//! The seeded tree generator (#29).

mod common;

use meshbox::{Document, ErrorCode, Limits, PreviewOptions};

const FOREST: &str = "\
palette forest
  t #5a3a22
  T #7a5232
  g #2f5e2a
  G #4f8a3a
  h #7fb24e
  . transparent
";

const OAK: &str = "\
tree oak palette=forest seed=12 unit=0.0625
  trunk   height=24 radius=3 taper=0.6 key=t segments=6
  branch  levels=2 count=3 angle=35 length=0.6 jitter=20 key=T
  leaves  style=blob size=10 keys=g,G,h dither=bayer4
";

fn doc(text: &str) -> Document {
    Document::parse(&format!("{FOREST}{text}")).unwrap()
}

fn error(text: &str) -> meshbox::Error {
    Document::parse(&format!("{FOREST}{text}")).unwrap_err()
}

/// Whether the model's solid voxels are one piece, joined face to face.
fn joined(model: &meshbox::VoxelModel) -> bool {
    let [w, d, h] = model.size();
    let solid = |x: u32, y: u32, z: u32| model.voxel(x, y, z).is_some();
    let total = model.solid_count();
    let mut seen = vec![false; (w * d * h) as usize];
    let index = |x: u32, y: u32, z: u32| ((y * d + z) * w + x) as usize;
    let start = (0..h)
        .flat_map(|y| (0..d).flat_map(move |z| (0..w).map(move |x| (x, y, z))))
        .find(|&(x, y, z)| solid(x, y, z))
        .unwrap();
    let mut stack = vec![start];
    seen[index(start.0, start.1, start.2)] = true;
    let mut count = 0;
    while let Some((x, y, z)) = stack.pop() {
        count += 1;
        let near = [
            (x.wrapping_sub(1), y, z),
            (x + 1, y, z),
            (x, y.wrapping_sub(1), z),
            (x, y + 1, z),
            (x, y, z.wrapping_sub(1)),
            (x, y, z + 1),
        ];
        for (a, b, c) in near {
            if a < w && b < h && c < d && solid(a, b, c) && !seen[index(a, b, c)] {
                seen[index(a, b, c)] = true;
                stack.push((a, b, c));
            }
        }
    }
    count == total
}

#[test]
fn the_same_seed_gives_the_same_bytes_and_two_seeds_differ() {
    let d = doc(OAK);
    let model = d.model("oak").unwrap();
    assert_eq!(model.size(), [39, 35, 50]);
    // The trunk's foot is the origin.
    assert_eq!(model.origin(), [21.0, 0.0, 18.0]);
    assert_eq!(model.unit(), 0.0625);
    let hash = common::fnv(&d.mesh("oak").unwrap().to_bytes());
    assert_eq!(hash, 0x84be_2677_08d6_e34b, "{hash:#x}");
    assert_eq!(doc(OAK).mesh("oak").unwrap(), d.mesh("oak").unwrap());
    let other = doc(&OAK.replace("seed=12", "seed=13"));
    assert_ne!(other.mesh("oak").unwrap(), d.mesh("oak").unwrap());
    let tree = d.generator("oak").unwrap();
    assert_eq!((tree.name(), tree.seed()), ("oak", 12));
    assert_eq!(d.generators().len(), 1);
}

#[test]
fn trees_have_count_to_the_levels_tips_each_in_its_leaves() {
    for (levels, count) in [(0, 3), (1, 1), (1, 5), (2, 3), (3, 2), (2, 8)] {
        let text = format!(
            "tree t palette=forest seed=7\n  trunk height=16 radius=2 key=t\n  branch levels={levels} count={count} angle=40 length=0.7 jitter=30\n  leaves size=5 keys=g,G\n"
        );
        let d = doc(&text);
        let tree = d.generator("t").unwrap();
        let model = d.model("t").unwrap();
        assert_eq!(
            tree.tips().len(),
            (count as usize).pow(levels),
            "{levels} {count}"
        );
        // Wood, branches and leaves are one piece: every blob touches its branch.
        assert!(joined(model), "{levels} {count}");
        for tip in tree.tips() {
            let at = tip.map(|v| v.floor() as u32);
            let key = model.voxel(at[0], at[1], at[2]);
            assert!(key.is_some(), "{levels} {count}: {tip:?}");
            // Leaves around the tip: within 2 voxels of it, a third of the voxels at least,
            // the rest wood or the air of a thin blob.
            let near = |x: u32, y: u32, z: u32| {
                let c = [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5];
                (0..3).map(|i| (c[i] - tip[i]).powi(2)).sum::<f32>() <= 4.0
            };
            let (mut leaves, mut all) = (0, 0);
            for y in at[1].saturating_sub(3)..at[1] + 3 {
                for z in at[2].saturating_sub(3)..at[2] + 3 {
                    for x in at[0].saturating_sub(3)..at[0] + 3 {
                        if near(x, y, z) {
                            all += 1;
                            if matches!(model.voxel(x, y, z), Some('g' | 'G')) {
                                leaves += 1;
                            }
                        }
                    }
                }
            }
            assert!(
                3 * leaves > all,
                "{levels} {count}: {tip:?} {leaves} of {all}"
            );
        }
        let wood = (0..model.size()[2])
            .flat_map(|y| {
                (0..model.size()[1]).flat_map(move |z| (0..model.size()[0]).map(move |x| (x, y, z)))
            })
            .filter(|&(x, y, z)| model.voxel(x, y, z) == Some('t'))
            .count();
        assert!(wood > 0);
    }
    // Without a branch line, one tip: the trunk's top.
    let d = doc("tree t palette=forest\n  trunk height=10 key=t\n");
    let tree = d.generator("t").unwrap();
    assert_eq!(tree.tips().len(), 1);
    let model = d.model("t").unwrap();
    assert_eq!(model.size()[2], 10);
    assert_eq!(tree.tips()[0][1], 10.0);
}

#[test]
fn leaves_shade_from_low_to_high_and_cards_cross() {
    let d = doc(
        "tree t palette=forest seed=1\n  trunk height=4 radius=1 key=t\n  leaves size=12 keys=g,G,h\n",
    );
    let m = d.model("t").unwrap();
    let [w, depth, h] = m.size();
    let at_height = |key: char| {
        (0..h)
            .filter(|&y| (0..depth).any(|z| (0..w).any(|x| m.voxel(x, y, z) == Some(key))))
            .collect::<Vec<_>>()
    };
    let (low, mid, high) = (at_height('g'), at_height('G'), at_height('h'));
    assert!(low.first() < mid.first() && mid.first() < high.first());
    assert!(low.last() < high.last());
    // Cards: two crossed slabs a voxel thick.
    let d = doc(
        "tree t palette=forest\n  trunk height=6 radius=1 key=t\n  leaves style=cards size=6 keys=g\n",
    );
    let m = d.model("t").unwrap();
    let tip = d.generator("t").unwrap().tips()[0].map(|v| v.floor() as u32);
    let leaves = m.solid_count()
        - (0..m.size()[2])
            .map(|y| {
                (0..m.size()[1])
                    .flat_map(|z| (0..m.size()[0]).map(move |x| (x, z)))
                    .filter(|&(x, z)| m.voxel(x, y, z) == Some('t'))
                    .count()
            })
            .sum::<usize>();
    // 7 by 7 squares, crossing on a column of 7, less the trunk's voxels they hold.
    assert!(leaves > 0 && leaves <= 2 * 49 - 7, "{leaves}");
    assert_eq!(m.voxel(tip[0] + 2, tip[1], tip[2]), Some('g'));
    assert_eq!(m.voxel(tip[0], tip[1], tip[2] + 2), Some('g'));
    assert_eq!(m.voxel(tip[0] + 2, tip[1], tip[2] + 2), None);
}

#[test]
fn variants_grow_the_seeds_after_the_tree_s() {
    let d = doc(OAK);
    let v = d.variants("oak", 4).unwrap();
    assert_eq!(
        v.model_names(),
        ["oak_s12", "oak_s13", "oak_s14", "oak_s15"]
    );
    assert_eq!(v.mesh("oak_s12").unwrap(), d.mesh("oak").unwrap());
    assert_eq!(
        v.mesh("oak_s13").unwrap(),
        doc(&OAK.replace("seed=12", "seed=13")).mesh("oak").unwrap()
    );
    assert_eq!(v.generator("oak_s14").unwrap().seed(), 14);
    assert_eq!(v.palettes(), d.palettes());
    // Seeds wrap.
    let top = doc(&OAK.replace("seed=12", &format!("seed={}", u64::MAX)));
    assert_eq!(
        top.variants("oak", 2).unwrap().model_names(),
        [format!("oak_s{}", u64::MAX), "oak_s0".to_owned()]
    );
    let e = d.variants("nothing", 2).unwrap_err();
    assert_eq!(e.code, ErrorCode::UnknownName);
    let plain = doc(&format!(
        "{OAK}voxels dot 1x1x1 palette=forest\n  level 0\n    g\n"
    ));
    let e = plain.variants("dot", 2).unwrap_err();
    assert_eq!(e.code, ErrorCode::UnknownName);
    assert!(e.message.contains("not generated"), "{}", e.message);
    assert_eq!(
        d.variants("oak", 0).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        d.variants("oak", 257).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    // Variants count toward the voxel limit together.
    let limits = Limits {
        max_voxels: 39 * 35 * 50 * 2,
        ..Limits::default()
    };
    assert_eq!(
        d.variants_with("oak", 9, &limits).unwrap_err().code,
        ErrorCode::LimitExceeded
    );
    // A grid sheet of nine seeds, three a row.
    let names = v.model_names();
    let sheet = v
        .preview_grid_with(
            &names,
            2,
            &PreviewOptions {
                scale: 2,
                grid: false,
                pivots: false,
                frame_step: None,
            },
            &Limits::default(),
        )
        .unwrap();
    assert!(sheet.width() > 2 * 60 && sheet.height() > 2 * 60);
}

#[test]
fn a_tree_is_a_voxel_model_for_derivations_and_uses() {
    let d = doc(&format!(
        "{OAK}voxels small = oak:scale(2):flip_x\nmodel grove palette=forest unit=1\n  part a use=oak at=0,0,0\n  part b use=oak at=4,0,0 rotate=0,90,0\n"
    ));
    assert_eq!(d.model("small").unwrap().unit(), 0.125);
    assert_eq!(d.model_names(), ["oak", "small", "grove"]);
    let export = d.export().unwrap();
    assert_eq!(export.nodes("grove").len(), 3);
}

#[test]
fn errors_name_their_place() {
    let at = |text: &str| {
        let e = error(text);
        let p = e.position.unwrap();
        (e.code, p.line - 7, p.column)
    };
    assert_eq!(
        at("tree t palette=forest\n  branch levels=1\n"),
        (ErrorCode::Syntax, 1, 6)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=0 key=t\n"),
        (ErrorCode::InvalidArgument, 2, 16)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=t\n  trunk height=4 key=t\n"),
        (ErrorCode::DuplicateName, 3, 3)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=x\n"),
        (ErrorCode::UnknownName, 2, 22)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=.\n"),
        (ErrorCode::InvalidArgument, 2, 22)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=t\n  leaves keys=g,,G\n"),
        (ErrorCode::Syntax, 3, 17)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=t\n  leaves keys=g,q\n"),
        (ErrorCode::UnknownName, 3, 17)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=t\n  leaves keys=g style=round\n"),
        (ErrorCode::InvalidArgument, 3, 23)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=t\n  branch levels=5 count=8\n"),
        (ErrorCode::LimitExceeded, 3, 17)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=t\n  branch spin=3\n"),
        (ErrorCode::Syntax, 3, 10)
    );
    assert_eq!(
        at("tree t palette=forest\n  trunk height=4 key=t\n  roots depth=3\n"),
        (ErrorCode::Syntax, 3, 3)
    );
    assert_eq!(
        at("tree t palette=forest wind=3\n  trunk height=4 key=t\n"),
        (ErrorCode::Syntax, 1, 23)
    );
    assert_eq!(
        at("tree t palette=nope\n  trunk height=4 key=t\n"),
        (ErrorCode::UnknownName, 1, 16)
    );
    assert_eq!(
        at("tree t palette=forest seed=-1\n  trunk height=4 key=t\n"),
        (ErrorCode::InvalidArgument, 1, 28)
    );
    // Too tall for the side limit.
    let limits = Limits {
        max_voxel_side: 32,
        ..Limits::default()
    };
    let e = Document::parse_with(
        &format!("{FOREST}tree t palette=forest\n  trunk height=40 key=t\n"),
        &limits,
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.position.unwrap().line - 7),
        (ErrorCode::LimitExceeded, 1)
    );
    // Trees count toward `max_voxels`.
    let limits = Limits {
        max_voxels: 1000,
        ..Limits::default()
    };
    let e = Document::parse_with(&format!("{FOREST}{OAK}"), &limits).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded);
}

#[test]
fn review_cases_thin_trunks_work_and_the_ground() {
    // A thin square trunk still has wood in every layer, joined to its branch.
    for text in [
        "tree t palette=forest\n  trunk height=6 radius=0.5 segments=4 key=t\n",
        "tree t palette=forest\n  trunk height=24 radius=2 taper=0 segments=4 key=t\n  branch levels=1 count=1 angle=0 length=0.5\n",
    ] {
        let d = doc(text);
        let m = d.model("t").unwrap();
        for y in 0..m.size()[2] {
            assert!(
                (0..m.size()[1]).any(|z| (0..m.size()[0]).any(|x| m.voxel(x, y, z).is_some())),
                "{text}: layer {y}"
            );
        }
        assert!(joined(m), "{text}");
    }
    // Many large parts in a small grid are refused before they are drawn.
    let e = error(
        "tree t palette=forest\n  trunk height=16 key=t\n  branch levels=4 count=8 angle=0 length=1\n  leaves style=blob size=100 keys=g\n",
    );
    assert_eq!(e.code, ErrorCode::LimitExceeded);
    assert!(e.message.contains("test more than"), "{}", e.message);
    // A tree without a trunk keeps its name: a model built on it is not unknown.
    let errors = meshbox::check(&format!(
        "{FOREST}tree bare palette=forest\n  leaves keys=g\nvoxels copy = bare:flip_x\n"
    ));
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, ErrorCode::Syntax);
}
