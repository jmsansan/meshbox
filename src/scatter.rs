//! Scattering over terrain (#31): seeded instances of models on a terrain's surface,
//! kept as lists of transforms rather than merged geometry.
//!
//! The algorithm is pinned, as the generators' are: the same seed gives the same
//! instances on every platform and in every later 0.x version, and a change is noted
//! in the CHANGELOG. Every step is `f64` arithmetic on the terrain's `f32` heights
//! and the crate's random stream, with no platform function (no square root or
//! trigonometry: turns come from the crate's own series).
//!
//! The `place` lines run in order. Line `i` (from 0) draws from the stream of
//! `mix(seed ^ (i + 1))` (SplitMix64's finalizer). It throws
//! `floor(density × width × depth)` darts, the terrain's width and depth in meters,
//! and for each:
//!
//! 1. draws `x` then `z`, each `u = (next_u64 >> 11) / 2^53` times the width or depth
//!    `W`, rounded to where it is written: `f64(f32(u × W − W / 2)) + W / 2`, a point
//!    in meters from the terrain's back left corner, in the cell
//!    `(min(floor(x / cell), w - 1), min(floor(z / cell), d - 1))`;
//! 2. keeps it only if the cell is open in the `mask`, has no key of `avoid` (the
//!    water's key counts for a cell under water), is no steeper than `slope<D` (the
//!    cell's mean slope, as a painting rule measures it), has a surface height within
//!    `height=`, is within `near=`'s distance of an instance of that model placed
//!    by an earlier line, and is at least `spacing` from every instance placed so
//!    far, by any line: dart throwing, which samples a Poisson disk;
//! 3. then, for an instance kept, draws its variant (`floor(unit × variants)`) when
//!    `variants` is more than 1, its turn about Y (`next_u64 >> 47`, of 2^17 turns)
//!    with `rotate=random`, and its scale (`low + unit × (high - low)`) with `scale=`.
//!
//! The surface height is that of the terrain's mesh: on a smooth or flat terrain,
//! the plane of the cell's triangle under the point (cells split along their shorter
//! diagonal); on a terraced one, the cell's top.

use crate::random::{Random, mix};
use crate::terrain::{Terrain, TerrainStyle};

/// The most darts the `place` lines of a document throw, all scatters together.
pub(crate) const MAX_DARTS: u64 = 1 << 24;
/// The most instances a document's scatters place, all together.
pub(crate) const MAX_INSTANCES: usize = 1 << 18;

/// What is left of a document's darts and instances.
pub(crate) struct Budget {
    pub darts: u64,
    pub instances: usize,
    /// Distance tests between a dart and the instances near it.
    pub tests: u64,
}

/// The most distance tests (a dart against an instance near it, for `spacing` or
/// `near=`) a document's scatters make, all together. Darts and instances alone do not
/// bound the work: dense earlier lines can crowd a later line's neighborhoods.
pub(crate) const MAX_TESTS: u64 = 1 << 28;

/// How a scatter's glb draws its instances.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum Instancing {
    /// A node per model with `EXT_mesh_gpu_instancing`: the default.
    Gpu,
    /// A node per instance, for viewers without the extension.
    Nodes,
}

impl Instancing {
    /// Its name in the text format: `gpu` or `nodes`.
    pub fn as_str(self) -> &'static str {
        match self {
            Instancing::Gpu => "gpu",
            Instancing::Nodes => "nodes",
        }
    }
}

/// One instance: where it stands on the terrain, in meters with the terrain's origin
/// (the middle of its grid at height 0), its turn as a unit quaternion `[x, y, z, w]`
/// (about Y only) and its uniform scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    /// Where its origin stands, in meters.
    pub translation: [f32; 3],
    /// Its turn about Y, a unit quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
    /// Its uniform scale.
    pub scale: f32,
}

/// The instances of one model, or of one variant of a generator.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceGroup {
    pub(crate) model: String,
    pub(crate) source: String,
    pub(crate) seed: Option<u64>,
    pub(crate) instances: Vec<Instance>,
}

impl InstanceGroup {
    /// The model drawn: the model placed, or with `variants=`, its variant
    /// `NAME_sSEED` as [`Document::variants`](crate::Document::variants) names it.
    pub fn model(&self) -> &str {
        &self.model
    }
    /// The model the `place` line names.
    pub fn source(&self) -> &str {
        &self.source
    }
    /// The variant's seed, for a variant.
    pub fn seed(&self) -> Option<u64> {
        self.seed
    }
    /// Its instances, in the order placed.
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }
}

/// A scatter: instances of models on a terrain, grouped by the model drawn, in the
/// order each model is first placed.
///
/// ```
/// let document = meshbox::Document::parse(
///     "palette p\n  g #4f8a3a\n  s #8f97a3\n\
///      terrain field 8x8 palette=p key=g\n  heights\n    000000000\n    000000000\n    000000000\n    000000000\n    000000000\n    000000000\n    000000000\n    000000000\n    000000000\n\
///      rock stone palette=p size=8x8x6 keys=s\n\
///      scatter stones on=field seed=1\n  place stone spacing=2 density=0.5\n",
/// )?;
/// let scatter = document.scatter("stones").unwrap();
/// let stones = &scatter.groups()[0];
/// assert_eq!(stones.model(), "stone");
/// assert!(!stones.instances().is_empty());
/// # Ok::<(), meshbox::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Scatter {
    pub(crate) name: String,
    pub(crate) terrain: String,
    pub(crate) instancing: Instancing,
    pub(crate) groups: Vec<InstanceGroup>,
}

impl Scatter {
    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// The terrain it stands on.
    pub fn terrain(&self) -> &str {
        &self.terrain
    }
    /// How its glb draws the instances.
    pub fn instancing(&self) -> Instancing {
        self.instancing
    }
    /// Its instances, by model drawn.
    pub fn groups(&self) -> &[InstanceGroup] {
        &self.groups
    }
    /// How many instances it has in all.
    pub fn instance_count(&self) -> usize {
        self.groups.iter().map(|g| g.instances.len()).sum()
    }
}

/// A `place` line, its names looked up.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Place {
    pub model: String,
    /// For a generator, its seed: variants take the seeds from it on.
    pub seed: Option<u64>,
    pub variants: u32,
    pub spacing: f64,
    pub density: f64,
    /// The square of the cosine of the steepest slope.
    pub slope: Option<f64>,
    pub height: Option<(f64, f64)>,
    pub avoid: Vec<char>,
    /// Whether each cell is open, `x` fastest, rows from the back.
    pub mask: Option<Vec<bool>>,
    /// The earlier lines that place the model named, and the distance from their
    /// instances.
    pub near: Option<(Vec<usize>, f64)>,
    pub rotate: bool,
    pub scale: Option<(f64, f64)>,
}

/// Why a scatter could not be placed: the line, and what.
#[derive(Debug)]
pub(crate) enum TooMany {
    /// More than [`MAX_DARTS`] darts in the document, reached on that line.
    Darts(usize),
    /// More than [`MAX_INSTANCES`] instances in the document, reached on that line.
    Instances(usize),
    /// More than [`MAX_TESTS`] distance tests in the document, reached on that line.
    Tests(usize),
}

/// The number of darts a line throws on a terrain of `size` meters.
pub(crate) fn darts(density: f64, size: [f64; 2]) -> u64 {
    let n = (density * size[0] * size[1]).floor();
    if n >= MAX_DARTS as f64 + 1.0 {
        MAX_DARTS + 1
    } else {
        n as u64
    }
}

/// A unit in `[0, 1)` with 53 random bits.
fn unit53(random: &mut Random) -> f64 {
    (random.next_u64() >> 11) as f64 / (1u64 << 53) as f64
}

/// The height of the terrain's surface at `(gx, gz)` in cells from its back left
/// corner, in the cell `(cx, cz)`.
pub(crate) fn surface(t: &Terrain, cx: usize, cz: usize, gx: f64, gz: f64) -> f64 {
    let h = |dx: usize, dz: usize| f64::from(t.height_at(cx + dx, cz + dz));
    let (h00, h10, h01, h11) = (h(0, 0), h(1, 0), h(0, 1), h(1, 1));
    if t.style == TerrainStyle::Terraced {
        return h00.max(h10).max(h01).max(h11);
    }
    let (fx, fz) = (gx - cx as f64, gz - cz as f64);
    if t.main_diagonal_at(cx, cz) {
        // Split from the back left corner to the front right.
        if fx >= fz {
            h00 + fx * (h10 - h00) + fz * (h11 - h10)
        } else {
            h00 + fz * (h01 - h00) + fx * (h11 - h01)
        }
    } else if fx + fz <= 1.0 {
        h00 + fx * (h10 - h00) + fz * (h01 - h00)
    } else {
        h11 + (1.0 - fx) * (h01 - h11) + (1.0 - fz) * (h10 - h11)
    }
}

/// Whether the cell `(x, z)` is no steeper than the slope whose cosine squared is
/// `cos2`: its mean slope, as [`crate::terrain_paint`] measures a rule's.
fn gentle(t: &Terrain, x: usize, z: usize, cos2: f64) -> bool {
    let h = |dx: usize, dz: usize| f64::from(t.height_at(x + dx, z + dz));
    let (h00, h10, h01, h11) = (h(0, 0), h(1, 0), h(0, 1), h(1, 1));
    let cell = f64::from(t.cell);
    let gx = ((h10 + h11) - (h00 + h01)) / (2.0 * cell);
    let gz = ((h01 + h11) - (h00 + h10)) / (2.0 * cell);
    cos2 * (1.0 + gx * gx + gz * gz) <= 1.0
}

/// A grid of buckets of points, `side` meters a bucket, to find near points fast.
struct Buckets {
    side: f64,
    map: std::collections::HashMap<(i64, i64), Vec<[f64; 2]>>,
}

impl Buckets {
    fn new(side: f64) -> Self {
        Self {
            side,
            map: std::collections::HashMap::new(),
        }
    }
    fn key(&self, p: [f64; 2]) -> (i64, i64) {
        (
            (p[0] / self.side).floor() as i64,
            (p[1] / self.side).floor() as i64,
        )
    }
    fn insert(&mut self, p: [f64; 2]) {
        let k = self.key(p);
        self.map.entry(k).or_default().push(p);
    }
    /// Whether a point is closer to `p` than `r` (or within `r` when `inclusive`),
    /// with `r` at most the side. Each point tested takes one of `tests`; `None` when
    /// they run out.
    fn any_within(&self, p: [f64; 2], r: f64, inclusive: bool, tests: &mut u64) -> Option<bool> {
        let (i, j) = self.key(p);
        let r2 = r * r;
        for a in i - 1..=i + 1 {
            for b in j - 1..=j + 1 {
                let Some(list) = self.map.get(&(a, b)) else {
                    continue;
                };
                for q in list {
                    *tests = tests.checked_sub(1)?;
                    let (dx, dz) = (q[0] - p[0], q[1] - p[1]);
                    let d2 = dx * dx + dz * dz;
                    if d2 < r2 || (inclusive && d2 <= r2) {
                        return Some(true);
                    }
                }
            }
        }
        Some(false)
    }
}

/// One instance as placed: its line, variant, point in meters from the back left
/// corner, height, turn and scale.
struct Placed {
    line: usize,
    variant: u32,
    point: [f64; 2],
    height: f64,
    turn: Option<u32>,
    scale: f64,
}

/// Places the lines of `places` on `terrain` from `seed`.
pub(crate) fn scatter(
    name: &str,
    terrain: &Terrain,
    instancing: Instancing,
    seed: u64,
    places: &[Place],
    budget: &mut Budget,
) -> Result<Scatter, TooMany> {
    let [w, d] = terrain.size.map(|s| s as usize);
    let cell = f64::from(terrain.cell);
    let size = [w as f64 * cell, d as f64 * cell];
    let water = terrain.water();
    let mut placed: Vec<Placed> = Vec::new();
    for (i, place) in places.iter().enumerate() {
        let n = darts(place.density, size);
        if n > budget.darts {
            return Err(TooMany::Darts(i));
        }
        budget.darts -= n;
        let mut random = Random::new(mix(seed ^ (i as u64 + 1)));
        // Every instance so far, in buckets of this line's spacing.
        let mut spaced = Buckets::new(place.spacing);
        for p in &placed {
            spaced.insert(p.point);
        }
        let near = place.near.as_ref().map(|(lines, r)| {
            let mut b = Buckets::new(*r);
            for p in placed.iter().filter(|p| lines.contains(&p.line)) {
                b.insert(p.point);
            }
            (b, *r)
        });
        for _ in 0..n {
            // Where the instance will stand, as the `f32` it is written in.
            let x =
                f64::from((unit53(&mut random) * size[0] - size[0] / 2.0) as f32) + size[0] / 2.0;
            let z =
                f64::from((unit53(&mut random) * size[1] - size[1] / 2.0) as f32) + size[1] / 2.0;
            let (gx, gz) = (x / cell, z / cell);
            let cx = (gx.floor() as usize).min(w - 1);
            let cz = (gz.floor() as usize).min(d - 1);
            if let Some(mask) = &place.mask {
                if !mask[cz * w + cx] {
                    continue;
                }
            }
            if !place.avoid.is_empty() {
                let key = terrain.key(cx as u32, cz as u32);
                let wet = water
                    .filter(|_| terrain.is_under_water(cx as u32, cz as u32))
                    .map(|(_, k)| k);
                if place
                    .avoid
                    .iter()
                    .any(|&a| key == Some(a) || wet == Some(a))
                {
                    continue;
                }
            }
            if let Some(cos2) = place.slope {
                if !gentle(terrain, cx, cz, cos2) {
                    continue;
                }
            }
            let height = surface(terrain, cx, cz, gx, gz);
            if let Some((low, high)) = place.height {
                if height < low || height > high {
                    continue;
                }
            }
            if let Some((b, r)) = &near {
                match b.any_within([x, z], *r, true, &mut budget.tests) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => return Err(TooMany::Tests(i)),
                }
            }
            match spaced.any_within([x, z], place.spacing, false, &mut budget.tests) {
                Some(false) => {}
                Some(true) => continue,
                None => return Err(TooMany::Tests(i)),
            }
            if budget.instances == 0 {
                return Err(TooMany::Instances(i));
            }
            budget.instances -= 1;
            let variant = if place.variants > 1 {
                ((unit53(&mut random) * f64::from(place.variants)) as u32).min(place.variants - 1)
            } else {
                0
            };
            let turn = place.rotate.then(|| (random.next_u64() >> 47) as u32);
            let scale = match place.scale {
                Some((low, high)) => low + unit53(&mut random) * (high - low),
                None => 1.0,
            };
            spaced.insert([x, z]);
            placed.push(Placed {
                line: i,
                variant,
                point: [x, z],
                height,
                turn,
                scale,
            });
        }
    }
    // Grouped by the model drawn (the model placed, and its seed for a variant), in the
    // order each is first placed.
    let mut groups: Vec<InstanceGroup> = Vec::new();
    for p in &placed {
        let place = &places[p.line];
        let (model, seed) = match place.seed.filter(|_| place.variants > 1) {
            Some(s) => {
                let s = s.wrapping_add(u64::from(p.variant));
                (format!("{}_s{s}", place.model), Some(s))
            }
            None => (place.model.clone(), None),
        };
        let rotation = match p.turn {
            // Half the turn, about Y.
            Some(k) => {
                let [c, s] = crate::primitive::turn64(k, 1 << 18);
                [0.0, s as f32, 0.0, c as f32]
            }
            None => [0.0, 0.0, 0.0, 1.0],
        };
        let instance = Instance {
            translation: [
                (p.point[0] - size[0] / 2.0) as f32,
                p.height as f32,
                (p.point[1] - size[1] / 2.0) as f32,
            ],
            rotation,
            scale: p.scale as f32,
        };
        match groups
            .iter_mut()
            .find(|g| g.source == place.model && g.seed == seed)
        {
            Some(g) => g.instances.push(instance),
            None => groups.push(InstanceGroup {
                model,
                source: place.model.clone(),
                seed,
                instances: vec![instance],
            }),
        }
    }
    Ok(Scatter {
        name: name.to_owned(),
        terrain: terrain.name.clone(),
        instancing,
        groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(spacing: f64, density: f64) -> Place {
        Place {
            model: "m".to_owned(),
            seed: None,
            variants: 1,
            spacing,
            density,
            slope: None,
            height: None,
            avoid: Vec::new(),
            mask: None,
            near: None,
            rotate: false,
            scale: None,
        }
    }

    #[test]
    fn distance_tests_are_bounded() {
        let d = crate::Document::parse(
            "palette p\n  g #00ff00\nterrain t 8x8 palette=p key=g\nmodel m palette=p\n  box size=1x1x1 key=g\n",
        )
        .unwrap();
        let t = d.terrain("t").unwrap();
        // Dense small instances, then a line with a wide spacing whose darts each test
        // many of them.
        let places = [line(0.05, 200.0), line(4.0, 50.0)];
        let budget = |tests| Budget {
            darts: MAX_DARTS,
            instances: MAX_INSTANCES,
            tests,
        };
        let mut wide = budget(MAX_TESTS);
        assert!(scatter("s", t, Instancing::Gpu, 1, &places, &mut wide).is_ok());
        let used = MAX_TESTS - wide.tests;
        assert!(used > 100_000, "{used}");
        let mut tight = budget(used - 1);
        assert!(matches!(
            scatter("s", t, Instancing::Gpu, 1, &places, &mut tight),
            Err(TooMany::Tests(_))
        ));
        let mut exact = budget(used);
        assert!(scatter("s", t, Instancing::Gpu, 1, &places, &mut exact).is_ok());
        assert_eq!(exact.tests, 0);
    }
}
