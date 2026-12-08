//! Low-poly primitives: boxes, wedges, gable prisms, cylinders, cones, spheres and
//! planes, placed in a `model` and meshed with flat normals (#18).
//!
//! Every shape is convex, made of flat convex faces in a fixed order. Angles come from
//! [`turn`], a polynomial of the crate's own evaluated in `f64` with operations that
//! IEEE 754 rounds exactly, never from the platform's `sin` and `cos`, so that a model
//! gives the same bytes on every platform.

use std::collections::HashMap;

use crate::document::Entry;
use crate::mesh::Mesh;
use crate::palette::{Palette, PaletteTexture};
use crate::transform::Transform;
use crate::{Color, Error, ErrorCode, Limits, Result};

/// The fewest and most segments around a cylinder, cone or sphere.
pub(crate) const MIN_SEGMENTS: u32 = 3;
pub(crate) const MAX_SEGMENTS: u32 = 64;
/// The fewest rings from pole to pole of a sphere; the most is [`MAX_SEGMENTS`].
pub(crate) const MIN_RINGS: u32 = 2;

/// What a primitive is, with its sizes in the model's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    /// `[width, depth, height]` from the minimum corner.
    Box([f32; 3]),
    /// A ramp: full height at the back (-Z), down to nothing at the front (+Z).
    Wedge([f32; 3]),
    /// A gable roof: a triangle across X, its ridge at the middle, along Z.
    Prism([f32; 3]),
    /// Around +Y from the center of its base.
    Cylinder {
        radius: f32,
        height: f32,
        segments: u32,
    },
    Cone {
        radius: f32,
        height: f32,
        segments: u32,
    },
    /// Around its center.
    Sphere {
        radius: f32,
        segments: u32,
        rings: u32,
    },
    /// `[width, depth]`, one-sided, facing +Y.
    Plane([f32; 2]),
    /// A seeded low-poly rock (#30): `[width, depth, height]`, its seed, roughness in
    /// percent and splits of its icosahedron (1 or 2).
    Rock {
        size: [f32; 3],
        seed: u64,
        roughness: u32,
        facets: u32,
    },
}

/// The face groups whose key can be set apart from the shape's.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Group {
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
    /// The round sides of a cylinder, cone or sphere.
    Sides,
}

impl Group {
    pub(crate) const ALL: [Group; 7] = [
        Group::Top,
        Group::Bottom,
        Group::Front,
        Group::Back,
        Group::Left,
        Group::Right,
        Group::Sides,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Group::Top => "top",
            Group::Bottom => "bottom",
            Group::Front => "front",
            Group::Back => "back",
            Group::Left => "left",
            Group::Right => "right",
            Group::Sides => "sides",
        }
    }
}

impl Kind {
    /// The groups its faces are made in: [`Kind::groups`], or `Top` for a plane.
    pub(crate) fn face_groups(self) -> &'static [Group] {
        match self {
            Kind::Plane(_) => &[Group::Top],
            _ => self.groups(),
        }
    }

    /// The groups this kind has. `sides=` sets those between the top and the bottom.
    pub(crate) fn groups(self) -> &'static [Group] {
        use Group::*;
        match self {
            Kind::Box(_) => &[Top, Bottom, Front, Back, Left, Right],
            Kind::Wedge(_) => &[Top, Bottom, Back, Left, Right],
            Kind::Prism(_) => &[Top, Bottom, Front, Back],
            Kind::Cylinder { .. } | Kind::Sphere { .. } | Kind::Rock { .. } => {
                &[Top, Bottom, Sides]
            }
            Kind::Cone { .. } => &[Bottom, Sides],
            Kind::Plane(_) => &[],
        }
    }

    /// The keyword of the kind.
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            Kind::Box(_) => "box",
            Kind::Wedge(_) => "wedge",
            Kind::Prism(_) => "prism",
            Kind::Cylinder { .. } => "cylinder",
            Kind::Cone { .. } => "cone",
            Kind::Sphere { .. } => "sphere",
            Kind::Plane(_) => "plane",
            Kind::Rock { .. } => "rock",
        }
    }
}

/// A group key that makes no faces: the group is left out, as a lathe's cap that the
/// next ring covers.
pub(crate) const NO_FACES: u16 = u16::MAX;

/// A primitive placed in a model: its kind, its place, and its key for each group as
/// an index into the model's keys.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shape {
    pub kind: Kind,
    /// The minimum corner of a box, wedge, prism or plane; the center of the base of a
    /// cylinder or cone; the center of a sphere.
    pub at: [f32; 3],
    /// The key of each group, in the order of [`Group::ALL`].
    pub keys: [u16; 7],
    /// Where a turned, scaled or mirrored shape goes: its point `at` is moved to
    /// `place.at` and the rest is mapped around it.
    pub place: Option<Place>,
    /// For smooth normals, the crease in whole degrees: faces of one key that meet at
    /// a smaller angle share their normals at their common corners. `None` for flat.
    pub smooth: Option<u32>,
    /// `wind=` (#36): the weight at the top of the shape, 0 at its bottom.
    pub wind: Option<f32>,
}

/// A part moved from where it is written: a point `p` of it goes to
/// `at + transform(p - anchor)`, the anchor being the shape's `at` or the used model's
/// origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub at: [f32; 3],
    pub transform: Transform,
}

/// A part that uses another model: that model, its origin placed at `at` in units of
/// the model that uses it, its own unit kept.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Use {
    /// The part's name, or the used model's when the part has none.
    pub name: String,
    pub model: Entry,
    pub at: [f32; 3],
    pub transform: Transform,
    /// The point it turns about when animated, in units of the model that uses it
    /// (#38): it then has a node of its own at that point.
    pub pivot: Option<[f32; 3]>,
}

/// A shape part with a pivot (#38): its own glb node at that point, drawing that
/// shape's mesh.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShapePivot {
    /// Its index in [`ShapeModel::shapes`].
    pub shape: usize,
    /// The part's name.
    pub name: String,
    /// The pivot, in the model's units.
    pub point: [f32; 3],
}

/// A model made of primitives.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeModel {
    pub(crate) name: String,
    pub(crate) palette: usize,
    pub(crate) origin: [f32; 3],
    pub(crate) unit: f32,
    pub(crate) shapes: Vec<Shape>,
    /// The parts that use other models, in the order written.
    pub(crate) uses: Vec<Use>,
    /// The shape parts with pivots, in the order of their shapes.
    pub(crate) pivots: Vec<ShapePivot>,
    /// The palette keys the shapes use, in palette order.
    pub(crate) keys: Vec<char>,
    /// The box around the shapes and the used models, in units.
    pub(crate) bounds: ([f32; 3], [f32; 3]),
}

impl ShapeModel {
    /// The model's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The origin, in units, that positions are measured from.
    pub fn origin(&self) -> [f32; 3] {
        self.origin
    }

    /// The side of one unit, in meters.
    pub fn unit(&self) -> f32 {
        self.unit
    }

    /// The index of the model's palette among the document's palettes.
    pub fn palette_index(&self) -> usize {
        self.palette
    }

    /// How many primitives the model has, mirrored copies included.
    pub fn shape_count(&self) -> usize {
        self.shapes.len()
    }

    /// How many parts use another model, mirrored copies included.
    pub fn use_count(&self) -> usize {
        self.uses.len()
    }

    /// The box around the model's shapes and the models it uses, in units: its
    /// minimum and maximum corners. Turned shapes and models count by the corners of
    /// their own boxes, so the box may be larger than the faces.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        self.bounds
    }
}

/// The cosine and sine of `k / n` of a turn, in `f32`, without the platform's
/// trigonometry: the angle is folded into the first quadrant with exact integer
/// arithmetic, then a Taylor series runs in `f64`. Quarter turns are exact.
pub(crate) fn turn(k: u32, n: u32) -> [f32; 2] {
    turn64(k, n).map(|v| v as f32)
}

/// [`turn`] in `f64`.
pub(crate) fn turn64(k: u32, n: u32) -> [f64; 2] {
    let t = (k % n) as u64;
    let n64 = n as u64;
    let quadrant = 4 * t / n64;
    let rest = 4 * t - quadrant * n64;
    let (c, s) = if rest == 0 {
        (1.0, 0.0)
    } else {
        let x = std::f64::consts::FRAC_PI_2 * rest as f64 / n64 as f64;
        series(x)
    };
    let (c, s) = match quadrant {
        0 => (c, s),
        1 => (-s, c),
        2 => (-c, -s),
        _ => (s, -c),
    };
    [c, s]
}

/// `(cos x, sin x)` for `0 <= x <= π/2`, by Taylor series to well past `f32`'s
/// precision.
fn series(x: f64) -> (f64, f64) {
    let x2 = x * x;
    let (mut cos, mut sin) = (0.0f64, 0.0f64);
    // Horner's rule from the highest term: x^26 / 26! is below 1e-22 at π/2.
    for i in (0..=13).rev() {
        let n = 2.0 * i as f64;
        cos = 1.0 - x2 * cos / ((n + 1.0) * (n + 2.0));
        sin = 1.0 - x2 * sin / ((n + 2.0) * (n + 3.0));
    }
    (cos, x * sin)
}

/// A flat convex face: its corners, counter-clockwise seen from outside, and its group.
struct Face {
    corners: Vec<[f32; 3]>,
    group: Group,
}

fn face(corners: Vec<[f32; 3]>, group: Group) -> Face {
    Face { corners, group }
}

/// The faces of `shape`, in units, in a fixed order, each turned to face outward.
fn faces(shape: &Shape) -> Vec<Face> {
    use Group::*;
    let [ax, ay, az] = shape.at;
    let mut out = match shape.kind {
        Kind::Box([w, d, h]) => {
            let (x0, x1, y0, y1, z0, z1) = (ax, ax + w, ay, ay + h, az, az + d);
            vec![
                face(
                    vec![[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
                    Top,
                ),
                face(
                    vec![[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
                    Bottom,
                ),
                face(
                    vec![[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
                    Front,
                ),
                face(
                    vec![[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
                    Back,
                ),
                face(
                    vec![[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
                    Left,
                ),
                face(
                    vec![[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
                    Right,
                ),
            ]
        }
        Kind::Wedge([w, d, h]) => {
            let (x0, x1, y0, y1, z0, z1) = (ax, ax + w, ay, ay + h, az, az + d);
            vec![
                face(
                    vec![[x0, y1, z0], [x0, y0, z1], [x1, y0, z1], [x1, y1, z0]],
                    Top,
                ),
                face(
                    vec![[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
                    Bottom,
                ),
                face(
                    vec![[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
                    Back,
                ),
                face(vec![[x0, y0, z0], [x0, y0, z1], [x0, y1, z0]], Left),
                face(vec![[x1, y0, z1], [x1, y0, z0], [x1, y1, z0]], Right),
            ]
        }
        Kind::Prism([w, d, h]) => {
            let (x0, x1, y0, y1, z0, z1) = (ax, ax + w, ay, ay + h, az, az + d);
            let xm = ax + w / 2.0;
            vec![
                face(
                    vec![[x0, y0, z0], [x0, y0, z1], [xm, y1, z1], [xm, y1, z0]],
                    Top,
                ),
                face(
                    vec![[x1, y0, z1], [x1, y0, z0], [xm, y1, z0], [xm, y1, z1]],
                    Top,
                ),
                face(
                    vec![[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
                    Bottom,
                ),
                face(vec![[x0, y0, z1], [x1, y0, z1], [xm, y1, z1]], Front),
                face(vec![[x1, y0, z0], [x0, y0, z0], [xm, y1, z0]], Back),
            ]
        }
        Kind::Cylinder {
            radius,
            height,
            segments,
        } => {
            let ring = |y: f32| circle(shape.at, radius, y, segments);
            let (bottom, top) = (ring(ay), ring(ay + height));
            let mut faces = vec![
                face(top.iter().rev().copied().collect(), Top),
                face(bottom.clone(), Bottom),
            ];
            for i in 0..segments as usize {
                let j = (i + 1) % segments as usize;
                faces.push(face(vec![bottom[i], bottom[j], top[j], top[i]], Sides));
            }
            faces
        }
        Kind::Cone {
            radius,
            height,
            segments,
        } => {
            let bottom = circle(shape.at, radius, ay, segments);
            let apex = [ax, ay + height, az];
            let mut faces = vec![face(bottom.clone(), Bottom)];
            for i in 0..segments as usize {
                let j = (i + 1) % segments as usize;
                faces.push(face(vec![bottom[i], bottom[j], apex], Sides));
            }
            faces
        }
        Kind::Sphere {
            radius,
            segments,
            rings,
        } => {
            // Ring `i` of `rings + 1`, from the bottom pole: its height and radius.
            let ring = |i: u32| {
                let [c, s] = turn(i, 2 * rings);
                circle(shape.at, radius * s, ay - radius * c, segments)
            };
            let bottom = [ax, ay - radius, az];
            let top = [ax, ay + radius, az];
            let n = segments as usize;
            let mut faces = Vec::new();
            let mut below = ring(1);
            for i in 0..n {
                faces.push(face(vec![bottom, below[(i + 1) % n], below[i]], Bottom));
            }
            for r in 1..rings - 1 {
                let above = ring(r + 1);
                for i in 0..n {
                    let j = (i + 1) % n;
                    faces.push(face(vec![below[i], below[j], above[j], above[i]], Sides));
                }
                below = above;
            }
            for i in 0..n {
                faces.push(face(vec![top, below[i], below[(i + 1) % n]], Top));
            }
            faces
        }
        Kind::Rock {
            size,
            seed,
            roughness,
            facets,
        } => {
            // Its triangles face outward already; each is keyed by how much it faces up.
            let faces = crate::generate::rock::triangles(shape.at, size, seed, roughness, facets)
                .into_iter()
                .map(|t| {
                    let n = normalize(cross_of(&t));
                    let group = if n[1] > 1.0 / 3.0 {
                        Top
                    } else if n[1] < -1.0 / 3.0 {
                        Bottom
                    } else {
                        Sides
                    };
                    face(t.to_vec(), group)
                })
                .collect();
            return place_faces(shape, faces);
        }
        Kind::Plane([w, d]) => {
            let (x0, x1, z0, z1) = (ax, ax + w, az, az + d);
            // One-sided, so it keeps its own winding: it faces +Y.
            return place_faces(
                shape,
                vec![face(
                    vec![[x0, ay, z0], [x0, ay, z1], [x1, ay, z1], [x1, ay, z0]],
                    Top,
                )],
            );
        }
    };
    // Each shape is convex: a face that turns toward the shape's center is reversed.
    // In the shape's own place: a turned shape is turned after.
    let local = Shape {
        place: None,
        ..shape.clone()
    };
    let (min, max) = bounds(std::slice::from_ref(&local));
    let center = [0, 1, 2].map(|i| (min[i] + max[i]) / 2.0);
    for f in &mut out {
        let n = cross_of(&f.corners);
        let toward = [0, 1, 2]
            .map(|i| f.corners[0][i] - center[i])
            .iter()
            .zip(n)
            .map(|(a, b)| a * b)
            .sum::<f32>();
        if toward < 0.0 {
            f.corners.reverse();
        }
    }
    place_faces(shape, out)
}

/// `faces` of `shape`, moved where its place puts them.
fn place_faces(shape: &Shape, mut out: Vec<Face>) -> Vec<Face> {
    if let Some(place) = &shape.place {
        for f in &mut out {
            for c in &mut f.corners {
                *c = placed(*c, shape.at, place);
            }
            if place.transform.flip {
                f.corners.reverse();
            }
        }
    }
    out
}

/// `c`, a point of a shape anchored at `anchor`, where `place` puts it.
pub(crate) fn placed(c: [f32; 3], anchor: [f32; 3], place: &Place) -> [f32; 3] {
    let v = place.transform.apply(sub(c, anchor));
    [place.at[0] + v[0], place.at[1] + v[1], place.at[2] + v[2]]
}

/// The box around the eight corners of the box from `min` to `max`, each mapped by
/// `f`.
pub(crate) fn mapped_box(
    min: [f32; 3],
    max: [f32; 3],
    f: impl Fn([f32; 3]) -> [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for i in 0..8 {
        let pick = |axis: usize| {
            if i >> axis & 1 == 0 {
                min[axis]
            } else {
                max[axis]
            }
        };
        let p = f([pick(0), pick(1), pick(2)]);
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    (lo, hi)
}

/// The union of two boxes.
pub(crate) fn union(a: ([f32; 3], [f32; 3]), b: ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    (
        [0, 1, 2].map(|i| a.0[i].min(b.0[i])),
        [0, 1, 2].map(|i| a.1[i].max(b.1[i])),
    )
}

/// `segments` points around +Y through `center`, at height `y`, from +X toward +Z.
fn circle(center: [f32; 3], radius: f32, y: f32, segments: u32) -> Vec<[f32; 3]> {
    (0..segments)
        .map(|k| {
            let [c, s] = turn(k, segments);
            [center[0] + radius * c, y, center[2] + radius * s]
        })
        .collect()
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Whether a triangle of `model`, in its units, has no area once in meters, where its
/// mesh holds it.
fn collapsed_in_meters(model: &ShapeModel, p: [[f32; 3]; 3]) -> bool {
    collapsed(p.map(|c| position(c, model.origin, model.unit)))
}

/// Whether a triangle has no area in `f32`: its two edges' cross product is zero.
pub(crate) fn collapsed(p: [[f32; 3]; 3]) -> bool {
    // In `f64`, far finer than the `f32` corners, so that tiny edges do not underflow
    // and no rounding of their directions makes two edges parallel.
    let edge = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| f64::from(b[i]) - f64::from(a[i]));
    let (a, b) = (edge(p[0], p[1]), edge(p[0], p[2]));
    a[1] * b[2] == a[2] * b[1] && a[2] * b[0] == a[0] * b[2] && a[0] * b[1] == a[1] * b[0]
}

/// The unnormalized normal of a polygon from every edge (Newell's method).
fn newell(corners: &[[f32; 3]]) -> [f32; 3] {
    let mut n = [0.0f32; 3];
    for (i, a) in corners.iter().enumerate() {
        let b = corners[(i + 1) % corners.len()];
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

/// The unnormalized normal of a flat convex polygon, from its first three corners.
fn cross_of(corners: &[[f32; 3]]) -> [f32; 3] {
    cross(sub(corners[1], corners[0]), sub(corners[2], corners[0]))
}

/// A unit vector along `v`, with `f32` operations that IEEE 754 rounds exactly. A
/// vector too short or too long for its squared length to be a normal `f32` is first
/// divided by its largest component, so that it keeps its direction; only the zero
/// vector (or one that is not finite) falls back to +Y.
pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    let squared = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let v = if squared.is_normal() {
        v
    } else {
        let largest = v[0].abs().max(v[1].abs()).max(v[2].abs());
        if !(largest > 0.0 && largest.is_finite()) {
            return [0.0, 1.0, 0.0];
        }
        v.map(|c| c / largest)
    };
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / length)
}

/// The least and greatest offsets along X and along Z of a ring of `segments` points
/// of radius `radius`, as [`circle`] makes them.
fn ring_extent(radius: f32, segments: u32) -> ([f32; 2], [f32; 2]) {
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for k in 0..segments {
        let [c, s] = turn(k, segments);
        let p = [radius * c, radius * s];
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (lo, hi)
}

/// The box around `shapes`, in units.
pub(crate) fn bounds(shapes: &[Shape]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for shape in shapes {
        let [ax, ay, az] = shape.at;
        let (lo, hi) = match shape.kind {
            Kind::Box([w, d, h]) | Kind::Wedge([w, d, h]) | Kind::Prism([w, d, h]) => {
                ([ax, ay, az], [ax + w, ay + h, az + d])
            }
            // Round shapes: the box around their corners, not around the round
            // shape they stand for, so that three segments make a box three units wide.
            Kind::Cylinder {
                radius,
                height,
                segments,
            }
            | Kind::Cone {
                radius,
                height,
                segments,
            } => {
                let (lo, hi) = ring_extent(radius, segments);
                (
                    [ax + lo[0], ay, az + lo[1]],
                    [ax + hi[0], ay + height, az + hi[1]],
                )
            }
            Kind::Sphere {
                radius,
                segments,
                rings,
            } => {
                let mut lo = [0.0f32; 2];
                let mut hi = [0.0f32; 2];
                for i in 1..rings {
                    let [_, s] = turn(i, 2 * rings);
                    let (l, h) = ring_extent(radius * s, segments);
                    for j in 0..2 {
                        lo[j] = lo[j].min(l[j]);
                        hi[j] = hi[j].max(h[j]);
                    }
                }
                (
                    [ax + lo[0], ay - radius, az + lo[1]],
                    [ax + hi[0], ay + radius, az + hi[1]],
                )
            }
            Kind::Plane([w, d]) => ([ax, ay, az], [ax + w, ay, az + d]),
            Kind::Rock {
                size,
                seed,
                roughness,
                facets,
            } => {
                let mut lo = [f32::INFINITY; 3];
                let mut hi = [f32::NEG_INFINITY; 3];
                for t in crate::generate::rock::triangles(shape.at, size, seed, roughness, facets) {
                    for c in t {
                        for i in 0..3 {
                            lo[i] = lo[i].min(c[i]);
                            hi[i] = hi[i].max(c[i]);
                        }
                    }
                }
                (lo, hi)
            }
        };
        let (lo, hi) = match &shape.place {
            Some(place) => mapped_box(lo, hi, |c| placed(c, shape.at, place)),
            None => (lo, hi),
        };
        for i in 0..3 {
            min[i] = min[i].min(lo[i]);
            max[i] = max[i].max(hi[i]);
        }
    }
    if shapes.is_empty() {
        ([0.0; 3], [0.0; 3])
    } else {
        (min, max)
    }
}

/// A triangle of a model in units, with its flat unit normal and its key index.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Triangle {
    pub corners: [[f32; 3]; 3],
    pub normal: [f32; 3],
    pub key: u16,
}

/// A flat face of a model in units, with its unit normal, the normal of each corner
/// (the face's own unless smoothed), key and translucency.
struct Polygon {
    corners: Vec<[f32; 3]>,
    normal: [f32; 3],
    normals: Vec<[f32; 3]>,
    key: u16,
    translucent: bool,
    /// The shape's wind (#36): its weight, and the lowest and highest heights of its
    /// faces' corners, in units.
    wind: Option<(f32, f32, f32)>,
}

/// Which limit [`polygons`] stopped at.
enum Over {
    Triangles,
    Vertices,
}

/// The normal of each corner of `faces`, `(corners, normal, key)` of one shape: the
/// normalized sum, in face order, of the normals of the faces of the same key that
/// share the corner's position and meet the corner's face at less than `crease`
/// degrees, the face itself included.
/// How far below the crease's cosine a dot product of two unit normals still counts
/// as under the crease: a few thousandths of a degree near 45.
const CREASE_TOLERANCE: f32 = 1e-5;

/// A face before smoothing: its corners, its normal and its key.
type Flat = (Vec<[f32; 3]>, [f32; 3], u16);

fn smoothed(faces: &[Flat], crease: u32) -> Vec<Vec<[f32; 3]>> {
    let [cos, _] = turn(crease.min(180), 360);
    let bits = |p: [f32; 3]| p.map(|v| (v + 0.0).to_bits());
    let mut around: HashMap<([u32; 3], u16), Vec<usize>> = HashMap::new();
    for (i, (corners, _, key)) in faces.iter().enumerate() {
        for &c in corners {
            let list = around.entry((bits(c), *key)).or_default();
            if list.last() != Some(&i) {
                list.push(i);
            }
        }
    }
    faces
        .iter()
        .enumerate()
        .map(|(i, (corners, n, key))| {
            corners
                .iter()
                .map(|&c| {
                    let mut sum = [0.0f32; 3];
                    for &j in &around[&(bits(c), *key)] {
                        let m = faces[j].1;
                        let dot = n[0] * m[0] + n[1] * m[1] + n[2] * m[2];
                        // Within rounding of the crease is under it, so that a
                        // cylinder of 8 segments, 45 degrees a join, is smooth all
                        // around at the default crease.
                        // A zero crease joins only equal normals, bit for bit.
                        let under = if crease == 0 {
                            m == *n
                        } else {
                            dot >= cos - CREASE_TOLERANCE
                        };
                        if j == i || under {
                            sum = [sum[0] + m[0], sum[1] + m[1], sum[2] + m[2]];
                        }
                    }
                    normalize(sum)
                })
                .collect()
        })
        .collect()
}

/// The polygons of `model`, each as its corners, normal and key, opaque ones first,
/// translucent after; faces of a fully transparent key, and faces collapsed to no
/// area, are left out. Stops once more than `max_triangles` triangles or
/// `max_vertices` vertices would be made, before the faces past it are kept.
fn polygons(
    model: &ShapeModel,
    palette: &Palette,
    max_triangles: u64,
    max_vertices: u64,
) -> std::result::Result<Vec<Polygon>, Over> {
    let color = |key: u16| {
        palette
            .keys
            .iter()
            .find(|(k, _)| Some(k) == model.keys.get(key as usize))
            .map(|&(_, c)| c)
    };
    let mut opaque = Vec::new();
    let mut clear = Vec::new();
    let mut triangles = 0u64;
    let mut vertices = 0u64;
    for shape in &model.shapes {
        // A shape whose every group is fully transparent makes no face: its faces are
        // not even made.
        let groups = shape.kind.face_groups();
        if groups.iter().all(|g| {
            let index = Group::ALL.iter().position(|a| a == g).unwrap_or(0);
            color(shape.keys[index]).is_none_or(|c| c.a == 0)
        }) {
            continue;
        }
        let mut kept = Vec::new();
        for f in faces(shape) {
            let index = Group::ALL.iter().position(|g| *g == f.group).unwrap_or(0);
            let key = shape.keys[index];
            let Some(c) = color(key) else { continue };
            if c.a == 0 {
                continue;
            }
            // The first three corners can fall on a line, rounded, while the rest of the
            // face encloses area: then the sum over every edge (Newell's) decides.
            let mut cross = cross_of(&f.corners);
            if cross == [0.0; 3] {
                cross = newell(&f.corners);
                if cross == [0.0; 3] {
                    continue;
                }
            }
            // Only the fan triangles with area in meters count, as only they are written.
            triangles += (1..f.corners.len() - 1)
                .filter(|&i| {
                    !collapsed_in_meters(model, [f.corners[0], f.corners[i], f.corners[i + 1]])
                })
                .count() as u64;
            vertices += f.corners.len() as u64;
            if triangles > max_triangles {
                return Err(Over::Triangles);
            }
            if vertices > max_vertices {
                return Err(Over::Vertices);
            }
            let normal = normalize(cross);
            kept.push((f.corners, normal, key));
        }
        let wind = shape.wind.map(|weight| {
            let heights = kept.iter().flat_map(|(c, _, _)| c.iter().map(|p| p[1]));
            let low = heights.clone().fold(f32::INFINITY, f32::min);
            let high = heights.fold(f32::NEG_INFINITY, f32::max);
            (weight, low, high)
        });
        let corner_normals = match shape.smooth {
            Some(crease) => smoothed(&kept, crease),
            None => kept.iter().map(|(c, n, _)| vec![*n; c.len()]).collect(),
        };
        for ((corners, normal, key), normals) in kept.into_iter().zip(corner_normals) {
            let c = color(key).unwrap_or(Color::TRANSPARENT);
            let entry = Polygon {
                corners,
                normal,
                normals,
                key,
                translucent: !c.is_opaque(),
                wind,
            };
            if c.is_opaque() {
                opaque.push(entry);
            } else {
                clear.push(entry);
            }
        }
    }
    opaque.extend(clear);
    Ok(opaque)
}

/// The triangles of `model` in units, opaque first, for the preview.
pub(crate) fn triangles(
    model: &ShapeModel,
    palette: &Palette,
    max: u64,
) -> Option<(Vec<Triangle>, Vec<Triangle>)> {
    let mut opaque = Vec::new();
    let mut clear = Vec::new();
    for Polygon {
        corners,
        normal,
        key,
        translucent,
        ..
    } in polygons(model, palette, max, u64::MAX).ok()?
    {
        for i in 1..corners.len() - 1 {
            let t = Triangle {
                corners: [corners[0], corners[i], corners[i + 1]],
                normal,
                key,
            };
            if collapsed_in_meters(model, t.corners) {
                continue;
            }
            if translucent {
                clear.push(t);
            } else {
                opaque.push(t);
            }
        }
    }
    Some((opaque, clear))
}

/// The mesh of `model`, whose palette is `palettes[model.palette]`. `vertices` counts
/// the vertices of the document's meshes so far.
pub(crate) fn mesh(
    model: &ShapeModel,
    palettes: &[Palette],
    texture: Option<&PaletteTexture>,
    limits: &Limits,
    vertices: &mut u64,
) -> Result<Mesh> {
    let palette = &palettes[model.palette];
    let remaining = limits.max_vertices.saturating_sub(*vertices);
    let polygons = match polygons(model, palette, limits.max_triangles, remaining) {
        Ok(p) => p,
        Err(Over::Triangles) => {
            return Err(Error::new(
                ErrorCode::LimitExceeded,
                format!(
                    "Model `{}` meshes to more triangles than the limit of {}",
                    model.name, limits.max_triangles
                ),
            ));
        }
        Err(Over::Vertices) => {
            return Err(Error::new(
                ErrorCode::LimitExceeded,
                format!(
                    "With model `{}`, the meshes have more vertices than the limit of {}",
                    model.name, limits.max_vertices
                ),
            ));
        }
    };
    let count: u64 = polygons.iter().map(|p| p.corners.len() as u64).sum();
    *vertices += count;
    let uvs: Vec<[f32; 2]> = model
        .keys
        .iter()
        .map(|&key| {
            texture
                .and_then(|t| t.uv_of(model.palette, key))
                .unwrap_or([0.0, 0.0])
        })
        .collect();
    let mut mesh = Mesh::default();
    let any_wind = polygons.iter().any(|p| p.wind.is_some());
    let mut translucent_start = None;
    for Polygon {
        corners,
        normals,
        key,
        translucent,
        wind,
        ..
    } in &polygons
    {
        if *translucent && translucent_start.is_none() {
            translucent_start = Some(mesh.indices.len());
        }
        let base = mesh.positions.len() as u32;
        for (&c, &n) in corners.iter().zip(normals) {
            mesh.positions.push(position(c, model.origin, model.unit));
            mesh.normals.push(n);
            mesh.uvs.push(uvs[*key as usize]);
            if any_wind {
                mesh.wind.push(match *wind {
                    Some((weight, low, high)) if high > low => weight * (c[1] - low) / (high - low),
                    _ => 0.0,
                });
            }
        }
        for i in 1..corners.len() as u32 - 1 {
            let t = [base, base + i, base + i + 1];
            // A fan triangle whose corners round onto a line in meters has no area: left
            // out, as `polygons` counts it, so that the count holds.
            if collapsed(t.map(|v| mesh.positions[v as usize])) {
                continue;
            }
            mesh.indices.extend_from_slice(&t);
        }
    }
    mesh.translucent_start = translucent_start.unwrap_or(mesh.indices.len());
    mesh.naive_triangles = mesh.indices.len() as u64 / 3;
    mesh.weld();
    Ok(mesh)
}

/// A point in units to meters from the origin.
fn position(c: [f32; 3], origin: [f32; 3], unit: f32) -> [f32; 3] {
    [
        (c[0] - origin[0]) * unit,
        (c[1] - origin[1]) * unit,
        (c[2] - origin[2]) * unit,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_are_exact_at_quarters_and_close_elsewhere() {
        assert_eq!(turn(0, 4), [1.0, 0.0]);
        assert_eq!(turn(1, 4), [0.0, 1.0]);
        assert_eq!(turn(2, 4), [-1.0, 0.0]);
        assert_eq!(turn(3, 4), [0.0, -1.0]);
        for n in MIN_SEGMENTS..=MAX_SEGMENTS * 2 {
            for k in 0..n {
                let a = std::f64::consts::TAU * k as f64 / n as f64;
                let [c, s] = turn(k, n);
                assert!((c as f64 - a.cos()).abs() < 1e-7, "{k}/{n}");
                assert!((s as f64 - a.sin()).abs() < 1e-7, "{k}/{n}");
            }
        }
    }
}
