//! Scattering over terrain (#31).

mod common;

use meshbox::{Document, ErrorCode, Instance, Instancing, Limits, Mesh, PreviewOptions};

const BASE: &str = "\
palette forest
  t #5a3a22
  g #2f5e2a
  G #4f8a3a
  h #7fb24e
  p #b89a6a
  w #3a6ea5
  s #8f97a3
  S #5c6370

terrain meadow 24x20 cell=1.5 step=0.25 palette=forest key=G
  noise cell=6 range=0..16 seed=3
  path key=p width=2 points=0,10 23,10
  water level=1 key=w

tree oak palette=forest seed=12 unit=0.0625
  trunk height=24 radius=3 taper=0.6 key=t segments=6
  branch levels=2 count=3 angle=35 length=0.6 jitter=20
  leaves style=blob size=10 keys=g,G,h dither=bayer4

bush shrub palette=forest seed=5 size=10x7x10 keys=g,G,h unit=0.0625
rock boulder palette=forest seed=3 size=12x8x10 keys=S,s unit=0.0625
";

const LINES: usize = 22;

const FOREST: &str = "\
scatter forest on=meadow seed=4
  place oak variants=4 spacing=3 density=0.2 slope<25 height=1.5..3.5 avoid=p,w
  place shrub variants=3 spacing=1.5 density=0.4 near=oak:4 avoid=p,w
  place boulder spacing=5 density=0.05 rotate=random scale=0.8..1.2
";

fn doc(text: &str) -> Document {
    Document::parse(&format!("{BASE}{text}")).unwrap()
}

fn error(text: &str) -> (ErrorCode, usize, usize) {
    match Document::parse(&format!("{BASE}{text}")) {
        Ok(_) => (ErrorCode::Io, 0, 0),
        Err(e) => {
            let p = e.position.unwrap();
            (e.code, p.line.saturating_sub(LINES), p.column)
        }
    }
}

/// Every instance of the scatter with the line's model it came from.
fn all(d: &Document, name: &str) -> Vec<(String, Instance)> {
    d.scatter(name)
        .unwrap()
        .groups()
        .iter()
        .flat_map(|g| g.instances().iter().map(|i| (g.source().to_owned(), *i)))
        .collect()
}

/// The height of the mesh's ground under `(x, z)`, if any, from its upward faces: the
/// water's surface left out.
fn mesh_height(mesh: &Mesh, x: f32, z: f32) -> Option<f32> {
    let (x, z) = (f64::from(x), f64::from(z));
    let mut best: Option<f64> = None;
    let ground = mesh.indices.len() - mesh.water_indices().len();
    for t in mesh.indices[..ground].chunks(3) {
        let p: Vec<[f64; 3]> = t
            .iter()
            .map(|&i| mesh.positions[i as usize].map(f64::from))
            .collect();
        let (a, b, c) = (p[0], p[1], p[2]);
        let det = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
        if det.abs() < 1e-12 {
            continue;
        }
        let l1 = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / det;
        let l2 = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / det;
        let l3 = 1.0 - l1 - l2;
        let e = -1e-9;
        if l1 >= e && l2 >= e && l3 >= e {
            let y = l1 * a[1] + l2 * b[1] + l3 * c[1];
            best = Some(best.map_or(y, |h: f64| h.max(y)));
        }
    }
    best.map(|y| y as f32)
}

#[test]
fn instances_keep_their_spacing_and_rules_and_sit_on_the_surface() {
    let d = doc(FOREST);
    let t = d.terrain("meadow").unwrap();
    let ground = d.mesh("meadow").unwrap();
    let list = all(&d, "forest");
    let count = |m: &str| list.iter().filter(|(s, _)| s == m).count();
    assert!(count("oak") >= 3, "{}", count("oak"));
    assert!(count("shrub") >= 10, "{}", count("shrub"));
    assert!(count("boulder") >= 1);
    let spacing = |m: &str| -> f32 {
        match m {
            "oak" => 3.0,
            "shrub" => 1.5,
            _ => 5.0,
        }
    };
    let [w, dd] = t.size();
    let cell = t.cell();
    for (m, i) in &list {
        let [x, y, z] = i.translation;
        // On the surface, within a millimeter.
        let h = mesh_height(&ground, x, z).unwrap();
        assert!((h - y).abs() < 1e-3, "{m} at {x},{z}: {y} vs {h}");
        let cx = ((x / cell + w as f32 / 2.0).floor() as u32).min(w - 1);
        let cz = ((z / cell + dd as f32 / 2.0).floor() as u32).min(dd - 1);
        if m != "boulder" {
            assert_ne!(t.key(cx, cz), Some('p'), "{m} on the path");
            assert!(!t.is_under_water(cx, cz), "{m} in the water");
        }
        if m == "oak" {
            assert!((1.5..=3.5).contains(&y), "{y}");
            // The cell's mean slope is at most 25°: tan² 25° ≈ 0.2174.
            let hh = |a: u32, b: u32| f64::from(t.height(a, b).unwrap());
            let c = f64::from(cell);
            let gx =
                ((hh(cx + 1, cz) + hh(cx + 1, cz + 1)) - (hh(cx, cz) + hh(cx, cz + 1))) / (2.0 * c);
            let gz =
                ((hh(cx, cz + 1) + hh(cx + 1, cz + 1)) - (hh(cx, cz) + hh(cx + 1, cz))) / (2.0 * c);
            assert!(
                gx * gx + gz * gz <= 0.2175,
                "too steep: {}",
                gx * gx + gz * gz
            );
            assert_eq!(i.rotation, [0.0, 0.0, 0.0, 1.0]);
            assert_eq!(i.scale, 1.0);
        }
        if m == "shrub" {
            let near = list.iter().any(|(o, j)| {
                o == "oak" && {
                    let (dx, dz) = (j.translation[0] - x, j.translation[2] - z);
                    dx * dx + dz * dz <= 16.0 + 1e-3
                }
            });
            assert!(near, "a shrub far from oaks at {x},{z}");
        }
        if m == "boulder" {
            assert!((0.8..=1.2).contains(&i.scale));
            let [qx, qy, qz, qw] = i.rotation;
            assert_eq!((qx, qz), (0.0, 0.0));
            assert!((qy * qy + qw * qw - 1.0).abs() < 1e-6);
        }
        // No two closer than the smaller of their spacings: the later one keeps its own
        // from every instance placed before it.
        for (o, j) in &list {
            if std::ptr::eq(j, i) {
                continue;
            }
            let (dx, dz) = (j.translation[0] - x, j.translation[2] - z);
            let r = spacing(m).min(spacing(o));
            assert!(
                dx * dx + dz * dz >= r * r - 1e-3,
                "{m} and {o} too close at {x},{z}"
            );
        }
    }
    // The boulders turn: some quaternion is not the identity.
    assert!(
        list.iter()
            .any(|(m, i)| m == "boulder" && i.rotation != [0.0, 0.0, 0.0, 1.0])
    );
}

#[test]
fn the_same_seed_gives_the_same_instances() {
    let d = doc(FOREST);
    let s = d.scatter("forest").unwrap();
    let mut bytes = Vec::new();
    for g in s.groups() {
        bytes.extend_from_slice(g.model().as_bytes());
        for i in g.instances() {
            for v in i.translation.iter().chain(&i.rotation).chain([&i.scale]) {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let h = common::fnv(&bytes);
    assert_eq!(h, 0x31a8_9dab_b95a_05de, "{h:#x}");
    // Another seed, other instances.
    let other = doc(&FOREST.replace("seed=4", "seed=5"));
    assert_ne!(other.scatter("forest"), d.scatter("forest"));
    // Groups are the variants drawn, named as `variants` names them.
    let models: Vec<&str> = s.groups().iter().map(|g| g.model()).collect();
    for m in &models {
        assert!(
            m.starts_with("oak_s1") || m.starts_with("shrub_s") || *m == "boulder",
            "{m}"
        );
    }
    let oak = s.groups().iter().find(|g| g.source() == "oak").unwrap();
    assert_eq!(oak.model(), format!("oak_s{}", oak.seed().unwrap()));
    assert!((12..16).contains(&oak.seed().unwrap()));
    assert_eq!(s.terrain(), "meadow");
    assert_eq!(s.instancing(), Instancing::Gpu);
}

#[test]
fn a_mask_and_terraces_bound_the_instances() {
    let rows: String = (0..20)
        .map(|z| {
            let row: String = (0..24)
                .map(|x| if x < 6 && z < 5 { '#' } else { '.' })
                .collect();
            format!("      {row}\n")
        })
        .collect();
    let d = doc(&format!(
        "scatter corner on=meadow seed=1\n  place boulder spacing=0.5 density=2\n    mask\n{rows}"
    ));
    let list = all(&d, "corner");
    assert!(list.len() > 10);
    for (_, i) in &list {
        let [x, _, z] = i.translation;
        // Cells 0..6 and 0..5 of 24 by 20 cells of 1.5 m, centered.
        assert!(x < -18.0 + 9.0 && z < -15.0 + 7.5, "{x},{z}");
    }
    // On flat and terraced terrains too, each sits on the surface within a millimeter.
    for style in ["flat", "terraced"] {
        let styled = Document::parse(&format!(
            "{}scatter s on=meadow seed=2\n  place boulder spacing=1 density=0.5\n",
            BASE.replace(
                "palette=forest key=G",
                &format!("palette=forest key=G style={style}")
            )
        ))
        .unwrap();
        let ground = styled.mesh("meadow").unwrap();
        let list = all(&styled, "s");
        assert!(list.len() > 10, "{style}");
        for (_, i) in list {
            let [x, y, z] = i.translation;
            let h = mesh_height(&ground, x, z).unwrap();
            assert!((h - y).abs() < 1e-3, "{style} {x},{z}: {y} vs {h}");
        }
    }
}

#[test]
fn the_glb_instances_each_mesh_once() {
    let d = doc(FOREST);
    let glb = d.scatter_glb("forest").unwrap();
    let json = common::glb_json(&glb);
    assert!(json.contains("\"extensionsUsed\":[\"EXT_mesh_gpu_instancing\"]"));
    let s = d.scatter("forest").unwrap();
    assert_eq!(
        json.matches("\"EXT_mesh_gpu_instancing\":{\"attributes\"")
            .count(),
        s.groups().len()
    );
    assert_eq!(json.matches("\"primitives\"").count(), s.groups().len());
    // The boulders turn and scale; the oaks do neither.
    assert_eq!(json.matches("\"ROTATION\"").count(), 1);
    assert_eq!(json.matches("\"SCALE\"").count(), 1);
    // As plain nodes: a node per instance, one more per model and the root.
    let nodes = doc(&FOREST.replace("seed=4", "seed=4 instancing=nodes"));
    let s = nodes.scatter("forest").unwrap();
    let json = common::glb_json(&nodes.scatter_glb("forest").unwrap());
    assert!(!json.contains("EXT_mesh_gpu_instancing"));
    assert_eq!(json.matches("\"translation\"").count(), s.instance_count());
    assert_eq!(json.matches("\"primitives\"").count(), s.groups().len());
    assert_eq!(
        d.scatter_glb("nothing").unwrap_err().code,
        ErrorCode::UnknownName
    );
}

#[test]
fn errors_name_their_place() {
    let cases: &[(&str, (ErrorCode, usize, usize))] = &[
        (
            "scatter s seed=1\n  place oak spacing=1 density=1\n",
            (ErrorCode::Syntax, 1, 17),
        ),
        (
            "scatter s on=nowhere\n  place oak spacing=1 density=1\n",
            (ErrorCode::UnknownName, 1, 14),
        ),
        (
            "scatter s on=oak\n  place oak spacing=1 density=1\n",
            (ErrorCode::InvalidArgument, 1, 14),
        ),
        (
            "scatter s on=meadow\n  place elm spacing=1 density=1\n",
            (ErrorCode::UnknownName, 2, 9),
        ),
        (
            "scatter s on=meadow\n  place meadow spacing=1 density=1\n",
            (ErrorCode::InvalidArgument, 2, 9),
        ),
        (
            "scatter s on=meadow\n  place oak density=1\n",
            (ErrorCode::Syntax, 2, 22),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1\n",
            (ErrorCode::Syntax, 2, 22),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=0 density=1\n",
            (ErrorCode::InvalidArgument, 2, 21),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 slope<95\n",
            (ErrorCode::InvalidArgument, 2, 39),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 slope=20\n",
            (ErrorCode::Syntax, 2, 33),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 height=3..1\n",
            (ErrorCode::InvalidArgument, 2, 40),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 avoid=p,q\n",
            (ErrorCode::UnknownName, 2, 41),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 near=shrub:2\n",
            (ErrorCode::UnknownName, 2, 38),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 rotate=yes\n",
            (ErrorCode::InvalidArgument, 2, 40),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 wind=2\n",
            (ErrorCode::Syntax, 2, 33),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1 spacing=2\n",
            (ErrorCode::Syntax, 2, 33),
        ),
        (
            "model hut palette=forest unit=1\n  box size=2x2x2 key=s\nscatter s on=meadow\n  place hut variants=2 spacing=1 density=1\n",
            (ErrorCode::InvalidArgument, 4, 22),
        ),
        (
            "scatter s on=meadow\n  grow oak\n",
            (ErrorCode::Syntax, 2, 3),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1\n    mask\n      ##\n",
            (ErrorCode::SizeMismatch, 3, 5),
        ),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1\n    mask\n      #x\n",
            (ErrorCode::Syntax, 4, 8),
        ),
        (
            "scatter s on=meadow instancing=cpu\n  place oak spacing=1 density=1\n",
            (ErrorCode::InvalidArgument, 1, 32),
        ),
        ("scatter s on=meadow\n", (ErrorCode::Syntax, 1, 9)),
        (
            "scatter s on=meadow\n  place oak spacing=1 density=1\nscatter s on=meadow\n  place oak spacing=1 density=1\n",
            (ErrorCode::DuplicateName, 3, 9),
        ),
        (
            "terrain big 100x100 palette=forest key=G\n  noise cell=6 range=0..1\nscatter s on=big\n  place oak spacing=0.01 density=1000\n",
            (ErrorCode::LimitExceeded, 4, 3),
        ),
    ];
    let mut bad = Vec::new();
    for (text, want) in cases {
        let got = error(text);
        let ok = if want.2 == 0 {
            (got.0, got.1) == (want.0, want.1)
        } else {
            got == *want
        };
        if !ok {
            bad.push(format!("{text:?}: {got:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    for (text, want) in cases {
        let got = error(text);
        if want.2 == 0 {
            assert_eq!((got.0, got.1), (want.0, want.1), "{text}");
        } else {
            assert_eq!(&got, want, "{text}");
        }
    }
}

#[test]
fn scatters_count_toward_the_vertex_limit() {
    let d = doc(FOREST);
    let tight = Limits {
        max_vertices: 1000,
        ..Limits::default()
    };
    assert_eq!(
        d.scatter_glb_with("forest", &tight).unwrap_err().code,
        ErrorCode::LimitExceeded
    );
}

#[test]
fn near_counts_every_earlier_line_of_the_model() {
    let d = doc("\
scatter grove on=meadow seed=2
  place oak spacing=3 density=0.2 height=0..2
  place oak spacing=3 density=0.2 height=2..4
  place shrub spacing=1 density=0.5 near=oak:2
");
    let list = all(&d, "grove");
    let oaks: Vec<&Instance> = list
        .iter()
        .filter(|(m, _)| m == "oak")
        .map(|(_, i)| i)
        .collect();
    let shrubs: Vec<&Instance> = list
        .iter()
        .filter(|(m, _)| m == "shrub")
        .map(|(_, i)| i)
        .collect();
    assert!(oaks.iter().any(|o| o.translation[1] < 2.0));
    assert!(oaks.iter().any(|o| o.translation[1] > 2.0));
    let close = |s: &Instance, o: &Instance| {
        let (dx, dz) = (
            s.translation[0] - o.translation[0],
            s.translation[2] - o.translation[2],
        );
        dx * dx + dz * dz <= 4.0 + 1e-3
    };
    for s in &shrubs {
        assert!(
            oaks.iter().any(|o| close(s, o)),
            "shrub at {:?} near no oak",
            s.translation
        );
    }
    // Some shrub is near only oaks of the second line.
    assert!(shrubs.iter().any(|s| {
        let near: Vec<_> = oaks.iter().filter(|o| close(s, o)).collect();
        !near.is_empty() && near.iter().all(|o| o.translation[1] >= 2.0)
    }));
    // Both lines draw the same model: one group.
    let groups = d.scatter("grove").unwrap().groups();
    assert_eq!(groups.iter().filter(|g| g.model() == "oak").count(), 1);
}

#[test]
fn the_dart_limit_counts_every_scatter_of_the_document() {
    // Each line alone is under the limit of 2^24 darts; together they are over.
    let one = "place oak spacing=50 density=225 height=900..1000";
    let text = format!(
        "terrain big 100x100 cell=2 palette=forest key=G\n  noise cell=6 range=0..1\nscatter a on=big\n  {one}\nscatter b on=big\n  {one}\n"
    );
    assert_eq!(error(&text), (ErrorCode::LimitExceeded, 6, 3));
    let alone = format!(
        "terrain big 100x100 cell=2 palette=forest key=G\n  noise cell=6 range=0..1\nscatter a on=big\n  {one}\n"
    );
    assert!(doc(&alone).scatter("a").unwrap().groups().is_empty());
}

#[test]
fn the_scene_draws_the_terrain_and_its_instances() {
    let d = doc(FOREST);
    let options = PreviewOptions {
        scale: 2,
        grid: true,
        pivots: false,
        frame_step: None,
    };
    let scene = d.preview_scatter("forest", &options).unwrap();
    // The same view without instances is the terrain alone: the instances change it.
    let bare = doc("scatter forest on=meadow seed=4\n  place boulder spacing=5 density=0\n");
    let empty = bare.preview_scatter("forest", &options).unwrap();
    assert_ne!(scene, empty);
    // Deterministic.
    assert_eq!(scene, d.preview_scatter("forest", &options).unwrap());
    // The whole sheet ends with the scene: it is taller than the models alone.
    let names = d.model_names();
    let models = d
        .preview_models_with(&names, &options, &Limits::default())
        .unwrap();
    let sheet = d.preview_with(&options, &Limits::default()).unwrap();
    assert!(sheet.height() >= models.height() + scene.height() - 16);
    assert_eq!(
        d.preview_scatter("nothing", &options).unwrap_err().code,
        ErrorCode::UnknownName
    );
    // Every instance's triangles count toward the limit.
    let ground = d.mesh("meadow").unwrap().indices.len() as u64 / 3;
    let tight = Limits {
        max_triangles: ground + 10,
        ..Limits::default()
    };
    assert!(d.preview_models_with(&["meadow"], &options, &tight).is_ok());
    assert_eq!(
        d.preview_scatter_with("forest", &options, &tight)
            .unwrap_err()
            .code,
        ErrorCode::LimitExceeded
    );
}

#[test]
fn a_scene_over_the_limit_draws_its_terrain_alone_in_the_sheet() {
    let d = doc(FOREST);
    let options = PreviewOptions {
        scale: 2,
        grid: true,
        pivots: false,
        frame_step: None,
    };
    let ground = d.mesh("meadow").unwrap().indices.len() as u64 / 3;
    let oak = d.mesh("oak").unwrap().indices.len() as u64 / 3;
    // Room for every model's row, not for the whole forest.
    let tight = Limits {
        max_triangles: ground.max(oak) * 3,
        ..Limits::default()
    };
    let sheet = d.preview_with(&options, &tight).unwrap();
    let full = d.preview_with(&options, &Limits::default()).unwrap();
    assert_ne!(sheet, full);
    assert_eq!(
        d.preview_scatter_with("forest", &options, &tight)
            .unwrap_err()
            .code,
        ErrorCode::LimitExceeded
    );
    // A bad scale is refused before any scene is made.
    let bad = PreviewOptions {
        scale: 0,
        grid: true,
        pivots: false,
        frame_step: None,
    };
    assert_eq!(
        d.preview_scatter("forest", &bad).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
}
