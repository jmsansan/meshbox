//! Placements of parts (#19): a positive scale, then rotations by whole degrees about
//! X, then Y, then Z, and mirrors across an axis.
//!
//! The sines and cosines come from [`turn`], so that quarter turns are exact and
//! other angles give the same bits on every platform.

use crate::primitive::{normalize, turn};

/// A linear map of a part's points, with the map of its normals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Transform {
    /// The rows of the matrix applied to points.
    pub linear: [[f32; 3]; 3],
    /// The rows of its inverse transpose, applied to normals.
    pub normal: [[f32; 3]; 3],
    /// Whether the determinant is negative, as after a mirror: faces keep facing out
    /// only with their windings reversed.
    pub flip: bool,
}

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

impl Transform {
    pub(crate) const IDENTITY: Transform = Transform {
        linear: IDENTITY,
        normal: IDENTITY,
        flip: false,
    };

    /// Scales by `scale` along X, Y and Z, then rotates by `degrees` about X, then Y,
    /// then Z, each counter-clockwise seen from the axis's positive end.
    pub(crate) fn new(degrees: [i32; 3], scale: [f32; 3]) -> Transform {
        let [x, y, z] = degrees.map(|d| {
            let [c, s] = turn(d.rem_euclid(360) as u32, 360);
            (c as f64, s as f64)
        });
        let rx = [[1.0, 0.0, 0.0], [0.0, x.0, -x.1], [0.0, x.1, x.0]];
        let ry = [[y.0, 0.0, y.1], [0.0, 1.0, 0.0], [-y.1, 0.0, y.0]];
        let rz = [[z.0, -z.1, 0.0], [z.1, z.0, 0.0], [0.0, 0.0, 1.0]];
        let r = product(rz, product(ry, rx));
        let mut linear = [[0.0f32; 3]; 3];
        let mut normal = [[0.0f32; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                linear[i][j] = (r[i][j] * scale[j] as f64) as f32;
                normal[i][j] = (r[i][j] / scale[j] as f64) as f32;
            }
        }
        Transform {
            linear,
            normal,
            flip: false,
        }
    }

    /// This transform, then a mirror across `axis` (0 for X, 1 for Y, 2 for Z).
    pub(crate) fn mirrored(mut self, axis: usize) -> Transform {
        for v in &mut self.linear[axis] {
            *v = -*v;
        }
        for v in &mut self.normal[axis] {
            *v = -*v;
        }
        self.flip = !self.flip;
        self
    }

    /// This transform, then `outer`.
    pub(crate) fn then(self, outer: Transform) -> Transform {
        let mul = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| {
            let mut out = [[0.0f32; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
                }
            }
            out
        };
        Transform {
            linear: mul(outer.linear, self.linear),
            normal: mul(outer.normal, self.normal),
            flip: self.flip != outer.flip,
        }
    }

    pub(crate) fn is_identity(&self) -> bool {
        *self == Transform::IDENTITY
    }

    /// The point or vector `v` mapped, with `f32` operations in a fixed order.
    pub(crate) fn apply(&self, v: [f32; 3]) -> [f32; 3] {
        self.linear.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
    }

    /// The unit normal `n` mapped, as a unit normal.
    pub(crate) fn apply_normal(&self, n: [f32; 3]) -> [f32; 3] {
        normalize(self.normal.map(|r| r[0] * n[0] + r[1] * n[1] + r[2] * n[2]))
    }

    /// The glTF matrix of this transform after which `translation` is added: a 4×4
    /// matrix in column-major order.
    pub(crate) fn gltf_matrix(&self, translation: [f32; 3]) -> [f32; 16] {
        let l = &self.linear;
        [
            l[0][0],
            l[1][0],
            l[2][0],
            0.0,
            l[0][1],
            l[1][1],
            l[2][1],
            0.0,
            l[0][2],
            l[1][2],
            l[2][2],
            0.0,
            translation[0],
            translation[1],
            translation[2],
            1.0,
        ]
    }
}

fn product(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_turns_are_exact() {
        let t = Transform::new([0, 90, 0], [1.0; 3]);
        assert_eq!(t.apply([1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]);
        let t = Transform::new([90, 0, 90], [2.0, 1.0, 1.0]);
        // X is scaled, turned about X (no change), then about Z onto +Y.
        assert_eq!(t.apply([1.0, 0.0, 0.0]), [0.0, 2.0, 0.0]);
        // Y turns about X onto +Z, and stays there about Z.
        assert_eq!(t.apply([0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
        assert!(!t.flip);
        let m = t.mirrored(0);
        assert!(m.flip);
        assert_eq!(m.apply([0.0, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        assert_eq!(Transform::new([0; 3], [1.0; 3]), Transform::IDENTITY);
        assert_eq!(
            Transform::new([360, -360, 0], [1.0; 3]),
            Transform::IDENTITY
        );
    }
}
