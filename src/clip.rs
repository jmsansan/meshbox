//! Keyframe clips (#33): rigid animation of a model's pivoted parts, counted in ticks.
//!
//! A clip animates the nodes of pivoted parts (#38) with tracks of `rotate_x`,
//! `rotate_y` and `rotate_z` (degrees), `move` (an offset in the units of the model
//! whose part it is) and `scale`, each a list of `tick:value` keys eased by `step`
//! (hold each key until the next) or `linear`. Before its first key a track holds
//! that key's value, and after its last the last's. A node's turn is its X turn, then
//! Y, then Z, as a part's `rotate=` is.
//!
//! Sines and cosines come from the crate's own series ([`turn64`]) at a thousandth of
//! a degree, so [`Clip::sample`] gives the same bits on every platform, and the glb's
//! keys are the same samples.

use crate::primitive::turn64;

/// The last tick a key may be at: about 4.8 hours at 60 ticks a second.
pub(crate) const MAX_TICK: u32 = 1 << 20;
/// The most keys a track has.
pub(crate) const MAX_KEYS: usize = 4096;
/// The most tracks a clip has.
pub(crate) const MAX_TRACKS: usize = 256;
/// The most keys a clip's glb channels hold together, sampled keys included.
pub(crate) const MAX_BAKED: usize = 1 << 20;

/// What a track animates.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Property {
    /// A turn about X, in degrees.
    RotateX,
    /// A turn about Y, in degrees.
    RotateY,
    /// A turn about Z, in degrees.
    RotateZ,
    /// An offset from the pivot, in the units of the model whose part it is.
    Move,
    /// A scale about the pivot, along X, Y and Z.
    Scale,
}

impl Property {
    /// Its name in the text.
    pub fn name(self) -> &'static str {
        match self {
            Property::RotateX => "rotate_x",
            Property::RotateY => "rotate_y",
            Property::RotateZ => "rotate_z",
            Property::Move => "move",
            Property::Scale => "scale",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Property> {
        Some(match text {
            "rotate_x" => Property::RotateX,
            "rotate_y" => Property::RotateY,
            "rotate_z" => Property::RotateZ,
            "move" => Property::Move,
            "scale" => Property::Scale,
            _ => return None,
        })
    }

    fn axis(self) -> Option<usize> {
        match self {
            Property::RotateX => Some(0),
            Property::RotateY => Some(1),
            Property::RotateZ => Some(2),
            _ => None,
        }
    }
}

/// How a track goes from one key to the next.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Ease {
    /// Each key's value holds until the next key.
    Step,
    /// Straight from each key's value to the next's.
    Linear,
}

/// One property of one node, keyed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Track {
    /// The index of its node in [`Clip::nodes`].
    pub node: usize,
    pub property: Property,
    pub ease: Ease,
    /// Ticks, strictly increasing, and values: degrees in `[0]` for a turn, a vector
    /// for `move` and `scale`.
    pub keys: Vec<(u32, [f64; 3])>,
}

impl Track {
    /// Its value at `tick`, which may fall between ticks.
    fn at(&self, tick: f64) -> [f64; 3] {
        let keys = &self.keys;
        let after = keys.partition_point(|&(t, _)| f64::from(t) <= tick);
        if after == 0 {
            return keys[0].1;
        }
        if after == keys.len() {
            return keys[keys.len() - 1].1;
        }
        let (t0, v0) = keys[after - 1];
        let (t1, v1) = keys[after];
        match self.ease {
            Ease::Step => v0,
            Ease::Linear => {
                let f = (tick - f64::from(t0)) / f64::from(t1 - t0);
                [0, 1, 2].map(|i| v0[i] + (v1[i] - v0[i]) * f)
            }
        }
    }
}

/// An animated node: its glb name, where its pivot sits in its parent in meters, and
/// the meters of a unit of the model whose part it is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ClipNode {
    pub name: String,
    pub rest: [f32; 3],
    pub unit: f32,
}

/// A keyframe clip of a model's pivoted parts (#33).
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub(crate) name: String,
    pub(crate) model: String,
    pub(crate) looping: bool,
    pub(crate) tick_rate: u32,
    pub(crate) nodes: Vec<ClipNode>,
    pub(crate) tracks: Vec<Track>,
}

/// A node's local transform at a tick: what glTF's `translation`, `rotation` and
/// `scale` hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// The node's name in the glb, `MODEL/PART`.
    pub node: String,
    /// Where its pivot sits in its parent, moved, in meters.
    pub translation: [f32; 3],
    /// Its turn, a unit quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
    /// Its scale along X, Y and Z.
    pub scale: [f32; 3],
}

/// `a b`, quaternions `[x, y, z, w]`.
fn product(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// The turn of `degrees` about `axis`, at a thousandth of a degree.
fn about(axis: usize, degrees: f64) -> [f64; 4] {
    // Half the angle, in thousandths of a degree of a 720-degree period.
    let k = (degrees * 1000.0).round() as i64;
    let [c, s] = turn64(k.rem_euclid(720_000) as u32, 720_000);
    let mut q = [0.0, 0.0, 0.0, c];
    q[axis] = s;
    q
}

impl Clip {
    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// The model it animates.
    pub fn model(&self) -> &str {
        &self.model
    }
    /// Whether it starts again after its last tick (`loop`), or stays there (`once`).
    pub fn looping(&self) -> bool {
        self.looping
    }
    /// Ticks a second (60 unless `tick_rate=` says).
    pub fn tick_rate(&self) -> u32 {
        self.tick_rate
    }
    /// Its length in ticks: its last key's tick.
    pub fn length(&self) -> u32 {
        self.tracks
            .iter()
            .filter_map(|t| t.keys.last().map(|k| k.0))
            .max()
            .unwrap_or(0)
    }
    /// The glb names of the nodes it animates, in the order of its tracks.
    pub fn nodes(&self) -> Vec<&str> {
        self.nodes.iter().map(|n| n.name.as_str()).collect()
    }

    /// The tick of the clip that `tick` from its start shows: wrapped by the length
    /// for a `loop` clip, so that its length shows tick 0, and held at the length for
    /// a `once` clip.
    pub fn local_tick(&self, tick: u64) -> u32 {
        let length = u64::from(self.length());
        match (self.looping, length) {
            (_, 0) => 0,
            (true, n) => (tick % n) as u32,
            (false, n) => tick.min(n) as u32,
        }
    }

    /// Each animated node's local transform `tick` ticks from the clip's start, in
    /// the order of [`Clip::nodes`].
    pub fn sample(&self, tick: u64) -> Vec<Pose> {
        let t = f64::from(self.local_tick(tick));
        (0..self.nodes.len()).map(|n| self.pose(n, t)).collect()
    }

    /// Node `n`'s pose at the clip's tick `t`.
    fn pose(&self, n: usize, t: f64) -> Pose {
        let node = &self.nodes[n];
        let mut degrees = [0.0f64; 3];
        let mut offset = [0.0f64; 3];
        let mut scale = [1.0f64; 3];
        for track in self.tracks.iter().filter(|k| k.node == n) {
            let v = track.at(t);
            match track.property.axis() {
                Some(axis) => degrees[axis] = v[0],
                None if track.property == Property::Move => offset = v,
                None => scale = v,
            }
        }
        let q = product(
            about(2, degrees[2]),
            product(about(1, degrees[1]), about(0, degrees[0])),
        );
        let unit = f64::from(node.unit);
        Pose {
            node: node.name.clone(),
            translation: [0, 1, 2].map(|i| (f64::from(node.rest[i]) + offset[i] * unit) as f32),
            rotation: q.map(|v| v as f32),
            scale: scale.map(|v| v as f32),
        }
    }

    /// The glTF channels of the clip: for each node, its translation, rotation and
    /// scale where tracks animate them, keyed at the clip's ticks. A rotation keyed
    /// linearly is sampled finely enough that glTF's spherical interpolation follows
    /// the clip: at most 90 degrees a step when one axis turns, every tick when more
    /// than one does or when stepped and eased turns mix, and more often when a turn
    /// is faster than 90 degrees a tick.
    pub(crate) fn channels(&self) -> Vec<Channel> {
        self.plan(usize::MAX)
            .unwrap_or_default()
            .into_iter()
            .map(|(n, path, step, ticks)| self.channel(n, path, step, &ticks))
            .collect()
    }

    /// The ticks of each channel, as [`Clip::channels`] keys them: node, property,
    /// whether it steps, ticks. `None` once they would hold more than `budget` keys
    /// together, counted before they are listed.
    #[allow(clippy::type_complexity)]
    pub(crate) fn plan(&self, budget: usize) -> Option<Vec<(usize, &'static str, bool, Vec<f64>)>> {
        let mut left = budget;
        let mut take = |n: usize| -> Option<()> {
            left = left.checked_sub(n)?;
            Some(())
        };
        let mut out = Vec::new();
        for n in 0..self.nodes.len() {
            let tracks: Vec<&Track> = self.tracks.iter().filter(|t| t.node == n).collect();
            for (path, pick) in [("translation", Property::Move), ("scale", Property::Scale)] {
                if let Some(track) = tracks.iter().find(|t| t.property == pick) {
                    take(track.keys.len())?;
                    let ticks = track.keys.iter().map(|k| f64::from(k.0)).collect();
                    out.push((n, path, track.ease == Ease::Step, ticks));
                }
            }
            let turns: Vec<&Track> = tracks
                .iter()
                .copied()
                .filter(|t| t.property.axis().is_some())
                .collect();
            if turns.is_empty() {
                continue;
            }
            let mut ticks: Vec<u32> = turns
                .iter()
                .flat_map(|t| t.keys.iter().map(|k| k.0))
                .collect();
            ticks.sort_unstable();
            ticks.dedup();
            if turns.iter().all(|t| t.ease == Ease::Step) {
                take(ticks.len())?;
                let ticks = ticks.iter().map(|&t| f64::from(t)).collect();
                out.push((n, "rotation", true, ticks));
                continue;
            }
            let mixed = turns.iter().any(|t| t.ease == Ease::Step);
            // Between each pair of ticks, the steps that sample it: enough that no
            // step turns more than 90 degrees in all, and for several turns or mixed
            // eases at least one a tick.
            let steps: Vec<u64> = ticks
                .windows(2)
                .map(|pair| {
                    let (a, b) = (f64::from(pair[0]), f64::from(pair[1]));
                    let changing: Vec<f64> = turns
                        .iter()
                        .map(|t| (t.at(b)[0] - t.at(a)[0]).abs())
                        .filter(|d| *d > 0.0)
                        .collect();
                    let turned: f64 = changing.iter().sum();
                    let least = if mixed || changing.len() > 1 {
                        u64::from(pair[1] - pair[0])
                    } else {
                        1
                    };
                    ((turned / 90.0).ceil() as u64).max(least)
                })
                .collect();
            let count = steps.iter().fold(1u64, |sum, &s| sum.saturating_add(s));
            take(usize::try_from(count).ok()?)?;
            let mut fine = Vec::with_capacity(count as usize);
            for (pair, &s) in ticks.windows(2).zip(&steps) {
                let (a, b) = (f64::from(pair[0]), f64::from(pair[1]));
                fine.extend((0..s).map(|i| a + (b - a) * i as f64 / s as f64));
            }
            if let Some(&last) = ticks.last() {
                fine.push(f64::from(last));
            }
            out.push((n, "rotation", false, fine));
        }
        Some(out)
    }

    fn channel(&self, n: usize, path: &'static str, step: bool, ticks: &[f64]) -> Channel {
        let rate = f64::from(self.tick_rate);
        let mut values = Vec::new();
        let mut times: Vec<f32> = Vec::with_capacity(ticks.len());
        for &t in ticks {
            // glTF's times increase strictly: of samples that `f32` cannot tell apart,
            // far into a long clip, the last is kept, so that keys are.
            let time = (t / rate) as f32;
            if times.last().is_some_and(|&last| time <= last) {
                times.pop();
                values.truncate(values.len() - if path == "rotation" { 4 } else { 3 });
            }
            times.push(time);
            let pose = self.pose(n, t);
            match path {
                "translation" => values.extend_from_slice(&pose.translation),
                "scale" => values.extend_from_slice(&pose.scale),
                _ => values.extend_from_slice(&pose.rotation),
            }
        }
        Channel {
            node: n,
            path,
            step,
            times,
            values,
        }
    }
}

/// One glTF animation channel and its sampler: the index of its node in
/// [`Clip::nodes`], the property, whether it steps, key times in seconds and values.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Channel {
    pub node: usize,
    pub path: &'static str,
    pub step: bool,
    pub times: Vec<f32>,
    pub values: Vec<f32>,
}
