//! Grids, extruded and lathed (#21).

use meshbox::{Document, ErrorCode, Mesh};
use std::collections::HashMap;

const PALETTE: &str = "palette p\n  w #ffffff\n  r #ff0000\n  g #00ff00\n";

fn doc(text: &str) -> Document {
    let text = format!("{PALETTE}{text}");
    Document::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn error(text: &str) -> ErrorCode {
    Document::parse(&format!("{PALETTE}{text}"))
        .unwrap_err()
        .code
}

/// Every directed edge is matched by its reverse, by exact positions.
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

#[test]
fn extrude_stands_the_grid_up_facing_front() {
    let d = doc("\
grid panel 3x2 palette=p
  wr.
  .g.
model plank = grid:panel:extrude(2)
voxels shell = grid:panel:extrude(3):outline(w)
");
    let m = d.model("plank").unwrap();
    assert_eq!(m.size(), [3, 2, 2]);
    assert_eq!(m.solid_count(), 6);
    // The top row is the top level; columns run along X, the depth along Z.
    for z in 0..2 {
        assert_eq!(m.voxel(0, 1, z), Some('w'));
        assert_eq!(m.voxel(1, 1, z), Some('r'));
        assert_eq!(m.voxel(1, 0, z), Some('g'));
        assert_eq!(m.voxel(0, 0, z), None);
    }
    assert_eq!(m.origin(), [1.5, 0.0, 1.0]);
    assert_eq!(m.unit(), 1.0 / 16.0);
    // The result is a voxel model, so voxel modifiers apply.
    assert_eq!(d.model("shell").unwrap().size(), [5, 5, 4]);
}

#[test]
fn lathe_turns_each_row_into_a_ring() {
    let d = doc("\
grid profile 3x4 palette=p
  w..
  rrr
  ..r
  gg.
model pot = grid:profile:lathe(12):scale(16)
");
    let m = d.shape_model("pot").unwrap();
    // The two rows of radius 3 and the same key make one ring.
    assert_eq!(m.shape_count(), 3);
    assert_eq!(m.unit(), 1.0);
    let mesh = d.mesh("pot").unwrap();
    // Each ring's 24 side triangles and 10 a cap, but the caps the next ring covers:
    // the top of the lowest and the bottom of the highest.
    assert_eq!(mesh.stats().triangles, 3 * 24 + 4 * 10);
    // Rings of one radius and two keys touch without caps between them: closed.
    let d = doc("grid g 2x2 palette=p
  wr
  wg
model can = grid:g:lathe(8)
");
    let can = d.mesh("can").unwrap();
    assert!(closed(&can));
    assert_eq!(can.stats().triangles, 2 * 16 + 2 * 6);
    // The pivot is the axis's foot, whatever the segments.
    let d = doc("grid g 1x1 palette=p
  w
model odd = grid:g:lathe(3)
");
    assert_eq!(d.shape_model("odd").unwrap().origin(), [0.0, 0.0, 0.0]);
    // The side walls: the radius of each band of height.
    for t in mesh.indices.chunks(3) {
        let n = mesh.normals[t[0] as usize];
        if n[1].abs() > 1e-6 {
            continue;
        }
        let p = [t[0], t[1], t[2]].map(|i| mesh.positions[i as usize]);
        let y = (p[0][1] + p[1][1] + p[2][1]) / 3.0;
        let expected = match y {
            y if y < 1.0 => 2.0,
            y if y < 3.0 => 3.0,
            _ => 1.0,
        };
        for c in p {
            let r = (c[0] * c[0] + c[2] * c[2]).sqrt();
            assert!((r - expected).abs() < 1e-5, "{y}: {r} for {expected}");
        }
    }
    let b = mesh.bounds().unwrap();
    assert_eq!((b.min[1], b.max[1]), (0.0, 4.0));
    assert!((b.max[0] - 3.0).abs() < 1e-6);
    // Each ring is colored by its outermost cell: three keys.
    let mut uvs: Vec<[u32; 2]> = mesh.uvs.iter().map(|u| u.map(f32::to_bits)).collect();
    uvs.sort();
    uvs.dedup();
    assert_eq!(uvs.len(), 3);
}

#[test]
fn a_sprite_copied_from_spritebox_is_a_grid() {
    // From spritebox's README, `sprite` renamed to `grid`, rows unchanged.
    let text = "\
palette field
  .  transparent
  k  #1a1c2c
  w  #f4f4f4
  g  #38b764
  G  #a7f070
  b  #5d275d
  p  #b13e53
  P  #ef7d57
  o  #f4b41b
  y  #ffe478

palette dusk from=field   ; field's keys; these replace or add
  p  #3b5dc9
  P  #73eff7

grid coin 8x8 palette=field
  ..kkkk..
  .kooyyk.
  kooyywok
  kooyyook
  kooooook
  koooooyk
  .koooyk.
  ..kkkk..

model coin_3d = grid:coin:extrude(1)
";
    let d = Document::parse(text).unwrap();
    let coin = d.model("coin_3d").unwrap();
    assert_eq!(coin.size(), [8, 1, 8]);
    assert_eq!(coin.solid_count(), 52);
    assert_eq!(coin.voxel(5, 5, 0), Some('w'));
    // A grid is not a model.
    assert_eq!(d.model_names(), ["coin_3d"]);
}

#[test]
fn grid_errors() {
    let g = "grid g 2x1 palette=p\n  w.\n";
    for (text, code) in [
        (
            "model m = grid:nothing:extrude(1)\n".to_owned(),
            ErrorCode::UnknownName,
        ),
        (
            format!("{g}model m = grid:g:extrude(0)\n"),
            ErrorCode::InvalidArgument,
        ),
        (
            format!("{g}model m = grid:g:lathe(2)\n"),
            ErrorCode::InvalidArgument,
        ),
        (format!("{g}model m = grid:g\n"), ErrorCode::Syntax),
        (format!("{g}model m = grid:g:flip_x\n"), ErrorCode::Syntax),
        (
            format!("{g}voxels v = grid:g:extrude(1)\nmodel m = v:extrude(2)\n"),
            ErrorCode::Syntax,
        ),
        (
            format!("{g}voxels v = grid:g:lathe(8)\n"),
            ErrorCode::InvalidArgument,
        ),
        (
            format!("{g}model m = grid:g:lathe(8):hollow\n"),
            ErrorCode::InvalidArgument,
        ),
        (
            "grid g 2x1 palette=p\n  ..\nmodel m = grid:g:lathe(8)\n".to_owned(),
            ErrorCode::InvalidArgument,
        ),
        (
            "grid g 2x2 palette=p\n  w.\n".to_owned(),
            ErrorCode::SizeMismatch,
        ),
        (
            "grid g 2x1 palette=p\n  w..\n".to_owned(),
            ErrorCode::SizeMismatch,
        ),
        (
            "grid g 2x1 palette=p\n  wz\n".to_owned(),
            ErrorCode::UnknownName,
        ),
        (format!("{g}{g}"), ErrorCode::DuplicateName),
        (
            "palette q\n  w #000000\ngrid g 1x1\n  w\n".to_owned(),
            ErrorCode::Syntax,
        ),
        (
            format!("{g}model m = grid:g:extrude(300)\n"),
            ErrorCode::InvalidArgument,
        ),
    ] {
        assert_eq!(error(&text), code, "{text}");
    }
    // With one palette, `palette=` may be left out, as in spritebox.
    let d =
        Document::parse("palette p\n  w #ffffff\ngrid g 1x1\n  w\nmodel m = grid:g:extrude(1)\n")
            .unwrap();
    assert_eq!(d.model("m").unwrap().solid_count(), 1);
}
