//! Keyframe clips and glTF animation export (#33).
mod common;

use common::json::{self, Json};
use meshbox::{Document, Ease, ErrorCode, Pose, Property};

const CHEST: &str = "\
palette p
  w #6b4423
  k #3b2417
model lid palette=p unit=1 origin=0,0,0
  box size=10x10x2 at=-5,0,-5 key=w
model chest palette=p unit=1 origin=0,0,0
  part base box size=10x10x6 at=-5,0,-5 key=k
  part lid use=lid at=0,6,0 pivot=0,0,-5
  part latch box size=2x2x1 at=2,4,5 key=w pivot=1,2,0
clip chest_open model=chest once tick_rate=60
  lid rotate_x 0:0 12:-100 16:-95 ease=linear
  latch move 0:0,0,0 10:0,2,0 ease=linear
  latch scale 0:1 10:2
clip latch_spin model=chest loop tick_rate=30
  latch rotate_z 0:0 120:360 ease=linear
";

fn doc(text: &str) -> Document {
    Document::parse(text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// The turn of `degrees` about `axis` as a quaternion `[x, y, z, w]`, in `f64`.
fn about(axis: usize, degrees: f64) -> [f64; 4] {
    let half = degrees.to_radians() / 2.0;
    let mut q = [0.0, 0.0, 0.0, half.cos()];
    q[axis] = half.sin();
    q
}

fn close(a: &[f32], b: &[f64], tolerance: f64, what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for (x, y) in a.iter().zip(b) {
        assert!(
            (f64::from(*x) - y).abs() <= tolerance,
            "{what}: {a:?} is not {b:?}"
        );
    }
}

fn pose<'a>(poses: &'a [Pose], node: &str) -> &'a Pose {
    poses
        .iter()
        .find(|p| p.node == node)
        .unwrap_or_else(|| panic!("no pose of `{node}` in {poses:?}"))
}

#[test]
fn a_clip_is_read_as_written() {
    let d = doc(CHEST);
    assert_eq!(d.clips().len(), 2);
    let clip = d.clip("chest_open").unwrap();
    assert_eq!(clip.name(), "chest_open");
    assert_eq!(clip.model(), "chest");
    assert!(!clip.looping());
    assert_eq!(clip.tick_rate(), 60);
    assert_eq!(clip.length(), 16);
    assert_eq!(clip.nodes(), ["chest/lid", "chest/latch"]);
    let spin = d.clip("latch_spin").unwrap();
    assert!(spin.looping());
    assert_eq!(spin.tick_rate(), 30);
    assert_eq!(spin.length(), 120);
    assert_eq!(Property::RotateX.name(), "rotate_x");
    assert_ne!(Ease::Step, Ease::Linear);
}

#[test]
fn sampling_at_keys_and_between_them() {
    let d = doc(CHEST);
    // Before the clip moves, each node is at its pivot, unturned.
    let start = d.sample("chest_open", 0).unwrap();
    assert_eq!(start.len(), 2);
    let lid = pose(&start, "chest/lid");
    assert_eq!(lid.translation, [0.0, 6.0, -5.0]);
    assert_eq!(lid.rotation, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(lid.scale, [1.0; 3]);
    let latch = pose(&start, "chest/latch");
    assert_eq!(latch.translation, [3.0, 6.0, 5.0]);

    // At a key, its value.
    let at12 = d.sample("chest_open", 12).unwrap();
    close(
        &pose(&at12, "chest/lid").rotation,
        &about(0, -100.0),
        1e-6,
        "lid at 12",
    );
    // Between keys, linearly: half way from 0 to -100 at tick 6.
    let at6 = d.sample("chest_open", 6).unwrap();
    close(
        &pose(&at6, "chest/lid").rotation,
        &about(0, -50.0),
        1e-6,
        "lid at 6",
    );
    // From -100 at 12 to -95 at 16: -97.5 at 14.
    let at14 = d.sample("chest_open", 14).unwrap();
    close(
        &pose(&at14, "chest/lid").rotation,
        &about(0, -97.5),
        1e-6,
        "lid at 14",
    );
    // `move` adds to the pivot, in the model's units; `scale` steps by default.
    let latch = pose(&at6, "chest/latch");
    close(&latch.translation, &[3.0, 7.2, 5.0], 1e-6, "latch at 6");
    assert_eq!(latch.scale, [1.0; 3]);
    let at9 = d.sample("chest_open", 9).unwrap();
    assert_eq!(pose(&at9, "chest/latch").scale, [1.0; 3]);
    let at10 = d.sample("chest_open", 10).unwrap();
    assert_eq!(pose(&at10, "chest/latch").scale, [2.0; 3]);
    assert_eq!(pose(&at10, "chest/latch").translation, [3.0, 8.0, 5.0]);

    // A `once` clip stays on its last key.
    let end = d.sample("chest_open", 16).unwrap();
    assert_eq!(d.sample("chest_open", 17).unwrap(), end);
    assert_eq!(d.sample("chest_open", u64::MAX).unwrap(), end);
    close(
        &pose(&end, "chest/lid").rotation,
        &about(0, -95.0),
        1e-6,
        "lid at the end",
    );

    let e = d.sample("nothing", 0).unwrap_err();
    assert_eq!(e.code, ErrorCode::UnknownName);
}

#[test]
fn a_loop_at_its_length_is_tick_zero() {
    let d = doc(CHEST);
    let zero = d.sample("latch_spin", 0).unwrap();
    assert_eq!(d.sample("latch_spin", 120).unwrap(), zero);
    assert_eq!(d.sample("latch_spin", 240).unwrap(), zero);
    assert_eq!(
        d.sample("latch_spin", 150).unwrap(),
        d.sample("latch_spin", 30).unwrap()
    );
    // Half way round, a half turn about Z.
    let half = d.sample("latch_spin", 60).unwrap();
    close(&half[0].rotation, &about(2, 180.0), 1e-6, "half a turn");
    let clip = d.clip("latch_spin").unwrap();
    assert_eq!(clip.local_tick(121), 1);
    assert_eq!(d.clip("chest_open").unwrap().local_tick(121), 16);
}

#[test]
fn turns_combine_x_then_y_then_z() {
    let d = doc(&format!(
        "{CHEST}clip tilt model=chest\n  lid rotate_x 0:90\n  lid rotate_y 0:90\n"
    ));
    let q = d.sample("tilt", 0).unwrap()[0].rotation;
    // q = qy · qx for X first, then Y.
    let (x, y) = (about(0, 90.0), about(1, 90.0));
    let expected = [
        y[3] * x[0] + y[0] * x[3] + y[1] * x[2] - y[2] * x[1],
        y[3] * x[1] - y[0] * x[2] + y[1] * x[3] + y[2] * x[0],
        y[3] * x[2] + y[0] * x[1] - y[1] * x[0] + y[2] * x[3],
        y[3] * x[3] - y[0] * x[0] - y[1] * x[1] - y[2] * x[2],
    ];
    close(&q, &expected, 1e-6, "X then Y");
}

/// A glb's JSON and binary chunk.
fn read(glb: &[u8]) -> (Json, Vec<u8>) {
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc = json::parse(common::glb_json(glb).trim_end_matches(' '));
    let rest = &glb[20 + json_len..];
    assert_eq!(&rest[4..8], b"BIN\0");
    (doc, rest[8..].to_vec())
}

fn floats(bin: &[u8], doc: &Json, accessor: usize) -> Vec<f32> {
    let a = doc.get("accessors").at(accessor);
    let view = doc.get("bufferViews").at(a.get("bufferView").usize());
    let offset = view.get("byteOffset").usize();
    let len = view.get("byteLength").usize();
    bin[offset..offset + len]
        .chunks(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

/// glTF's interpolation of a channel's values at `time`.
fn interpolate(times: &[f32], values: &[f32], width: usize, step: bool, time: f32) -> Vec<f64> {
    let after = times.partition_point(|&t| t <= time);
    let value = |i: usize| -> Vec<f64> {
        values[i * width..(i + 1) * width]
            .iter()
            .map(|&v| f64::from(v))
            .collect()
    };
    if after == 0 {
        return value(0);
    }
    if after == times.len() || step {
        return value(after - 1);
    }
    let (a, b) = (value(after - 1), value(after));
    let f = f64::from(time - times[after - 1]) / f64::from(times[after] - times[after - 1]);
    if width == 4 {
        // Spherical, the shorter way.
        let dot: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        let (b, dot) = if dot < 0.0 {
            (b.iter().map(|v| -v).collect::<Vec<_>>(), -dot)
        } else {
            (b, dot)
        };
        let angle = dot.min(1.0).acos();
        if angle < 1e-9 {
            return a;
        }
        let (wa, wb) = (
            ((1.0 - f) * angle).sin() / angle.sin(),
            (f * angle).sin() / angle.sin(),
        );
        return a.iter().zip(&b).map(|(x, y)| wa * x + wb * y).collect();
    }
    a.iter().zip(&b).map(|(x, y)| x + (y - x) * f).collect()
}

#[test]
fn the_glb_animates_as_sample_does() {
    let d = doc(CHEST);
    let glb = d.glb("chest").unwrap();
    let (json, bin) = read(&glb);
    let animations = json.get("animations");
    assert_eq!(animations.len(), 2);
    let nodes = json.get("nodes");
    for a in 0..animations.len() {
        let animation = animations.at(a);
        let name = animation.get("name").str();
        let clip = d.clip(name).unwrap();
        let rate = f64::from(clip.tick_rate());
        assert_eq!(
            animation.get("extras").get("loop"),
            &Json::Bool(clip.looping())
        );
        assert_eq!(
            animation.get("extras").get("tick_rate").num(),
            rate,
            "{name}"
        );
        let channels = animation.get("channels");
        assert!(channels.len() > 0);
        for c in 0..channels.len() {
            let channel = channels.at(c);
            let sampler = animation.get("samplers").at(channel.get("sampler").usize());
            let node = nodes
                .at(channel.get("target").get("node").usize())
                .get("name")
                .str()
                .to_owned();
            let path = channel.get("target").get("path").str();
            let step = match sampler.get("interpolation").str() {
                "STEP" => true,
                "LINEAR" => false,
                other => panic!("interpolation {other}"),
            };
            let input = sampler.get("input").usize();
            let times = floats(&bin, &json, input);
            let values = floats(&bin, &json, sampler.get("output").usize());
            let width = if path == "rotation" { 4 } else { 3 };
            assert_eq!(values.len(), times.len() * width, "{name} {node} {path}");
            assert!(times.windows(2).all(|w| w[0] < w[1]), "times increase");
            let accessor = json.get("accessors").at(input);
            assert_eq!(accessor.get("min").at(0).num() as f32, times[0]);
            assert_eq!(
                accessor.get("max").at(0).num() as f32,
                times[times.len() - 1]
            );
            let of = |p: &Pose| -> Vec<f64> {
                let v: &[f32] = match path {
                    "translation" => &p.translation,
                    "scale" => &p.scale,
                    _ => &p.rotation,
                };
                v.iter().map(|&x| f64::from(x)).collect()
            };
            // At each key on a tick, the very values of `sample`.
            for (i, &t) in times.iter().enumerate() {
                let tick = f64::from(t) * rate;
                // A loop at its length shows tick 0, as the glb does when it wraps.
                let wraps = clip.looping() && tick.round() as u32 == clip.length();
                if (tick - tick.round()).abs() > 1e-3 || wraps {
                    continue;
                }
                let expected = of(pose(&d.sample(name, tick.round() as u64).unwrap(), &node));
                close(
                    &values[i * width..(i + 1) * width],
                    &expected,
                    1e-6,
                    &format!("{name} {node} {path} at tick {tick}"),
                );
            }
            // At every tick, glTF's interpolation follows the clip.
            for tick in 0..clip.length() + u32::from(!clip.looping()) {
                let time = (f64::from(tick) / rate) as f32;
                let got = interpolate(&times, &values, width, step, time);
                let expected = of(pose(&d.sample(name, u64::from(tick)).unwrap(), &node));
                let got: Vec<f32> = got.iter().map(|&v| v as f32).collect();
                close(
                    &got,
                    &expected,
                    1e-5,
                    &format!("{name} {node} {path} between keys at {tick}"),
                );
            }
        }
    }
}

#[test]
fn rotations_are_keyed_finely_enough() {
    let d = doc(CHEST);
    let glb = d.glb("chest").unwrap();
    let (json, _) = read(&glb);
    let spin = json.get("animations").at(1);
    assert_eq!(spin.get("name").str(), "latch_spin");
    let sampler = spin.get("samplers").at(0);
    // 360 degrees in steps of at most 90: five keys.
    let input = json.get("accessors").at(sampler.get("input").usize());
    assert_eq!(input.get("count").usize(), 5);
    // Two axes at once: a key every tick.
    let both = doc(&format!(
        "{CHEST}clip wobble model=chest\n  lid rotate_x 0:0 8:30 ease=linear\n  lid rotate_y 0:0 8:30 ease=linear\n"
    ));
    let (json, _) = read(&both.glb("chest").unwrap());
    let wobble = json.get("animations").at(2);
    assert_eq!(wobble.get("name").str(), "wobble");
    let input = json
        .get("accessors")
        .at(wobble.get("samplers").at(0).get("input").usize());
    assert_eq!(input.get("count").usize(), 9);
}

#[test]
fn a_model_without_clips_writes_no_animations() {
    let d = doc(CHEST);
    let (json, _) = read(&d.glb("lid").unwrap());
    assert!(json.get("animations").is_null());
    // The same document gives the same bytes.
    assert_eq!(d.glb("chest").unwrap(), doc(CHEST).glb("chest").unwrap());
    let export = d.export().unwrap();
    let files: Vec<_> = export.glb_files().map(|f| f.unwrap()).collect();
    let chest = files.iter().find(|(n, _)| n == "model-chest.glb").unwrap();
    assert_eq!(chest.1, d.glb("chest").unwrap());
}

#[test]
fn clip_errors_name_their_place() {
    let base = "palette p\n  w #6b4423\nmodel lid palette=p unit=1\n  box size=1x1x1 key=w\nvoxels dot 1x1x1 palette=p\n  level 0\n    w\nmodel m palette=p unit=1\n  part a box size=1x1x1 key=w pivot=0,0,0\n  part b box size=1x1x1 at=2,0,0 key=w\n  part c use=lid at=4,0,0\n";
    // Line 12 is the clip, 13 its first track.
    let cases: &[(&str, ErrorCode, usize, usize)] = &[
        (
            "clip x model=m\n  nope rotate_x 0:0\n",
            ErrorCode::UnknownName,
            13,
            3,
        ),
        (
            "clip x model=m\n  b rotate_x 0:0\n",
            ErrorCode::UnknownName,
            13,
            3,
        ),
        (
            "clip x model=m\n  c rotate_x 0:0\n",
            ErrorCode::UnknownName,
            13,
            3,
        ),
        (
            "clip x model=m\n  a rotate_x 0:0 12:5 8:1\n",
            ErrorCode::InvalidArgument,
            13,
            23,
        ),
        (
            "clip x model=m\n  a rotate_x 0:0 0:1\n",
            ErrorCode::InvalidArgument,
            13,
            18,
        ),
        ("clip x model=m\n  a turn 0:0\n", ErrorCode::Syntax, 13, 5),
        ("clip x model=m\n  a rotate_x\n", ErrorCode::Syntax, 13, 0),
        (
            "clip x model=m\n  a rotate_x 0\n",
            ErrorCode::Syntax,
            13,
            14,
        ),
        (
            "clip x model=m\n  a rotate_x 0:x\n",
            ErrorCode::Syntax,
            13,
            16,
        ),
        ("clip x model=m\n  a move 0:1\n", ErrorCode::Syntax, 13, 12),
        (
            "clip x model=m\n  a rotate_x 0:0 ease=smooth\n",
            ErrorCode::InvalidArgument,
            13,
            23,
        ),
        (
            "clip x model=m\n  a rotate_x 0:0\n  a rotate_x 4:0\n",
            ErrorCode::DuplicateName,
            14,
            5,
        ),
        (
            "clip x model=nope\n  a rotate_x 0:0\n",
            ErrorCode::UnknownName,
            12,
            14,
        ),
        (
            "clip x model=dot\n  a rotate_x 0:0\n",
            ErrorCode::InvalidArgument,
            12,
            14,
        ),
        ("clip x\n  a rotate_x 0:0\n", ErrorCode::Syntax, 12, 0),
        (
            "clip x model=m loop once\n  a rotate_x 0:0\n",
            ErrorCode::Syntax,
            12,
            21,
        ),
        (
            "clip x model=m tick_rate=0\n  a rotate_x 0:0\n",
            ErrorCode::InvalidArgument,
            12,
            26,
        ),
        (
            "clip x model=m speed=2\n  a rotate_x 0:0\n",
            ErrorCode::Syntax,
            12,
            16,
        ),
        ("clip x model=m\n", ErrorCode::Syntax, 12, 6),
        (
            "clip x model=m\n  a rotate_x 0:0\nclip x model=m\n  a rotate_x 0:0\n",
            ErrorCode::DuplicateName,
            14,
            6,
        ),
    ];
    for &(text, code, line, column) in cases {
        let e = Document::parse(&format!("{base}{text}")).unwrap_err();
        assert_eq!(e.code, code, "{text}: {e}");
        let p = e.position.unwrap_or_else(|| panic!("{text}: {e}"));
        assert_eq!(p.line, line, "{text}: {e}");
        if column > 0 {
            assert_eq!(p.column, column, "{text}: {e}");
        }
    }
}

#[test]
fn a_clip_too_long_to_key_is_refused() {
    // Two axes keyed every tick for a million ticks.
    let text = format!(
        "{CHEST}clip long model=chest\n  lid rotate_x 0:0 1048576:30 ease=linear\n  lid rotate_y 0:0 1048576:30 ease=linear\n"
    );
    let e = Document::parse(&text).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "{e}");
    assert_eq!(e.position.unwrap().line, 16);
}

#[test]
fn the_animated_glb_is_pinned() {
    // The same bytes on every platform: the quaternions come from the crate's own
    // trigonometry. A change here is a change to the clip algorithm.
    let glb = doc(CHEST).glb("chest").unwrap();
    // The binary chunk: the JSON names the crate's version.
    let (_, bin) = read(&glb);
    assert_eq!(
        common::fnv(&bin),
        0x96ed_929d_1084_6194,
        "{:#x}",
        common::fnv(&bin)
    );
}

#[test]
fn a_part_of_a_used_model_moves_in_that_model_s_units() {
    let d = doc("\
palette p
  w #6b4423
model handle palette=p unit=0.5 origin=0,0,0
  part bar box size=4x1x1 key=w
  part knob box size=1x1x1 at=4,0,0 key=w pivot=0,0,0
model door palette=p unit=1 origin=0,0,0
  part slab box size=4x8x1 key=w
  part handle use=handle at=1,4,1 pivot=0,0,0
clip turn model=door once
  handle rotate_y 0:0 10:90 ease=linear
  handle/knob move 0:0,0,0 10:2,0,0 ease=linear
");
    let clip = d.clip("turn").unwrap();
    assert_eq!(clip.nodes(), ["door/handle", "door/handle/knob"]);
    let start = d.sample("turn", 0).unwrap();
    // The knob's pivot, in the handle's meters: 4 units of 0.5.
    assert_eq!(start[1].translation, [2.0, 0.0, 0.0]);
    let end = d.sample("turn", 10).unwrap();
    // 2 of the handle's units are 1 meter.
    assert_eq!(end[1].translation, [3.0, 0.0, 0.0]);
    assert_eq!(start[0].translation, [1.0, 4.0, 1.0]);
    // The glb animates the very nodes, found by path.
    let (json, _) = read(&d.glb("door").unwrap());
    let animation = json.get("animations").at(0);
    let names: Vec<String> = (0..animation.get("channels").len())
        .map(|c| {
            let node = animation
                .get("channels")
                .at(c)
                .get("target")
                .get("node")
                .usize();
            json.get("nodes").at(node).get("name").str().to_owned()
        })
        .collect();
    assert!(names.contains(&"door/handle".to_owned()), "{names:?}");
    assert!(names.contains(&"door/handle/knob".to_owned()), "{names:?}");
}

#[test]
fn stepped_and_linear_turns_mix() {
    let d = doc(&format!(
        "{CHEST}clip mix model=chest loop\n  lid rotate_x 0:0 10:-60 ease=linear\n  lid rotate_y 0:0 5:30 10:0\n"
    ));
    // The stepped turn holds 0 until tick 5, then 30 until tick 10.
    let at4 = d.sample("mix", 4).unwrap();
    close(&at4[0].rotation, &about(0, -24.0), 1e-6, "mix at 4");
    let at5 = d.sample("mix", 5).unwrap();
    let (x, y) = (about(0, -30.0), about(1, 30.0));
    let expected = [
        y[3] * x[0] + y[0] * x[3] + y[1] * x[2] - y[2] * x[1],
        y[3] * x[1] - y[0] * x[2] + y[1] * x[3] + y[2] * x[0],
        y[3] * x[2] + y[0] * x[1] - y[1] * x[0] + y[2] * x[3],
        y[3] * x[3] - y[0] * x[0] - y[1] * x[1] - y[2] * x[2],
    ];
    close(&at5[0].rotation, &expected, 1e-6, "mix at 5");
    // Keyed every tick, linearly: 11 keys.
    let (json, _) = read(&d.glb("chest").unwrap());
    let mix = json.get("animations").at(2);
    assert_eq!(mix.get("name").str(), "mix");
    let sampler = mix.get("samplers").at(0);
    assert_eq!(sampler.get("interpolation").str(), "LINEAR");
    let input = json.get("accessors").at(sampler.get("input").usize());
    assert_eq!(input.get("count").usize(), 11);
}

#[test]
fn a_loop_that_ends_elsewhere_starts_again_at_its_first_key() {
    let d = doc(&format!(
        "{CHEST}clip swing model=chest loop\n  lid rotate_x 0:0 20:-40 ease=linear\n"
    ));
    let end = d.clip("swing").unwrap();
    assert_eq!(end.length(), 20);
    assert_eq!(
        d.sample("swing", 20).unwrap(),
        d.sample("swing", 0).unwrap()
    );
    close(
        &d.sample("swing", 19).unwrap()[0].rotation,
        &about(0, -38.0),
        1e-6,
        "just before the end",
    );
}

#[test]
fn clips_are_bounded_together() {
    // Each clip alone fits, keyed every tick; together they make too many keys.
    let mut text = CHEST.to_owned();
    for i in 0..3 {
        text.push_str(&format!(
            "clip c{i} model=chest\n  lid rotate_x 0:0 400000:30 ease=linear\n  lid rotate_y 0:0 400000:30 ease=linear\n"
        ));
    }
    let e = Document::parse(&text).unwrap_err();
    assert_eq!(e.code, ErrorCode::LimitExceeded, "{e}");
    assert_eq!(e.position.unwrap().line, 22);
}

#[test]
fn a_turn_faster_than_90_degrees_a_tick_is_refused() {
    let e = Document::parse(&format!(
        "{CHEST}clip fast model=chest\n  lid rotate_x 0:0 2:270 ease=linear\n"
    ))
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e}");
    assert_eq!(e.position.unwrap().line, 16);
    // 90 a tick is fine.
    doc(&format!(
        "{CHEST}clip quick model=chest\n  lid rotate_x 0:0 2:180 ease=linear\n"
    ));
}

#[test]
fn a_path_that_names_two_parts_is_refused() {
    let e = Document::parse(&format!(
        "{CHEST}model pair palette=p unit=1\n  part lid box size=1x1x1 key=w pivot=0,0,0\n  use=lid at=0,4,0\nclip both model=pair\n  lid rotate_x 0:0\n"
    ))
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e}");
    assert_eq!(e.position.unwrap().line, 20);
}
