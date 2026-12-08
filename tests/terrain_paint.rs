//! Terrain painting: rules, paths, water and dithered borders (#26).

use meshbox::{Document, ErrorCode, PreviewOptions, png};

const PALETTE: &str =
    "palette p\n  g #00ff00\n  r #ff0000\n  d #804020\n  s #c0b080\n  w #2060c0a0\n";

fn doc(text: &str) -> Document {
    let text = format!("{PALETTE}{text}");
    Document::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn keys(d: &Document, name: &str) -> Vec<String> {
    let t = d.terrain(name).unwrap();
    let [w, depth] = t.size();
    (0..depth)
        .map(|z| (0..w).map(|x| t.key(x, z).unwrap()).collect())
        .collect()
}

#[test]
fn rules_paint_by_slope_and_height_after_the_grid() {
    // A ramp rising one meter a cell from the left (45 degrees), flat on the right.
    let d = doc("\
terrain t 4x2 step=1 palette=p
  heights
    01233
    01233
    01233
  paint
    gggr
    gggr
  rule key=d slope>40
  rule key=s height>2.75 slope<10
");
    // The ramp's cells are steep; the flat top is high; the grid's `r` is painted
    // over by the second rule.
    assert_eq!(keys(&d, "t"), ["ddds", "ddds"]);
    let d = doc(
        "terrain t 4x1 step=1 palette=p\n  heights\n    01233\n    01233\n  paint\n    gggg\n  rule key=d slope>46\n  rule key=r height<0.5\n",
    );
    // A 45 degree slope is not steeper than 46; the first cell's mean height is 0.5.
    assert_eq!(keys(&d, "t"), ["gggg"]);
}

#[test]
fn a_path_paints_the_cells_near_its_line() {
    let d = doc(
        "terrain t 7x5 palette=p key=g\n  path key=s width=1 points=0,2 6,2\n  path key=r width=2 points=3,0 3,0\n",
    );
    assert_eq!(
        keys(&d, "t"),
        ["ggrrrgg", "gggrggg", "sssssss", "ggggggg", "ggggggg"].map(String::from)
    );
    // A diagonal of width 1 joins its cells by their corners.
    let d = doc("terrain t 4x4 palette=p key=g\n  path key=s points=0,0 3,3\n");
    assert_eq!(keys(&d, "t"), ["sggg", "gsgg", "ggsg", "gggs"]);
}

#[test]
fn water_covers_the_cells_below_its_level_with_its_own_material() {
    let d = doc("\
terrain t 3x2 step=1 palette=p key=g
  heights
    2222
    2002
    2222
  water level=1 key=w
");
    let t = d.terrain("t").unwrap();
    assert_eq!(t.water(), Some((1.0, 'w')));
    let under: Vec<bool> = (0..2)
        .flat_map(|z| (0..3).map(move |x| (x, z)))
        .map(|(x, z)| t.is_under_water(x, z))
        .collect();
    // Every cell has a corner at 0 but for none: all six are under water.
    assert_eq!(under, [true; 6]);
    let mesh = d.mesh("t").unwrap();
    assert_eq!(mesh.water_indices().len(), 6 * 6);
    assert!(mesh.translucent_indices().is_empty());
    for &i in mesh.water_indices() {
        assert_eq!(mesh.positions[i as usize][1], 1.0);
        assert_eq!(mesh.normals[i as usize], [0.0, 1.0, 0.0]);
    }
    let glb = String::from_utf8_lossy(&d.glb("t").unwrap()).into_owned();
    assert!(glb.contains("\"name\":\"water\""), "{glb}");
    // Only the cells with a corner below the level.
    let d = doc(
        "terrain t 3x1 step=1 palette=p key=g\n  heights\n    0222\n    0222\n  water level=1 key=w\n",
    );
    let t = d.terrain("t").unwrap();
    assert!(t.is_under_water(0, 0) && !t.is_under_water(1, 0) && !t.is_under_water(2, 0));
    assert_eq!(d.mesh("t").unwrap().water_indices().len(), 6);
}

#[test]
fn dithered_borders_split_the_cells_that_meet_another_key() {
    let count = |text: &str| {
        let d = doc(text);
        let mesh = d.mesh("t").unwrap();
        let red = d.palette_texture().unwrap().unwrap().uv("p", 'r').unwrap();
        let tris = mesh.indices.len() / 3;
        let reds = mesh
            .indices
            .chunks(3)
            .filter(|t| mesh.uvs[t[0] as usize] == red)
            .count();
        (tris, reds)
    };
    // Without `borders`, two triangles a cell.
    assert_eq!(count("terrain t 2x1 palette=p\n  paint\n    gr\n"), (4, 2));
    // Bayer 2: each cell four sub-quads; at the border, each cell takes the other key
    // in one of its two, and none further in.
    assert_eq!(
        count("terrain t 2x1 palette=p\n  paint\n    gr\n  borders dither=bayer2\n"),
        (16, 2 * (1 + 3))
    );
    // Bayer 4: sixteen a cell; cells away from a border stay whole.
    let (tris, _) = count("terrain t 3x1 palette=p\n  paint\n    ggr\n  borders dither=bayer4\n");
    assert_eq!(tris, 2 + 2 * 16 * 2);
    // Dithered cells keep the shape of their neighbors' edges: the mesh stays closed
    // at every shared corner, smooth or flat.
    for style in ["smooth", "flat", "terraced"] {
        let text = format!(
            "terrain t 3x3 style={style} step=0.3 palette=p\n  heights\n    0123\n    1234\n    0312\n    2101\n  paint\n    ggr\n    grr\n    ggg\n  borders dither=bayer4\n"
        );
        let mesh = doc(&text).mesh("t").unwrap();
        let b = mesh.bounds().unwrap();
        assert!(b.min[1] >= 0.0 && b.max[1] <= 1.2, "{style}");
    }
}

#[test]
fn the_top_view_shows_the_path_the_pond_and_the_borders() {
    let text = "\
terrain meadow 16x16 palette=p key=g
  noise cell=8 octaves=2 seed=5 range=0..2
  lower at=11,11 radius=4 by=2
  rule key=d slope>30
  path key=s width=2 points=1,14 6,8 14,2
  water level=0.4 key=w
  borders dither=bayer4
";
    let d = doc(text);
    let preview = d
        .preview(&PreviewOptions {
            scale: 4,
            grid: false,
            pivots: false,
            frame_step: None,
        })
        .unwrap();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in png::encode(&preview) {
        hash = (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    assert_eq!(hash, 0xbbcf_16cc_1cf6_fd67, "{hash:#x}");
}

#[test]
fn painting_errors_name_their_place() {
    let at = |text: &str| {
        let e = Document::parse(&format!("{PALETTE}{text}")).unwrap_err();
        let p = e.position.unwrap();
        (e.code, p.line - 6, p.column)
    };
    let t = "terrain t 4x4 palette=p key=g\n";
    assert_eq!(
        at(&format!("{t}  rule key=d\n")),
        (ErrorCode::Syntax, 2, 13)
    );
    assert_eq!(
        at(&format!("{t}  rule slope>30\n")),
        (ErrorCode::Syntax, 2, 16)
    );
    assert_eq!(
        at(&format!("{t}  rule key=d slope>90\n")),
        (ErrorCode::InvalidArgument, 2, 20)
    );
    assert_eq!(
        at(&format!("{t}  rule key=d steep>3\n")),
        (ErrorCode::Syntax, 2, 14)
    );
    assert_eq!(
        at(&format!("{t}  rule key=x height>1\n")),
        (ErrorCode::UnknownName, 2, 12)
    );
    assert_eq!(
        at(&format!("{t}  path key=s points=1,1 2\n")),
        (ErrorCode::Syntax, 2, 25)
    );
    assert_eq!(
        at(&format!("{t}  path key=s width=0 points=1,1\n")),
        (ErrorCode::InvalidArgument, 2, 20)
    );
    assert_eq!(
        at(&format!("{t}  water level=1\n")),
        (ErrorCode::Syntax, 2, 16)
    );
    assert_eq!(
        at(&format!(
            "{t}  water level=1 key=w\n  water level=2 key=w\n"
        )),
        (ErrorCode::DuplicateName, 3, 3)
    );
    assert_eq!(
        at(&format!("{t}  borders dither=bayer8\n")),
        (ErrorCode::Syntax, 2, 11)
    );
}

#[test]
fn review_of_26_order_surface_falloff_and_bounds() {
    // Paths come after every rule, wherever the rule is written.
    let d = doc("terrain t 3x1 palette=p key=g\n  path key=s points=1,0\n  rule key=d height<1\n");
    assert_eq!(keys(&d, "t"), ["dsd"]);
    // A cell whose center is exactly half a width from a path's line is on it.
    let d = doc("terrain t 13x10 palette=p key=g\n  path key=s width=2 points=0,0 12,9\n");
    let t = d.terrain("t").unwrap();
    for z in 0..10u32 {
        for x in 0..13u32 {
            // Distance from the center to the line 3z = ... through (0.5,0.5), (12.5,9.5).
            let (cx, cz) = (x as f64, z as f64);
            let cross = (cx * 9.0 - cz * 12.0).abs();
            let on = cross <= 15.0;
            assert_eq!(t.key(x, z) == Some('s'), on, "{x},{z}");
        }
    }
    // A dithered cell keeps the surface of its two triangles: one high corner, split
    // along the other diagonal, leaves the cell's center on the ground at 0.
    for n in [2, 4] {
        let text = format!(
            "terrain t 2x1 step=1 style=flat palette=p\n  heights\n    400\n    000\n  paint\n    gr\n  borders dither=bayer{n}\n"
        );
        let mesh = doc(&text).mesh("t").unwrap();
        let center = mesh
            .positions
            .iter()
            .find(|p| p[0] == -0.5 && p[2] == 0.0)
            .unwrap();
        assert_eq!(center[1], 0.0, "bayer{n}");
    }
    // Fewer squares take the other key further from the border, never more.
    let d = doc("terrain t 2x1 palette=p\n  paint\n    gr\n  borders dither=bayer4\n");
    let mesh = d.mesh("t").unwrap();
    let red = d.palette_texture().unwrap().unwrap().uv("p", 'r').unwrap();
    let mut by_column = [0usize; 4];
    for t in mesh.indices.chunks(3) {
        let p: Vec<[f32; 3]> = t.iter().map(|&i| mesh.positions[i as usize]).collect();
        let x = (p[0][0] + p[1][0] + p[2][0]) / 3.0;
        if x < 0.0 && mesh.uvs[t[0] as usize] == red {
            // The green cell's columns, from the border at x = 0 inward.
            by_column[((-x) * 4.0) as usize] += 1;
        }
    }
    // Two triangles a square: 2, 1, 1 and 0 squares.
    assert_eq!(by_column, [4, 2, 2, 0]);
    // Water above the ground is inside the preview.
    let d = doc("terrain t 1x1 palette=p key=g\n  water level=10 key=w\n");
    let t = d.terrain("t").unwrap();
    assert!(t.is_under_water(0, 0));
    let image = d
        .preview(&PreviewOptions {
            scale: 4,
            grid: false,
            pivots: false,
            frame_step: None,
        })
        .unwrap();
    // The front view is as tall as the water is high: 10 cells at 4 pixels.
    assert!(image.height() > 40, "{}", image.height());
}

#[test]
fn dithered_cells_keep_their_corners_exactly() {
    // A corner far smaller than its neighbors stays itself in a dithered cell.
    let d = doc(
        "terrain t 2x1 palette=p\n  set at=0,0 to=1\n  set at=1,0 to=0.0000000001\n  paint\n    gr\n  borders dither=bayer4\n",
    );
    let mesh = d.mesh("t").unwrap();
    let corner = mesh
        .positions
        .iter()
        .filter(|p| p[0] == 0.0 && p[2] == -0.5)
        .map(|p| p[1])
        .collect::<Vec<_>>();
    assert!(!corner.is_empty());
    assert!(corner.iter().all(|&y| y == 0.000_000_000_1), "{corner:?}");
}
