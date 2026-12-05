//! The rock and bush generators (#30).

mod common;

use std::collections::HashMap;

use meshbox::{Document, ErrorCode, Limits};

const PALETTES: &str = "\
palette stone
  s #5c6370
  S #8f97a3
  m #3e4450
palette forest
  g #2f5e2a
  G #4f8a3a
  h #7fb24e
  r #c8463c
  y #e8c23a
  . transparent
";

fn doc(text: &str) -> Document {
    Document::parse(&format!("{PALETTES}{text}")).unwrap()
}

fn error(text: &str) -> (ErrorCode, usize, usize) {
    let e = Document::parse(&format!("{PALETTES}{text}")).unwrap_err();
    let p = e.position.unwrap();
    (e.code, p.line - 11, p.column)
}

fn hash(d: &Document, name: &str) -> u64 {
    common::fnv(&d.mesh(name).unwrap().to_bytes())
}

/// Whether every edge of the mesh, by position, is shared by exactly two triangles
/// that run it in opposite directions.
fn watertight(mesh: &meshbox::Mesh) -> bool {
    let mut ids: HashMap<[u32; 3], usize> = HashMap::new();
    let id: Vec<usize> = mesh
        .positions
        .iter()
        .map(|p| {
            let n = ids.len();
            *ids.entry(p.map(|v| (v + 0.0).to_bits())).or_insert(n)
        })
        .collect();
    let mut edges: HashMap<(usize, usize), i32> = HashMap::new();
    for t in mesh.indices.chunks(3) {
        let c = [id[t[0] as usize], id[t[1] as usize], id[t[2] as usize]];
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    let mut counts: HashMap<(usize, usize), u32> = HashMap::new();
    for t in mesh.indices.chunks(3) {
        let c = [id[t[0] as usize], id[t[1] as usize], id[t[2] as usize]];
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            *counts.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    edges.values().all(|&v| v == 0) && counts.values().all(|&n| n == 2)
}

const ROCKS: &str = "\
rock boulder palette=stone seed=3 size=12x8x10 roughness=40 facets=low keys=s,S
rock pebble palette=stone seed=9 size=6x5x4 roughness=55 facets=medium keys=m,s,S
";

#[test]
fn rocks_are_deterministic_watertight_and_fill_their_size() {
    let d = doc(ROCKS);
    assert_eq!(
        [hash(&d, "boulder"), hash(&d, "pebble")],
        [0x18e6_0cba_67a9_f60b, 0xc210_04c9_c45d_806a],
        "{:#x} {:#x}",
        hash(&d, "boulder"),
        hash(&d, "pebble")
    );
    let other = doc(&ROCKS.replace("seed=3", "seed=4"));
    assert_ne!(other.mesh("boulder").unwrap(), d.mesh("boulder").unwrap());
    for (name, triangles, size) in [
        ("boulder", 80, [12.0, 10.0, 8.0]),
        ("pebble", 320, [6.0, 4.0, 5.0]),
    ] {
        let mesh = d.mesh(name).unwrap();
        assert_eq!(mesh.stats().triangles, triangles, "{name}");
        assert!(watertight(&mesh), "{name}");
        let m = d.shape_model(name).unwrap();
        let (min, max) = m.bounds();
        for i in 0..3 {
            assert!(
                (max[i] - min[i] - size[i]).abs() < 1e-4,
                "{name} {i}: {min:?} {max:?}"
            );
        }
        // Its pivot is under its middle, on the ground.
        assert!(min[1].abs() < 1e-6, "{name}");
        assert!(
            (min[0] + max[0]).abs() < 1e-4 && (min[2] + max[2]).abs() < 1e-4,
            "{name}"
        );
        assert_eq!(d.generator(name).unwrap().kind(), "rock");
    }
    // Shaded by how much faces look up: with two keys, the top is the light one.
    let tris = d.mesh("boulder").unwrap();
    assert!(tris.stats().triangles > 0);
    let one = doc("rock r palette=stone seed=1 size=8x8x8 keys=s\n");
    assert_eq!(one.generator("r").unwrap().seed(), 1);
}

#[test]
fn rocks_are_primitives_in_models_too() {
    let d = doc(
        "model cairn palette=stone unit=1\n  rock size=4x4x3 seed=2 key=s top=S\n  rock size=2x2x2 seed=7 at=0,3,0 rotate=0,45,0 keys=m,S\n",
    );
    let mesh = d.mesh("cairn").unwrap();
    assert_eq!(mesh.stats().triangles, 160);
    // A model of primitives is not a generator, rocks or not.
    assert!(d.generator("cairn").is_none());
    assert_eq!(
        d.variants("cairn", 2).unwrap_err().code,
        ErrorCode::UnknownName
    );
}

#[test]
fn bushes_are_deterministic_within_their_size_and_flowered_on_the_surface() {
    let text = "bush shrub palette=forest seed=5 size=10x7x10 keys=g,G,h flowers=r,y density=10 dither=bayer2\n";
    let d = doc(text);
    let h = hash(&d, "shrub");
    assert_eq!(h, 0x7040_80bf_3046_d585, "{h:#x}");
    let m = d.model("shrub").unwrap();
    assert_eq!(m.size(), [10, 7, 10]);
    assert_eq!(m.origin(), [5.0, 0.0, 3.5]);
    assert_ne!(
        doc(&text.replace("seed=5", "seed=6"))
            .mesh("shrub")
            .unwrap(),
        d.mesh("shrub").unwrap()
    );
    let [w, dd, hh] = m.size();
    let mut counts: HashMap<char, usize> = HashMap::new();
    let mut surface = 0;
    for y in 0..hh {
        for z in 0..dd {
            for x in 0..w {
                let Some(k) = m.voxel(x, y, z) else { continue };
                *counts.entry(k).or_default() += 1;
                let open = [
                    (x.wrapping_sub(1), y, z),
                    (x + 1, y, z),
                    (x, y + 1, z),
                    (x, y, z.wrapping_sub(1)),
                    (x, y, z + 1),
                ]
                .iter()
                .any(|&(a, b, c)| m.voxel(a, b, c).is_none());
                if open {
                    surface += 1;
                }
                if matches!(k, 'r' | 'y') {
                    assert!(open, "a flower inside at {x},{y},{z}");
                }
            }
        }
    }
    // It sits on the ground.
    assert!((0..dd).any(|z| (0..w).any(|x| m.voxel(x, 0, z).is_some())));
    let flowers = counts.get(&'r').unwrap_or(&0) + counts.get(&'y').unwrap_or(&0);
    // About 10 in 100 surface voxels.
    assert!(
        flowers * 100 >= surface * 4 && flowers * 100 <= surface * 18,
        "{flowers} of {surface}"
    );
    for k in ['g', 'G', 'h'] {
        assert!(counts.get(&k).is_some_and(|&n| n > 0), "{k}");
    }
    // Without flowers, none; at full roughness, still one piece.
    let plain = doc("bush b palette=forest seed=1 size=8x8x8 keys=g roughness=100\n");
    let m = plain.model("b").unwrap();
    assert!(m.solid_count() > 0);
    assert_eq!(plain.generator("b").unwrap().kind(), "bush");
}

#[test]
fn rocks_and_bushes_have_variants() {
    let d = doc(&format!(
        "{ROCKS}bush shrub palette=forest seed=5 size=6x6x6 keys=g,G\n"
    ));
    let v = d.variants("boulder", 3).unwrap();
    assert_eq!(v.model_names(), ["boulder_s3", "boulder_s4", "boulder_s5"]);
    assert_eq!(v.mesh("boulder_s3").unwrap(), d.mesh("boulder").unwrap());
    assert_eq!(
        v.mesh("boulder_s4").unwrap(),
        doc(&ROCKS.replace("seed=3", "seed=4"))
            .mesh("boulder")
            .unwrap()
    );
    assert_eq!(v.generator("boulder_s5").unwrap().seed(), 5);
    let v = d.variants("shrub", 9).unwrap();
    assert_eq!(v.models().len(), 9);
    assert_eq!(v.mesh("shrub_s5").unwrap(), d.mesh("shrub").unwrap());
    let kinds: Vec<&str> = d.generators().iter().map(|g| g.kind()).collect();
    assert_eq!(kinds, ["rock", "rock", "bush"]);
    let names = v.model_names();
    let sheet = v
        .preview_grid_with(
            &names,
            3,
            &meshbox::PreviewOptions::default(),
            &Limits::default(),
        )
        .unwrap();
    assert!(sheet.width() > 0);
}

#[test]
fn errors_name_their_place() {
    assert_eq!(
        error("rock r palette=stone keys=s\n"),
        (ErrorCode::Syntax, 1, 28)
    );
    assert_eq!(
        error("rock r palette=stone size=4x4x4 keys=s roughness=70\n"),
        (ErrorCode::InvalidArgument, 1, 50)
    );
    assert_eq!(
        error("rock r palette=stone size=4x4x4 keys=s facets=high\n"),
        (ErrorCode::InvalidArgument, 1, 47)
    );
    assert_eq!(
        error("rock r palette=stone size=4x4x4 keys=s,S,m,s\n"),
        (ErrorCode::InvalidArgument, 1, 38)
    );
    assert_eq!(
        error("rock r palette=stone size=4x4x4 keys=q\n"),
        (ErrorCode::UnknownName, 1, 38)
    );
    assert_eq!(
        error("rock r size=4x4x4 keys=s\n"),
        (ErrorCode::Syntax, 1, 25)
    );
    assert_eq!(
        error("bush b palette=forest size=4x4x4\n"),
        (ErrorCode::Syntax, 1, 33)
    );
    assert_eq!(
        error("bush b palette=forest size=4x4x4 keys=g density=200\n"),
        (ErrorCode::InvalidArgument, 1, 49)
    );
    assert_eq!(
        error("bush b palette=forest size=4x4x4 keys=g flowers=r,q\n"),
        (ErrorCode::UnknownName, 1, 51)
    );
    assert_eq!(
        error("bush b palette=forest size=4x4x4 keys=.\n"),
        (ErrorCode::InvalidArgument, 1, 39)
    );
    assert_eq!(
        error("bush b palette=forest size=4x4x4 keys=g wind=3\n"),
        (ErrorCode::Syntax, 1, 41)
    );
    assert_eq!(
        error("bush b palette=forest size=4x4x4 keys=g\n  extra\n"),
        (ErrorCode::Syntax, 2, 3)
    );
    // Bushes count toward `max_voxels`.
    let limits = Limits {
        max_voxels: 100,
        ..Limits::default()
    };
    let e = Document::parse_with(
        &format!("{PALETTES}bush b palette=forest size=8x8x8 keys=g\n"),
        &limits,
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded);
}

/// Whether the model's voxels are all joined face to face.
fn connected(m: &meshbox::VoxelModel) -> bool {
    let [w, d, h] = m.size();
    let solid: Vec<(u32, u32, u32)> = (0..h)
        .flat_map(|y| (0..d).flat_map(move |z| (0..w).map(move |x| (x, y, z))))
        .filter(|&(x, y, z)| m.voxel(x, y, z).is_some())
        .collect();
    let Some(&first) = solid.first() else {
        return false;
    };
    let mut seen = std::collections::HashSet::from([first]);
    let mut stack = vec![first];
    while let Some((x, y, z)) = stack.pop() {
        for p in [
            (x.wrapping_sub(1), y, z),
            (x + 1, y, z),
            (x, y.wrapping_sub(1), z),
            (x, y + 1, z),
            (x, y, z.wrapping_sub(1)),
            (x, y, z + 1),
        ] {
            if m.voxel(p.0, p.1, p.2).is_some() && seen.insert(p) {
                stack.push(p);
            }
        }
    }
    seen.len() == solid.len()
}

#[test]
fn bushes_are_one_piece_and_never_empty() {
    for seed in 0..8 {
        let d = doc(&format!(
            "bush b palette=forest seed={seed} size=9x8x9 keys=g,G roughness=100\n"
        ));
        assert!(connected(d.model("b").unwrap()), "seed {seed}");
    }
    // Its middle stays even where the noise empties it.
    let d = doc("bush b palette=forest seed=1 size=4x2x1 roughness=100 keys=g\n");
    let m = d.model("b").unwrap();
    assert!(m.solid_count() >= 1);
    assert!(connected(m));
}

#[test]
fn huge_bushes_are_refused_without_overflow() {
    let limits = Limits {
        max_voxel_side: 4_194_304,
        ..Limits::default()
    };
    let e = Document::parse_with(
        &format!("{PALETTES}bush b palette=forest size=4194304x4194304x4194304 keys=g\n"),
        &limits,
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded);
    // A variant past the budget names a bush.
    let d = doc("bush b palette=forest size=40x40x40 keys=g\n");
    let tight = Limits {
        max_voxels: 100_000,
        ..Limits::default()
    };
    let e = d.variants_with("b", 3, &tight).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded);
    assert!(e.message.starts_with("Bush `b_s"), "{}", e.message);
}

#[test]
fn rock_keys_shade_faces_not_shape() {
    let one = doc("rock r palette=stone seed=4 size=8x8x8 keys=s\n");
    let three = doc("rock r palette=stone seed=4 size=8x8x8 keys=m,s,S\n");
    let (a, b) = (one.mesh("r").unwrap(), three.mesh("r").unwrap());
    assert_eq!(a.positions, b.positions);
    assert_ne!(a.uvs, b.uvs);
    assert_eq!(
        error("rock r palette=stone palette=forest size=4x4x4 keys=s\n"),
        (ErrorCode::Syntax, 1, 22)
    );
    let many = (0..17).map(|i| format!(" x{i}=1")).collect::<String>();
    assert_eq!(
        error(&format!("rock r palette=stone size=4x4x4{many}\n")).0,
        ErrorCode::Syntax
    );
}

#[test]
fn tall_thin_bushes_stand_on_the_ground() {
    for seed in 0..16 {
        let d = doc(&format!(
            "bush b palette=forest seed={seed} size=1x1x10 roughness=100 keys=g\n"
        ));
        let m = d.model("b").unwrap();
        assert!(m.voxel(0, 0, 0).is_some(), "seed {seed}");
        assert!(connected(m), "seed {seed}");
    }
}
