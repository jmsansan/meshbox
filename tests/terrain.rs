//! Heightmap terrain (#24).

use meshbox::{Document, ErrorCode, Mesh, PreviewOptions, TerrainStyle};

const PALETTE: &str =
    "palette p\n  g #00ff00\n  r #ff0000\n  b #0000ff\n  w #4060ff80\n  . transparent\n";

fn doc(text: &str) -> Document {
    let text = format!("{PALETTE}{text}");
    Document::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn error(text: &str) -> meshbox::Error {
    Document::parse(&format!("{PALETTE}{text}")).unwrap_err()
}

/// A 2×2 terrain whose center corner is one step up.
fn hill(style: &str, extra: &str) -> Mesh {
    let text = format!(
        "terrain t 2x2 cell=2 step=1 palette=p key=g style={style}{extra}\n  heights\n    000\n    010\n    000\n"
    );
    doc(&text).mesh("t").unwrap()
}

fn triangles(mesh: &Mesh) -> Vec<[[f32; 3]; 3]> {
    mesh.indices
        .chunks(3)
        .map(|t| [0, 1, 2].map(|i| mesh.positions[t[i] as usize]))
        .collect()
}

fn face_normal(t: [[f32; 3]; 3]) -> [f32; 3] {
    let u = [0, 1, 2].map(|i| t[1][i] - t[0][i]);
    let v = [0, 1, 2].map(|i| t[2][i] - t[0][i]);
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    n.map(|c| c / l)
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
}

#[test]
fn a_terrain_reads_its_heights_and_keys() {
    let d = doc("\
terrain meadow 3x2 cell=0.5 step=0.25 palette=p
  heights
    0123
    49az
    0000
  paint
    grb
    bgg
");
    let t = d.terrain("meadow").unwrap();
    assert_eq!(t.size(), [3, 2]);
    assert_eq!(t.cell(), 0.5);
    assert_eq!(t.style(), TerrainStyle::Smooth);
    assert_eq!(t.skirt(), None);
    assert_eq!(t.origin(), [1.5, 0.0, 1.0]);
    assert_eq!(t.height(3, 0), Some(0.75));
    assert_eq!(t.height(0, 1), Some(1.0));
    assert_eq!(t.height(2, 1), Some(2.5));
    assert_eq!(t.height(3, 1), Some(35.0 * 0.25));
    assert_eq!(t.height(4, 0), None);
    assert_eq!(t.height(0, 3), None);
    assert_eq!(t.key(1, 0), Some('r'));
    assert_eq!(t.key(0, 1), Some('b'));
    assert_eq!(t.key(3, 0), None);
    // Terrains are models: they share the names, the export and the preview.
    assert_eq!(d.model_names(), ["meadow"]);
    let glb = d.glb("meadow").unwrap();
    assert_eq!(&glb[..4], b"glTF");
    assert!(d.preview(&PreviewOptions::default()).is_ok());
}

#[test]
fn smooth_terrain_shares_corners_and_averages_slopes() {
    let mesh = hill("smooth", "");
    assert_eq!(mesh.stats().triangles, 8);
    // One key: the nine corners are welded.
    assert_eq!(mesh.stats().vertices, 9);
    let b = mesh.bounds().unwrap();
    assert_eq!((b.min, b.max), ([-2.0, 0.0, -2.0], [2.0, 1.0, 2.0]));
    let normal_at = |p: [f32; 3]| {
        let i = mesh.positions.iter().position(|&q| q == p).unwrap();
        mesh.normals[i]
    };
    // The top is level on both axes; the middle of an edge leans away from it.
    assert_eq!(normal_at([0.0, 1.0, 0.0]), [0.0, 1.0, 0.0]);
    let n = normal_at([-2.0, 0.0, 0.0]);
    assert!(
        close(n, [-1.0 / 5f32.sqrt(), 2.0 / 5f32.sqrt(), 0.0]),
        "{n:?}"
    );
    assert!(close(
        normal_at([0.0, 0.0, 2.0]),
        [0.0, 2.0 / 5f32.sqrt(), 1.0 / 5f32.sqrt()]
    ));
    // Each cell takes its shorter diagonal, which keeps the top corner in one triangle
    // a cell: four triangles touch it.
    let top = triangles(&mesh)
        .iter()
        .filter(|t| t.contains(&[0.0, 1.0, 0.0]))
        .count();
    assert_eq!(top, 4);
    // Every triangle faces up.
    for t in triangles(&mesh) {
        assert!(face_normal(t)[1] > 0.0, "{t:?}");
    }
}

#[test]
fn flat_terrain_gives_each_triangle_its_own_normal() {
    let mesh = hill("flat", "");
    assert_eq!(mesh.stats().triangles, 8);
    for t in mesh.indices.chunks(3) {
        let corners = [0, 1, 2].map(|i| mesh.positions[t[i] as usize]);
        let n = face_normal(corners);
        assert!(n[1] > 0.0);
        for &i in t {
            assert!(close(mesh.normals[i as usize], n), "{n:?}");
        }
    }
    // A cell's two triangles slope differently: its corners are not welded across.
    assert!(mesh.stats().vertices > 9);
}

#[test]
fn terraced_terrain_has_flat_tops_and_walls_where_cells_differ() {
    let text = "terrain t 2x2 cell=2 step=1 palette=p style=terraced\n  heights\n    000\n    001\n    000\n  paint\n    gr\n    gb\n";
    let mesh = doc(text).mesh("t").unwrap();
    // Four tops of two triangles, and one wall of two between each pair of cells of
    // different heights: the right column is one step up.
    assert_eq!(mesh.stats().triangles, 12);
    let tris = triangles(&mesh);
    let walls: Vec<_> = tris
        .iter()
        .filter(|t| face_normal(**t)[1].abs() < 1e-6)
        .collect();
    assert_eq!(walls.len(), 4);
    for w in walls {
        // At x = 0 in meters, from 0 to 1, facing the lower cells at -X.
        assert!(w.iter().all(|c| c[0] == 0.0 && (0.0..=1.0).contains(&c[1])));
        assert!(close(face_normal(*w), [-1.0, 0.0, 0.0]));
    }
    for t in tris.iter().filter(|t| face_normal(**t)[1] > 0.5) {
        let y = t[0][1];
        assert!(t.iter().all(|c| c[1] == y), "a top is flat");
        let right = t.iter().all(|c| c[0] >= 0.0);
        assert_eq!(y, if right { 1.0 } else { 0.0 });
    }
    // The normals of a terraced terrain are exact.
    for n in &mesh.normals {
        assert!([[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]].contains(n), "{n:?}");
    }
}

#[test]
fn a_skirt_closes_the_sides_down_to_below_the_lowest_ground() {
    for style in ["smooth", "flat", "terraced"] {
        let mesh = hill(style, " skirt=0.5");
        let tris = triangles(&mesh);
        let walls: Vec<_> = tris
            .iter()
            .filter(|t| face_normal(**t)[1].abs() < 1e-6)
            .collect();
        // Two triangles under each of the eight edges of the grid's cells.
        assert_eq!(walls.len(), 16, "{style}");
        let b = mesh.bounds().unwrap();
        // Every terraced cell has the top corner, so its lowest ground is 1.
        let floor = if style == "terraced" { 0.5 } else { -0.5 };
        assert_eq!(b.min[1], floor, "{style}");
        for w in walls {
            let n = face_normal(*w);
            // Each wall faces out, at the edge it hangs from.
            let at = (0..3).find(|&i| n[i].abs() > 0.5).unwrap();
            assert_eq!(n[at].signum() * 2.0, w[0][at], "{style} {w:?}");
        }
    }
}

#[test]
fn translucent_cells_come_after_opaque_ones() {
    let d = doc("terrain t 2x1 palette=p\n  paint\n    wg\n");
    let mesh = d.mesh("t").unwrap();
    assert_eq!(mesh.opaque_indices().len(), 6);
    assert_eq!(mesh.translucent_indices().len(), 6);
}

#[test]
fn the_top_view_shows_the_paint_cell_by_cell() {
    let d = doc("terrain t 3x2 palette=p\n  paint\n    grb\n    bgr\n");
    let scale = 8;
    let image = d.preview(&PreviewOptions { scale, grid: false }).unwrap();
    // The label, then the views: the front is 3 cells wide, the right 2, both flat.
    let top = 8 + 7 + 4;
    let left = 8 + 3 * scale + 8 + 2 * scale + 8;
    let rows = ["grb", "bgr"];
    for (z, row) in rows.iter().enumerate() {
        for (x, key) in row.chars().enumerate() {
            let c = image
                .pixel(
                    left + x as u32 * scale + scale / 2,
                    top + z as u32 * scale + scale / 2,
                )
                .unwrap();
            let channel = match key {
                'r' => c.r,
                'g' => c.g,
                _ => c.b,
            };
            assert!(channel > 0, "cell {x},{z}: {c:?}");
            assert_eq!(
                [c.r, c.g, c.b].iter().filter(|&&v| v > 0).count(),
                1,
                "cell {x},{z} is one key: {c:?}"
            );
        }
    }
}

#[test]
fn terrains_mesh_the_same_bytes_every_time() {
    let text = "terrain t 4x3 cell=0.75 step=0.3 palette=p style=smooth skirt=1\n  heights\n    01210\n    12321\n    02420\n    00100\n  paint\n    ggrg\n    gbbg\n    wggg\n";
    let mesh = doc(text).mesh("t").unwrap();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in mesh.to_bytes() {
        hash = (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    assert_eq!(hash, 0x5026_f610_4413_30a6, "{hash:#x}");
}

#[test]
fn errors_name_their_place() {
    let at = |text: &str| {
        let e = error(text);
        let p = e.position.unwrap();
        (e.code, p.line - 6, p.column)
    };
    // A heights grid is one corner wider and deeper than the cells.
    assert_eq!(
        at("terrain t 2x2 palette=p key=g\n  heights\n    00\n    000\n    000\n"),
        (ErrorCode::SizeMismatch, 3, 7)
    );
    assert_eq!(
        at("terrain t 2x2 palette=p key=g\n  heights\n    000\n    0000\n    000\n"),
        (ErrorCode::SizeMismatch, 4, 8)
    );
    assert_eq!(
        at("terrain t 2x2 palette=p key=g\n  heights\n    000\n    000\n"),
        (ErrorCode::SizeMismatch, 2, 3)
    );
    assert_eq!(
        at("terrain t 2x1 palette=p key=g\n  heights\n    000\n    0A0\n"),
        (ErrorCode::InvalidArgument, 4, 6)
    );
    assert_eq!(
        at("terrain t 2x1 palette=p\n  paint\n    gx\n"),
        (ErrorCode::UnknownName, 3, 6)
    );
    assert_eq!(
        at("terrain t 2x1 palette=p\n  paint\n    g.\n"),
        (ErrorCode::InvalidArgument, 3, 6)
    );
    assert_eq!(
        at("terrain t 2x1 palette=p\n  paint\n    g\n"),
        (ErrorCode::SizeMismatch, 3, 6)
    );
    assert_eq!(at("terrain t 2x1 palette=p\n"), (ErrorCode::Syntax, 1, 9));
    assert_eq!(
        at("terrain t 2x1 palette=p key=g style=round\n"),
        (ErrorCode::InvalidArgument, 1, 37)
    );
    assert_eq!(
        at("terrain t 2x1 palette=p key=g\n  hills\n"),
        (ErrorCode::Syntax, 2, 3)
    );
    assert_eq!(
        at(
            "terrain t 2x1 palette=p key=g\n  heights\n    000\n    000\n  heights\n    000\n    000\n"
        ),
        (ErrorCode::DuplicateName, 5, 3)
    );
    assert_eq!(
        at("terrain t 2x1 palette=q key=g\n"),
        (ErrorCode::UnknownName, 1, 23)
    );
    assert_eq!(
        at("terrain t 0x1 palette=p key=g\n"),
        (ErrorCode::InvalidArgument, 1, 11)
    );
    assert_eq!(
        at("terrain t 2x1 palette=p key=g cell=0\n"),
        (ErrorCode::InvalidArgument, 1, 36)
    );
    // Terrains and models share names, and no model is built on a terrain.
    assert_eq!(
        at("terrain t 2x1 palette=p key=g\nvoxels t 1x1x1 palette=p\n  level 0\n    g\n"),
        (ErrorCode::DuplicateName, 2, 8)
    );
    let e = error("terrain t 2x1 palette=p key=g\nmodel m palette=p\n  use=t\n");
    assert_eq!(e.code, ErrorCode::UnknownName);
    assert!(e.message.contains("is a terrain"), "{}", e.message);
    let e = error("terrain t 2x1 palette=p key=g\nmodel m = t:flip_x\n");
    assert_eq!(e.code, ErrorCode::UnknownName);
    assert!(e.message.contains("is a terrain"), "{}", e.message);
}

#[test]
fn terrains_count_toward_the_limits() {
    let text = format!("{PALETTE}terrain t 8x8 palette=p key=g\n");
    let limits = meshbox::Limits {
        max_voxels: 80,
        ..meshbox::Limits::default()
    };
    // 9 × 9 corners.
    assert_eq!(
        Document::parse_with(&text, &limits).unwrap_err().code,
        ErrorCode::LimitExceeded
    );
    let limits = meshbox::Limits {
        max_triangles: 127,
        ..meshbox::Limits::default()
    };
    let d = Document::parse_with(&text, &limits).unwrap();
    assert_eq!(
        d.mesh_with("t", &limits).unwrap_err().code,
        ErrorCode::LimitExceeded
    );
    let limits = meshbox::Limits {
        max_triangles: 128,
        ..meshbox::Limits::default()
    };
    assert!(d.mesh_with("t", &limits).is_ok());
}

#[test]
fn each_cell_takes_its_shorter_diagonal_in_exact_heights() {
    // Heights whose differences tie in decimals but not in `f32`.
    for rows in [["04", "13"], ["13", "04"], ["40", "31"], ["00", "00"]] {
        let text = format!(
            "terrain t 1x1 step=0.1 palette=p key=g style=flat\n  heights\n    {}\n    {}\n",
            rows[0], rows[1]
        );
        let mesh = doc(&text).mesh("t").unwrap();
        let tris = triangles(&mesh);
        assert_eq!(tris.len(), 2);
        let shared: Vec<[f32; 3]> = tris[0]
            .iter()
            .copied()
            .filter(|c| tris[1].contains(c))
            .collect();
        assert_eq!(shared.len(), 2);
        let other: Vec<[f32; 3]> = tris
            .iter()
            .flatten()
            .copied()
            .filter(|c| !shared.contains(c))
            .collect();
        let length = |a: [f32; 3], b: [f32; 3]| -> f64 {
            (0..3)
                .map(|i| (f64::from(a[i]) - f64::from(b[i])).powi(2))
                .sum()
        };
        let (taken, left) = (length(shared[0], shared[1]), length(other[0], other[1]));
        assert!(taken <= left, "{rows:?}: {taken} > {left}");
        if taken == left {
            // A tie takes the back left to front right diagonal.
            assert!(shared.iter().any(|c| c[0] < 0.0 && c[2] < 0.0), "{rows:?}");
        }
    }
}

#[test]
fn the_triangle_limit_counts_exactly_what_is_meshed() {
    // A skirt too shallow to show at this height has no area: its walls are left out,
    // and do not count.
    let text = format!(
        "{PALETTE}terrain t 1x1 step=1024 skirt=1/65536 palette=p key=g\n  heights\n    zz\n    zz\n"
    );
    let limits = meshbox::Limits {
        max_triangles: 2,
        ..meshbox::Limits::default()
    };
    let d = Document::parse_with(&text, &limits).unwrap();
    assert_eq!(d.mesh_with("t", &limits).unwrap().stats().triangles, 2);
    assert!(d.preview_with(&PreviewOptions::default(), &limits).is_ok());
}
