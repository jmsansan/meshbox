//! The seeded rock (#30): a low-poly blob, an icosahedron subdivided and its corners
//! pushed in and out by a seeded amount, flat-shaded.
//!
//! The algorithm is pinned, as the tree's is: a change is noted in the CHANGELOG.
//!
//! 1. The twelve corners of an icosahedron, `(0, ±1, ±φ)` and its cyclic turns with
//!    φ the golden ratio, and its twenty faces, each turned to face outward.
//! 2. Each of the twelve corners `i` gets a radius `1 + r * (v - 1/2)`, with `r` the
//!    roughness over 100 and `v` the crate's lattice value `random::lattice(seed, 0,
//!    i, 0)`.
//! 3. `facets=low` splits every face once into four at its edges' midpoints,
//!    `facets=medium` twice: 80 or 320 triangles. Each new corner, numbered in the
//!    order made, points at its edge's middle pushed onto the unit sphere, and its
//!    radius is the mean of its edge's plus `r / 2^level * (v - 1/2)`, `v` the
//!    lattice value `(seed, level, i, 0)`: a midpoint displacement, rougher at large
//!    scales than small ones.
//! 4. The blob is stretched to fill `size` exactly (width along X, depth along Z,
//!    height along Y), its box centered over `at` and its lowest corner at `at`'s
//!    height.
//!
//! Faces are keyed by how much they face up: `bottom` below a third of a turn up
//! (their normal's Y under -1/3), `top` above (over 1/3), `sides` between.

use crate::random::lattice;

/// The golden ratio, `(1 + √5) / 2`.
const PHI: f64 = 1.618_033_988_749_895;

/// The icosahedron's corners.
const CORNERS: [[f64; 3]; 12] = [
    [-1.0, PHI, 0.0],
    [1.0, PHI, 0.0],
    [-1.0, -PHI, 0.0],
    [1.0, -PHI, 0.0],
    [0.0, -1.0, PHI],
    [0.0, 1.0, PHI],
    [0.0, -1.0, -PHI],
    [0.0, 1.0, -PHI],
    [PHI, 0.0, -1.0],
    [PHI, 0.0, 1.0],
    [-PHI, 0.0, -1.0],
    [-PHI, 0.0, 1.0],
];

/// Its faces, counter-clockwise seen from outside.
const FACES: [[usize; 3]; 20] = [
    [0, 11, 5],
    [0, 5, 1],
    [0, 1, 7],
    [0, 7, 10],
    [0, 10, 11],
    [1, 5, 9],
    [5, 11, 4],
    [11, 10, 2],
    [10, 7, 6],
    [7, 1, 8],
    [3, 9, 4],
    [3, 4, 2],
    [3, 2, 6],
    [3, 6, 8],
    [3, 8, 9],
    [4, 9, 5],
    [2, 4, 11],
    [6, 2, 10],
    [8, 6, 7],
    [9, 8, 1],
];

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / n, v[1] / n, v[2] / n]
}

/// The rock's triangles, counter-clockwise seen from outside, in units: `size` is
/// `[width, depth, height]`, `facets` 1 or 2 splits.
pub(crate) fn triangles(
    at: [f32; 3],
    size: [f32; 3],
    seed: u64,
    roughness: u32,
    facets: u32,
) -> Vec<[[f32; 3]; 3]> {
    let rough = f64::from(roughness) / 100.0;
    let mut corners: Vec<[f64; 3]> = CORNERS.iter().map(|&c| unit(c)).collect();
    let mut radii: Vec<f64> = (0..corners.len())
        .map(|i| 1.0 + rough * (f64::from(lattice(seed, 0, i as u32, 0)) - 0.5))
        .collect();
    let mut faces: Vec<[usize; 3]> = FACES.to_vec();
    let mut amplitude = rough;
    for level in 1..=facets {
        amplitude /= 2.0;
        let mut middle: std::collections::HashMap<(usize, usize), usize> =
            std::collections::HashMap::new();
        let mut split = Vec::with_capacity(faces.len() * 4);
        for &[a, b, c] in &faces {
            let mut mid = |p: usize, q: usize| {
                *middle.entry((p.min(q), p.max(q))).or_insert_with(|| {
                    let (u, v) = (corners[p], corners[q]);
                    let i = corners.len();
                    corners.push(unit([
                        (u[0] + v[0]) / 2.0,
                        (u[1] + v[1]) / 2.0,
                        (u[2] + v[2]) / 2.0,
                    ]));
                    let noise = f64::from(lattice(seed, level, i as u32, 0)) - 0.5;
                    radii.push((radii[p] + radii[q]) / 2.0 + amplitude * noise);
                    i
                })
            };
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            split.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = split;
    }
    // Stretched to fill `size` exactly: X across the width, Z the depth, Y the height,
    // the middle over `at` and the lowest corner on its ground.
    let pushed: Vec<[f64; 3]> = corners
        .iter()
        .zip(&radii)
        .map(|(c, r)| [c[0] * r, c[1] * r, c[2] * r])
        .collect();
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in &pushed {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let extent = [size[0], size[2], size[1]].map(f64::from);
    let base = [
        f64::from(at[0]) - extent[0] / 2.0,
        f64::from(at[1]),
        f64::from(at[2]) - extent[2] / 2.0,
    ];
    let place = |p: [f64; 3]| {
        [0, 1, 2].map(|i| (base[i] + (p[i] - lo[i]) / (hi[i] - lo[i]) * extent[i]) as f32)
    };
    faces.iter().map(|f| f.map(|i| place(pushed[i]))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icosahedron_faces_outward() {
        for f in FACES {
            let [a, b, c] = f.map(|i| CORNERS[i]);
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let centroid = [0, 1, 2].map(|i| a[i] + b[i] + c[i]);
            assert!(
                n[0] * centroid[0] + n[1] * centroid[1] + n[2] * centroid[2] > 0.0,
                "{f:?}"
            );
        }
    }
}
