//! Terrain painting (#26): rules by slope and height, paths, water and dithered
//! borders. Every test is plain arithmetic in `f64` on the terrain's `f32` heights,
//! so that a terrain paints the same cells on every platform.

use crate::terrain::Terrain;

/// A comparison of a rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Compare {
    Above,
    Below,
}

/// `rule key=K [slope>D|slope<D] [height>H|height<H]`: paints the cells that meet
/// every condition.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rule {
    pub key: u16,
    /// The comparison, and the square of the cosine of the slope in degrees.
    pub slope: Option<(Compare, f64)>,
    /// The comparison, and the height in meters.
    pub height: Option<(Compare, f64)>,
}

/// `path key=K width=W points=X,Z X,Z ...`: paints the cells whose centers are within
/// half the width of the polyline through the centers of the cells named.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Path {
    pub key: u16,
    pub width: f32,
    pub points: Vec<[f32; 2]>,
}

/// A step of painting after the `paint` grid.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Paint {
    Rule(Rule),
    Path(Path),
}

/// The thresholds of an ordered dither of `n` by `n` (2 or 4): Bayer's matrices,
/// rows from the back.
const BAYER2: [[u32; 2]; 2] = [[0, 2], [3, 1]];
const BAYER4: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// The threshold of the sub-quad `(i, j)` of a dither of side `n`.
pub(crate) fn bayer(n: u32, i: u32, j: u32) -> u32 {
    if n == 2 {
        BAYER2[j as usize][i as usize]
    } else {
        BAYER4[j as usize][i as usize]
    }
}

/// Applies the rules of `steps`, in order, then its paths, in order, to the terrain's
/// cells.
pub(crate) fn paint(terrain: &mut Terrain, steps: &[Paint]) {
    let [w, d] = terrain.size.map(|s| s as usize);
    for step in steps {
        if let Paint::Rule(rule) = step {
            for z in 0..d {
                for x in 0..w {
                    if meets(terrain, rule, x, z) {
                        terrain.cells[z * w + x] = rule.key;
                    }
                }
            }
        }
    }
    for step in steps {
        if let Paint::Path(path) = step {
            let r = f64::from(path.width) / 2.0;
            for z in 0..d {
                for x in 0..w {
                    let c = [x as f64 + 0.5, z as f64 + 0.5];
                    if near(&path.points, c, r * r) {
                        terrain.cells[z * w + x] = path.key;
                    }
                }
            }
        }
    }
}

/// Whether the cell `(x, z)` meets every condition of `rule`.
fn meets(t: &Terrain, rule: &Rule, x: usize, z: usize) -> bool {
    let h = |dx: usize, dz: usize| f64::from(t.height_at(x + dx, z + dz));
    let (h00, h10, h01, h11) = (h(0, 0), h(1, 0), h(0, 1), h(1, 1));
    if let Some((compare, cos2)) = rule.slope {
        // The cell's mean slope, from the mean of its edges' rises along X and Z:
        // steeper than `D` degrees when `cos²D · (1 + gx² + gz²) > 1`, that is when
        // `gx² + gz² > tan²D`.
        let cell = f64::from(t.cell);
        let gx = ((h10 + h11) - (h00 + h01)) / (2.0 * cell);
        let gz = ((h01 + h11) - (h00 + h10)) / (2.0 * cell);
        let v = cos2 * (1.0 + gx * gx + gz * gz);
        let ok = match compare {
            Compare::Above => v > 1.0,
            Compare::Below => v < 1.0,
        };
        if !ok {
            return false;
        }
    }
    if let Some((compare, level)) = rule.height {
        let mean = (h00 + h10 + h01 + h11) / 4.0;
        let ok = match compare {
            Compare::Above => mean > level,
            Compare::Below => mean < level,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Whether `c` is within `sqrt(r2)` of the polyline through the centers of the cells
/// `points`. Inside a segment, the distance is measured as `cross² <= r2 · length²`,
/// without a division, so that a cell exactly at the edge of a path is on it.
fn near(points: &[[f32; 2]], c: [f64; 2], r2: f64) -> bool {
    let p = |i: usize| [f64::from(points[i][0]) + 0.5, f64::from(points[i][1]) + 0.5];
    let to_point = |a: [f64; 2]| {
        let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
        dx * dx + dz * dz <= r2
    };
    if points.len() == 1 {
        return to_point(p(0));
    }
    (1..points.len()).any(|i| {
        let (a, b) = (p(i - 1), p(i));
        let (ux, uz) = (b[0] - a[0], b[1] - a[1]);
        let (vx, vz) = (c[0] - a[0], c[1] - a[1]);
        let length2 = ux * ux + uz * uz;
        let along = vx * ux + vz * uz;
        if along <= 0.0 || length2 == 0.0 {
            to_point(a)
        } else if along >= length2 {
            to_point(b)
        } else {
            let cross = vx * uz - vz * ux;
            cross * cross <= r2 * length2
        }
    })
}
