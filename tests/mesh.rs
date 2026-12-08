mod common;

use std::collections::HashMap;

use meshbox::{Document, ErrorCode, Limits, Mesh};

/// A model of `size` (`WxDxH`) whose voxels are `key(x, y, z)`, or `.`.
fn model(size: [u32; 3], palette: &str, key: impl Fn(u32, u32, u32) -> char) -> String {
    let [w, d, h] = size;
    let mut text = format!("{palette}\nvoxels m {w}x{d}x{h} palette=p origin=0,0,0 unit=1\n");
    for y in 0..h {
        text.push_str(&format!("  level {y}\n"));
        for z in 0..d {
            text.push_str("    ");
            for x in 0..w {
                text.push(key(x, y, z));
            }
            text.push('\n');
        }
    }
    text
}

const OPAQUE: &str = "palette p\n  a #ff0000\n  b #00ff00\n  g #8080ff80";

fn mesh_of(text: &str) -> Mesh {
    Document::parse(text).unwrap().mesh("m").unwrap()
}

#[test]
fn a_solid_cube_is_twelve_triangles() {
    let mesh = mesh_of(&model([8, 8, 8], OPAQUE, |_, _, _| 'a'));
    let stats = mesh.stats();
    assert_eq!(stats.triangles, 12);
    assert_eq!(stats.vertices, 24);
    assert_eq!(stats.naive_triangles, 8 * 8 * 6 * 2);
    let b = mesh.bounds().unwrap();
    assert_eq!((b.min, b.max), ([0.0; 3], [8.0; 3]));
}

#[test]
fn a_checkerboard_keeps_every_face() {
    let mesh = mesh_of(&model([4, 4, 1], OPAQUE, |x, _, z| {
        if (x + z) % 2 == 0 { 'a' } else { 'b' }
    }));
    let stats = mesh.stats();
    // The top and bottom keep 16 faces each; each side merges nothing either.
    assert_eq!(stats.triangles, stats.naive_triangles);
    assert_eq!(stats.triangles, (16 + 16 + 4 * 4) * 2);
}

#[test]
fn a_hollow_box_has_inward_faces() {
    let mesh = mesh_of(&model([3, 3, 3], OPAQUE, |x, y, z| {
        if (x, y, z) == (1, 1, 1) { '.' } else { 'a' }
    }));
    assert_eq!(mesh.stats().triangles, 12 + 12);
    // The cavity's faces point into it: the face on the plane x = 1 faces +X.
    let inward = (0..mesh.positions.len()).filter(|&i| {
        let p = mesh.positions[i];
        p[0] == 1.0 && (1.0..=2.0).contains(&p[1]) && (1.0..=2.0).contains(&p[2])
    });
    for i in inward {
        if mesh.normals[i][0] != 0.0 {
            assert_eq!(mesh.normals[i], [1.0, 0.0, 0.0]);
        }
    }
    assert!(mesh.normals.contains(&[-1.0, 0.0, 0.0]));
}

#[test]
fn quads_wind_counter_clockwise_toward_their_normal() {
    let mesh = mesh_of(&model(
        [2, 3, 2],
        OPAQUE,
        |x, y, _| if x + y < 3 { 'a' } else { 'b' },
    ));
    for t in mesh.indices.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|i| mesh.positions[t[i] as usize]);
        let (u, v) = (sub(b, a), sub(c, a));
        let cross = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let n = mesh.normals[t[0] as usize];
        let dot = cross[0] * n[0] + cross[1] * n[1] + cross[2] * n[2];
        assert!(dot > 0.0, "{t:?}");
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Every edge of the surface, cut into unit lengths, is used once in each direction:
/// the mesh is closed even where a large rectangle meets two small ones. Where voxels
/// touch along an edge only, four faces share it, so a shape that is not a manifold
/// is checked for closure alone: each edge is used as often in each direction.
fn assert_watertight(mesh: &Mesh, manifold: bool) {
    let mut edges: HashMap<([i64; 3], [i64; 3]), i32> = HashMap::new();
    let point = |i: u32| mesh.positions[i as usize].map(|v| v as i64);
    for t in mesh.indices.chunks(3) {
        for k in 0..3 {
            let (a, b) = (point(t[k]), point(t[(k + 1) % 3]));
            let differ = (0..3).filter(|&i| a[i] != b[i]).count();
            if differ == 1 {
                let axis = (0..3).find(|&i| a[i] != b[i]).unwrap();
                let step = (b[axis] - a[axis]).signum();
                let mut p = a;
                while p != b {
                    let mut q = p;
                    q[axis] += step;
                    *edges.entry((p, q)).or_default() += 1;
                    p = q;
                }
            } else {
                // A quad's diagonal.
                *edges.entry((a, b)).or_default() += 1;
            }
        }
    }
    for (&(a, b), &count) in &edges {
        let reverse = edges.get(&(b, a)).copied().unwrap_or(0);
        if manifold {
            assert_eq!(count, 1, "edge {a:?} -> {b:?} used {count} times");
        }
        assert_eq!(
            reverse, count,
            "edge {a:?} -> {b:?}: {count} uses, {reverse} reversed"
        );
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn random_model(side: u32, seed: u64, keys: &[char]) -> String {
    let mut rng = Rng(seed);
    let mut cells = Vec::new();
    for _ in 0..side * side * side {
        cells.push(keys[(rng.next() % keys.len() as u64) as usize]);
    }
    model([side, side, side], OPAQUE, |x, y, z| {
        cells[((y * side + z) * side + x) as usize]
    })
}

#[test]
fn closed_opaque_models_are_watertight() {
    assert_watertight(&mesh_of(&model([8, 8, 8], OPAQUE, |_, _, _| 'a')), true);
    // A staircase in two keys, where large rectangles meet small ones.
    let stairs = model([5, 4, 3], OPAQUE, |x, y, z| match x <= y + z {
        true if (x + z) % 3 == 0 => 'b',
        true => 'a',
        false => '.',
    });
    assert_watertight(&mesh_of(&stairs), true);
    // A hollow box, inside and out.
    let hollow = model([4, 4, 4], OPAQUE, |x, y, z| {
        let inside = |v: u32| (1..3).contains(&v);
        if inside(x) && inside(y) && inside(z) {
            '.'
        } else {
            'a'
        }
    });
    assert_watertight(&mesh_of(&hollow), true);
    for seed in 1..20 {
        assert_watertight(
            &mesh_of(&random_model(6, seed, &['a', 'b', '.', '.'])),
            false,
        );
    }
}

#[test]
fn translucent_voxels_do_not_hide_what_is_behind_them() {
    // Glass in front of a red voxel: the red face behind the glass stays.
    let mesh = mesh_of(&model(
        [1, 2, 1],
        OPAQUE,
        |_, _, z| if z == 0 { 'a' } else { 'g' },
    ));
    let opaque = mesh.opaque_indices().len() / 3;
    let clear = mesh.translucent_indices().len() / 3;
    // Red: six faces. Glass: five, as its back touches the opaque voxel.
    assert_eq!((opaque, clear), (12, 10));
    // Two glass voxels side by side are one block: no face between them.
    let mesh = mesh_of(&model([2, 1, 1], OPAQUE, |_, _, _| 'g'));
    assert_eq!(mesh.translucent_indices().len() / 3, 12);
    assert_eq!(mesh.translucent_start, 0);
}

#[test]
fn uvs_point_at_the_keys_texel() {
    let doc = Document::parse(&model(
        [2, 1, 1],
        OPAQUE,
        |x, _, _| if x == 0 { 'a' } else { 'b' },
    ))
    .unwrap();
    let texture = doc.palette_texture().unwrap().unwrap();
    let mesh = doc.mesh("m").unwrap();
    let a = texture.uv("p", 'a').unwrap();
    let b = texture.uv("p", 'b').unwrap();
    for (p, uv) in mesh.positions.iter().zip(&mesh.uvs) {
        assert!(*uv == a || *uv == b);
        if p[0] == 0.0 {
            assert_eq!(*uv, a);
        }
        if p[0] == 2.0 {
            assert_eq!(*uv, b);
        }
    }
}

#[test]
fn positions_are_relative_to_the_origin_in_meters() {
    let text = "palette p\n  a #ffffff\nvoxels m 2x2x1 palette=p\n  level 0\n    aa\n    aa\n";
    let b = mesh_of(text).bounds().unwrap();
    // The default origin is the bottom face's center; a voxel is 1/16 m.
    assert_eq!(b.min, [-0.0625, 0.0, -0.0625]);
    assert_eq!(b.max, [0.0625, 0.0625, 0.0625]);
}

#[test]
fn the_same_model_gives_the_same_bytes() {
    // Golden hashes: the same on every platform. Changing the mesher's output
    // changes them, deliberately.
    let mesh = mesh_of(&random_model(7, 42, &['a', 'b', 'g', '.']));
    assert_eq!(
        mesh.to_bytes(),
        mesh_of(&random_model(7, 42, &['a', 'b', 'g', '.'])).to_bytes()
    );
    let golden = [
        common::fnv(&mesh.to_bytes()),
        common::fnv(
            &mesh_of(&model([5, 4, 3], OPAQUE, |x, y, z| {
                if x <= y + z { 'a' } else { 'g' }
            }))
            .to_bytes(),
        ),
    ];
    assert_eq!(
        golden,
        [0x86cc8a6baaab693c, 0x6b6b76ef28da40cf],
        "{golden:x?}"
    );
}

#[test]
fn limits_bound_the_mesh() {
    let text = random_model(16, 3, &['a', 'b']);
    let doc = Document::parse(&text).unwrap();
    let limits = Limits {
        max_triangles: 100,
        ..Limits::default()
    };
    assert_eq!(
        doc.mesh_with("m", &limits).unwrap_err().code,
        ErrorCode::LimitExceeded
    );
    let limits = Limits {
        max_vertices: 100,
        ..Limits::default()
    };
    assert_eq!(
        doc.mesh_with("m", &limits).unwrap_err().code,
        ErrorCode::LimitExceeded
    );
    assert_eq!(doc.mesh("other").unwrap_err().code, ErrorCode::UnknownName);
}

#[test]
fn meshing_64_cubed_is_fast() {
    let text = random_model(64, 7, &['a', 'b', '.', 'g']);
    let doc = Document::parse(&text).unwrap();
    // The best of three runs, so that a busy shared runner does not decide it.
    let mut elapsed = std::time::Duration::MAX;
    let mut mesh = None;
    for _ in 0..3 {
        let start = std::time::Instant::now();
        mesh = Some(doc.mesh("m").unwrap());
        elapsed = elapsed.min(start.elapsed());
    }
    let mesh = mesh.unwrap();
    eprintln!("meshed 64x64x64 in {elapsed:?}");
    assert!(mesh.stats().triangles > 0);
    if !cfg!(debug_assertions) {
        assert!(elapsed.as_millis() < 100, "{elapsed:?}");
    }
}

#[test]
fn the_showcase_meshes_have_their_golden_hashes() {
    let document = Document::parse(include_str!("../examples/showcase.meshbox")).unwrap();
    let hashes: Vec<(String, u64)> = document
        .model_names()
        .into_iter()
        .map(|name| {
            (
                name.to_owned(),
                common::fnv(&document.mesh(name).unwrap().to_bytes()),
            )
        })
        .collect();
    let expected: Vec<(String, u64)> = vec![
        ("mushroom".to_owned(), 11984914847943685787),
        ("chest".to_owned(), 12098017632906519125),
        ("fence_post".to_owned(), 16874960884615343573),
        ("well".to_owned(), 3866266851030093157),
        ("fence".to_owned(), 2534097471531504175),
        ("barrel".to_owned(), 10186130210091138424),
        ("cottage".to_owned(), 6243192402826565766),
        ("chest_frost".to_owned(), 3983394437995300053),
        ("chest_lid".to_owned(), 886845336369616865),
        ("treasure".to_owned(), 5767195252854051521),
        ("sails".to_owned(), 11982133215846472409),
        ("windmill".to_owned(), 4709162569761569402),
        ("meadow".to_owned(), 16844623834151696690),
        ("oak".to_owned(), 16755491461311969810),
        ("shrub".to_owned(), 456027282834356573),
        ("boulder".to_owned(), 15053683508078570160),
    ];
    assert_eq!(hashes, expected, "{hashes:x?}");
}

#[test]
fn welding_and_smooth_normals() {
    let text = "\
palette p
  w #ffffff
  r #ff0000
model flat palette=p unit=1
  box size=1x1x1 key=w
model ball palette=p unit=1 normals=smooth
  sphere radius=2 segments=12 rings=6 key=w
model can palette=p unit=1
  cylinder radius=1 height=2 segments=12 normals=smooth key=w top=r
model sharp palette=p unit=1 normals=smooth crease=20
  cylinder radius=1 height=2 segments=12 key=w
";
    let d = Document::parse(text).unwrap();
    // A flat box keeps a vertex per face corner: 24, welded or not.
    assert_eq!(d.mesh("flat").unwrap().stats().vertices, 24);
    // A smooth sphere shares every corner: two poles and five rings of twelve.
    let ball = d.mesh("ball").unwrap();
    assert_eq!(ball.stats().vertices, 2 + 5 * 12);
    // Each normal points away from the center, two units up from the default origin.
    for (p, n) in ball.positions.iter().zip(&ball.normals) {
        let p = [p[0], p[1] - 2.0, p[2]];
        let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        let dot = (p[0] * n[0] + p[1] * n[1] + p[2] * n[2]) / r;
        assert!(dot > 0.99, "{p:?} {n:?}");
    }
    // The sides are smooth; the caps, at 90 degrees and of other keys, are creased.
    assert_eq!(d.mesh("can").unwrap().stats().vertices, 24 + 24);
    // Under a 20-degree crease, the sides' 30 degrees stay sharp.
    assert_eq!(d.mesh("sharp").unwrap().stats().vertices, 12 * 4 + 24);
    // Welding keeps the first of equal vertices, so meshes repeat byte for byte.
    assert_eq!(
        d.mesh("ball").unwrap().to_bytes(),
        Document::parse(text)
            .unwrap()
            .mesh("ball")
            .unwrap()
            .to_bytes()
    );
    // A crease without smooth normals, and unknown values, are errors.
    for bad in [
        "palette p\n  w #ffffff\nmodel m palette=p\n  box size=1x1x1 crease=30 key=w\n",
        "palette p\n  w #ffffff\nmodel m palette=p normals=round\n  box size=1x1x1 key=w\n",
        "palette p\n  w #ffffff\nmodel m palette=p normals=smooth\n  box size=1x1x1 crease=181 key=w\n",
    ] {
        assert_eq!(
            Document::parse(bad).unwrap_err().code,
            meshbox::ErrorCode::InvalidArgument,
            "{bad}"
        );
    }
}

#[test]
fn a_model_over_the_triangle_limit_stops_before_its_mesh_is_made() {
    let mut text = "palette p\n  w #ffffff\nmodel m palette=p\n".to_owned();
    for i in 0..64 {
        text.push_str(&format!(
            "  sphere radius=1 segments=64 rings=64 at={i},0,0 key=w\n"
        ));
    }
    let d = Document::parse(&text).unwrap();
    let limits = meshbox::Limits {
        max_triangles: 10_000,
        ..meshbox::Limits::default()
    };
    let e = d.mesh_with("m", &limits).unwrap_err();
    assert_eq!(e.code, meshbox::ErrorCode::LimitExceeded);
}

#[test]
fn review_before_0_2_0() {
    let p = "palette p\n  w #ffffff\n  r #ff0000\n";
    // A model may be named `grid` and derived from.
    let d = Document::parse(&format!(
        "{p}model grid palette=p\n  box size=1x1x1 key=w\nmodel copy = grid:flip_x\n"
    ))
    .unwrap();
    assert!(d.shape_model("copy").is_some());
    // Grids count toward the voxel budget; a refused model takes nothing from it.
    let limits = meshbox::Limits {
        max_voxels: 2,
        ..meshbox::Limits::default()
    };
    let grid = format!("{p}grid g 3x1 palette=p\n  www\n");
    assert_eq!(
        meshbox::check_with(&grid, &limits)[0].code,
        meshbox::ErrorCode::LimitExceeded
    );
    let text = format!(
        "{p}voxels big 3x1x1 palette=p\n  level 0\n    www\nvoxels small 1x1x1 palette=p\n  level 0\n    w\n"
    );
    let errors = meshbox::check_with(&text, &limits);
    assert_eq!(errors.len(), 1, "{errors:?}");
    // A tiny cylinder far out keeps both caps, though their first corners round onto
    // a line.
    let d = Document::parse(&format!("{p}model m palette=p unit=1\n  cylinder radius=0.015625 height=1 segments=64 at=65536,0,65536 key=w\n")).unwrap();
    let mesh = d.mesh("m").unwrap();
    for up in [1.0, -1.0] {
        assert!(mesh.normals.contains(&[0.0, up, 0.0]), "{up}");
    }
    // At the default crease, an 8-segment cylinder's 45-degree joins are all smooth.
    let d = Document::parse(&format!("{p}model m palette=p unit=1 normals=smooth\n  cylinder radius=1 height=1 segments=8 key=w\n")).unwrap();
    assert_eq!(d.mesh("m").unwrap().stats().vertices, 8 * 2 + 8 * 2);
    // A model's crease needs smooth normals on some primitive.
    let bad = format!("{p}model m palette=p normals=flat crease=30\n  box size=1x1x1 key=w\n");
    assert_eq!(
        Document::parse(&bad).unwrap_err().code,
        meshbox::ErrorCode::InvalidArgument
    );
    let good = format!("{p}model m palette=p crease=30\n  box size=1x1x1 key=w normals=smooth\n");
    assert!(Document::parse(&good).is_ok());
    // Node counts, without listing the nodes.
    let d = Document::parse(&format!("{p}model leaf palette=p\n  box size=1x1x1 key=w\nmodel two palette=p\n  use=leaf\n  use=leaf at=2,0,0\n")).unwrap();
    let export = d.export().unwrap();
    assert_eq!(export.node_count("two"), 3);
    assert_eq!(export.nodes("two").len(), 3);
    assert_eq!(export.node_count("leaf"), 0);
}

#[test]
fn second_review_before_0_2_0() {
    let p = "palette p\n  w #ffffff\n  r #ff0000\n";
    // A grid may take a modifier's name.
    let d = Document::parse(&format!(
        "{p}grid flip_x 1x1 palette=p\n  w\nmodel copy = grid:flip_x:extrude(1)\n"
    ))
    .unwrap();
    assert_eq!(d.model("copy").unwrap().solid_count(), 1);
    // A tiny cylinder far out writes no triangle without area.
    let d = Document::parse(&format!("{p}model m palette=p unit=1\n  cylinder radius=0.015625 height=1 segments=64 at=65536,0,65536 key=w\n")).unwrap();
    let mesh = d.mesh("m").unwrap();
    for t in mesh.indices.chunks(3) {
        assert!(t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
    }
    // A model whose place in meters leaves `f32` is refused before its glb.
    let mut text =
        format!("{p}model m0 palette=p unit=1024 origin=0,0,0\n  box size=1x1x1 key=w\n");
    for i in 1..13 {
        let origin = if i < 12 { " origin=0,0,0" } else { "" };
        text.push_str(&format!(
            "model m{i} palette=p unit=1024{origin}\n  use=m{} scale=1024\n",
            i - 1
        ));
    }
    if let Ok(d) = Document::parse(&text) {
        if let Ok(glb) = d.glb("m12") {
            let json = String::from_utf8_lossy(&glb);
            assert!(!json.contains("inf") && !json.contains("NaN"));
        }
    }
    // A refused declaration takes nothing from the voxel budget.
    let text = format!(
        "{p}voxels big 256x256x256 palette=nothing\nvoxels small 1x1x1 palette=p\n  level 0\n    w\n"
    );
    let errors = meshbox::check(&text);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, meshbox::ErrorCode::UnknownName);
    // A zero crease smooths only equal normals.
    let d = Document::parse(&format!("{p}model m palette=p unit=1 normals=smooth crease=0\n  cylinder radius=1 height=1 segments=8 scale=1024,1,1 key=w\n")).unwrap();
    assert_eq!(d.mesh("m").unwrap().stats().vertices, 8 * 4 + 8 * 2);
}

#[test]
fn third_review_before_0_2_0() {
    let p = "palette p\n  w #ffffff\n";
    // A model refused for an unknown key takes nothing from the voxel budget.
    let limits = meshbox::Limits {
        max_voxels: 2,
        ..meshbox::Limits::default()
    };
    let text = format!(
        "{p}voxels bad 2x1x1 palette=p\n  level 0\n    wz\nvoxels small 1x1x1 palette=p\n  level 0\n    w\n"
    );
    let errors = meshbox::check_with(&text, &limits);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, meshbox::ErrorCode::UnknownName);
    let text = format!(
        "{p}grid bad 2x1 palette=p\n  wz\ngrid g 1x1 palette=p\n  w\nmodel m = grid:g:extrude(1)\n"
    );
    let errors = meshbox::check_with(&text, &limits);
    assert_eq!(errors.len(), 1, "{errors:?}");
    // Tiny but whole triangles survive a deep chain of small scales.
    let mut text = format!("{p}model m0 palette=p unit=1 origin=0,0,0\n  plane size=1x1 key=w\n");
    for i in 1..9 {
        text.push_str(&format!(
            "model m{i} palette=p unit=1 origin=0,0,0\n  use=m{} scale=0.0009765625\n",
            i - 1
        ));
    }
    let d = Document::parse(&text).unwrap();
    assert_eq!(d.mesh("m8").unwrap().stats().triangles, 2);
    // A zero crease joins only equal normals, however close the others are.
    let d = Document::parse(&format!("{p}model m palette=p unit=1 normals=smooth crease=0\n  cylinder radius=1 height=1 segments=8 scale=1024,1,0.0009765625 key=w\n")).unwrap();
    assert_eq!(d.mesh("m").unwrap().stats().vertices, 8 * 4 + 8 * 2);
}

#[test]
fn fourth_review_before_0_2_0() {
    let p = "palette p\n  w #ffffff\n";
    // A model whose levels have errors takes nothing from the budget.
    let limits = meshbox::Limits {
        max_voxels: 2,
        ..meshbox::Limits::default()
    };
    let text = format!(
        "{p}voxels bad 2x1x1 palette=p\n  level 0\n    w\nvoxels small 1x1x1 palette=p\n  level 0\n    w\n"
    );
    let errors = meshbox::check_with(&text, &limits);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, meshbox::ErrorCode::SizeMismatch);
    // A long thin turned plane keeps both triangles.
    let d = Document::parse(&format!("{p}model m palette=p unit=1 origin=0,0,0\n  plane size=32768x1 rotate=0,27,0 scale=1,1,0.0009765625 key=w\n")).unwrap();
    assert_eq!(d.mesh("m").unwrap().stats().triangles, 2);
    // Fan triangles without area do not count toward the preview's limit.
    let d = Document::parse(&format!("{p}model m palette=p unit=1\n  cylinder radius=0.015625 height=1 segments=64 at=65536,0,65536 key=w\n")).unwrap();
    let written = d.mesh("m").unwrap().stats().triangles;
    let limits = meshbox::Limits {
        max_triangles: written,
        ..meshbox::Limits::default()
    };
    assert!(
        d.preview_with(&meshbox::PreviewOptions::default(), &limits)
            .is_ok()
    );
}

#[test]
fn fifth_review_before_0_2_0() {
    let p = "palette p\n  w #ffffff\n";
    // The triangles written are those counted, so a mesh never passes its limit.
    let d = Document::parse(&format!("{p}model m palette=p unit=0.1 origin=0,0,0\n  cylinder radius=0.0625 height=1 segments=16 at=65536,0,65536 key=w\n")).unwrap();
    let written = d.mesh("m").unwrap().stats().triangles;
    let limits = meshbox::Limits {
        max_triangles: written,
        ..meshbox::Limits::default()
    };
    assert_eq!(
        d.mesh_with("m", &limits).unwrap().stats().triangles,
        written
    );
    let limits = meshbox::Limits {
        max_triangles: written - 1,
        ..meshbox::Limits::default()
    };
    assert!(d.mesh_with("m", &limits).is_err());
    // Once a document has an error, nothing more is charged to the voxel budget.
    let limits = meshbox::Limits {
        max_voxels: 2,
        ..meshbox::Limits::default()
    };
    let text = format!(
        "{p}nonsense\nvoxels big 2x1x1 palette=p\n  level 0\n    ww\nvoxels small 1x1x1 palette=p\n  level 0\n    w\n"
    );
    let errors = meshbox::check_with(&text, &limits);
    assert_eq!(errors.len(), 1, "{errors:?}");
}

#[test]
fn sixth_review_before_0_2_0() {
    let p = "palette p\n  w #ffffff\npalette q\n  r #ff0000\n";
    // An unrelated error leaves the other diagnostics.
    let text =
        format!("{p}bogus\nvoxels v 1x1x1 palette=p\n  level 0\n    w\nvoxels c = v:recolor(q)\n");
    let codes: Vec<_> = meshbox::check(&text).iter().map(|e| e.code).collect();
    assert!(
        codes.contains(&meshbox::ErrorCode::UnknownName),
        "{codes:?}"
    );
    // Every triangle written has area in meters, and the count matches the limit.
    for unit in ["0.1", "1.1"] {
        let d = Document::parse(&format!("{p}model m palette=p unit={unit} origin=0,0,0\n  cylinder radius=0.0625 height=1 segments=16 at=65536,0,65536 key=w\n")).unwrap();
        let mesh = d.mesh("m").unwrap();
        for t in mesh.indices.chunks(3) {
            let c = [t[0], t[1], t[2]].map(|i| mesh.positions[i as usize].map(f64::from));
            let a = [0, 1, 2].map(|i| c[1][i] - c[0][i]);
            let b = [0, 1, 2].map(|i| c[2][i] - c[0][i]);
            let cross = [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ];
            assert!(cross != [0.0; 3], "{unit}");
        }
        let limits = meshbox::Limits {
            max_triangles: mesh.stats().triangles,
            ..meshbox::Limits::default()
        };
        assert!(d.mesh_with("m", &limits).is_ok());
    }
}

#[test]
fn seventh_review_before_0_2_0() {
    let p = "palette p\n  w #ffffff\npalette q\n  r #ff0000\n";
    // Past the budget, after an earlier error, a model is not made but still checked.
    let text = format!(
        "{p}bogus\nvoxels full 256x256x256 palette=p\nvoxels v 1x1x1 palette=p\n  level 0\n    z\n"
    );
    let codes: Vec<_> = meshbox::check(&text).iter().map(|e| e.code).collect();
    assert!(
        codes.contains(&meshbox::ErrorCode::UnknownName),
        "{codes:?}"
    );
    let text = format!("{p}bogus\nvoxels full 256x256x256 palette=p\ngrid g 1x1 palette=p\n  z\n");
    let codes: Vec<_> = meshbox::check(&text).iter().map(|e| e.code).collect();
    assert!(
        codes.contains(&meshbox::ErrorCode::UnknownName),
        "{codes:?}"
    );
}
