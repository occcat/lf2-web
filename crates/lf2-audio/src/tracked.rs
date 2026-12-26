//! Sounds of a rollback match, whose ticks may turn out differently after the player heard them.
//!
//! Every sound has a single buffer, as in the original: starting it again stops it first. A wrong
//! guess could therefore silence a sound that was right, and a late correction could cut off a
//! newer one. This keeps what each tick asked for as long as it can still change, and makes the
//! mixer play what would be heard if every tick had been right from the start: the newest start of
//! each sound, from where it would be by now.

use crate::mixer::{AudioMixer, MIX_MAX_VOLUME};
use crate::rollback::ROLLBACK_WINDOW_TICKS;
use crate::wav::TARGET_SAMPLE_RATE;

/// One request for a sound, made by a simulated tick.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TrackedSound {
    pub sound_id: u32,
    pub tick: u32,
    /// Names the request, so that it can be taken back.
    pub voice_id: u32,
    /// How many ticks ago the sound should have started.
    pub catchup_ticks: u32,
    pub left: i32,
    pub right: i32,
}

/// All requests of one tick for one sound. Together they start it once, as loud as their sum.
#[derive(Debug)]
pub(crate) struct Start {
    sound_id: u32,
    tick: u32,
    /// Those that were not taken back.
    requests: Vec<u32>,
    /// What its voice is called in the mixer.
    voice_id: u32,
    left: i32,
    right: i32,
    /// On [`AudioMixer::clock`].
    began: i64,
    /// Whether the buffer plays from this start.
    current: bool,
}

impl AudioMixer {
    /// Follows one step of a rollback match: takes back the requests in `cancelled`, which only a
    /// wrong guess had made, and adds `sounds`. `live_tick` is the newest tick simulated so far.
    ///
    /// A sound that should not have started fades out within 8 ms, and an earlier start of it goes
    /// on. A sound that several objects ask for in the same tick starts once, and stays as long as
    /// one of them still does.
    pub fn play_tracked(&mut self, live_tick: u32, cancelled: &[u32], sounds: &[TrackedSound]) {
        let mut changed: Vec<u32> = Vec::new();
        for &voice_id in cancelled {
            let mut starts = self.starts.iter();
            let Some(index) = starts.position(|s| s.requests.contains(&voice_id)) else {
                continue;
            };
            let start = &mut self.starts[index];
            start.requests.retain(|&request| request != voice_id);
            if start.requests.is_empty() {
                let start = self.starts.swap_remove(index);
                if start.current {
                    self.cancel_voice_with_fade(start.voice_id);
                    changed.push(start.sound_id);
                }
            }
        }
        for sound in sounds {
            let key = (sound.sound_id, sound.tick);
            let mut starts = self.starts.iter_mut();
            if let Some(start) = starts.find(|s| (s.sound_id, s.tick) == key) {
                start.requests.push(sound.voice_id);
                start.left += sound.left;
                start.right += sound.right;
                continue;
            }
            let behind = i64::from(sound.catchup_ticks) * i64::from(TARGET_SAMPLE_RATE / 30);
            self.starts.push(Start {
                sound_id: sound.sound_id,
                tick: sound.tick,
                requests: vec![sound.voice_id],
                voice_id: sound.voice_id,
                left: sound.left,
                right: sound.right,
                began: self.clock - behind,
                current: false,
            });
            changed.push(sound.sound_id);
        }
        for sound_id in changed {
            self.play_newest_start(sound_id);
        }
        self.forget_settled_starts(live_tick.saturating_sub(ROLLBACK_WINDOW_TICKS));
    }

    fn play_newest_start(&mut self, sound_id: u32) {
        let starts = self.starts.iter().enumerate();
        let same_sound = starts.filter(|(_, start)| start.sound_id == sound_id);
        let Some((index, newest)) = same_sound.max_by_key(|(_, start)| start.tick) else {
            return;
        };
        if newest.current {
            return;
        }
        for start in &mut self.starts {
            start.current &= start.sound_id != sound_id;
        }
        let start = &mut self.starts[index];
        start.current = true;
        let (left, right) = (start.left.min(100), start.right.min(100));
        let (voice_id, cursor) = (start.voice_id, (self.clock - start.began).max(0) as usize);
        self.play_from(
            sound_id,
            false,
            MIX_MAX_VOLUME,
            left,
            right,
            voice_id,
            cursor,
        );
    }

    /// Ticks before `settled` cannot change any more, so only their newest start of each sound can
    /// be heard again.
    fn forget_settled_starts(&mut self, settled: u32) {
        let mut newest: Vec<(u32, u32)> = Vec::new();
        for start in self.starts.iter().filter(|s| s.tick < settled) {
            match newest.iter_mut().find(|(id, _)| *id == start.sound_id) {
                Some((_, tick)) => *tick = (*tick).max(start.tick),
                None => newest.push((start.sound_id, start.tick)),
            }
        }
        self.starts
            .retain(|s| s.tick >= settled || newest.contains(&(s.sound_id, s.tick)));
    }
}
