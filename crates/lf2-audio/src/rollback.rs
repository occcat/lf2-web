//! GGPO rollback audio deduplication and 8ms cosine micro-fade cancellation tracker.
//!
//! Uses composite key `u64 = (tick << 32) | (slot << 16) | sound_id` across a 16-tick
//! rollback horizon so re-simulated frames suppress duplicate SFX while mispredicted
//! voices receive an 8ms (352-frame @ 44.1 kHz) smooth raised-cosine fade-out.

use crate::wav::TARGET_SAMPLE_RATE;
use std::f32::consts::PI;

/// Default rollback snapshot window in simulation ticks (16 frames).
pub const ROLLBACK_WINDOW_TICKS: u32 = 16;

/// Micro-fade duration in milliseconds for cancelled mispredicted voices.
pub const MICRO_FADE_MS: u32 = 8;

/// Number of stereo frames in an 8ms micro-fade at `44,100 Hz` (`352` frames).
pub const MICRO_FADE_FRAMES: usize =
    ((TARGET_SAMPLE_RATE as usize) * (MICRO_FADE_MS as usize)) / 1000;

/// Action returned by [`AudioRollbackTracker::emit`] for each simulation sound event.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AudioRollbackAction {
    /// Start a new voice (optionally fast-forwarding `catchup_ticks` if emitted mid-resim).
    Play { voice_id: u32, catchup_ticks: u32 },
    /// Sound already played on the prior timeline for `(tick, slot, sound_id)`: skip!
    SuppressDuplicate,
}

/// Evaluates a smooth raised-cosine fade-out gain in `[0.0, 1.0]` over `total` frames.
///
/// `step = 0` -> `1.0`, `step >= total` -> `0.0`.
#[inline]
pub fn cosine_fade_gain(step: usize, total: usize) -> f32 {
    if total == 0 || step >= total {
        return 0.0;
    }
    0.5 * (1.0 + (PI * (step as f32) / (total as f32)).cos())
}

#[derive(Copy, Clone, Debug, Default)]
struct AudioEntry {
    key: u64,
    tick: u32,
    voice_id: u32,
    active: bool,
    pending_reverify: bool,
}

/// Tracks recently played rollback-aware SFX voices across the 16-frame GGPO rollback ring.
#[derive(Clone, Debug)]
pub struct AudioRollbackTracker {
    entries: [AudioEntry; 128],
    next_voice: u32,
    window_ticks: u32,
    pub played_count: u64,
    pub suppressed_count: u64,
    pub cancelled_count: u64,
}

impl Default for AudioRollbackTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioRollbackTracker {
    pub fn new() -> Self {
        Self::with_window(ROLLBACK_WINDOW_TICKS)
    }

    pub fn with_window(window_ticks: u32) -> Self {
        Self {
            entries: [AudioEntry::default(); 128],
            next_voice: 1,
            window_ticks: window_ticks.max(1),
            played_count: 0,
            suppressed_count: 0,
            cancelled_count: 0,
        }
    }

    /// Computes the deterministic 64-bit deduplication key `(tick << 32) | (slot << 16) | sound_id`.
    #[inline(always)]
    pub const fn make_key(tick: u32, slot: u16, sound_id: u16) -> u64 {
        ((tick as u64) << 32) | ((slot as u64) << 16) | (sound_id as u64)
    }

    /// Resets all tracked entries and counters (e.g. on match/edition reload).
    pub fn reset(&mut self) {
        self.entries = [AudioEntry::default(); 128];
        self.next_voice = 1;
        self.played_count = 0;
        self.suppressed_count = 0;
        self.cancelled_count = 0;
    }

    /// Marks all recorded voices with `entry.tick >= rollback_tick` as pending re-verification
    /// before re-simulating `[rollback_tick .. live_tick)`.
    pub fn begin_rollback(&mut self, rollback_tick: u32) {
        for e in &mut self.entries {
            if e.active && e.tick >= rollback_tick {
                e.pending_reverify = true;
            }
        }
    }

    /// Called by simulation when `(tick, slot, sound_id)` triggers.
    ///
    /// - If the identical `(tick, slot, sound_id)` already fired on the prior timeline,
    ///   clears `pending_reverify` and returns [`AudioRollbackAction::SuppressDuplicate`].
    /// - Otherwise assigns a fresh `voice_id` and returns [`AudioRollbackAction::Play`].
    pub fn emit(
        &mut self,
        tick: u32,
        current_live_tick: u32,
        slot: u16,
        sound_id: u16,
    ) -> AudioRollbackAction {
        let key = Self::make_key(tick, slot, sound_id);
        let mut free_idx: Option<usize> = None;
        let mut oldest_idx = 0usize;
        let mut oldest_tick = u32::MAX;

        for (i, e) in self.entries.iter_mut().enumerate() {
            if e.active {
                if e.key == key {
                    e.pending_reverify = false;
                    self.suppressed_count += 1;
                    return AudioRollbackAction::SuppressDuplicate;
                }
                if e.tick < oldest_tick {
                    oldest_tick = e.tick;
                    oldest_idx = i;
                }
            } else if free_idx.is_none() {
                free_idx = Some(i);
            }
        }

        let dst = free_idx.unwrap_or(oldest_idx);
        let vid = self.next_voice;
        self.next_voice = self.next_voice.wrapping_add(1).max(1);
        self.entries[dst] = AudioEntry {
            key,
            tick,
            voice_id: vid,
            active: true,
            pending_reverify: false,
        };
        self.played_count += 1;
        AudioRollbackAction::Play {
            voice_id: vid,
            catchup_ticks: current_live_tick.saturating_sub(tick),
        }
    }

    /// Finalizes rollback re-simulation into a caller-provided slice, returning the number
    /// of cancelled `voice_id`s that should be faded out with an 8ms cosine micro-fade.
    pub fn finish_rollback_into(&mut self, live_tick: u32, out_cancel_voices: &mut [u32]) -> usize {
        let mut n_cancel = 0usize;
        let min_keep = live_tick.saturating_sub(self.window_ticks);
        for e in &mut self.entries {
            if !e.active {
                continue;
            }
            if e.pending_reverify {
                if n_cancel < out_cancel_voices.len() {
                    out_cancel_voices[n_cancel] = e.voice_id;
                    n_cancel += 1;
                }
                self.cancelled_count += 1;
                e.active = false;
                e.pending_reverify = false;
            } else if e.tick < min_keep {
                e.active = false;
            }
        }
        n_cancel
    }

    /// Convenience wrapper returning all cancelled `voice_id`s as a `Vec<u32>`.
    pub fn finish_rollback(&mut self, live_tick: u32) -> Vec<u32> {
        let mut buf = [0u32; 128];
        let n = self.finish_rollback_into(live_tick, &mut buf);
        buf[..n].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_suppresses_duplicates_and_cancels_mispredicted_voices() {
        let mut tracker = AudioRollbackTracker::new();

        // Original predicted timeline ticks 10..12
        let v10 = match tracker.emit(10, 10, 0, 5) {
            AudioRollbackAction::Play {
                voice_id,
                catchup_ticks,
            } => {
                assert_eq!(catchup_ticks, 0);
                voice_id
            }
            _ => panic!("expected Play"),
        };
        let v11_mispredicted = match tracker.emit(11, 11, 1, 7) {
            AudioRollbackAction::Play { voice_id, .. } => voice_id,
            _ => panic!("expected Play"),
        };
        assert_ne!(v10, v11_mispredicted);

        // Rollback to tick 10: tick 10 re-occurs (suppressed!), tick 11 does NOT, new sound at tick 11 plays!
        tracker.begin_rollback(10);
        assert_eq!(
            tracker.emit(10, 12, 0, 5),
            AudioRollbackAction::SuppressDuplicate
        );
        match tracker.emit(11, 12, 1, 9) {
            AudioRollbackAction::Play { catchup_ticks, .. } => assert_eq!(catchup_ticks, 1),
            _ => panic!("expected Play for new corrected SFX"),
        }

        let cancelled = tracker.finish_rollback(12);
        assert_eq!(cancelled, vec![v11_mispredicted]);
        assert_eq!(tracker.played_count, 3);
        assert_eq!(tracker.suppressed_count, 1);
        assert_eq!(tracker.cancelled_count, 1);

        // Verify cosine fade curve boundaries
        assert!((cosine_fade_gain(0, MICRO_FADE_FRAMES) - 1.0).abs() < 1e-6);
        assert!((cosine_fade_gain(MICRO_FADE_FRAMES / 2, MICRO_FADE_FRAMES) - 0.5).abs() < 0.01);
        assert_eq!(cosine_fade_gain(MICRO_FADE_FRAMES, MICRO_FADE_FRAMES), 0.0);
    }
}
