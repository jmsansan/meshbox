//! Derived models and modifiers (#20).

use meshbox::{Document, ErrorCode, Mesh, VoxelModel};

const PALETTES: &str = "\
palette p
  w #ffffff
  r #ff0000
  g #00ff00
  c #00000000
palette q
  w #000000
  r #0000ff
  g #ffff00
";

/// An asymmetric model: no flip or turn of it gives it back.
const A: &str = "\
voxels a 3x2x2 palette=p origin=0,0,0
  level 0
    wr.
    ..g
  level 1
    w..
    ...
";

fn doc(models: &str) -> Document {
    let text = format!("{PALETTES}{models}");
    Document::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn error(models: &str) -> (ErrorCode, String) {
    let e = Document::parse(&format!("{PALETTES}{models}")).unwrap_err();
    (e.code, e.message)
}

/// The solid voxels as `([x, y, z], key)`, by `x`, then `y`, then `z`.
fn solids(m: &VoxelModel) -> Vec<([u32; 3], char)> {
    let [w, d, h] = m.size();
    let mut out = Vec::new();
    for x in 0..w {
        for y in 0..h {
            for z in 0..d {
                if let Some(k) = m.voxel(x, y, z) {
                    out.push(([x, y, z], k));
                }
            }
        }
    }
    out
}

fn bounds(mesh: &Mesh) -> ([f32; 3], [f32; 3]) {
    let b = mesh.bounds().unwrap();
    (b.min, b.max)
}

/// The triangles as sets of exact corners, with their normals, sorted.
fn triangles(mesh: &Mesh) -> Vec<[[u32; 3]; 4]> {
    let bits = |p: [f32; 3]| p.map(|v| (v + 0.0).to_bits());
    let mut out: Vec<[[u32; 3]; 4]> = mesh
        .indices
        .chunks(3)
        .map(|t| {
            let mut c = [t[0], t[1], t[2]].map(|i| bits(mesh.positions[i as usize]));
            c.sort();
            [c[0], c[1], c[2], bits(mesh.normals[t[0] as usize])]
        })
        .collect();
    out.sort();
    out
}

#[test]
fn flips_mirror_the_voxels_and_the_origin() {
    let d = doc(&format!(
        "{A}voxels fx = a:flip_x\nvoxels fy = a:flip_y\nvoxels fz = a:flip_z\n"
    ));
    let fx = d.model("fx").unwrap();
    assert_eq!(
        solids(fx),
        [
            ([0, 0, 1], 'g'),
            ([1, 0, 0], 'r'),
            ([2, 0, 0], 'w'),
            ([2, 1, 0], 'w')
        ]
    );
    assert_eq!(fx.origin(), [3.0, 0.0, 0.0]);
    assert_eq!(fx.size(), [3, 2, 2]);
    assert_eq!(
        solids(d.model("fy").unwrap()),
        [
            ([0, 0, 0], 'w'),
            ([0, 1, 0], 'w'),
            ([1, 1, 0], 'r'),
            ([2, 1, 1], 'g')
        ]
    );
    assert_eq!(d.model("fy").unwrap().origin(), [0.0, 2.0, 0.0]);
    assert_eq!(
        solids(d.model("fz").unwrap()),
        [
            ([0, 0, 1], 'w'),
            ([0, 1, 1], 'w'),
            ([1, 0, 1], 'r'),
            ([2, 0, 0], 'g')
        ]
    );
}

#[test]
fn turns_move_the_voxels_as_a_turned_part_would() {
    let d = doc(&format!("{A}voxels t = a:rotate_y(90)\n"));
    let t = d.model("t").unwrap();
    // About Y, X goes to -Z: the model is 2 wide and 3 deep.
    assert_eq!(t.size(), [2, 3, 2]);
    assert_eq!(
        solids(t),
        [
            ([0, 0, 1], 'r'),
            ([0, 0, 2], 'w'),
            ([0, 1, 2], 'w'),
            ([1, 0, 0], 'g')
        ]
    );
    assert_eq!(t.origin(), [0.0, 0.0, 3.0]);
    // Every turn covers the same space as the model used with that turn.
    for (axis, name) in ["x", "y", "z"].iter().enumerate() {
        for degrees in [90, 180, 270] {
            let mut rotate = [0; 3];
            rotate[axis] = degrees;
            let d = doc(&format!(
                "{A}voxels t = a:rotate_{name}({degrees})\n\
                 model u palette=p origin=0,0,0\n  use=a rotate={},{},{}\n",
                rotate[0], rotate[1], rotate[2]
            ));
            let (t, u) = (d.mesh("t").unwrap(), d.mesh("u").unwrap());
            assert_eq!(bounds(&t), bounds(&u), "{name} {degrees}");
            assert_eq!(d.model("t").unwrap().solid_count(), 4, "{name} {degrees}");
        }
    }
}

#[test]
fn scale_and_offset_change_the_unit_and_the_origin() {
    let d = doc(&format!(
        "{A}voxels s = a:scale(2)\nvoxels o = a:offset(1,0,-2)\nvoxels so = a:scale(2):offset(1,0,0)\n"
    ));
    let a = bounds(&d.mesh("a").unwrap());
    assert_eq!(d.model("s").unwrap().unit(), 0.125);
    assert_eq!(
        bounds(&d.mesh("s").unwrap()),
        (a.0.map(|v| v * 2.0), a.1.map(|v| v * 2.0))
    );
    assert_eq!(d.model("o").unwrap().origin(), [-1.0, 0.0, 2.0]);
    let o = bounds(&d.mesh("o").unwrap());
    assert_eq!(o.0, [a.0[0] + 0.0625, a.0[1], a.0[2] - 0.125]);
    // An offset after a scale is in the scaled units.
    assert_eq!(bounds(&d.mesh("so").unwrap()).0[0], 0.125);
    assert_eq!(solids(d.model("o").unwrap()), solids(d.model("a").unwrap()));
}

#[test]
fn recolor_and_swap_change_the_keys() {
    let d = doc(&format!(
        "{A}voxels b = a:recolor(q)\nvoxels s = a:swap(w,g)\nvoxels c = a:swap(r,c)\n"
    ));
    let b = d.model("b").unwrap();
    assert_eq!(d.palettes()[b.palette_index()].name(), "q");
    assert_eq!(solids(b), solids(d.model("a").unwrap()));
    assert_eq!(
        solids(d.model("s").unwrap()),
        [
            ([0, 0, 0], 'g'),
            ([0, 1, 0], 'g'),
            ([1, 0, 0], 'r'),
            ([2, 0, 1], 'w')
        ]
    );
    // A key swapped for a fully transparent one is empty space.
    assert_eq!(d.model("c").unwrap().solid_count(), 3);
    // Every key the model uses must be in the new palette.
    let (code, message) = error(
        "palette k\n  w #000000\nvoxels v 1x2x1 palette=p\n  level 0\n    w\n    g\nvoxels b = v:recolor(k)\n",
    );
    assert_eq!(code, ErrorCode::UnknownName, "{message}");
    assert!(message.contains("`g`"), "{message}");
    let (code, _) = error(&format!("{A}voxels s = a:swap(w,z)\n"));
    assert_eq!(code, ErrorCode::UnknownName);
}

#[test]
fn hollow_keeps_the_shell() {
    let full = "    www\n    www\n    www\n";
    let d = doc(&format!(
        "voxels cube 3x3x3 palette=p\n  level 0\n{full}  level 1\n{full}  level 2\n{full}voxels h = cube:hollow\n"
    ));
    let h = d.model("h").unwrap();
    assert_eq!(h.solid_count(), 26);
    assert_eq!(h.voxel(1, 1, 1), None);
    assert_eq!(h.voxel(1, 0, 1), Some('w'));
    // A model without inside voxels is unchanged.
    let d = doc(&format!("{A}voxels h = a:hollow\n"));
    assert_eq!(solids(d.model("h").unwrap()), solids(d.model("a").unwrap()));
}

#[test]
fn pad_and_crop_resize_the_box_and_keep_the_voxels_in_place() {
    let d = doc(&format!(
        "{A}voxels p = a:pad(2)\nvoxels c = p:crop\nvoxels e = a:swap(w,c):swap(r,c):swap(g,c)\n"
    ));
    let p = d.model("p").unwrap();
    assert_eq!(p.size(), [7, 6, 6]);
    assert_eq!(p.origin(), [2.0, 2.0, 2.0]);
    assert_eq!(p.voxel(2, 2, 2), Some('w'));
    assert_eq!(bounds(&d.mesh("p").unwrap()), bounds(&d.mesh("a").unwrap()));
    let c = d.model("c").unwrap();
    assert_eq!(c.size(), [3, 2, 2]);
    assert_eq!(solids(c), solids(d.model("a").unwrap()));
    assert_eq!(c.origin(), [0.0, 0.0, 0.0]);
    assert_eq!(d.model("e").unwrap().solid_count(), 0);
    let (code, _) = error(&format!(
        "{A}voxels e = a:swap(w,c):swap(r,c):swap(g,c):crop\n"
    ));
    assert_eq!(code, ErrorCode::InvalidArgument);
}

#[test]
fn outline_wraps_the_model_in_a_shell() {
    let d = doc("voxels dot 1x1x1 palette=p\n  level 0\n    w\nvoxels o = dot:outline(r)\n");
    let o = d.model("o").unwrap();
    assert_eq!(o.size(), [3, 3, 3]);
    assert_eq!(o.voxel(1, 1, 1), Some('w'));
    let reds: Vec<[u32; 3]> = solids(o)
        .into_iter()
        .filter(|(_, k)| *k == 'r')
        .map(|(p, _)| p)
        .collect();
    assert_eq!(
        reds,
        [
            [0, 1, 1],
            [1, 0, 1],
            [1, 1, 0],
            [1, 1, 2],
            [1, 2, 1],
            [2, 1, 1]
        ]
    );
    assert_eq!(o.origin(), [1.5, 1.0, 1.5]);
    let (code, _) =
        error("voxels dot 1x1x1 palette=p\n  level 0\n    w\nvoxels o = dot:outline(c)\n");
    assert_eq!(code, ErrorCode::InvalidArgument);
}

#[test]
fn chained_modifiers_equal_them_one_by_one() {
    let d = doc(&format!(
        "{A}model all = a:flip_x:rotate_y(90):pad(1):outline(g):swap(w,r):scale(2):offset(1,2,3)\n\
         model s1 = a:flip_x\nmodel s2 = s1:rotate_y(90)\nmodel s3 = s2:pad(1)\n\
         model s4 = s3:outline(g)\nmodel s5 = s4:swap(w,r)\nmodel s6 = s5:scale(2)\n\
         voxels s7 = s6:offset(1,2,3)\n"
    ));
    let (all, s7) = (d.model("all").unwrap(), d.model("s7").unwrap());
    assert_eq!(solids(all), solids(s7));
    assert_eq!(
        (all.size(), all.origin(), all.unit()),
        (s7.size(), s7.origin(), s7.unit())
    );
    assert_eq!(d.mesh("all").unwrap(), d.mesh("s7").unwrap());
    // Derived models keep definition order, among the voxel models.
    assert_eq!(d.model_names()[..3], ["a", "all", "s1"]);
}

#[test]
fn models_of_primitives_take_the_modifiers_of_every_model() {
    let d = doc("\
model m palette=p unit=1 origin=0,0,0
  box size=2x1x1 at=1,0,0 key=w
  wedge size=1x1x2 at=0,0,1 rotate=0,90,0 key=r
voxels dot 1x1x1 palette=p origin=0,0,0 unit=1
  level 0
    g
model n palette=p unit=1 origin=0,0,0
  use=m
  use=dot at=4,0,0
model f = n:flip_x:rotate_z(90)
model k = m:swap(w,g):recolor(q)
model kw palette=q unit=1 origin=0,0,0
  box size=2x1x1 at=1,0,0 key=g
  wedge size=1x1x2 at=0,0,1 rotate=0,90,0 key=r
model s = n:scale(2):offset(1,0,0)
");
    let f = d.mesh("f").unwrap();
    let turned = d.mesh("n").unwrap();
    assert_eq!(triangles(&f).len(), triangles(&turned).len());
    let (min, max) = bounds(&f);
    let (n_min, n_max) = bounds(&turned);
    // Flipped across X, then X goes to Y and Y to -X.
    assert_eq!(min, [-n_max[1], -n_max[0], n_min[2]]);
    assert_eq!(max, [-n_min[1], -n_min[0], n_max[2]]);
    assert_eq!(d.shape_model("f").unwrap().bounds().0, [-2.0, -5.0, 0.0]);
    // Swapped then recolored: the keys of `kw` in palette `q`.
    let k = d.shape_model("k").unwrap();
    assert_eq!(d.palettes()[k.palette_index()].name(), "q");
    assert_eq!(
        triangles(&d.mesh("k").unwrap()),
        triangles(&d.mesh("kw").unwrap())
    );
    assert_eq!(d.mesh("k").unwrap().uvs, d.mesh("kw").unwrap().uvs);
    // A scale scales the models used too; an offset is in the scaled units.
    let s = bounds(&d.mesh("s").unwrap());
    assert_eq!(s.0, [n_min[0] * 2.0 + 2.0, n_min[1] * 2.0, n_min[2] * 2.0]);
    assert_eq!(s.1, [n_max[0] * 2.0 + 2.0, n_max[1] * 2.0, n_max[2] * 2.0]);
}

#[test]
fn flipped_primitives_keep_their_faces_outward() {
    let d = doc("\
model m palette=p unit=1 origin=0,0,0
  box size=2x3x1 at=1,0,0 key=w
model f = m:flip_z
");
    let f = d.mesh("f").unwrap();
    assert_eq!(bounds(&f), ([1.0, 0.0, -3.0], [3.0, 1.0, 0.0]));
    for t in f.indices.chunks(3) {
        let p = [t[0], t[1], t[2]].map(|i| f.positions[i as usize]);
        let n = f.normals[t[0] as usize];
        let e1 = [0, 1, 2].map(|i| p[1][i] - p[0][i]);
        let e2 = [0, 1, 2].map(|i| p[2][i] - p[0][i]);
        let cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        assert!(cross.iter().zip(n).map(|(a, b)| a * b).sum::<f32>() > 0.0);
        let c = [0, 1, 2].map(|i| (p[0][i] + p[1][i] + p[2][i]) / 3.0);
        let away = (c[0] - 2.0) * n[0] + (c[1] - 0.5) * n[1] + (c[2] + 1.5) * n[2];
        assert!(away > 0.0);
    }
}

#[test]
fn errors_name_the_modifier_and_cycles_are_found() {
    let shape = "model m palette=p unit=1\n  box size=1x1x1 key=w\n";
    for (text, code) in [
        (
            format!("{shape}model h = m:hollow\n"),
            ErrorCode::InvalidArgument,
        ),
        (
            format!("{shape}voxels v = m:flip_x\n"),
            ErrorCode::InvalidArgument,
        ),
        (
            format!("{A}voxels x = y:flip_x\nvoxels y = x:crop\n"),
            ErrorCode::Cycle,
        ),
        (
            "model x = y:flip_x\nmodel y palette=p\n  use=x\n".to_owned(),
            ErrorCode::Cycle,
        ),
        (
            format!("{A}voxels b = nothing:flip_x\n"),
            ErrorCode::UnknownName,
        ),
        (
            format!("{A}voxels b = a:recolor(nothing)\n"),
            ErrorCode::UnknownName,
        ),
        (format!("{A}voxels b = a:spin\n"), ErrorCode::Syntax),
        (
            format!("{A}voxels b = a:rotate_y(45)\n"),
            ErrorCode::InvalidArgument,
        ),
        (
            format!("{A}voxels b = a:scale(0)\n"),
            ErrorCode::InvalidArgument,
        ),
        (format!("{A}voxels b = a:flip_x(1)\n"), ErrorCode::Syntax),
        (
            format!("{A}voxels b = a:pad(0)\n"),
            ErrorCode::InvalidArgument,
        ),
        (
            format!("{A}voxels b = a:pad(300)\n"),
            ErrorCode::LimitExceeded,
        ),
        (
            format!("{A}voxels b = a:swap(w,w)\n"),
            ErrorCode::InvalidArgument,
        ),
        (format!("{A}voxels b = a:\n"), ErrorCode::Syntax),
        (format!("{A}voxels b = a extra\n"), ErrorCode::Syntax),
        (
            format!("{A}voxels a = a:flip_x\n"),
            ErrorCode::DuplicateName,
        ),
        (
            format!("{A}voxels b = a:scale(1024):scale(1024)\n"),
            ErrorCode::InvalidArgument,
        ),
    ] {
        let (got, message) = error(&text);
        assert_eq!(got, code, "{text}: {message}");
    }
    // A chain longer than the nesting limit is refused.
    let mut text = A.to_owned();
    let mut last = "a".to_owned();
    for i in 0..40 {
        text.push_str(&format!("voxels d{i} = {last}:flip_x\n"));
        last = format!("d{i}");
    }
    assert_eq!(error(&text).0, ErrorCode::LimitExceeded);
    // A key `:` is a key, inside the parentheses.
    let d = doc(
        "palette k\n  : #ffffff\n  w #000000\nvoxels v 1x1x1 palette=k\n  level 0\n    :\nvoxels s = v:swap(:,w)\n",
    );
    assert_eq!(d.model("s").unwrap().voxel(0, 0, 0), Some('w'));
}

#[test]
fn review_of_47_budgets_origins_and_positions() {
    // A model refused leaves the voxel budget as it was, and a crop needs room only
    // for what it makes.
    let limits = meshbox::Limits {
        max_voxels: 3,
        ..meshbox::Limits::default()
    };
    let text = format!(
        "{PALETTES}voxels a 2x1x1 palette=p\n  level 0\n    w.\nvoxels b = a:pad(1)\nvoxels c = a:crop\n"
    );
    let errors = meshbox::check_with(&text, &limits);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, ErrorCode::LimitExceeded);
    assert_eq!(errors[0].position.unwrap().line, 13);
    // A turn that moves the origin past its bound is refused as an offset is.
    let (code, _) = error(
        "voxels v 1x1x1 palette=p origin=-65536,0,0\n  level 0\n    w\nvoxels f = v:flip_x\n",
    );
    assert_eq!(code, ErrorCode::InvalidArgument);
    // A malformed number is reported where it is written.
    let e = Document::parse(&format!(
        "{PALETTES}{A}voxels b = a:flip_x:offset(1,bad,3)\n"
    ))
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Syntax);
    let column = e.position.unwrap().column;
    assert_eq!(column, "voxels b = a:flip_x:offset(1,".len() + 1);
    // A model of primitives recolors into a palette of the keys its faces use.
    let d = doc(
        "palette only\n  b #123456\nmodel m palette=p\n  box size=1x1x1 key=z top=g bottom=g sides=g\nmodel n = m:recolor(q)\n",
    );
    assert_eq!(
        d.palettes()[d.shape_model("n").unwrap().palette_index()].name(),
        "q"
    );
}
