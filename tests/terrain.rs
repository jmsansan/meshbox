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
    let image = d
        .preview(&PreviewOptions {
            scale,
            grid: false,
            pivots: false,
            frame_step: None,
        })
        .unwrap();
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
    assert_eq!(hash, 0xf87c_95cc_29ee_0fa6, "{hash:#x}");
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
        max_terrain_vertices: 80,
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

/// Each triangle of a mesh as its corners' bytes: position, normal and UV.
fn triangle_bytes(mesh: &meshbox::Mesh) -> Vec<Vec<u32>> {
    let mut out: Vec<Vec<u32>> = mesh
        .indices
        .chunks(3)
        .map(|t| {
            t.iter()
                .flat_map(|&i| {
                    let i = i as usize;
                    let p = mesh.positions[i].map(f32::to_bits);
                    let n = mesh.normals[i].map(f32::to_bits);
                    let uv = mesh.uvs[i].map(f32::to_bits);
                    p.into_iter().chain(n).chain(uv).collect::<Vec<_>>()
                })
                .collect()
        })
        .collect();
    out.sort();
    out
}

const CHUNKED: &str = "\
palette q
  g #4f8a3a
  d #806040
  w #2060c080
terrain field 21x13 cell=1.5 chunk=8 palette=q key=g
  noise cell=6 octaves=3 seed=9 range=0..4
  rule key=d slope>30
  path key=d width=2 points=0,6 20,6
";

#[test]
fn chunks_share_their_edges_exactly() {
    let d = Document::parse(CHUNKED).unwrap();
    let export = d.export().unwrap();
    let chunks = export.chunks("field");
    // 21 × 13 cells in chunks of 8: 3 × 2.
    let names: Vec<&str> = chunks.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "field_c0_c0",
            "field_c1_c0",
            "field_c2_c0",
            "field_c0_c1",
            "field_c1_c1",
            "field_c2_c1"
        ]
    );
    // Smooth: every vertex on the line between two neighbors is in both, with the
    // same position and normal, bit for bit.
    let edge = |p: [f32; 3]| {
        // Grid X and Z of the point, in cells from the back left corner.
        let (x, z) = (p[0] / 1.5 + 10.5, p[2] / 1.5 + 6.5);
        (x, z)
    };
    let mut shared = 0;
    for (a, b, along_x) in [
        (0, 1, true),
        (1, 2, true),
        (3, 4, true),
        (4, 5, true),
        (0, 3, false),
        (1, 4, false),
        (2, 5, false),
    ] {
        let boundary = if along_x {
            8.0 * ((a % 3) + 1) as f32
        } else {
            8.0
        };
        let on = |m: &meshbox::Mesh| -> Vec<[u32; 6]> {
            let mut v: Vec<[u32; 6]> = m
                .positions
                .iter()
                .zip(&m.normals)
                .filter(|(p, _)| {
                    let (x, z) = edge(**p);
                    if along_x {
                        x == boundary
                    } else {
                        z == boundary
                    }
                })
                .map(|(p, n)| {
                    let (p, n) = (p.map(f32::to_bits), n.map(f32::to_bits));
                    [p[0], p[1], p[2], n[0], n[1], n[2]]
                })
                .collect();
            v.sort();
            v.dedup();
            v
        };
        let (ea, eb) = (on(chunks[a].1), on(chunks[b].1));
        assert!(!ea.is_empty());
        assert_eq!(ea, eb, "{a} and {b}");
        shared += ea.len();
    }
    // The corners on each line: 9 down a back chunk's side, 6 down a front one's, and
    // 9, 9 and 6 across.
    assert_eq!(shared, 2 * (9 + 6) + 9 + 9 + 6);
    // Together the chunks are the whole mesh, triangle for triangle.
    let mut all: Vec<Vec<u32>> = chunks.iter().flat_map(|(_, m)| triangle_bytes(m)).collect();
    all.sort();
    assert_eq!(all, triangle_bytes(&d.mesh("field").unwrap()));
    // The glb: the terrain's node without a mesh, a child and a mesh per chunk.
    let glb = String::from_utf8_lossy(&export.glb("field").unwrap()).into_owned();
    assert!(
        glb.contains("{\"name\":\"field\",\"children\":[1,2,3,4,5,6]}"),
        "{glb}"
    );
    assert!(
        glb.contains("{\"name\":\"field_c2_c1\",\"mesh\":5}"),
        "{glb}"
    );
    let nodes = export.nodes("field");
    assert_eq!(nodes.len(), 7);
    assert_eq!(export.node_count("field"), 7);
    assert_eq!(nodes[3].name, "field_c2_c0");
    assert_eq!(nodes[3].model, "field");
}

#[test]
fn chunks_hold_every_style_skirt_water_and_border() {
    for style in ["smooth", "flat", "terraced"] {
        let text = format!(
            "palette q\n  g #4f8a3a\n  d #806040\n  w #2060c080\nterrain t 10x7 style={style} skirt=1 chunk=4 palette=q key=g\n  noise cell=4 octaves=2 seed=3 range=0..3\n  rule key=d height>2\n  water level=1 key=w\n  borders dither=bayer4\n"
        );
        let d = Document::parse(&text).unwrap();
        let export = d.export().unwrap();
        let chunks = export.chunks("t");
        assert_eq!(chunks.len(), 3 * 2);
        let mut all: Vec<Vec<u32>> = chunks.iter().flat_map(|(_, m)| triangle_bytes(m)).collect();
        all.sort();
        assert_eq!(all, triangle_bytes(&d.mesh("t").unwrap()), "{style}");
        // Water stays last in each chunk, apart.
        let water: usize = chunks.iter().map(|(_, m)| m.water_indices().len()).sum();
        assert_eq!(water, d.mesh("t").unwrap().water_indices().len(), "{style}");
    }
    // Without `chunk=`, nothing is split.
    let d = Document::parse("palette q\n  g #4f8a3a\nterrain t 4x4 palette=q key=g\n").unwrap();
    let export = d.export().unwrap();
    assert!(export.chunks("t").is_empty());
    assert!(export.nodes("t").is_empty());
    assert_eq!(d.terrain("t").unwrap().chunk(), None);
}

#[test]
fn the_height_grid_matches_the_mesh_at_every_vertex() {
    for style in ["smooth", "flat"] {
        let text = CHUNKED.replace("chunk=8", &format!("style={style}"));
        let d = Document::parse(&text).unwrap();
        let grid = d.terrain_heights("field").unwrap();
        assert_eq!((grid.rows, grid.columns), (14, 22));
        assert_eq!(grid.scale, [31.5, 1.0, 19.5]);
        assert_eq!(grid.heights.len(), 14 * 22);
        let mesh = d.mesh("field").unwrap();
        for p in &mesh.positions {
            // Centered: the field's corner (0, 0) is at minus half its scale.
            let x = (p[0] + grid.scale[0] / 2.0) / 1.5;
            let z = (p[2] + grid.scale[2] / 2.0) / 1.5;
            assert_eq!(x.fract(), 0.0);
            assert_eq!(z.fract(), 0.0);
            let h = grid.heights[z as usize * grid.columns + x as usize];
            assert_eq!(p[1], h, "{style} {x},{z}");
        }
        let t = d.terrain("field").unwrap();
        assert_eq!(grid.heights[3 * 22 + 5], t.height(5, 3).unwrap());
        assert_eq!(grid.to_bytes().len(), 14 * 22 * 4);
    }
    assert!(
        Document::parse(CHUNKED)
            .unwrap()
            .terrain_heights("nothing")
            .is_none()
    );
}

#[test]
fn chunk_and_terrain_limits() {
    let err = |text: &str, limits: &meshbox::Limits| {
        let e = Document::parse_with(&format!("{PALETTE}{text}"), limits).unwrap_err();
        (e.code, e.position.map(|p| p.column))
    };
    let defaults = meshbox::Limits::default();
    assert_eq!(
        err("terrain t 4x4 chunk=0 palette=p key=g\n", &defaults),
        (ErrorCode::InvalidArgument, Some(21))
    );
    assert_eq!(
        err("terrain t 4x4 chunk=1.5 palette=p key=g\n", &defaults),
        (ErrorCode::InvalidArgument, Some(21))
    );
    // 300 × 300 chunks of one cell are more nodes than a glb holds.
    assert_eq!(
        err("terrain t 300x300 chunk=1 palette=p key=g\n", &defaults).0,
        ErrorCode::LimitExceeded
    );
    let small = meshbox::Limits {
        max_terrain_side: 16,
        ..meshbox::Limits::default()
    };
    assert_eq!(
        err("terrain t 17x2 palette=p key=g\n", &small).0,
        ErrorCode::LimitExceeded
    );
    assert!(
        Document::parse_with(
            &format!("{PALETTE}terrain t 16x16 palette=p key=g\n"),
            &small
        )
        .is_ok()
    );
    // A terrain wider than a voxel model may be.
    assert!(
        Document::parse(&format!(
            "{PALETTE}terrain t 512x4 chunk=64 palette=p key=g\n"
        ))
        .is_ok()
    );
}

#[test]
fn a_planar_slope_keeps_equal_normal_bytes_across_chunks() {
    // A flat-shaded slope along X: normals with a zero Z, which must not be -0 in one
    // chunk and 0 in the other.
    let text = format!(
        "{PALETTE}terrain t 2x1 style=flat chunk=1 palette=p key=g\n  heights\n    210\n    210\n"
    );
    let d = Document::parse(&text).unwrap();
    let export = d.export().unwrap();
    let chunks = export.chunks("t");
    assert_eq!(chunks.len(), 2);
    let on = |m: &meshbox::Mesh| -> Vec<[u32; 6]> {
        let mut v: Vec<[u32; 6]> = m
            .positions
            .iter()
            .zip(&m.normals)
            .filter(|(p, _)| p[0] == 0.0)
            .map(|(p, n)| {
                let (p, n) = (p.map(f32::to_bits), n.map(f32::to_bits));
                [p[0], p[1], p[2], n[0], n[1], n[2]]
            })
            .collect();
        v.sort();
        v.dedup();
        v
    };
    let (a, b) = (on(chunks[0].1), on(chunks[1].1));
    assert_eq!(a.len(), 2);
    assert_eq!(a, b);
}
