//! The crate's random stream (#25): SplitMix64, a small, documented generator whose
//! every output is pinned, so that a seed gives the same values on every platform and
//! in every later 0.x version. Changing it is a breaking change, noted in the
//! CHANGELOG.

/// The increment of SplitMix64, the golden ratio in 64 bits.
const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

/// SplitMix64's finalizer: a bijection of 64 bits that mixes every input bit into
/// every output bit.
pub(crate) fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A stream of random numbers from a seed.
#[derive(Clone, Debug)]
pub(crate) struct Random {
    state: u64,
}

#[allow(dead_code)]
impl Random {
    pub(crate) fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// The next 64 random bits.
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GAMMA);
        mix(self.state)
    }

    /// A number in `[0, 1)` with 24 random bits: exact in `f32`.
    pub(crate) fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u32 << 24) as f32
    }
}

/// A random number in `[0, 1)` with 24 bits for the point `(i, j)` of layer `layer`
/// of the noise of `seed`: each input is mixed in turn, so that neighbors share
/// nothing.
pub(crate) fn lattice(seed: u64, layer: u32, i: u32, j: u32) -> f32 {
    let mut h = mix(seed.wrapping_add(GAMMA));
    h = mix(h ^ u64::from(layer).wrapping_add(GAMMA));
    h = mix(h ^ u64::from(i).wrapping_add(GAMMA));
    h = mix(h ^ u64::from(j).wrapping_add(GAMMA));
    (h >> 40) as f32 / (1u32 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix64_gives_its_published_values() {
        // The reference sequence of SplitMix64 from seed 1234567.
        let mut r = Random::new(1234567);
        let got: Vec<u64> = (0..3).map(|_| r.next_u64()).collect();
        assert_eq!(
            got,
            [
                6457827717110365317,
                3203168211198807973,
                9817491932198370423
            ]
        );
    }
}
