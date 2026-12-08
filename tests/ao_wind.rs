//! Baked voxel ambient occlusion and the foliage wind weight (#36).

mod common;

use common::json::{self, Json};
use meshbox::{Document, ErrorCode, Mesh, PreviewOptions};

/// A floor with two walls meeting over its corner: the floor's middle voxel has a
/// crease at one corner of its top.
const CREASE: &str = "\
palette p
  w #c8a070
voxels v 3x3x2 palette=p origin=0,0,0 unit=1 ao=on
  level 0
    www
    www
    www
  level 1
    ww.
    w..
    ...
";

fn mesh(text: &str, name: &str) -> Mesh {
    Document::parse(text)
        .unwrap_or_else(|e| panic!("{e}"))
        .mesh(name)
        .unwrap()
}

fn error(text: &str) -> (ErrorCode, usize, usize) {
    let e = Document::parse(text).unwrap_err();
    let p = e.position.unwrap();
    (e.code, p.line, p.column)
}

/// The occlusion at the vertices of +Y faces at `at`, which must all agree.
fn up_ao(mesh: &Mesh, at: [f32; 3]) -> f32 {
    let all: Vec<f32> = (0..mesh.positions.len())
        .filter(|&i| mesh.positions[i] == at && mesh.normals[i] == [0.0, 1.0, 0.0])
        .map(|i| mesh.ao[i])
        .collect();
    assert!(!all.is_empty(), "no vertex at {at:?}");
    assert!(all.iter().all(|&a| a == all[0]), "{at:?}: {all:?}");
    all[0]
}

#[test]
fn occlusion_is_off_unless_asked() {
    let off = CREASE.replace(" ao=on", "");
    let plain = mesh(&off, "v");
    assert!(plain.ao.is_empty() && plain.wind.is_empty());
    assert_eq!(
        mesh(&CREASE.replace("ao=on", "ao=off"), "v").to_bytes(),
        plain.to_bytes()
    );
    let glb = Document::parse(&off).unwrap().glb("v").unwrap();
    let text = String::from_utf8_lossy(&glb);
    assert!(!text.contains("_AO") && !text.contains("_WIND"));
}

#[test]
fn corners_darken_by_their_neighbors() {
    let m = mesh(CREASE, "v");
    assert_eq!(m.ao.len(), m.positions.len());
    assert!(m.wind.is_empty());
    // The crease: both sides above the corner are solid.
    assert_eq!(up_ao(&m, [1.0, 1.0, 1.0]), 0.0);
    // One wall voxel touching the corner, as a side for one face and as the
    // diagonal for the other.
    assert_eq!(up_ao(&m, [2.0, 1.0, 1.0]), 2.0 / 3.0);
    // Open: nothing above the corner.
    assert_eq!(up_ao(&m, [2.0, 1.0, 2.0]), 1.0);
    assert_eq!(up_ao(&m, [3.0, 1.0, 3.0]), 1.0);
    // Faces on the model's outside are open: the walls' tops.
    assert_eq!(up_ao(&m, [0.0, 2.0, 0.0]), 1.0);
    // Every value is one of the four levels.
    for &a in &m.ao {
        assert!([0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0].contains(&a), "{a}");
    }
}

/// A wall along -X: the corner at (1, 1, 1) has a side and a diagonal over it from
/// each face that touches it.
#[test]
fn one_side_and_a_diagonal() {
    let text = "\
palette p
  w #c8a070
voxels v 3x3x2 palette=p origin=0,0,0 unit=1 ao=on
  level 0
    www
    www
    www
  level 1
    w..
    w..
    ...
";
    let m = mesh(text, "v");
    assert_eq!(up_ao(&m, [1.0, 1.0, 1.0]), 1.0 / 3.0);
    // At the wall's end: one side for one face, the diagonal for the other.
    assert_eq!(up_ao(&m, [1.0, 1.0, 2.0]), 2.0 / 3.0);
    // Away from the wall.
    assert_eq!(up_ao(&m, [2.0, 1.0, 1.0]), 1.0);
}

/// A side face, facing -X: the floor under it occludes its lower corners, with the
/// floor's voxels beside it on the diagonals.
#[test]
fn side_faces_are_occluded_too() {
    let text = "palette p
  w #c8a070
voxels v 3x3x2 palette=p origin=0,0,0 unit=1 ao=on
  level 0
    www
    www
    www
  level 1
    ...
    ..w
    ...
";
    let m = mesh(text, "v");
    let at = |p: [f32; 3]| -> f32 {
        let all: Vec<f32> = (0..m.positions.len())
            .filter(|&i| m.positions[i] == p && m.normals[i] == [-1.0, 0.0, 0.0])
            .map(|i| m.ao[i])
            .collect();
        assert!(
            !all.is_empty() && all.iter().all(|&a| a == all[0]),
            "{p:?}: {all:?}"
        );
        all[0]
    };
    assert_eq!(at([2.0, 1.0, 1.0]), 1.0 / 3.0);
    assert_eq!(at([2.0, 1.0, 2.0]), 1.0 / 3.0);
    assert_eq!(at([2.0, 2.0, 1.0]), 1.0);
    assert_eq!(at([2.0, 2.0, 2.0]), 1.0);
}

#[test]
fn faces_merge_only_where_occlusion_stays() {
    let on = mesh(CREASE, "v");
    let off = mesh(&CREASE.replace(" ao=on", ""), "v");
    assert!(on.indices.len() > off.indices.len());
    // Along the open floor, away from the wall, rectangles still merge.
    let text = "\
palette p
  w #c8a070
voxels v 8x1x2 palette=p origin=0,0,0 unit=1 ao=on
  level 0
    wwwwwwww
  level 1
    w.......
";
    let m = mesh(text, "v");
    let up = m
        .indices
        .chunks(3)
        .filter(|t| {
            t.iter().all(|&i| {
                m.normals[i as usize] == [0.0, 1.0, 0.0] && m.positions[i as usize][1] == 1.0
            })
        })
        .count();
    // The floor's top: the voxel by the wall (dark on that side) and the six open
    // ones merged, two triangles each.
    assert_eq!(up, 4);
}

/// Each triangle of the crease face has the dark corner: the quad is split along
/// the darker diagonal.
#[test]
fn quads_split_on_the_darker_diagonal() {
    let m = mesh(CREASE, "v");
    let dark = (0..m.positions.len())
        .find(|&i| m.positions[i] == [1.0, 1.0, 1.0] && m.normals[i] == [0.0, 1.0, 0.0])
        .unwrap() as u32;
    let quad: Vec<&[u32]> = m
        .indices
        .chunks(3)
        .filter(|t| {
            t.iter().all(|&i| {
                let p = m.positions[i as usize];
                m.normals[i as usize] == [0.0, 1.0, 0.0]
                    && p[1] == 1.0
                    && (1.0..=2.0).contains(&p[0])
                    && (1.0..=2.0).contains(&p[2])
            })
        })
        .collect();
    assert_eq!(quad.len(), 2);
    assert!(quad.iter().all(|t| t.contains(&dark)), "{quad:?}");
}

/// The glb's JSON chunk and its binary chunk.
fn read(glb: &[u8]) -> (Json, Vec<u8>) {
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let text = std::str::from_utf8(&glb[20..20 + json_len]).unwrap();
    let doc = json::parse(text.trim_end_matches(' '));
    (doc, glb[20 + json_len + 8..].to_vec())
}

fn floats(bin: &[u8], doc: &Json, accessor: usize) -> Vec<f32> {
    let a = doc.get("accessors").at(accessor);
    let view = doc.get("bufferViews").at(a.get("bufferView").usize());
    let offset = view.get("byteOffset").usize()
        + if a.get("byteOffset").is_null() {
            0
        } else {
            a.get("byteOffset").usize()
        };
    let count = a.get("count").usize();
    bin[offset..offset + count * 4]
        .chunks(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

#[test]
fn the_glb_carries_ao_and_wind() {
    let text = "\
palette p
  w #c8a070
  g #3f7a3a
voxels v 1x1x3 palette=p origin=0,0,0 unit=1 ao=on
  level 0
    w
  level 1
    w
  level 2
    g
model m palette=p unit=1 origin=0,0,0
  box size=1x1x1 key=w
  box size=1x2x1 at=2,0,0 key=g wind=0.5
";
    let doc = Document::parse(text).unwrap();
    for (name, ao, wind) in [("v", true, false), ("m", false, true)] {
        let (gltf, bin) = read(&doc.glb(name).unwrap());
        let mesh = doc.mesh(name).unwrap();
        let primitives = gltf.get("meshes").at(0).get("primitives");
        let mut seen = (0, 0);
        for k in 0..primitives.len() {
            let attributes = primitives.at(k).get("attributes");
            for (attribute, on, all, counter) in [
                ("_AO", ao, &mesh.ao, &mut seen.0),
                ("_WIND", wind, &mesh.wind, &mut seen.1),
            ] {
                let a = attributes.get(attribute);
                assert_eq!(!a.is_null(), on, "{name} {attribute}");
                if on {
                    let accessor = gltf.get("accessors").at(a.usize());
                    assert_eq!(accessor.get("type").str(), "SCALAR");
                    assert_eq!(accessor.get("componentType").usize(), 5126);
                    let values = floats(&bin, &gltf, a.usize());
                    assert!(values.iter().all(|v| all.contains(v)));
                    *counter += values.len();
                }
            }
        }
        assert!(seen.0 > 0 || !ao, "{name}");
        assert!(seen.1 > 0 || !wind, "{name}");
    }
}

#[test]
fn shapes_sway_from_their_bottom_to_their_top() {
    let text = "\
palette p
  w #c8a070
  g #3f7a3a
model m palette=p unit=1 origin=0,0,0
  box size=1x1x1 key=w
  box size=1x2x1 at=2,1,0 key=g wind=0.5
";
    let m = mesh(text, "m");
    assert_eq!(m.wind.len(), m.positions.len());
    assert!(m.ao.is_empty());
    let mut tops = 0;
    for (p, &w) in m.positions.iter().zip(&m.wind) {
        if p[0] < 1.5 {
            assert_eq!(w, 0.0, "the plain box stays");
        } else {
            // The swaying box spans heights 1 to 3 (its center at 1 by `at=`, or
            // its base: either way its bottom is 0 and its top the weight).
            assert!((0.0..=0.5).contains(&w));
            if w == 0.5 {
                tops += 1;
            }
        }
    }
    assert!(tops > 0);
    let low = m
        .positions
        .iter()
        .zip(&m.wind)
        .filter(|(p, _)| p[0] > 1.5)
        .fold(f32::INFINITY, |a, (_, &w)| a.min(w));
    assert_eq!(low, 0.0);
}

#[test]
fn bushes_and_leaves_sway_and_trunks_stay() {
    let palette = "\
palette forest
  t #5a3a22
  g #2f5e2a
  G #4f8a3a
";
    let bush = mesh(
        &format!("{palette}bush b palette=forest size=6x6x5 keys=g,G seed=3 wind=2\n"),
        "b",
    );
    assert_eq!(bush.wind.len(), bush.positions.len());
    let (low, high) = bush
        .positions
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), p| {
            (l.min(p[1]), h.max(p[1]))
        });
    for (p, &w) in bush.positions.iter().zip(&bush.wind) {
        let expected = 2.0 * (p[1] - low) / (high - low);
        assert!((w - expected).abs() < 1e-5, "{w} {expected}");
    }

    let tree = mesh(
        &format!(
            "{palette}tree oak palette=forest seed=4 unit=0.0625\n  trunk height=12 radius=2 key=t\n  leaves style=blob size=8 keys=g,G wind=1.5\n"
        ),
        "oak",
    );
    assert_eq!(tree.wind.len(), tree.positions.len());
    let bottom = tree
        .positions
        .iter()
        .fold(f32::INFINITY, |l, p| l.min(p[1]));
    // The trunk's foot does not sway; the crown's top sways the most.
    for (p, &w) in tree.positions.iter().zip(&tree.wind) {
        if p[1] == bottom {
            assert_eq!(w, 0.0);
        }
        assert!((0.0..=1.5).contains(&w));
    }
    assert!(tree.wind.contains(&1.5));
    // Without `wind=`, no attribute.
    let still = mesh(
        &format!(
            "{palette}tree oak palette=forest seed=4 unit=0.0625\n  trunk height=12 radius=2 key=t\n  leaves style=blob size=8 keys=g,G\n"
        ),
        "oak",
    );
    assert!(still.wind.is_empty());
    assert_eq!(still.positions, tree.positions);
}

#[test]
fn ao_on_trees_and_bushes() {
    let palette = "palette forest\n  t #5a3a22\n  g #2f5e2a\n";
    let text = format!(
        "{palette}tree oak palette=forest seed=4 unit=0.0625 ao=on\n  trunk height=12 radius=2 key=t\n  leaves style=blob size=8 keys=g\nbush b palette=forest size=6x6x5 keys=g ao=on\n"
    );
    for name in ["oak", "b"] {
        let m = mesh(&text, name);
        assert_eq!(m.ao.len(), m.positions.len());
        assert!(m.ao.iter().any(|&a| a < 1.0), "{name} has creases");
    }
}

#[test]
fn errors_name_their_place() {
    let head = "palette p\n  w #ffffff\n";
    let voxels =
        |options: &str| format!("{head}voxels v 1x1x1 palette=p {options}\n  level 0\n    w\n");
    assert_eq!(
        error(&voxels("ao=yes")),
        (ErrorCode::InvalidArgument, 3, 29)
    );
    assert_eq!(error(&voxels("wind=1")), (ErrorCode::Syntax, 3, 26));
    let shape =
        |options: &str| format!("{head}model m palette=p\n  box size=1x1x1 key=w {options}\n");
    assert_eq!(
        error(&shape("wind=101")),
        (ErrorCode::InvalidArgument, 4, 29)
    );
    assert_eq!(
        error(&shape("wind=-1")),
        (ErrorCode::InvalidArgument, 4, 29)
    );
    assert_eq!(error(&shape("wind=lots")), (ErrorCode::Syntax, 4, 29));
    let leaves = |options: &str| {
        format!(
            "{head}tree t palette=p seed=1\n  trunk height=4 radius=1 key=w\n  leaves style=blob size=4 keys=w {options}\n"
        )
    };
    assert_eq!(
        error(&leaves("wind=200")),
        (ErrorCode::InvalidArgument, 5, 40)
    );
    assert_eq!(
        error(&format!("{head}bush b palette=p size=3x3x3 keys=w ao=1\n")),
        (ErrorCode::InvalidArgument, 3, 39)
    );
}

#[test]
fn the_preview_shades_occluded_corners() {
    let options = PreviewOptions::default();
    let on = Document::parse(CREASE).unwrap().preview(&options).unwrap();
    let off = Document::parse(&CREASE.replace(" ao=on", ""))
        .unwrap()
        .preview(&options)
        .unwrap();
    assert_ne!(on, off);
    // Occlusion only darkens.
    let sum = |i: &meshbox::Image| i.pixels().iter().map(|&b| b as u64).sum::<u64>();
    assert!(sum(&on) < sum(&off));
    assert_eq!(common::fnv(on.pixels()), 3423320836596128151);
}

/// Parts with and without the attributes in one model: those without get open
/// corners and no sway.
#[test]
fn parts_keep_their_attributes() {
    let text = "\
palette p
  w #c8a070
  g #3f7a3a
voxels dot 2x1x2 palette=p origin=0,0,0 unit=1 ao=on
  level 0
    ww
  level 1
    w.
model grass palette=p unit=1 origin=0,0,0
  box size=1x2x1 key=g wind=0.25
model scene palette=p unit=1 origin=0,0,0
  use=dot
  use=grass at=5,0,0
  box size=1x1x1 at=-5,0,0 key=w
";
    let dot = mesh(text, "dot");
    let grass = mesh(text, "grass");
    let scene = mesh(text, "scene");
    let n = scene.positions.len();
    assert_eq!((scene.ao.len(), scene.wind.len()), (n, n));
    for i in 0..n {
        let x = scene.positions[i][0];
        if x < -1.0 {
            assert_eq!((scene.ao[i], scene.wind[i]), (1.0, 0.0), "plain box");
        } else if x > 3.0 {
            assert_eq!(scene.ao[i], 1.0, "grass");
            assert!(grass.wind.contains(&scene.wind[i]));
        } else {
            assert_eq!(scene.wind[i], 0.0, "dot");
            assert!(dot.ao.contains(&scene.ao[i]));
        }
    }
    assert!(scene.ao.iter().any(|&a| a < 1.0));
    assert!(scene.wind.contains(&0.25));
}
