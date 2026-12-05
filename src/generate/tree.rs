//! The seeded tree generator (#29): a trunk, branches by a small recursive rule, and
//! leaves at the branch tips, as voxels.
//!
//! The algorithm is pinned, as the random stream and the noise are: the same
//! parameters and seed give the same voxels on every platform and in every later 0.x
//! version, or the change is noted in the CHANGELOG. Everything is computed in `f64`
//! with `+`, `-`, `*`, `/` and `sqrt`, which IEEE 754 rounds exactly, and angles come
//! from the crate's own series ([`turn64`]), never from the platform's `sin` or `cos`.
//!
//! In tree space, in voxels, the trunk's foot is at the origin and +Y is up:
//!
//! 1. The trunk stands from `(0, 0, 0)` to `(0, height, 0)`. Its cross-section is a
//!    regular polygon of `segments` sides, a side facing +X, whose circumradius
//!    narrows linearly from `radius` at the foot to `radius * taper` at the top.
//! 2. Each branch level, from 1 to `levels`, gives every branch of the level before
//!    (the trunk for level 1) `count` children from its tip. Child `k` leans `angle`
//!    degrees from its parent's direction, turned about it by the parent's own turn
//!    plus `k * 360 / count` degrees plus a seeded jitter in `[-jitter, jitter)`
//!    degrees (one draw of the stream per child, parents in order, level by level).
//!    It is `length` times as long as its parent; its radius starts at its parent's
//!    end radius and narrows by `taper`. Branches are round: the voxels whose centers
//!    lie within the radius of the segment, the radius interpolated along it. Every
//!    radius is at least [`MIN_RADIUS`], so that branches are joined face to face.
//! 3. Leaves go at every tip of the last level (the trunk's top when there are no
//!    branches), in tip order: a `blob` is a ball of diameter `size` times a seeded
//!    factor in `[0.85, 1.15)` (one draw a tip); `cards` are two crossed slabs one
//!    voxel thick and `size` wide, facing X and Z. Leaves fill only empty voxels.
//! 4. Leaf voxels are shaded across their keys by height, from the lowest leaf voxel
//!    (the first key) to the highest (the last): the key `floor(h * (n - 1) + t)` of
//!    `n` keys at the height fraction `h`, where `t` is 1/2, or with `dither=` the
//!    ordered (Bayer) threshold of the voxel at `(x + y, z + y)`.
//! 5. The grid spans every voxel any part reaches, cut at the ground (`y >= 0`).
//!    Voxel `(i, j, k)` has its center at `(min_x + i + 1/2, j + 1/2, min_z + k + 1/2)`,
//!    and the model's origin is the trunk's foot.

use crate::primitive::turn64;
use crate::random::Random;

/// The smallest radius of a branch, in voxels: a ball this wide around any point of a
/// segment holds the voxel around that point, so a branch is joined face to face.
pub(crate) const MIN_RADIUS: f64 = 0.9;
/// The most voxel tests a tree's parts may make together, the trunk's once a side.
pub(crate) const MAX_WORK: u64 = 1 << 26;
/// The most branch tips a tree may have.
pub(crate) const MAX_TIPS: u64 = 4096;
/// Steps per degree of the angles turned: 1/64 degree.
const STEPS: f64 = 64.0;
/// A whole turn in steps.
const TURN: u32 = 360 * 64;

/// How leaves are drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LeafStyle {
    Blob,
    Cards,
}

/// A tree's parameters, its keys as cell values (a key's index in the palette plus 1).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TreeSpec {
    pub height: u32,
    pub radius: f64,
    pub taper: f64,
    pub segments: u32,
    pub trunk_key: u16,
    pub levels: u32,
    pub count: u32,
    pub angle: f64,
    pub length: f64,
    pub jitter: f64,
    pub branch_key: u16,
    pub leaves: Option<Leaves>,
}

/// Leaves at the tips.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Leaves {
    pub style: LeafStyle,
    pub size: f64,
    /// From the lowest leaves to the highest.
    pub keys: Vec<u16>,
    /// 0 for none, or the side of the Bayer matrix: 2 or 4.
    pub dither: u32,
}

/// A tree made from a seed: its voxels and where its tips are.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Grown {
    /// `[width, depth, height]`.
    pub size: [u32; 3],
    /// `x` fastest, then `z`, then `y`.
    pub cells: Vec<u16>,
    /// The trunk's foot in voxels from the grid's back left bottom corner.
    pub origin: [f32; 3],
    /// The tips in voxels from the same corner.
    pub tips: Vec<[f32; 3]>,
}

/// Why a tree could not be made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TooLarge {
    /// A side is longer than the limit, given.
    Side(u64),
    /// It has more voxels than the limit, given.
    Voxels(u64),
    /// Its parts test more voxels than [`MAX_WORK`].
    Work(u64),
}

/// A segment of wood: a branch, round.
#[derive(Clone, Copy, Debug)]
struct Branch {
    from: [f64; 3],
    to: [f64; 3],
    /// Unit direction.
    dir: [f64; 3],
    length: f64,
    /// Radius at `from` and at `to`.
    radii: [f64; 2],
    /// The turn about the parent, in steps.
    turn: i64,
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalized(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt();
    if n == 0.0 {
        [0.0, 1.0, 0.0]
    } else {
        mul(a, 1.0 / n)
    }
}

/// Degrees to steps of a turn, rounded half away from zero.
fn steps(degrees: f64) -> i64 {
    (degrees * STEPS).round() as i64
}

/// `[cos, sin]` of a turn given in steps.
fn trig(steps: i64) -> [f64; 2] {
    turn64(steps.rem_euclid(i64::from(TURN)) as u32, TURN)
}

/// The tree of `spec` and `seed`, within `max_side` voxels a side and `max_voxels`
/// voxels in all.
pub(crate) fn grow(
    spec: &TreeSpec,
    seed: u64,
    max_side: u32,
    max_voxels: u64,
) -> Result<Grown, TooLarge> {
    let mut random = Random::new(seed);
    let height = f64::from(spec.height);
    let trunk = Branch {
        from: [0.0; 3],
        to: [0.0, height, 0.0],
        dir: [0.0, 1.0, 0.0],
        length: height,
        radii: [
            spec.radius.max(MIN_RADIUS),
            (spec.radius * spec.taper).max(MIN_RADIUS),
        ],
        turn: 0,
    };
    let mut branches: Vec<Branch> = Vec::new();
    let mut level: Vec<Branch> = vec![trunk];
    let lean = trig(steps(spec.angle));
    for _ in 0..spec.levels {
        let mut next = Vec::with_capacity(level.len() * spec.count as usize);
        for parent in &level {
            // A basis about the parent's direction.
            let reference = if parent.dir[1].abs() < 0.9 {
                [0.0, 1.0, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            let u = normalized(cross(reference, parent.dir));
            let v = cross(parent.dir, u);
            for k in 0..spec.count {
                let jitter = (2.0 * f64::from(random.unit()) - 1.0) * spec.jitter;
                let turn = parent.turn
                    + i64::from(TURN) * i64::from(k) / i64::from(spec.count)
                    + steps(jitter);
                let [c, s] = trig(turn);
                let side = add(mul(u, c), mul(v, s));
                let dir = normalized(add(mul(parent.dir, lean[0]), mul(side, lean[1])));
                let length = parent.length * spec.length;
                let base = parent.radii[1];
                next.push(Branch {
                    from: parent.to,
                    to: add(parent.to, mul(dir, length)),
                    dir,
                    length,
                    radii: [base, (base * spec.taper).max(MIN_RADIUS)],
                    turn,
                });
            }
        }
        branches.append(&mut level);
        level = next;
    }
    // The last level's ends are the tips.
    let tips: Vec<[f64; 3]> = level.iter().map(|b| b.to).collect();
    branches.extend(level);
    // Each tip's leaves: a ball's radius, or the cards' half side.
    let leaves: Vec<f64> = match &spec.leaves {
        Some(l) => tips
            .iter()
            .map(|_| match l.style {
                LeafStyle::Blob => l.size / 2.0 * (0.85 + 0.3 * f64::from(random.unit())),
                LeafStyle::Cards => l.size / 2.0,
            })
            .collect(),
        None => Vec::new(),
    };
    // The box around every part, cut at the ground.
    // The trunk, a prism, reaches its radius about its axis only.
    let r = trunk.radii[0];
    let (mut lo, mut hi) = ([-r, 0.0, -r], [r, height, r]);
    let mut grow_box = |p: [f64; 3], r: f64| {
        // A part wholly under the ground adds no voxel.
        if p[1] + r < 0.0 {
            return;
        }
        for i in 0..3 {
            lo[i] = lo[i].min(p[i] - r);
            hi[i] = hi[i].max(p[i] + r);
        }
    };
    for b in &branches[1..] {
        grow_box(b.from, b.radii[0]);
        grow_box(b.to, b.radii[1]);
    }
    for (tip, r) in tips.iter().zip(&leaves) {
        grow_box(*tip, *r);
    }
    lo[1] = 0.0;
    let corner = [lo[0].floor(), 0.0, lo[2].floor()];
    let far = [hi[0].ceil(), hi[1].ceil().max(1.0), hi[2].ceil()];
    let sides = [far[0] - corner[0], far[2] - corner[2], far[1] - corner[1]];
    let longest = sides.iter().fold(0.0f64, |m, &s| m.max(s));
    if longest > f64::from(max_side) {
        return Err(TooLarge::Side(u64::from(max_side)));
    }
    let size = sides.map(|s| s as u32);
    check_volume(size, max_voxels)?;
    let [w, d, h] = size.map(|s| s as usize);
    let center = |i: usize, j: usize, k: usize| {
        [
            corner[0] + i as f64 + 0.5,
            j as f64 + 0.5,
            corner[2] + k as f64 + 0.5,
        ]
    };
    // The voxels whose centers fall in the box from `a` to `b`, in tree space.
    let range = |a: f64, b: f64, origin: f64, n: usize| {
        let first = ((a - origin - 0.5).ceil().max(0.0)) as usize;
        let last = ((b - origin - 0.5).floor().min(n as f64 - 1.0)).max(-1.0);
        (first, last as i64)
    };
    let index = |i: usize, j: usize, k: usize| (j * d + k) * w + i;
    // The voxels each part tests, counted before any is: bounded, so that many large
    // parts in a small grid cannot take long.
    let span = |a: f64, b: f64, origin: f64, n: usize| {
        let (first, last) = range(a, b, origin, n);
        (last + 1 - first as i64).max(0) as u64
    };
    let cube = |c: [f64; 3], r: [f64; 3]| {
        span(c[0] - r[0], c[0] + r[0], corner[0], w)
            * span(c[1] - r[1], c[1] + r[1], 0.0, h)
            * span(c[2] - r[2], c[2] + r[2], corner[2], d)
    };
    let mut work = cube(
        [0.0, height / 2.0, 0.0],
        [trunk.radii[0], height / 2.0, trunk.radii[0]],
    ) * u64::from(spec.segments);
    for b in &branches[1..] {
        let r = b.radii[0].max(b.radii[1]);
        let mid = mul(add(b.from, b.to), 0.5);
        let half = sub(b.to, mid).map(|v| v.abs() + r);
        work = work.saturating_add(cube(mid, half));
    }
    if let Some(l) = &spec.leaves {
        for (tip, &r) in tips.iter().zip(&leaves) {
            work = work.saturating_add(match l.style {
                LeafStyle::Blob => cube(*tip, [r; 3]),
                LeafStyle::Cards => cube(*tip, [0.5, r, r]) + cube(*tip, [r, r, 0.5]),
            });
        }
    }
    if work > MAX_WORK {
        return Err(TooLarge::Work(MAX_WORK));
    }
    let mut cells = vec![0u16; w * d * h];
    // The trunk: a tapered prism.
    {
        let r = trunk.radii[0];
        let n = spec.segments;
        let apothem = turn64(1, 2 * n)[0];
        let normals: Vec<[f64; 2]> = (0..n).map(|s| turn64(2 * s + 1, 2 * n)).collect();
        let (x0, x1) = range(-r, r, corner[0], w);
        let (z0, z1) = range(-r, r, corner[2], d);
        let (y0, y1) = range(0.0, height, 0.0, h);
        for j in each(y0, y1) {
            for k in each(z0, z1) {
                for i in each(x0, x1) {
                    let p = center(i, j, k);
                    let t = (p[1] / height).clamp(0.0, 1.0);
                    let radius = trunk.radii[0] + (trunk.radii[1] - trunk.radii[0]) * t;
                    let inside = normals
                        .iter()
                        .all(|[c, s]| p[0] * c + p[2] * s <= (radius * apothem).max(MIN_RADIUS));
                    if inside {
                        cells[index(i, j, k)] = spec.trunk_key;
                    }
                }
            }
        }
    }
    // The branches: round, tapered segments.
    // The first is the trunk.
    for b in &branches[1..] {
        let r = b.radii[0].max(b.radii[1]);
        let (x0, x1) = range(
            b.from[0].min(b.to[0]) - r,
            b.from[0].max(b.to[0]) + r,
            corner[0],
            w,
        );
        let (y0, y1) = range(
            b.from[1].min(b.to[1]) - r,
            b.from[1].max(b.to[1]) + r,
            0.0,
            h,
        );
        let (z0, z1) = range(
            b.from[2].min(b.to[2]) - r,
            b.from[2].max(b.to[2]) + r,
            corner[2],
            d,
        );
        let axis = sub(b.to, b.from);
        let along = dot(axis, axis);
        for j in each(y0, y1) {
            for k in each(z0, z1) {
                for i in each(x0, x1) {
                    let p = center(i, j, k);
                    let t = if along > 0.0 {
                        (dot(sub(p, b.from), axis) / along).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let near = add(b.from, mul(axis, t));
                    let off = sub(p, near);
                    let radius = b.radii[0] + (b.radii[1] - b.radii[0]) * t;
                    if dot(off, off) <= radius * radius {
                        cells[index(i, j, k)] = spec.branch_key;
                    }
                }
            }
        }
    }
    // The leaves, in empty voxels, marked first and shaded after.
    const LEAF: u16 = u16::MAX;
    if let Some(l) = &spec.leaves {
        for (tip, &r) in tips.iter().zip(&leaves) {
            // A ball's box, or each card's.
            let boxes: &[[f64; 3]] = match l.style {
                LeafStyle::Blob => &[[r; 3]],
                LeafStyle::Cards => &[[0.5, r, r], [r, r, 0.5]],
            };
            for half in boxes {
                let (x0, x1) = range(tip[0] - half[0], tip[0] + half[0], corner[0], w);
                let (y0, y1) = range(tip[1] - half[1], tip[1] + half[1], 0.0, h);
                let (z0, z1) = range(tip[2] - half[2], tip[2] + half[2], corner[2], d);
                for j in each(y0, y1) {
                    for k in each(z0, z1) {
                        for i in each(x0, x1) {
                            let p = center(i, j, k);
                            let off = sub(p, *tip);
                            let leaf = match l.style {
                                LeafStyle::Blob => dot(off, off) <= r * r,
                                LeafStyle::Cards => {
                                    let thin = |v: f64| v > -0.5 && v <= 0.5;
                                    let wide = |v: f64| v.abs() <= r;
                                    wide(off[1])
                                        && ((thin(off[0]) && wide(off[2]))
                                            || (thin(off[2]) && wide(off[0])))
                                }
                            };
                            let cell = &mut cells[index(i, j, k)];
                            if leaf && *cell == 0 {
                                *cell = LEAF;
                            }
                        }
                    }
                }
            }
        }
        shade(&mut cells, [w, d, h], &l.keys, l.dither);
    }
    let origin = [-corner[0] as f32, 0.0, -corner[2] as f32];
    let tips = tips
        .iter()
        .map(|t| {
            [
                (t[0] - corner[0]) as f32,
                t[1] as f32,
                (t[2] - corner[2]) as f32,
            ]
        })
        .collect();
    Ok(Grown {
        size,
        cells,
        origin,
        tips,
    })
}

/// The indices from `first` to `last`, none when `last` is below `first`.
fn each(first: usize, last: i64) -> impl Iterator<Item = usize> {
    let end = if last < first as i64 {
        first
    } else {
        last as usize + 1
    };
    first..end
}

/// The ordered dither's thresholds, in sixteenths: Bayer's 2 × 2 and 4 × 4 matrices.
const BAYER2: [[u32; 2]; 2] = [[0, 2], [3, 1]];
const BAYER4: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Gives the leaf voxels (marked `u16::MAX`) their `keys` by height, dithered with a
/// Bayer matrix of side `dither` (2 or 4) or not (0).
pub(crate) fn shade(cells: &mut [u16], [w, d, h]: [usize; 3], keys: &[u16], dither: u32) {
    let layer = w * d;
    let rows: Vec<usize> = (0..h)
        .filter(|&j| cells[j * layer..(j + 1) * layer].contains(&u16::MAX))
        .collect();
    let (Some(&low), Some(&high)) = (rows.first(), rows.last()) else {
        return;
    };
    let n = keys.len();
    for j in low..=high {
        let fraction = if high == low {
            0.0
        } else {
            (j - low) as f64 / (high - low) as f64
        };
        for k in 0..d {
            for i in 0..w {
                let cell = &mut cells[(j * d + k) * w + i];
                if *cell != u16::MAX {
                    continue;
                }
                let threshold = match dither {
                    2 => (f64::from(BAYER2[(k + j) % 2][(i + j) % 2]) + 0.5) / 4.0,
                    4 => (f64::from(BAYER4[(k + j) % 4][(i + j) % 4]) + 0.5) / 16.0,
                    _ => 0.5,
                };
                let at = (fraction * (n - 1) as f64 + threshold).floor() as usize;
                *cell = keys[at.min(n - 1)];
            }
        }
    }
}

impl TooLarge {
    /// Why the tree named `name` was not made.
    pub(crate) fn message(self, what: &str, name: &str) -> String {
        match self {
            TooLarge::Side(max) => {
                format!("{what} `{name}` grows more than the limit of {max} voxels on a side")
            }
            TooLarge::Voxels(max) => {
                format!("{what} `{name}` grows more voxels than the {max} left of the limit")
            }
            TooLarge::Work(max) => format!(
                "{what} `{name}` has parts that together test more than {max} voxels; make fewer or smaller branches or leaves"
            ),
        }
    }
}

/// Whether a grid of `size` voxels fits within `max_voxels` and, at two bytes a voxel,
/// in memory, whatever the limits say.
pub(crate) fn check_volume(size: [u32; 3], max_voxels: u64) -> Result<(), TooLarge> {
    let count = size
        .iter()
        .try_fold(1u64, |n, &s| n.checked_mul(u64::from(s)))
        .filter(|&n| n <= max_voxels)
        .ok_or(TooLarge::Voxels(max_voxels))?;
    let fits = usize::try_from(count)
        .ok()
        .and_then(|c| c.checked_mul(2))
        .is_some_and(|bytes| bytes <= isize::MAX as usize);
    if fits {
        Ok(())
    } else {
        Err(TooLarge::Voxels(max_voxels))
    }
}
