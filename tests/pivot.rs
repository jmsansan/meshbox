//! Pivots and the node hierarchy (#38).
mod common;

use common::json::{self, Json};
use meshbox::{Document, ErrorCode, GlbNode, PreviewOptions};

const CHEST: &str = "\
palette p
  w #6b4423
  k #3b2417
model lid palette=p unit=1 origin=0,0,0
  box size=10x10x2 at=-5,0,-5 key=w
model chest palette=p unit=1 origin=0,0,0
  part base box size=10x10x6 at=-5,0,-5 key=k
  part lid use=lid at=0,6,0 pivot=0,0,-5
  part latch box size=2x2x1 at=2,4,5 key=w pivot=1,2,0
  mirror x part=latch as=latch2
";

fn doc(text: &str) -> Document {
    Document::parse(text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn glb_json(glb: &[u8]) -> Json {
    json::parse(&common::glb_json(glb))
}

fn nodes(d: &Document, name: &str) -> Vec<GlbNode> {
    d.export().unwrap().nodes(name)
}

fn find<'a>(nodes: &'a [GlbNode], name: &str) -> (usize, &'a GlbNode) {
    nodes
        .iter()
        .enumerate()
        .find(|(_, n)| n.name == name)
        .unwrap_or_else(|| panic!("no node `{name}`"))
}

/// `a · b`, column-major 4×4 matrices.
fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    out
}

fn apply(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

/// A turn of `degrees` (a multiple of 90) about X.
fn turn_x(degrees: i32) -> [f32; 16] {
    let (c, s) = match degrees.rem_euclid(360) {
        0 => (1.0, 0.0),
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        _ => (0.0, -1.0),
    };
    [
        1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
}

#[test]
fn a_lid_turned_about_its_pivot_opens_where_expected() {
    let d = doc(CHEST);
    let list = nodes(&d, "chest");
    let (l, lid) = find(&list, "chest/lid");
    assert_eq!(lid.pivot, Some([0.0, 6.0, -5.0]));
    assert_eq!(lid.parent, Some(0));
    assert_eq!(lid.model, "lid");
    let matrix = lid.matrix.unwrap();
    // A pivot node is a translation to its pivot alone.
    assert_eq!(&matrix[..12], &turn_x(0)[..12]);
    assert_eq!(&matrix[12..15], &[0.0, 6.0, -5.0]);
    let (_, rest) = find(&list, "chest/lid:rest");
    assert_eq!(rest.parent, Some(l));
    assert_eq!(rest.pivot, None);
    let rest = rest.matrix.unwrap();
    // The lid's front top edge, in the lid's units.
    let edge = [0.0, 2.0, 5.0];
    let at_rest = apply(&mul(&matrix, &rest), edge);
    assert!(close(at_rest, [0.0, 8.0, 5.0]), "{at_rest:?}");
    // Turned -90° about X at its hinge, the lid stands up behind the chest.
    let open = mul(&mul(&matrix, &turn_x(-90)), &rest);
    let p = apply(&open, edge);
    assert!(close(p, [0.0, 16.0, -7.0]), "{p:?}");
    // The hinge itself does not move.
    let hinge = apply(&open, [0.0, 0.0, -5.0]);
    assert!(close(hinge, [0.0, 6.0, -5.0]), "{hinge:?}");
}

#[test]
fn shape_parts_with_pivots_are_nodes_of_their_own() {
    let d = doc(CHEST);
    let list = nodes(&d, "chest");
    let names: Vec<&str> = list.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "chest",
            "chest/latch",
            "chest/latch2",
            "chest/lid",
            "chest/lid:rest"
        ]
    );
    let (_, latch) = find(&list, "chest/latch");
    // At (2, 4, 5) plus (1, 2, 0).
    assert_eq!(latch.pivot, Some([3.0, 6.0, 5.0]));
    assert_eq!(latch.model, "chest");
    assert_eq!(&latch.matrix.unwrap()[12..15], &[3.0, 6.0, 5.0]);
    // A mirrored copy pivots about the mirrored point.
    let (_, copy) = find(&list, "chest/latch2");
    assert_eq!(copy.pivot, Some([-3.0, 6.0, 5.0]));
    // In the glb, the latch's mesh (x 2..4, y 4..5, z 5..7) is around its pivot.
    let json = glb_json(&d.glb("chest").unwrap());
    let gltf_nodes = json.get("nodes");
    let node = (0..gltf_nodes.len())
        .map(|i| gltf_nodes.at(i))
        .find(|n| n.get("name").str() == "chest/latch")
        .unwrap();
    let mesh = json.get("meshes").at(node.get("mesh").usize());
    let position = mesh
        .get("primitives")
        .at(0)
        .get("attributes")
        .get("POSITION");
    let accessor = json.get("accessors").at(position.usize());
    let v = |key: &str| -> Vec<f64> { (0..3).map(|i| accessor.get(key).at(i).num()).collect() };
    assert_eq!(v("min"), [-1.0, -2.0, 0.0]);
    assert_eq!(v("max"), [1.0, -1.0, 2.0]);
    // A pivot node is written as a translation, turnable by an animation.
    assert!(node.get("matrix").is_null());
    assert_eq!(node.get("translation").len(), 3);
    assert_eq!(node.get("rotation").len(), 4);
}

#[test]
fn the_glb_hierarchy_matches_the_listed_nodes() {
    let d = doc(&format!(
        "{CHEST}model pair palette=p unit=1 origin=0,0,0\n  part left use=chest at=-8,0,0\n  part right use=chest at=8,0,0 rotate=0,90,0 pivot=0,0,0\n"
    ));
    for model in ["chest", "pair"] {
        let list = nodes(&d, model);
        let json = glb_json(&d.glb(model).unwrap());
        let gltf_nodes = json.get("nodes");
        assert_eq!(gltf_nodes.len(), list.len(), "{model}");
        for (i, n) in list.iter().enumerate() {
            let g = gltf_nodes.at(i);
            assert_eq!(g.get("name").str(), n.name);
            let children: Vec<usize> = if g.get("children").is_null() {
                Vec::new()
            } else {
                (0..g.get("children").len())
                    .map(|c| g.get("children").at(c).usize())
                    .collect()
            };
            assert_eq!(children, n.children, "{}", n.name);
            for &c in &n.children {
                assert_eq!(list[c].parent, Some(i));
            }
        }
    }
    // Paths go down through the parts: the right chest's lid.
    let list = nodes(&d, "pair");
    let (r, right) = find(&list, "pair/right");
    assert_eq!(right.pivot, Some([8.0, 0.0, 0.0]));
    let (rest, _) = find(&list, "pair/right:rest");
    assert_eq!(list[rest].parent, Some(r));
    let (lid, _) = find(&list, "pair/right/lid");
    assert_eq!(list[lid].parent, Some(rest));
    assert!(find(&list, "pair/left/latch2").1.pivot.is_some());
}

#[test]
fn pivots_leave_the_merged_mesh_unchanged() {
    let with = doc(CHEST);
    let without = doc(&CHEST
        .replace(" pivot=0,0,-5", "")
        .replace(" pivot=1,2,0", ""));
    assert_eq!(with.mesh("chest").unwrap(), without.mesh("chest").unwrap());
    // Without pivots, a model of shapes alone has one node.
    let shapes = doc(&CHEST.replace("  part lid use=lid at=0,6,0 pivot=0,0,-5\n", ""));
    let plain = doc(&CHEST
        .replace("  part lid use=lid at=0,6,0 pivot=0,0,-5\n", "")
        .replace(" pivot=1,2,0", ""));
    assert!(plain.export().unwrap().nodes("chest").is_empty());
    let list = nodes(&shapes, "chest");
    assert_eq!(list.len(), 3);
    assert_eq!(shapes.export().unwrap().node_count("chest"), 3);
}

#[test]
fn pivot_errors_name_their_place() {
    let base = "palette p\n  w #6b4423\nmodel m palette=p unit=1\n";
    let cases = [
        // Only a named part pivots.
        (
            "  box size=1x1x1 key=w pivot=0,0,0\n",
            ErrorCode::Syntax,
            30,
        ),
        (
            "  part a box size=1x1x1 key=w pivot=0,0\n",
            ErrorCode::Syntax,
            37,
        ),
        (
            "  part a box size=1x1x1 key=w pivot=0,0,x\n",
            ErrorCode::Syntax,
            0,
        ),
        (
            "  part a box size=1x1x1 key=w pivot=99999,0,0\n",
            ErrorCode::InvalidArgument,
            0,
        ),
    ];
    for (line, code, column) in cases {
        let e = Document::parse(&format!("{base}{line}")).unwrap_err();
        assert_eq!(e.code, code, "{line}: {e}");
        let p = e.position.unwrap();
        assert_eq!(p.line, 4, "{line}");
        if column > 0 {
            assert_eq!(p.column, column, "{line}: {e}");
        }
    }
}

#[test]
fn the_preview_marks_pivots_when_asked() {
    let d = doc(CHEST);
    let plain = d.preview(&PreviewOptions::default()).unwrap();
    let marked = d
        .preview(&PreviewOptions {
            pivots: true,
            frame_step: None,
            ..PreviewOptions::default()
        })
        .unwrap();
    assert_eq!(
        (plain.width(), plain.height()),
        (marked.width(), marked.height())
    );
    assert_ne!(plain, marked);
    // The cross's color is in the marked sheet only.
    let magenta = |img: &meshbox::Image| {
        (0..img.height()).any(|y| {
            (0..img.width()).any(|x| img.pixel(x, y) == Some(meshbox::Color::rgb(0xff, 0x3d, 0xf0)))
        })
    };
    assert!(magenta(&marked) && !magenta(&plain));
}

#[test]
fn nodes_composed_cover_the_merged_mesh_with_units_turns_and_mirrors() {
    let d = doc("\
palette p
  w #6b4423
  k #3b2417
model knob palette=p unit=0.25 origin=1,0,1
  box size=2x2x2 key=w
  part cap box size=2x1x1 at=0,2,0 key=k pivot=1,0,1
model door palette=p unit=0.5 origin=2,0,0
  box size=4x1x6 key=w
  part handle use=knob at=3,3,1 rotate=0,90,0 pivot=0,0,0
  part sign box size=2x1x1 at=1,4,1 key=k rotate=0,0,90 scale=1,2,1 pivot=0,1,0
  mirror x part=handle as=handle2
model hall palette=p unit=0.0625 origin=0,0,0
  part front use=door at=10,0,0 rotate=0,90,0 pivot=1,0,0
  part back use=door at=-10,0,0 scale=2
");
    for model in ["knob", "door", "hall"] {
        let list = nodes(&d, model);
        let json = glb_json(&d.glb(model).unwrap());
        let gltf_nodes = json.get("nodes");
        let mut world: Vec<[f32; 16]> = Vec::new();
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        for (i, n) in list.iter().enumerate() {
            let local = n.matrix.unwrap_or(turn_x(0));
            let w = match n.parent {
                Some(p) => mul(&world[p], &local),
                None => local,
            };
            world.push(w);
            let g = gltf_nodes.at(i);
            if g.get("mesh").is_null() {
                continue;
            }
            let mesh = json.get("meshes").at(g.get("mesh").usize());
            let primitives = mesh.get("primitives");
            for k in 0..primitives.len() {
                let position = primitives.at(k).get("attributes").get("POSITION");
                let a = json.get("accessors").at(position.usize());
                let lo: Vec<f32> = (0..3).map(|j| a.get("min").at(j).num() as f32).collect();
                let hi: Vec<f32> = (0..3).map(|j| a.get("max").at(j).num() as f32).collect();
                for c in 0..8 {
                    let corner = [0, 1, 2].map(|j| if c >> j & 1 == 0 { lo[j] } else { hi[j] });
                    let p = apply(&w, corner);
                    for j in 0..3 {
                        min[j] = min[j].min(p[j]);
                        max[j] = max[j].max(p[j]);
                    }
                }
            }
        }
        let merged = d.mesh(model).unwrap().bounds().unwrap();
        assert!(
            close(min, merged.min),
            "{model}: {min:?} vs {:?}",
            merged.min
        );
        assert!(
            close(max, merged.max),
            "{model}: {max:?} vs {:?}",
            merged.max
        );
    }
    // The hall reaches the knob's cap through two pivoted uses.
    let list = nodes(&d, "hall");
    let (_, cap) = find(&list, "hall/front/handle/cap");
    assert_eq!(cap.pivot, Some([1.0, 2.0, 1.0]));
    assert!(find(&list, "hall/back/handle2:rest").1.pivot.is_none());
}
