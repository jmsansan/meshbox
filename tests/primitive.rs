//! Low-poly primitives (#18): counts, bounds, outward normals, closed surfaces and
//! errors.
use meshbox::{Document, ErrorCode, Mesh};
use std::collections::HashMap;

const PALETTE: &str =
    "palette p\n  w #ffffff\n  r #ff0000\n  g #00ff00\n  b #0000ff\n  c #00ffff80\n  x #00000000\n";

fn document(shapes: &str) -> Document {
    let text = format!("{PALETTE}model m palette=p unit=1 origin=0,0,0\n{shapes}");
    Document::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn mesh(shape: &str) -> Mesh {
    document(&format!("  {shape}\n")).mesh("m").unwrap()
}

fn error(shapes: &str) -> meshbox::Error {
    let text = format!("{PALETTE}model m palette=p unit=1 origin=0,0,0\n{shapes}");
    Document::parse(&text).unwrap_err()
}

/// Every directed edge of a closed surface is matched by its reverse, by exact
/// positions.
fn closed(mesh: &Mesh) -> bool {
    let key = |i: u32| mesh.positions[i as usize].map(f32::to_bits);
    let mut edges: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
    for t in mesh.indices.chunks(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *edges.entry((key(a), key(b))).or_default() += 1;
            *edges.entry((key(b), key(a))).or_default() -= 1;
        }
    }
    edges.values().all(|&n| n == 0)
}

/// Each triangle's normal is a unit vector along its winding and points away from
/// `center`.
fn outward(mesh: &Mesh, center: [f32; 3]) -> bool {
    mesh.indices.chunks(3).all(|t| {
        let p = [t[0], t[1], t[2]].map(|i| mesh.positions[i as usize]);
        let n = mesh.normals[t[0] as usize];
        let e1 = [0, 1, 2].map(|i| p[1][i] - p[0][i]);
        let e2 = [0, 1, 2].map(|i| p[2][i] - p[0][i]);
        let cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let along = cross.iter().zip(n).map(|(a, b)| a * b).sum::<f32>();
        let length = n.iter().map(|c| c * c).sum::<f32>();
        let centroid = [0, 1, 2].map(|i| (p[0][i] + p[1][i] + p[2][i]) / 3.0 - center[i]);
        let away = centroid.iter().zip(n).map(|(a, b)| a * b).sum::<f32>();
        along > 0.0 && (length - 1.0).abs() < 1e-5 && away > 0.0
    })
}

fn bounds(mesh: &Mesh) -> ([f32; 3], [f32; 3]) {
    let b = mesh.bounds().unwrap();
    (b.min, b.max)
}

#[test]
fn a_box_has_six_faces_in_its_size() {
    let m = mesh("box size=4x2x3 at=1,0,-1 key=w");
    let stats = m.stats();
    assert_eq!((stats.vertices, stats.triangles), (24, 12));
    assert_eq!(bounds(&m), ([1.0, 0.0, -1.0], [5.0, 3.0, 1.0]));
    assert!(closed(&m));
    assert!(outward(&m, [3.0, 1.5, 0.0]));
    // Flat normals along the axes, exactly.
    for n in &m.normals {
        assert_eq!(n.iter().filter(|c| c.abs() == 1.0).count(), 1, "{n:?}");
    }
}

#[test]
fn a_wedge_and_a_prism_are_closed_prisms() {
    let m = mesh("wedge size=4x2x3 key=w");
    assert_eq!((m.stats().vertices, m.stats().triangles), (18, 8));
    assert_eq!(bounds(&m), ([0.0; 3], [4.0, 3.0, 2.0]));
    assert!(closed(&m) && outward(&m, [2.0, 1.0, 0.7]));
    let m = mesh("prism size=4x2x3 key=w");
    assert_eq!((m.stats().vertices, m.stats().triangles), (18, 8));
    assert_eq!(bounds(&m), ([0.0; 3], [4.0, 3.0, 2.0]));
    assert!(closed(&m) && outward(&m, [2.0, 1.0, 1.0]));
}

#[test]
fn round_shapes_have_their_segments() {
    let m = mesh("cylinder radius=2 height=3 segments=8 at=1,0,1 key=w");
    assert_eq!((m.stats().vertices, m.stats().triangles), (48, 28));
    let (min, max) = bounds(&m);
    assert_eq!((min[1], max[1]), (0.0, 3.0));
    assert_eq!((min[0], max[0]), (-1.0, 3.0));
    assert!(closed(&m) && outward(&m, [1.0, 1.5, 1.0]));
    let m = mesh("cone radius=2 height=3 segments=8 key=w");
    assert_eq!((m.stats().vertices, m.stats().triangles), (32, 14));
    assert!(closed(&m) && outward(&m, [0.0, 1.0, 0.0]));
    let m = mesh("sphere radius=2 segments=8 rings=4 key=w");
    assert_eq!((m.stats().vertices, m.stats().triangles), (112, 48));
    assert_eq!(bounds(&m), ([-2.0, -2.0, -2.0], [2.0, 2.0, 2.0]));
    assert!(closed(&m) && outward(&m, [0.0; 3]));
    // Three segments and sixty-four, the bounds of the range.
    for segments in [3, 64] {
        let m = mesh(&format!(
            "cylinder radius=1 height=1 segments={segments} key=w"
        ));
        assert_eq!(m.stats().triangles, 4 * segments - 4);
        assert!(closed(&m) && outward(&m, [0.0, 0.5, 0.0]));
    }
}

#[test]
fn a_plane_is_one_sided_and_faces_up() {
    let m = mesh("plane size=3x2 at=0,1,0 key=w");
    assert_eq!((m.stats().vertices, m.stats().triangles), (4, 2));
    assert!(m.normals.iter().all(|n| *n == [0.0, 1.0, 0.0]));
    assert!(!closed(&m));
}

#[test]
fn face_groups_take_their_own_keys() {
    let doc = document("  box size=1x1x1 key=w top=r sides=g front=b\n");
    let texture = doc.palette_texture().unwrap().unwrap();
    let uv = |k: char| texture.uv("p", k).unwrap();
    let m = doc.mesh("m").unwrap();
    for (n, u) in m.normals.iter().zip(&m.uvs) {
        let expected = match n {
            [_, y, _] if *y == 1.0 => 'r',
            [_, y, _] if *y == -1.0 => 'w',
            [_, _, z] if *z == 1.0 => 'b',
            _ => 'g',
        };
        assert_eq!(*u, uv(expected), "{n:?}");
    }
    // A translucent group comes after the opaque ones; a transparent one is left out.
    let m = document("  cylinder radius=1 height=1 key=w top=c bottom=x\n")
        .mesh("m")
        .unwrap();
    assert_eq!(m.translucent_indices().len(), 6 * 3);
    assert_eq!(m.stats().triangles, 6 + 16);
}

#[test]
fn models_of_primitives_export_and_preview_with_voxel_models() {
    let text = format!(
        "{PALETTE}voxels v 1x1x1 palette=p\n  level 0\n    w\nmodel m palette=p\n  box size=2x2x2 key=r\n  sphere radius=1 at=1,3,1 key=g\n"
    );
    let doc = Document::parse(&text).unwrap();
    assert_eq!(doc.model_names(), ["v", "m"]);
    let export = doc.export().unwrap();
    let names: Vec<&str> = export.meshes().map(|(n, _)| n).collect();
    assert_eq!(names, ["v", "m"]);
    assert_eq!(&doc.glb("m").unwrap()[..4], b"glTF");
    // The pivot defaults to the middle of the base, and a unit to 1/16 m.
    let m = doc.shape_model("m").unwrap();
    assert_eq!(m.origin(), [1.0, 0.0, 1.0]);
    assert_eq!(m.unit(), 1.0 / 16.0);
    assert_eq!(m.shape_count(), 2);
    let preview = doc.preview(&Default::default()).unwrap();
    assert!(preview.width() > 0 && preview.height() > 0);
}

#[test]
fn primitive_meshes_have_their_golden_hashes() {
    let doc = document(
        "  box size=12x8x10 key=w top=r\n  wedge size=14x5x12 at=-1,8,-1 key=r\n  prism size=4x6x2 at=0,10,0 key=g\n  cylinder radius=1.5 height=6 segments=8 at=9,9,3 key=b\n  cone radius=1 height=2 segments=12 at=4,0,9 key=w\n  sphere radius=1.25 segments=10 rings=5 at=2,2,9 key=g\n  plane size=3x3 at=-4,0,-4 key=c\n",
    );
    let bytes = doc.mesh("m").unwrap().to_bytes();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        hash = (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    // The same on every platform: angles come from the crate's own series.
    assert_eq!(hash, 0x43f1_59a2_d8e1_5e7d, "{hash:#x}");
}

#[test]
fn errors_name_their_place() {
    let at = |shapes: &str| {
        let e = error(shapes);
        (e.code, e.position.map(|p| (p.line, p.column)))
    };
    // Lines 1 to 7 are the palette, 8 the model.
    assert_eq!(at("  teapot size=1x1x1 key=w\n").0, ErrorCode::Syntax);
    assert_eq!(at("  box key=w\n").0, ErrorCode::Syntax);
    assert_eq!(
        at("  box size=1x0x1 key=w\n"),
        (ErrorCode::InvalidArgument, Some((9, 14)))
    );
    assert_eq!(at("  box size=1x1x1\n").0, ErrorCode::Syntax);
    assert_eq!(
        at("  box size=1x1x1 key=z\n"),
        (ErrorCode::UnknownName, Some((9, 22)))
    );
    assert_eq!(
        at("  cylinder radius=1 height=1 segments=2 key=w\n").0,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        at("  cylinder radius=1 height=1 segments=65 key=w\n").0,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        at("  cone radius=1 height=1 key=w top=r\n").0,
        ErrorCode::Syntax
    );
    assert_eq!(
        at("  wedge size=1x1x1 key=w front=r\n").0,
        ErrorCode::Syntax
    );
    assert_eq!(at("  plane size=1x1 key=w sides=r\n").0, ErrorCode::Syntax);
    assert_eq!(at("  box size=1x1x1 key=w colour=r\n").0, ErrorCode::Syntax);
    assert_eq!(at("  box size=1x1x1 key=ww\n").0, ErrorCode::Syntax);
    // A voxel model and a model of primitives share one space of names.
    let text = format!(
        "{PALETTE}voxels m 1x1x1 palette=p\n  level 0\n    w\nmodel m palette=p\n  box size=1x1x1 key=w\n"
    );
    assert_eq!(
        Document::parse(&text).unwrap_err().code,
        ErrorCode::DuplicateName
    );
}

#[test]
fn review_of_45_bounds_limits_and_keys() {
    // Bounds of the corners: three segments of radius 2 reach -1 and 2 along X.
    let d = document("  cylinder radius=2 height=1 segments=3 key=w\n");
    let (min, max) = d.shape_model("m").unwrap().bounds();
    assert_eq!((min[0], max[0]), (-1.0, 2.0));
    assert_eq!(bounds(&d.mesh("m").unwrap()).0[0], -1.0);
    // The cone, the plane and the cylinder along Z.
    let m = mesh("cone radius=2 height=3 segments=4 at=1,0,1 key=w");
    assert_eq!(bounds(&m), ([-1.0, 0.0, -1.0], [3.0, 3.0, 3.0]));
    let m = mesh("plane size=3x2 at=0,1,0 key=w");
    assert_eq!(bounds(&m), ([0.0, 1.0, 0.0], [3.0, 1.0, 2.0]));
    // The plane's triangles wind counter-clockwise seen from +Y.
    for t in m.indices.chunks(3) {
        let p = [t[0], t[1], t[2]].map(|i| m.positions[i as usize]);
        let e1 = [p[1][0] - p[0][0], p[1][2] - p[0][2]];
        let e2 = [p[2][0] - p[0][0], p[2][2] - p[0][2]];
        // y of e1 × e2: positive when the turn is counter-clockwise from above.
        assert!(e1[1] * e2[0] - e1[0] * e2[1] > 0.0);
    }
    let m = mesh("cylinder radius=2 height=3 segments=8 at=1,0,1 key=w");
    assert_eq!((bounds(&m).0[2], bounds(&m).1[2]), (-1.0, 3.0));
    // Sizes and scales too small to keep their sides apart are refused.
    assert_eq!(
        error("  box size=0.001x1x1 key=w\n").code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        error("  box size=1x1x1 scale=1,0.0001,1 key=w\n").code,
        ErrorCode::InvalidArgument
    );
    // An unknown key is reported once, however many groups it keys.
    let text = format!("{PALETTE}model m palette=p\n  box size=1x1x1 key=z\n");
    assert_eq!(meshbox::check(&text).len(), 1);
    // A key that only a group of another kind would take need not be in the palette.
    let text =
        format!("{PALETTE}model m palette=p\n  box size=1x1x1 key=w top=r bottom=r sides=r\n");
    let d = Document::parse(&text).unwrap();
    assert_eq!(d.mesh("m").unwrap().stats().triangles, 12);
    // A shape whose keys are all fully transparent makes nothing, within any limit.
    let limits = meshbox::Limits {
        max_triangles: 0,
        max_vertices: 0,
        ..meshbox::Limits::default()
    };
    let d = document("  sphere radius=1 segments=64 rings=64 key=x\n");
    assert_eq!(d.mesh_with("m", &limits).unwrap().stats().triangles, 0);
    let d = document("  sphere radius=1 segments=64 rings=64 key=w\n");
    let e = d.mesh_with("m", &limits).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded);
}
