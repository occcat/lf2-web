//! Zero-`unsafe` [`lf2_net::RollbackSim`] adapter over [`WorldState`].
//!
//! A snapshot is a full copy of the world, unoccupied object slots included. The engine reads some
//! of those, so a peer that rolled back must find the same leftovers there as one that did not.

use std::sync::Arc;

use crate::events::{AudioEvent, InputState};
use crate::world::{FrameInput, WorldEvent, WorldState};
use lf2_data::AssetDb;
use lf2_net::{AudioAction, AudioRollbackTracker, RollbackSim, MAX_PLAYERS};

/// Rollback-tracked audio trigger emitted during [`WorldRollbackSim::step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackAudioTrigger {
    pub voice_id: u32,
    pub catchup_ticks: u32,
    pub event: AudioEvent,
}

/// GGPO rollback simulation driver wrapping [`WorldState`] and an immutable `Arc<AssetDb>`.
pub struct WorldRollbackSim {
    pub world: WorldState,
    pub db: Arc<AssetDb>,
    /// Newly deduplicated audio voices to play on the host `AudioMixer` after `advance_tick`.
    pub emitted_audio: Vec<RollbackAudioTrigger>,
    /// Non-audio world events emitted on the live tick.
    pub emitted_world_events: Vec<WorldEvent>,
}

impl WorldRollbackSim {
    pub fn new(world: WorldState, db: Arc<AssetDb>) -> Self {
        Self {
            world,
            db,
            emitted_audio: Vec::with_capacity(32),
            emitted_world_events: Vec::with_capacity(8),
        }
    }

    pub fn drain_emitted_audio(&mut self) -> Vec<RollbackAudioTrigger> {
        std::mem::take(&mut self.emitted_audio)
    }

    pub fn drain_world_events(&mut self) -> Vec<WorldEvent> {
        std::mem::take(&mut self.emitted_world_events)
    }
}

impl RollbackSim for WorldRollbackSim {
    type Snapshot = WorldState;

    fn alloc_snapshot(&self) -> Self::Snapshot {
        self.world.clone()
    }

    fn tick(&self) -> u32 {
        self.world.tick_count as u32
    }

    fn step(
        &mut self,
        inputs: &[u8; MAX_PLAYERS],
        live_tick: u32,
        audio: &mut AudioRollbackTracker,
    ) {
        let mut slot_inputs = [None; 8];
        for (p, slot) in slot_inputs.iter_mut().enumerate().take(8) {
            if self.world.slots[p].joined && self.world.slots[p].is_human {
                *slot = Some(InputState::from_packed_byte(inputs[p]));
            }
        }
        let frame_in = FrameInput {
            slot_inputs,
            eight_humans: true,
            ..Default::default()
        };
        self.world.advance_hit_sparks();
        let _ = self.world.step_frame(&self.db, &frame_in);

        let cur_tick = self.world.tick_count as u32;
        for (idx, &ev) in self.world.audio_events.iter().enumerate() {
            let (slot_key, sound_key) = match ev {
                AudioEvent::ItemSound { world_x, sound_id } => (
                    ((world_x >> 4) as u16).wrapping_add(idx as u16),
                    (sound_id.max(0) as u16) & 0x7FFF,
                ),
                AudioEvent::FixedSound { world_x, fixed_id } => (
                    ((world_x >> 4) as u16).wrapping_add(idx as u16),
                    0x8000 | ((fixed_id as u16) & 0x7FFF),
                ),
            };
            if let AudioAction::Play {
                voice_id,
                catchup_ticks,
            } = audio.emit(cur_tick, live_tick, slot_key, sound_key)
            {
                self.emitted_audio.push(RollbackAudioTrigger {
                    voice_id,
                    catchup_ticks,
                    event: ev,
                });
            }
        }
        if cur_tick >= live_tick && !self.world.world_events.is_empty() {
            self.emitted_world_events
                .extend(self.world.world_events.iter().cloned());
        }
    }

    fn capture_snapshot(&self, dst: &mut Self::Snapshot) {
        dst.copy_from(&self.world);
    }

    fn restore_snapshot(&mut self, src: &Self::Snapshot) {
        self.world.copy_from(src);
    }

    fn state_hash64(&self) -> u64 {
        self.world.state_hash64()
    }
}
