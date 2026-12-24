//! Percentiles, budgets and rankings over measured frames.

use crate::frames::Frame;
use std::collections::BTreeMap;

/// Milliseconds per frame at 30, 60 and 144 Hz.
pub const BUDGETS_MS: [f32; 3] = [33.3, 16.7, 6.9];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub count: usize,
    pub mean: f32,
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
    pub max: f32,
}

impl Summary {
    /// Nearest-rank percentiles. Unmeasured (`NaN`) values are ignored.
    pub fn of(values: impl IntoIterator<Item = f32>) -> Option<Self> {
        let mut sorted: Vec<f32> = values.into_iter().filter(|v| !v.is_nan()).collect();
        sorted.sort_by(f32::total_cmp);
        let count = sorted.len();
        let max = *sorted.last()?;
        let rank = |percent: usize| sorted[(count * percent).div_ceil(100).max(1) - 1];
        Some(Self {
            count,
            mean: (sorted.iter().map(|&v| f64::from(v)).sum::<f64>() / count as f64) as f32,
            p50: rank(50),
            p95: rank(95),
            p99: rank(99),
            max,
        })
    }
}

/// The part of a tick that costs the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    TextureDecode,
    SoundDecode,
    Simulation,
    Render,
    Mix,
    Copy,
}

impl Cause {
    pub const ALL: [Cause; 6] = [
        Cause::TextureDecode,
        Cause::SoundDecode,
        Cause::Simulation,
        Cause::Render,
        Cause::Mix,
        Cause::Copy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Cause::TextureDecode => "贴图解码",
            Cause::SoundDecode => "音效解码",
            Cause::Simulation => "模拟步进",
            Cause::Render => "软件光栅与合成",
            Cause::Mix => "混音",
            Cause::Copy => "帧缓冲拷贝",
        }
    }

    /// Cost of this part within the heaviest display frame of `frame`.
    pub fn cost(self, frame: &Frame) -> f32 {
        let sounds = if !frame.sound_decode.is_nan() {
            frame.sound_decode.min(frame.step)
        } else if frame.new_sounds > 0.0 {
            // Wasm only reports how many sounds arrived. Next to decoding one, simulating the
            // tick costs next to nothing.
            frame.step
        } else {
            0.0
        };
        match self {
            Cause::TextureDecode => frame.texture_decode(),
            Cause::SoundDecode => sounds,
            Cause::Simulation => frame.step - sounds,
            Cause::Render => frame.render_first - frame.texture_decode(),
            Cause::Mix => frame.mix / 2.0,
            Cause::Copy => frame.copy,
        }
    }

    pub fn dominant(frame: &Frame) -> Self {
        Self::ALL
            .into_iter()
            .max_by(|a, b| a.cost(frame).total_cmp(&b.cost(frame)))
            .unwrap_or(Cause::Render)
    }
}

/// How often, and why, the heaviest display frame missed one budget.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Misses {
    pub total: usize,
    pub by_cause: BTreeMap<Cause, usize>,
}

impl Misses {
    pub fn count<'a>(frames: impl IntoIterator<Item = &'a Frame>, budget_ms: f32) -> Self {
        let mut misses = Self::default();
        for frame in frames {
            if frame.heaviest_display_frame() > budget_ms * 1000.0 {
                misses.total += 1;
                *misses.by_cause.entry(Cause::dominant(frame)).or_default() += 1;
            }
        }
        misses
    }
}

/// Load of one fighter, move, stage or arena.
#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub name: String,
    pub ticks: usize,
    /// Display frames with everything decoded.
    pub warm: Summary,
    /// Worst display frame including decoding.
    pub worst: f32,
    /// Display frames over the 60 Hz budget.
    pub over_60hz: usize,
    pub step_p99: f32,
    pub peak_objects: usize,
    /// `None` when the runner cannot see them.
    pub peak_stuck: Option<usize>,
}

impl Load {
    pub fn of(name: String, frames: &[&Frame]) -> Option<Self> {
        let decode = |f: &Frame| f.texture_decode() + Cause::SoundDecode.cost(f);
        let peak = |value: fn(&Frame) -> f32| {
            Summary::of(frames.iter().map(|f| value(f))).map(|s| s.max as usize)
        };
        Some(Self {
            name,
            ticks: frames.len(),
            warm: Summary::of(
                frames
                    .iter()
                    .map(|f| f.heaviest_display_frame() - decode(f)),
            )?,
            worst: Summary::of(frames.iter().map(|f| f.heaviest_display_frame()))?.max,
            over_60hz: Misses::count(frames.iter().copied(), BUDGETS_MS[1]).total,
            step_p99: Summary::of(frames.iter().map(|f| Cause::Simulation.cost(f)))?.p99,
            peak_objects: peak(|f| f.objects).unwrap_or(0),
            peak_stuck: peak(|f| f.stuck_objects),
        })
    }
}

/// Groups frames by name and orders the groups by `key`, largest first.
pub fn rank<'a>(
    frames: impl IntoIterator<Item = (String, &'a [Frame])>,
    key: fn(&Load) -> f32,
) -> Vec<Load> {
    let mut groups: BTreeMap<String, Vec<&Frame>> = BTreeMap::new();
    for (name, frames) in frames {
        groups.entry(name).or_default().extend(frames);
    }
    let mut loads: Vec<Load> = groups
        .into_iter()
        .filter_map(|(name, frames)| Load::of(name, &frames))
        .collect();
    loads.sort_by(|a, b| key(b).total_cmp(&key(a)));
    loads
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::tests::plain_frame;

    #[test]
    fn percentiles_use_nearest_rank_and_skip_unmeasured_values() {
        let summary = Summary::of((1..=100).map(|v| v as f32).chain([f32::NAN])).unwrap();
        assert_eq!(summary.count, 100);
        assert_eq!(
            (summary.p50, summary.p95, summary.p99, summary.max),
            (50.0, 95.0, 99.0, 100.0)
        );
        assert_eq!(summary.mean, 50.5);
        assert_eq!(Summary::of([7.0]).unwrap().p99, 7.0);
        assert_eq!(Summary::of([f32::NAN]), None);
    }

    #[test]
    fn misses_are_charged_to_the_most_expensive_part() {
        let mut texture = plain_frame();
        texture.render_first = 40_000.0;
        texture.new_textures = 1.0;
        let mut sound = plain_frame();
        sound.step = 20_000.0;
        sound.sound_decode = 19_000.0;
        let mut crowd = plain_frame();
        crowd.step = 20_000.0;
        crowd.sound_decode = f32::NAN;
        let frames = [plain_frame(), texture, sound, crowd];

        let misses = Misses::count(&frames, 16.7);
        assert_eq!(misses.total, 3);
        assert_eq!(misses.by_cause[&Cause::TextureDecode], 1);
        assert_eq!(misses.by_cause[&Cause::SoundDecode], 1);
        assert_eq!(misses.by_cause[&Cause::Simulation], 1);
        assert_eq!(Misses::count(&frames, 33.3).total, 1);

        // Wasm does not time sounds, only counts them.
        let mut voice = crowd;
        voice.new_sounds = 1.0;
        let misses = Misses::count(&[voice, crowd], 16.7);
        assert_eq!(misses.by_cause[&Cause::SoundDecode], 1);
        assert_eq!(misses.by_cause[&Cause::Simulation], 1);
    }

    #[test]
    fn causes_add_up_to_the_display_frame() {
        let mut frame = plain_frame();
        frame.render_first = 3000.0;
        frame.new_textures = 2.0;
        frame.sound_decode = 40.0;
        let total: f32 = Cause::ALL.iter().map(|c| c.cost(&frame)).sum();
        assert_eq!(total, frame.heaviest_display_frame());
    }

    #[test]
    fn ranking_merges_groups_and_separates_warm_from_worst() {
        let mut hitch = plain_frame();
        hitch.render_first = 30_000.0;
        hitch.new_textures = 1.0;
        hitch.objects = 9.0;
        let mut slow = plain_frame();
        slow.render_first = 2_000.0;
        slow.render_again = 2_000.0;
        let runs = [
            ("a".to_string(), vec![plain_frame(), hitch]),
            ("b".to_string(), vec![slow]),
            ("a".to_string(), vec![plain_frame()]),
        ];
        let groups = || runs.iter().map(|(n, f)| (n.clone(), f.as_slice()));

        let by_worst = rank(groups(), |l| l.worst);
        assert_eq!(by_worst[0].name, "a");
        assert_eq!(by_worst[0].ticks, 3);
        assert_eq!(by_worst[0].over_60hz, 1);
        assert_eq!(by_worst[0].peak_objects, 9);
        assert_eq!(by_worst[0].warm.max, plain_frame().heaviest_display_frame());
        assert_eq!(rank(groups(), |l| l.warm.p95)[0].name, "b");
    }
}
