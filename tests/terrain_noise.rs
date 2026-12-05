//! Procedural heights: seeded noise and edits (#25).

use meshbox::{Document, ErrorCode};

const PALETTE: &str = "palette p\n  g #00ff00\n";

fn doc(text: &str) -> Document {
    let text = format!("{PALETTE}{text}");
    Document::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn heights(d: &Document, name: &str) -> Vec<f32> {
    let t = d.terrain(name).unwrap();
    let [w, depth] = t.size();
    (0..=depth)
        .flat_map(|z| (0..=w).map(move |x| (x, z)))
        .map(|(x, z)| t.height(x, z).unwrap())
        .collect()
}

/// The noise of the fixture: three octaves over a 16 × 16 grid.
const FIXTURE: &str =
    "terrain n 16x16 palette=p key=g\n  noise cell=8 octaves=3 roughness=50 seed=7 range=0..1\n";

#[test]
fn noise_is_pinned_against_a_committed_fixture() {
    let got: Vec<String> = heights(&doc(FIXTURE), "n")
        .chunks(17)
        .map(|row| {
            let words: Vec<String> = row.iter().map(|h| format!("{:08x}", h.to_bits())).collect();
            words.join(" ")
        })
        .collect();
    let got = got.join("\n") + "\n";
    if std::env::var_os("MESHBOX_BLESS").is_some() {
        std::fs::write("tests/fixtures/terrain-noise.txt", &got).unwrap();
        return;
    }
    let committed = include_str!("fixtures/terrain-noise.txt").replace("\r\n", "\n");
    assert!(
        got == committed,
        "the noise changed: that is a breaking change for the CHANGELOG; bless with `MESHBOX_BLESS=1 cargo test --test terrain_noise`"
    );
}

#[test]
fn the_same_seed_gives_the_same_heights_and_another_seed_others() {
    let text = |seed: u32| {
        format!(
            "terrain hills 32x32 palette=p key=g\n  noise cell=8 octaves=4 roughness=60 seed={seed} range=-1..3\n  raise at=11.5,9 radius=7.25 by=1.5\n"
        )
    };
    let a = heights(&doc(&text(7)), "hills");
    assert_eq!(a, heights(&doc(&text(7)), "hills"));
    assert_ne!(a, heights(&doc(&text(8)), "hills"));
    assert!(
        a.iter().all(|h| (-1.0..3.0).contains(h)),
        "within the range"
    );
    // The mesh is pinned too.
    let mesh = doc(&text(7)).mesh("hills").unwrap();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in mesh.to_bytes() {
        hash = (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    assert_eq!(hash, 0x47a8_b883_2729_47a4, "{hash:#x}");
}

#[test]
fn noise_lies_on_its_lattice_and_is_smooth_between() {
    // One octave: the lattice points are the corners `cell` apart; the values between
    // stay between their neighbors' extremes.
    let d = doc("terrain n 8x1 palette=p key=g\n  noise cell=4 seed=1 range=0..1\n");
    let h = heights(&d, "n");
    let (a, b) = (h[0], h[4]);
    for &v in &h[1..4] {
        assert!(v >= a.min(b) - 1e-6 && v <= a.max(b) + 1e-6, "{h:?}");
    }
}

#[test]
fn edits_apply_in_order() {
    let d = doc("\
terrain t 20x20 palette=p key=g
  noise cell=4 octaves=2 seed=3 range=0..2
  raise at=5,5 radius=3 by=2
  lower at=15,5 radius=2.5 by=1
  flatten at=10,14 radius=4 to=1
  set at=0,20 to=-3
  heights
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000040000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
    000000000000000000000
");
    let base = doc("terrain t 20x20 palette=p key=g\n  noise cell=4 octaves=2 seed=3 range=0..2\n");
    let (h, b) = (heights(&d, "t"), heights(&base, "t"));
    let at = |x: usize, z: usize| z * 21 + x;
    // A bump adds its full height at its center, and nothing at its radius or past it.
    assert_eq!(h[at(5, 5)], b[at(5, 5)] + 2.0);
    assert_eq!(h[at(8, 5)], b[at(8, 5)]);
    assert!(h[at(6, 5)] > b[at(6, 5)] && h[at(6, 5)] < b[at(6, 5)] + 2.0);
    assert_eq!(h[at(15, 5)], b[at(15, 5)] - 1.0);
    // The grid adds on top of the flattened plot: its one corner is up 4 steps.
    for z in 0..=20 {
        for x in 0..=20 {
            let (dx, dz) = (x as f32 - 10.0, z as f32 - 14.0);
            if dx * dx + dz * dz <= 16.0 {
                let expect = if (x, z) == (10, 14) { 2.0 } else { 1.0 };
                assert_eq!(h[at(x, z)], expect, "{x},{z}");
            }
        }
    }
    assert_eq!(h[at(0, 20)], -3.0);
}

#[test]
fn flatten_levels_every_corner_inside_its_radius() {
    let d = doc("\
terrain t 40x40 palette=p key=g
  noise cell=8 octaves=3 seed=11 range=0..6
  flatten at=17.5,22.25 radius=6.5 to=2.5
");
    let t = d.terrain("t").unwrap();
    for z in 0..=40u32 {
        for x in 0..=40u32 {
            let (dx, dz) = (x as f64 - 17.5, z as f64 - 22.25);
            if dx * dx + dz * dz <= 6.5 * 6.5 {
                assert_eq!(t.height(x, z), Some(2.5), "{x},{z}");
            }
        }
    }
}

#[test]
fn a_large_terrain_builds_quickly() {
    let text = format!(
        "{PALETTE}terrain big 256x256 palette=p key=g\n  noise cell=32 octaves=4 roughness=50 seed=1 range=0..8\n  raise at=100,100 radius=30 by=4\n  flatten at=200,60 radius=20 to=3\n"
    );
    let start = std::time::Instant::now();
    let d = Document::parse(&text).unwrap();
    let mesh = d.mesh("big").unwrap();
    let elapsed = start.elapsed();
    assert_eq!(mesh.stats().triangles, 2 * 256 * 256);
    // Timed in release builds, as CI runs them.
    if !cfg!(debug_assertions) {
        assert!(elapsed.as_millis() < 200, "{elapsed:?}");
    }
}

#[test]
fn edit_errors_name_their_place() {
    let at = |text: &str| {
        let e = Document::parse(&format!("{PALETTE}{text}")).unwrap_err();
        let p = e.position.unwrap();
        (e.code, p.line - 2, p.column)
    };
    let t = "terrain t 4x4 palette=p key=g\n";
    assert_eq!(
        at(&format!("{t}  noise cell=0 range=0..1\n")),
        (ErrorCode::InvalidArgument, 2, 14)
    );
    assert_eq!(
        at(&format!("{t}  noise cell=4\n")),
        (ErrorCode::Syntax, 2, 15)
    );
    assert_eq!(
        at(&format!("{t}  noise cell=4 range=2..1\n")),
        (ErrorCode::InvalidArgument, 2, 22)
    );
    assert_eq!(
        at(&format!("{t}  noise cell=4 range=1-2\n")),
        (ErrorCode::Syntax, 2, 22)
    );
    assert_eq!(
        at(&format!("{t}  noise cell=4 octaves=9 range=0..1\n")),
        (ErrorCode::InvalidArgument, 2, 24)
    );
    assert_eq!(
        at(&format!("{t}  noise cell=4 scale=2 range=0..1\n")),
        (ErrorCode::Syntax, 2, 16)
    );
    assert_eq!(
        at(&format!("{t}  raise at=1,1 radius=0 by=1\n")),
        (ErrorCode::InvalidArgument, 2, 23)
    );
    assert_eq!(
        at(&format!("{t}  lower at=1,1 radius=2 by=-1\n")),
        (ErrorCode::InvalidArgument, 2, 28)
    );
    assert_eq!(
        at(&format!("{t}  flatten at=1 radius=2 to=1\n")),
        (ErrorCode::Syntax, 2, 14)
    );
    assert_eq!(
        at(&format!("{t}  set at=5,1 to=1\n")),
        (ErrorCode::InvalidArgument, 2, 10)
    );
    assert_eq!(
        at(&format!("{t}  set at=1,1 to=1 to=2\n")),
        (ErrorCode::Syntax, 2, 19)
    );
    assert_eq!(at(&format!("{t}  set 1,1\n")), (ErrorCode::Syntax, 2, 7));
}

#[test]
fn edits_are_bounded_and_corners_whole() {
    // `set` takes whole corners: a decimal that would round onto one is refused.
    let e = Document::parse(&format!(
        "{PALETTE}terrain t 4x4 palette=p key=g\n  set at=4.0000001,0 to=1\n"
    ))
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    // Edits walk at most 16 times `max_terrain_vertices` corners, octaves counted: here 1600.
    let limits = meshbox::Limits {
        max_terrain_vertices: 100,
        ..meshbox::Limits::default()
    };
    // 25 corners, 8 octaves: 200; then 56 bumps of 25 reach 1600.
    let ok = "terrain t 4x4 palette=p key=g\n  noise cell=2 octaves=8 range=0..1\n";
    assert!(Document::parse_with(&format!("{PALETTE}{ok}"), &limits).is_ok());
    let mut text = format!("{PALETTE}{ok}");
    for _ in 0..60 {
        text.push_str("  raise at=1,1 radius=1 by=1\n");
    }
    let e = Document::parse_with(&text, &limits).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded);
    // The 57th bump is the first past the limit: line 2 + 2 + 57.
    assert_eq!(e.position.unwrap().line, 61);
    // Too many options are refused before they are compared.
    let mut line = String::from("  set");
    for i in 0..20 {
        line.push_str(&format!(" o{i}=1"));
    }
    let e =
        Document::parse(&format!("{PALETTE}terrain t 4x4 palette=p key=g\n{line}\n")).unwrap_err();
    assert_eq!(e.code, ErrorCode::Syntax);
}
