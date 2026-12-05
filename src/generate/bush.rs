//! The seeded bush (#30): a voxel blob of noise inside an ellipsoid, shaded by height,
//! with seeded flowers on its surface.
//!
//! The algorithm is pinned, as the tree's is: a change is noted in the CHANGELOG.
//!
//! 1. The grid is `size`: `width × depth × height` voxels. The ellipsoid is centered
//!    across the width and depth, its radii half of them, and its center is at 0.4 of
//!    the height with a radius of 0.6 of it: the ground cuts a flat base.
//! 2. The voxel `(x, y, z)` is solid when `q <= 1 - r * v`: `q` is the squared
//!    distance of its center from the ellipsoid's center, each axis divided by its
//!    radius; `r` the roughness over 100; `v` the crate's lattice value
//!    `random::lattice(seed, y / 2, x / 2, z / 2)` (integer halves), so the surface
//!    is lumpy in blocks of two voxels.
//! 3. The voxel `(w / 2, floor(0.4 * h), d / 2)` (integer halves), the middle, and the
//!    voxels under it down to the ground are solid whatever step 2 says, and only the
//!    voxels joined face to face to them stay, so that nothing floats and a bush is
//!    never empty and always stands on the ground.
//! 4. They are shaded across `keys` by height as a tree's leaves are, with or without
//!    `dither=`.
//! 5. Every solid voxel with an empty voxel (or the grid's edge) beside or above it is
//!    on the surface. In order, `y` slowest, then `z`, then `x`, each draws a number
//!    `u` of the stream from `seed`; when `u * 100 < density`, it draws again to pick
//!    a key of `flowers` (`floor(u * n)` of `n`) and becomes that flower.

use crate::random::{Random, lattice};

use super::tree::{Grown, TooLarge, check_volume, shade};

/// A bush's parameters, keys as cell values (a key's index in the palette plus 1).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BushSpec {
    /// `[width, depth, height]` in voxels.
    pub size: [u32; 3],
    /// From the lowest voxels to the highest.
    pub keys: Vec<u16>,
    /// 0 for none, or the side of the Bayer matrix: 2 or 4.
    pub dither: u32,
    pub roughness: u32,
    pub flowers: Vec<u16>,
    /// Flowers per 100 surface voxels.
    pub density: u32,
}

/// The bush of `spec` and `seed`, within `max_side` voxels a side and `max_voxels`
/// voxels in all.
pub(crate) fn grow(
    spec: &BushSpec,
    seed: u64,
    max_side: u32,
    max_voxels: u64,
) -> Result<Grown, TooLarge> {
    if spec.size.iter().any(|&s| s > max_side) {
        return Err(TooLarge::Side(u64::from(max_side)));
    }
    check_volume(spec.size, max_voxels)?;
    let [w, d, h] = spec.size.map(|s| s as usize);
    let index = |x: usize, y: usize, z: usize| (y * d + z) * w + x;
    // The center is low, so that the ground cuts a flat base.
    let center = [w as f64 / 2.0, h as f64 * 0.4, d as f64 / 2.0];
    let radius = [w as f64 / 2.0, h as f64 * 0.6, d as f64 / 2.0];
    let rough = f64::from(spec.roughness) / 100.0;
    let mut solid = vec![false; w * d * h];
    for y in 0..h {
        for z in 0..d {
            for x in 0..w {
                let p = [x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5];
                let q: f64 = (0..3)
                    .map(|i| {
                        let t = (p[i] - center[i]) / radius[i];
                        t * t
                    })
                    .sum();
                let v = f64::from(lattice(seed, y as u32 / 2, x as u32 / 2, z as u32 / 2));
                solid[index(x, y, z)] = q <= 1.0 - rough * v;
            }
        }
    }
    // Keep what is joined to the middle, which stands on the ground.
    let middle = (w / 2, (h as f64 * 0.4) as usize, d / 2);
    for y in 0..=middle.1 {
        solid[index(middle.0, y, middle.2)] = true;
    }
    const LEAF: u16 = u16::MAX;
    let mut cells = vec![0u16; w * d * h];
    cells[index(middle.0, middle.1, middle.2)] = LEAF;
    let mut stack = vec![middle];
    while let Some((x, y, z)) = stack.pop() {
        let near = [
            (x.wrapping_sub(1), y, z),
            (x + 1, y, z),
            (x, y.wrapping_sub(1), z),
            (x, y + 1, z),
            (x, y, z.wrapping_sub(1)),
            (x, y, z + 1),
        ];
        for (a, b, c) in near {
            if a < w && b < h && c < d && solid[index(a, b, c)] && cells[index(a, b, c)] == 0 {
                cells[index(a, b, c)] = LEAF;
                stack.push((a, b, c));
            }
        }
    }
    shade(&mut cells, [w, d, h], &spec.keys, spec.dither);
    if !spec.flowers.is_empty() && spec.density > 0 {
        // Shading and flowers leave solid voxels solid, so the surface is unchanged.
        let empty = |cells: &[u16], a: usize, b: usize, c: usize| {
            a >= w || b >= h || c >= d || cells[index(a, b, c)] == 0
        };
        let mut random = Random::new(seed);
        let n = spec.flowers.len();
        for y in 0..h {
            for z in 0..d {
                for x in 0..w {
                    let open = cells[index(x, y, z)] != 0
                        && (empty(&cells, x.wrapping_sub(1), y, z)
                            || empty(&cells, x + 1, y, z)
                            || empty(&cells, x, y + 1, z)
                            || empty(&cells, x, y, z.wrapping_sub(1))
                            || empty(&cells, x, y, z + 1));
                    if open && f64::from(random.unit()) * 100.0 < f64::from(spec.density) {
                        let pick = (f64::from(random.unit()) * n as f64) as usize;
                        cells[index(x, y, z)] = spec.flowers[pick.min(n - 1)];
                    }
                }
            }
        }
    }
    Ok(Grown {
        size: spec.size,
        cells,
        origin: [w as f32 / 2.0, 0.0, d as f32 / 2.0],
        tips: Vec::new(),
    })
}
