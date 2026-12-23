//! Rollback-safe audio deduplication and misprediction micro-fade cancellation
//! keyed by `u64 = (tick << 32) | (slot << 16) | sound_id`.

use crate::sim::SNAPSHOT_RING_LEN;

/// Default micro-fade duration in milliseconds when cancelling a mispredicted voice.
pub const AUDIO_CANCEL_FADE_MS: u16 = 8;

/// Result of attempting to play a sound effect during normal or re-simulated execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioAction {
    /// Emit a new audio voice on the mixer; `catchup_ticks` indicates how many
    /// ticks behind live execution the voice was discovered during rollback.
    Play { voice_id: u32, catchup_ticks: u32 },
    /// Exact `(tick, slot, sound_id)` was already triggered on the prior timeline -> skip!
    SuppressDuplicate,
}

/// Fade-out instruction emitted when a previously played voice did not re-occur
/// on the corrected rollback timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioCancelEvent {
    pub voice_id: u32,
    pub fade_ms: u16,
}

#[derive(Clone, Copy, Default)]
struct AudioEntry {
    key: u64,
    tick: u32,
    voice_id: u32,
    active: bool,
    pending_reverify: bool,
}

/// Zero-allocation audio rollback deduplicator tracking up to 128 recent voices.
pub struct AudioRollbackTracker {
    entries: [AudioEntry; 128],
    cancel_buf: [AudioCancelEvent; 32],
    cancel_len: usize,
    next_voice: u32,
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
    /// Creates an empty [`AudioRollbackTracker`].
    pub const fn new() -> Self {
        Self {
            entries: [AudioEntry {
                key: 0,
                tick: 0,
                voice_id: 0,
                active: false,
                pending_reverify: false,
            }; 128],
            cancel_buf: [AudioCancelEvent {
                voice_id: 0,
                fade_ms: 0,
            }; 32],
            cancel_len: 0,
            next_voice: 1,
            played_count: 0,
            suppressed_count: 0,
            cancelled_count: 0,
        }
    }

    /// Computes the canonical 64-bit deduplication key `(tick << 32) | (slot << 16) | sound_id`.
    #[inline(always)]
    pub const fn make_key(tick: u32, slot: u16, sound_id: u16) -> u64 {
        ((tick as u64) << 32) | ((slot as u64) << 16) | (sound_id as u64)
    }

    /// Marks all voices emitted on or after `rollback_tick` for re-verification
    /// prior to re-simulating `[rollback_tick ..= live_tick]`.
    #[inline]
    pub fn begin_rollback(&mut self, rollback_tick: u32) {
        self.cancel_len = 0;
        for e in &mut self.entries {
            if e.active && e.tick >= rollback_tick {
                e.pending_reverify = true;
            }
        }
    }

    /// Records or deduplicates a sound trigger `(tick, slot, sound_id)`.
    #[inline]
    pub fn emit(
        &mut self,
        tick: u32,
        current_live_tick: u32,
        slot: u16,
        sound_id: u16,
    ) -> AudioAction {
        let key = Self::make_key(tick, slot, sound_id);
        let mut free_idx: Option<usize> = None;
        let mut oldest_idx = 0usize;
        let mut oldest_tick = u32::MAX;

        for (i, e) in self.entries.iter_mut().enumerate() {
            if e.active {
                if e.key == key {
                    e.pending_reverify = false;
                    self.suppressed_count += 1;
                    return AudioAction::SuppressDuplicate;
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
        AudioAction::Play {
            voice_id: vid,
            catchup_ticks: current_live_tick.saturating_sub(tick),
        }
    }

    /// Finalizes rollback reconciliation after re-simulation reaches `live_tick`:
    /// emits 8 ms micro-fade [`AudioCancelEvent`]s for voices that vanished on
    /// the corrected timeline and prunes expired history entries.
    #[inline]
    pub fn finish_rollback(&mut self, live_tick: u32) -> &[AudioCancelEvent] {
        self.cancel_len = 0;
        let min_keep = live_tick.saturating_sub(SNAPSHOT_RING_LEN as u32);
        for e in &mut self.entries {
            if !e.active {
                continue;
            }
            if e.pending_reverify {
                if self.cancel_len < self.cancel_buf.len() {
                    self.cancel_buf[self.cancel_len] = AudioCancelEvent {
                        voice_id: e.voice_id,
                        fade_ms: AUDIO_CANCEL_FADE_MS,
                    };
                    self.cancel_len += 1;
                }
                e.active = false;
                e.pending_reverify = false;
                self.cancelled_count += 1;
            } else if e.tick < min_keep {
                e.active = false;
            }
        }
        &self.cancel_buf[..self.cancel_len]
    }

    /// Returns the cancellation events produced by the most recent [`Self::finish_rollback`].
    #[inline]
    pub fn last_cancellations(&self) -> &[AudioCancelEvent] {
        &self.cancel_buf[..self.cancel_len]
    }
}
