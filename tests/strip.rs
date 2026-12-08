//! Animation strips in the preview (#34).
mod common;

use meshbox::{Document, ErrorCode, Limits, PreviewOptions, png};

const SHOWCASE: &str = include_str!("../examples/showcase.meshbox");

fn showcase() -> Document {
    Document::parse(SHOWCASE).unwrap()
}

fn options(frame_step: Option<u32>) -> PreviewOptions {
    options_at(8, frame_step)
}

fn options_at(scale: u32, frame_step: Option<u32>) -> PreviewOptions {
    PreviewOptions {
        scale,
        frame_step,
        ..PreviewOptions::default()
    }
}

#[test]
fn the_showcase_strips_are_pinned() {
    // The same pixels on every platform: the poses come from the crate's own
    // trigonometry, and the rasterizer is fixed-point.
    let d = showcase();
    let hash = |name: &str| {
        common::fnv(&png::encode(
            &d.preview_clip(name, &PreviewOptions::default()).unwrap(),
        ))
    };
    let (open, turn) = (hash("treasure_open"), hash("windmill_turn"));
    assert_eq!(open, 0x4be1_7a44_526a_9702, "treasure_open {open:#x}");
    assert_eq!(turn, 0xb956_e8f5_a71a_6b3f, "windmill_turn {turn:#x}");
}

#[test]
fn eight_frames_spread_over_the_clip_by_default() {
    let d = showcase();
    // The windmill's loop is 240 ticks: 8 frames are every 30 ticks, from 0 to 210.
    let spread = d
        .preview_clip("windmill_turn", &PreviewOptions::default())
        .unwrap();
    let every30 = d.preview_clip("windmill_turn", &options(Some(30))).unwrap();
    assert_eq!(spread, every30);
    // Every 240 ticks, the loop draws tick 0 alone: its length shows tick 0 again.
    let one = d
        .preview_clip("windmill_turn", &options(Some(240)))
        .unwrap();
    assert!(one.width() < spread.width() / 4);
    // A `once` clip's strip ends on its last tick: 20 for the chest, every 10 ticks
    // three frames, the last open; every 5 ticks, five.
    let three = d.preview_clip("treasure_open", &options(Some(10))).unwrap();
    let four = d.preview_clip("treasure_open", &options(Some(5))).unwrap();
    assert!(three.width() < four.width());
}

#[test]
fn the_frames_move_as_the_clip_does() {
    let d = Document::parse(
        "palette p\n  w #6b4423\n  k #3b2417\nmodel box palette=p unit=1 origin=0,0,0\n  \
         part base box size=4x4x2 at=-2,0,-2 key=k\n  \
         part lid box size=4x4x1 at=-2,2,-2 key=w pivot=0,0,0\n\
         clip still model=box once\n  lid rotate_x 0:0 8:0\n\
         clip open model=box once\n  lid rotate_x 0:0 8:-90 ease=linear\n",
    )
    .unwrap();
    // Two frames, at ticks 0 and 8, wide enough at 32 pixels a voxel that the frames
    // set the strip's width: the margin, two cells and the gap between them.
    let frames = |name: &str| {
        let image = d.preview_clip(name, &options_at(32, Some(8))).unwrap();
        let cell = (image.width() - 2 * 8 - 8) / 2;
        // Below the clip's label and each frame's tick.
        let top = 8 + (7 + 4) * 2;
        let region = |x0: u32| -> Vec<u8> {
            let mut out = Vec::new();
            for y in top..image.height() - 8 {
                for x in x0..x0 + cell {
                    let c = image.pixel(x, y).unwrap();
                    out.extend([c.r, c.g, c.b, c.a]);
                }
            }
            out
        };
        (region(8), region(8 + cell + 8))
    };
    let (first, last) = frames("still");
    assert_eq!(
        first, last,
        "a clip that moves nothing draws the same frames"
    );
    let (open_first, open_last) = frames("open");
    assert_ne!(open_first, open_last, "the lid turns");
    // Its box holds the lid turned too, so its first frame is drawn smaller.
    assert_ne!(first, open_first);
}

#[test]
fn strips_pose_at_most_max_triangles_together() {
    let text = "palette p\n  w #6b4423\nmodel box palette=p unit=1 origin=0,0,0\n  \
        part base box size=4x4x2 at=-2,0,-2 key=w\n  \
        part lid box size=4x4x1 at=-2,2,-2 key=w pivot=0,0,0\n\
        clip a model=box once\n  lid rotate_x 0:0 8:-90 ease=linear\n\
        clip b model=box once\n  lid rotate_x 0:0 8:-45 ease=linear\n";
    let d = Document::parse(text).unwrap();
    // 24 triangles and 2 parts walked (and the model): 8 frames a strip cost 216.
    let limits = |max_triangles| Limits {
        max_triangles,
        ..Limits::default()
    };
    let both = d
        .preview_with(&PreviewOptions::default(), &limits(450))
        .unwrap();
    let one = d
        .preview_with(&PreviewOptions::default(), &limits(300))
        .unwrap();
    // The second strip does not fit: its row is its label alone.
    assert!(one.height() < both.height());
    let e = d
        .preview_clip_with("a", &PreviewOptions::default(), &limits(215))
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "{e}");
    assert!(
        d.preview_clip_with("a", &PreviewOptions::default(), &limits(216))
            .is_ok()
    );
}

#[test]
fn the_sheet_ends_with_the_strips() {
    let d = showcase();
    let sheet = d.preview(&PreviewOptions::default()).unwrap();
    let without = Document::parse(
        &SHOWCASE
            .lines()
            .filter(|l| {
                !l.starts_with("clip ")
                    && !l.trim_start().starts_with("lid rotate_x")
                    && !l.trim_start().starts_with("sails rotate_z")
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap()
    .preview(&PreviewOptions::default())
    .unwrap();
    assert_eq!(sheet.width(), without.width().max(sheet.width()));
    assert!(sheet.height() > without.height());
    // `--model` sheets draw the strips of their models' clips alone.
    let treasure = d
        .preview_models_with(
            &["treasure"],
            &PreviewOptions::default(),
            &Default::default(),
        )
        .unwrap();
    let barrel = d
        .preview_models_with(&["barrel"], &PreviewOptions::default(), &Default::default())
        .unwrap();
    assert!(treasure.height() > barrel.height() * 2);
}

#[test]
fn strip_options_are_checked() {
    let d = showcase();
    for step in [0, (1 << 20) + 1] {
        let e = d
            .preview_clip("treasure_open", &options(Some(step)))
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e}");
        let e = d.preview(&options(Some(step))).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e}");
    }
    let e = d
        .preview_clip("nothing", &PreviewOptions::default())
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::UnknownName);
    // At most 32 frames, however small the step.
    let many = d.preview_clip("windmill_turn", &options(Some(1))).unwrap();
    let fewer = d.preview_clip("windmill_turn", &options(Some(7))).unwrap();
    assert_eq!(many.width(), fewer.width());
}
