//! Seeded value noise (#25), the crate's own, with spritebox's names for its
//! parameters: `cell`, `octaves`, `roughness` and `seed`.
//!
//! The algorithm is pinned, as the random stream is: changing it is a breaking change
//! noted in the CHANGELOG. For the point `(x, z)` on a grid of whole numbers:
//!
//! 1. Each octave `o`, from 0, has a lattice `cell / 2^o` apart: the point falls in
//!    the lattice square `((x * 2^o) div cell, (z * 2^o) div cell)` at the fractions
//!    `((x * 2^o) mod cell) / cell` and the same along Z, computed in integers and
//!    divided once in `f32`.
//! 2. The square's four corners take the values `random::lattice(seed, o, i, j)`,
//!    numbers in `[0, 1)` of 24 bits from SplitMix64's mixer.
//! 3. They are blended along X, then Z, by the smoothstep `t * t * (3 - 2 * t)` of
//!    each fraction: `a + (b - a) * s`.
//! 4. Octave `o` weighs `(roughness / 100)^o`, the weights multiplied in turn in
//!    `f32`, and the sum is divided by the sum of the weights: a value in `[0, 1)`.

use crate::random::lattice;

/// The most octaves.
pub(crate) const MAX_OCTAVES: u32 = 8;

/// Value noise's parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Noise {
    /// Grid points between lattice points of the first octave, at least 1.
    pub cell: u32,
    /// Octaves, 1 to [`MAX_OCTAVES`].
    pub octaves: u32,
    /// How much each octave weighs against the one before, in percent, 0 to 100.
    pub roughness: u32,
    pub seed: u64,
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

impl Noise {
    /// The noise at the grid point `(x, z)`, in `[0, 1)`.
    pub(crate) fn value(&self, x: u32, z: u32) -> f32 {
        let cell = u64::from(self.cell);
        let ratio = self.roughness as f32 / 100.0;
        let (mut sum, mut total, mut weight) = (0.0f32, 0.0f32, 1.0f32);
        for o in 0..self.octaves {
            let (px, pz) = (u64::from(x) << o, u64::from(z) << o);
            let (i, j) = ((px / cell) as u32, (pz / cell) as u32);
            let fx = smoothstep((px % cell) as f32 / cell as f32);
            let fz = smoothstep((pz % cell) as f32 / cell as f32);
            let v =
                |di: u32, dj: u32| lattice(self.seed, o, i.wrapping_add(di), j.wrapping_add(dj));
            let back = v(0, 0) + (v(1, 0) - v(0, 0)) * fx;
            let front = v(0, 1) + (v(1, 1) - v(0, 1)) * fx;
            sum += (back + (front - back) * fz) * weight;
            total += weight;
            weight *= ratio;
        }
        // Rounding may reach 1; the value stays below it.
        (sum / total).min(1.0 - f32::EPSILON / 2.0)
    }
}
