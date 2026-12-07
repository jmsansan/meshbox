//! Composed models (#19): parts that use other models, turned, scaled and mirrored.
mod common;

use common::json::{self, Json};
use meshbox::{Document, ErrorCode, Limits, Mesh, PreviewOptions, png};
use std::collections::HashMap;

const PALETTE: &str = "palette p\n  w #ffffff\n  r #ff0000\n  g #00ff00\n";

fn doc(models: &str) -> Document {
    let text = format!("{PALETTE}{models}");
    Document::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn error(models: &str) -> (ErrorCode, String) {
    let e = Document::parse(&format!("{PALETTE}{models}")).unwrap_err();
    (e.code, e.message)
}

fn bounds(mesh: &Mesh) -> ([f32; 3], [f32; 3]) {
    let b = mesh.bounds().unwrap();
    (b.min, b.max)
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

/// Each triangle winds counter-clockwise around its normal, and the normal points
/// away from the center of the box the triangle is in.
fn outward(mesh: &Mesh, boxes: &[([f32; 3], [f32; 3])]) -> bool {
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
        let centroid = [0, 1, 2].map(|i| (p[0][i] + p[1][i] + p[2][i]) / 3.0);
        let (lo, hi) = boxes
            .iter()
            .find(|(lo, hi)| (0..3).all(|i| lo[i] <= centroid[i] && centroid[i] <= hi[i]))
            .expect("a triangle in one of the boxes");
        let away = (0..3)
            .map(|i| (centroid[i] - (lo[i] + hi[i]) / 2.0) * n[i])
            .sum::<f32>();
        along > 0.0 && away > 0.0
    })
}

/// A glb's JSON chunk.
fn glb_json(glb: &[u8]) -> Json {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    json::parse(std::str::from_utf8(&glb[20..20 + len]).unwrap())
}

#[test]
fn nested_turned_parts_land_where_their_transforms_put_them() {
    let d = doc("\
model arm palette=p unit=1 origin=0,0,0
  box size=4x1x1 key=w
model body palette=p unit=1 origin=0,0,0
  part a use=arm at=10,0,0 rotate=0,90,0
model top palette=p unit=1 origin=0,0,0
  part b use=body at=0,5,0 rotate=0,0,90
voxels dot 1x1x1 palette=p origin=0,0,0 unit=0.5
  level 0
    r
model scene palette=p unit=1 origin=0,0,0
  use=top
  use=dot at=20,0,0 scale=2
");
    // About Y a quarter turn takes X to -Z; about Z, X to Y and Y to -X.
    assert_eq!(
        bounds(&d.mesh("body").unwrap()),
        ([10.0, 0.0, -4.0], [11.0, 1.0, 0.0])
    );
    let top = d.mesh("top").unwrap();
    assert_eq!(bounds(&top), ([-1.0, 15.0, -4.0], [0.0, 16.0, 0.0]));
    assert_eq!(top.stats().triangles, 12);
    assert!(closed(&top));
    assert!(outward(&top, &[([-1.0, 15.0, -4.0], [0.0, 16.0, 0.0])]));
    // The used model keeps its own unit, here half a meter, then is scaled.
    let scene = d.mesh("scene").unwrap();
    assert_eq!(bounds(&scene), ([-1.0, 0.0, -4.0], [21.0, 16.0, 1.0]));
    assert_eq!(scene.stats().triangles, 24);
    // The model's box in units counts the parts it uses.
    let m = d.shape_model("scene").unwrap();
    assert_eq!(m.bounds(), ([-1.0, 0.0, -4.0], [21.0, 16.0, 1.0]));
    assert_eq!((m.shape_count(), m.use_count()), (0, 2));
}

#[test]
fn a_primitive_turns_and_scales_about_its_place() {
    let d = doc("\
model m palette=p unit=1 origin=0,0,0
  box size=2x1x1 at=1,0,0 rotate=0,0,90 scale=1,3,1 key=w
");
    // Scaled to 2, 3 and 1 along X, Y and Z, then X turned onto Y and Y onto -X about
    // the point (1, 0, 0).
    let m = d.mesh("m").unwrap();
    assert_eq!(bounds(&m), ([-2.0, 0.0, 0.0], [1.0, 2.0, 1.0]));
    assert!(closed(&m));
    assert!(outward(&m, &[([-2.0, 0.0, 0.0], [1.0, 2.0, 1.0])]));
    // Other angles are close to the platform's, from the crate's own series.
    let d = doc("model m palette=p unit=1 origin=0,0,0\n  box size=1x1x1 rotate=0,45,0 key=w\n");
    let (min, max) = bounds(&d.mesh("m").unwrap());
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        (min[0] - 0.0).abs() < 1e-6 && (max[0] - 2.0 * half).abs() < 1e-6,
        "{min:?} {max:?}"
    );
    assert!(
        (min[2] + half).abs() < 1e-6 && (max[2] - half).abs() < 1e-6,
        "{min:?} {max:?}"
    );
}

#[test]
fn a_mirrored_part_keeps_its_faces_outward() {
    let d = doc("\
voxels step 2x1x1 palette=p origin=0,0,0 unit=1
  level 0
    rg
model m palette=p unit=1 origin=0,0,0
  part b box size=2x1x1 at=1,0,0 rotate=0,30,0 key=w
  mirror x part=b as=c
  part s use=step at=3,2,1
  mirror z part=s as=t
");
    let m = d.mesh("m").unwrap();
    assert!(closed(&m));
    let doc_m = d.shape_model("m").unwrap();
    assert_eq!((doc_m.shape_count(), doc_m.use_count()), (2, 2));
    // The copy of `b` is across the plane x = 0, `t` across z = 0.
    let (min, max) = bounds(&m);
    assert!(min[0] < -1.0 && max[0] > 2.0, "{min:?} {max:?}");
    assert_eq!((min[2], max[2]), (-2.0, 2.0));
    assert!(outward(
        &m,
        &[
            ([0.9, 0.0, -1.1], [3.3, 1.0, 0.9]),
            ([-3.3, 0.0, -1.1], [-0.9, 1.0, 0.9]),
            ([3.0, 2.0, 1.0], [5.0, 3.0, 2.0]),
            ([3.0, 2.0, -2.0], [5.0, 3.0, -1.0]),
        ],
    ));
    // Mirrored twice is the part itself, face for face.
    let twice = doc("\
model m palette=p unit=1 origin=0,0,0
  part b box size=2x1x1 at=1,0,0 key=w
  mirror y part=b as=c
  mirror y part=c as=d
");
    let mesh = twice.mesh("m").unwrap();
    // Welded, the third copy's triangles are the first's, vertex for vertex.
    let third = mesh.indices.len() / 3;
    assert_eq!(mesh.indices[..third], mesh.indices[2 * third..]);
}

#[test]
fn a_model_used_twice_is_written_once_with_two_nodes() {
    let d = doc("\
model door palette=p unit=1
  box size=1x1x2 key=r
model house palette=p unit=1 origin=0,0,0
  box size=6x6x4 key=w
  part front use=door at=2,0,6
  part back use=door at=2,0,0 rotate=0,180,0
");
    let glb = d.glb("house").unwrap();
    let json = glb_json(&glb);
    let meshes = json.get("meshes");
    assert_eq!(meshes.len(), 2);
    assert_eq!(meshes.at(0).get("name").str(), "house");
    assert_eq!(meshes.at(1).get("name").str(), "door");
    let nodes = json.get("nodes");
    assert_eq!(nodes.len(), 3);
    assert_eq!(json.get("scenes").at(0).get("nodes").len(), 1);
    let root = nodes.at(0);
    assert_eq!(root.get("mesh").usize(), 0);
    assert_eq!(root.get("children").len(), 2);
    for (i, name) in [(1, "house/front"), (2, "house/back")] {
        let node = nodes.at(i);
        assert_eq!(node.get("name").str(), name);
        assert_eq!(node.get("mesh").usize(), 1);
        assert_eq!(node.get("matrix").len(), 16);
    }
    // The door's origin is the middle of its base, placed at (2, 0, 6) in meters.
    let front = nodes.at(1).get("matrix");
    let m: Vec<f64> = (0..16).map(|i| front.at(i).num()).collect();
    assert_eq!(
        m,
        [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 2., 0., 6., 1.
        ]
    );
    let back = nodes.at(2).get("matrix");
    assert_eq!(back.at(0).num(), -1.0);
    assert_eq!(back.at(10).num(), -1.0);
    // The mesh merges the door twice; the export's mesh is the same.
    let mesh = d.mesh("house").unwrap();
    assert_eq!(mesh.stats().triangles, 36);
    assert_eq!(bounds(&mesh), ([0.0, 0.0, -0.5], [6.0, 4.0, 6.5]));
    let export = d.export().unwrap();
    let (_, exported) = export.meshes().find(|(n, _)| *n == "house").unwrap();
    assert_eq!(exported, &mesh);
    // A model that uses none is written as before: one node, one mesh.
    let door = glb_json(&d.glb("door").unwrap());
    assert_eq!(door.get("nodes").len(), 1);
    assert!(door.get("nodes").at(0).get("children").is_null());
}

#[test]
fn a_composed_model_previews_where_its_parts_go() {
    let text = format!(
        "{PALETTE}\
voxels flag 3x1x2 palette=p origin=0,0,0 unit=0.5
  level 0
    rrr
  level 1
    r..
model pole palette=p unit=1 origin=0,0,0
  cylinder radius=0.25 height=4 segments=6 key=w
  part f use=flag at=0.25,3,0 rotate=0,-90,0
model camp palette=p unit=1 origin=0,0,0
  plane size=8x6 key=g
  part left use=pole at=1,0,1
  part tilted use=pole at=6,0,4 rotate=0,0,-20
  mirror x part=left as=right
"
    );
    let d = Document::parse(&text).unwrap();
    let options = PreviewOptions::default();
    let bytes = png::encode(&d.preview(&options).unwrap());
    let again = png::encode(&Document::parse(&text).unwrap().preview(&options).unwrap());
    assert_eq!(bytes, again);
    // A golden hash: the same on every platform.
    let hash = common::fnv(&bytes);
    assert_eq!(hash, 0x55d1_9d0e_5da3_e553, "{hash:#x}");
}

#[test]
fn errors_name_their_place() {
    let at = |models: &str| error(models);
    let box_m = "model a palette=p\n  box size=1x1x1 key=w\n";
    // A cycle, and a model that uses itself.
    let (code, message) = at("model a palette=p\n  use=b\nmodel b palette=p\n  use=a\n");
    assert_eq!(code, ErrorCode::Cycle, "{message}");
    assert_eq!(at("model a palette=p\n  use=a\n").0, ErrorCode::Cycle);
    assert_eq!(
        at("model a palette=p\n  use=nothing\n").0,
        ErrorCode::UnknownName
    );
    // A mirror copies a part written before it, by name.
    assert_eq!(
        at(&format!("{box_m}  mirror x part=b as=c\n")).0,
        ErrorCode::UnknownName
    );
    assert_eq!(
        at("model a palette=p\n  part b box size=1x1x1 key=w\n  part b box size=1x1x1 key=w\n").0,
        ErrorCode::DuplicateName
    );
    assert_eq!(
        at(&format!("{box_m}  mirror w part=b as=c\n")).0,
        ErrorCode::Syntax
    );
    assert_eq!(
        at("model a palette=p\n  box size=1x1x1 key=w scale=-1\n").0,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        at("model a palette=p\n  box size=1x1x1 key=w rotate=0,400,0\n").0,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        at("model a palette=p\n  box size=1x1x1 key=w rotate=0,1.5,0\n").0,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        at("model a palette=p\n  box size=1x1x1 key=w rotate=90\n").0,
        ErrorCode::Syntax
    );
    assert_eq!(
        at("model a palette=p\n  use=x key=w\n").0,
        ErrorCode::Syntax
    );
    assert_eq!(at("model a palette=p\n  part\n").0, ErrorCode::Syntax);
    // Nesting is bounded by the limits.
    let chain = "model a palette=p\n  box size=1x1x1 key=w\nmodel b palette=p\n  use=a\nmodel c palette=p\n  use=b\n";
    let limits = Limits {
        max_nesting: 2,
        ..Limits::default()
    };
    let e = Document::parse_with(&format!("{PALETTE}{chain}"), &limits).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "{}", e.message);
    assert!(Document::parse(&format!("{PALETTE}{chain}")).is_ok());
}

#[test]
fn wide_nesting_is_bounded_without_repeated_work() {
    // Each level uses the one below twice: 2^17 planes, built once per level.
    let mut text = format!("{PALETTE}model m0 palette=p unit=1\n  plane size=1x1 key=w\n");
    for i in 1..=17 {
        text += &format!(
            "model m{i} palette=p unit=1\n  use=m{} at=0,0,0\n  use=m{} at=0,1,0\n",
            i - 1,
            i - 1
        );
    }
    let d = Document::parse(&text).unwrap();
    assert_eq!(d.mesh("m17").unwrap().stats().triangles, 2 << 17);
    // One glb node per use is more than the limit.
    assert_eq!(d.glb("m17").unwrap_err().code, ErrorCode::LimitExceeded);
    assert!(d.glb("m10").is_ok());
}

#[test]
fn review_of_46_scales_limits_and_order() {
    // Scales nested past what `f32` holds are refused: as soon as a model's box leaves
    // it, and otherwise by the mesh; the preview never panics.
    let mut text =
        format!("{PALETTE}model m0 palette=p unit=1\n  box size=2x2x2 at=-1,0,-1 key=w\n");
    for i in 1..14 {
        text.push_str(&format!(
            "model m{i} palette=p unit=1\n  use=m{} scale=1024\n",
            i - 1
        ));
    }
    assert_eq!(
        Document::parse(&text).unwrap_err().code,
        ErrorCode::LimitExceeded
    );
    let mut fewer = format!(
        "{PALETTE}model m0 palette=p unit=1
  box size=2x2x2 at=-1,0,-1 key=w
"
    );
    for i in 1..12 {
        fewer.push_str(&format!(
            "model m{i} palette=p unit=1
  use=m{} scale=1024
",
            i - 1
        ));
    }
    let d = Document::parse(&fewer).unwrap();
    assert!(d.shape_model("m11").is_some());
    let _ = d.mesh("m11");
    let _ = d.preview(&PreviewOptions::default());
    // A glb holds a model's own meshes: it fits where the merged mesh does not.
    let mut text = format!(
        "{PALETTE}model ball palette=p\n  sphere radius=1 segments=64 rings=64 key=w\nmodel many palette=p\n"
    );
    for i in 0..131 {
        text.push_str(&format!("  use=ball at={},0,0\n", i * 3));
    }
    let d = Document::parse(&text).unwrap();
    assert_eq!(d.mesh("many").unwrap_err().code, ErrorCode::LimitExceeded);
    let glb = d.glb("many").unwrap();
    assert_eq!(glb_json(&glb).get("nodes").len(), 132);
    // A mirrored copy keeps the place of its line among the parts.
    let d = doc("\
model sq palette=p unit=1
  plane size=1x1 key=w
model m palette=p unit=1 origin=0,0,0
  part a use=sq at=1,0,0
  mirror x part=a as=b
  part c use=sq at=3,0,0
");
    let json = glb_json(&d.glb("m").unwrap());
    let names: Vec<String> = (1..4)
        .map(|i| json.get("nodes").at(i).get("name").str().to_owned())
        .collect();
    assert_eq!(names, ["m/a", "m/b", "m/c"]);
}
