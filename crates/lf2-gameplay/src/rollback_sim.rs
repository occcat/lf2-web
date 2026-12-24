//! Zero-`unsafe` [`lf2_net::RollbackSim`] adapter over [`WorldState`].
//!
//! A snapshot is a full copy of the world, unoccupied object slots included. The engine reads some
//! of those, so a peer that rolled back must find the same leftovers there as one that did not.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::events::{AudioEvent, InputState};
use crate::world::{FrameInput, WorldEvent, WorldState};
use lf2_data::AssetDb;
use lf2_net::{AudioAction, AudioRollbackTracker, RollbackSim, MAX_PLAYERS};

/// Rollback-tracked audio trigger emitted during [`WorldRollbackSim::step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackAudioTrigger {
    /// Tick the sound belongs to.
    pub tick: u32,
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
    /// Non-audio events per tick, oldest first, that [`Self::take_confirmed_events`] has not
    /// handed out yet.
    pending_events: VecDeque<(u32, Vec<WorldEvent>)>,
}

impl WorldRollbackSim {
    pub fn new(world: WorldState, db: Arc<AssetDb>) -> Self {
        Self {
            world,
            db,
            emitted_audio: Vec::with_capacity(32),
            pending_events: VecDeque::new(),
        }
    }

    pub fn drain_emitted_audio(&mut self) -> Vec<RollbackAudioTrigger> {
        std::mem::take(&mut self.emitted_audio)
    }

    /// Non-audio events of the ticks up to `confirmed_tick`, each exactly once and in order.
    ///
    /// Unlike a sound, which fades out if its tick turns out differently, music that changed or a
    /// match that was left cannot be taken back. The host must therefore not learn about such an
    /// event before all inputs up to its tick are known.
    pub fn take_confirmed_events(&mut self, confirmed_tick: u32) -> Vec<WorldEvent> {
        let mut events = Vec::new();
        while let Some((_, of_tick)) = self
            .pending_events
            .pop_front_if(|(tick, _)| *tick <= confirmed_tick)
        {
            events.extend(of_tick);
        }
        events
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
        let sound_key = |event: AudioEvent| match event {
            AudioEvent::ItemSound { sound_id, .. } => (sound_id.max(0) as u16) & 0x7FFF,
            AudioEvent::FixedSound { fixed_id, .. } => 0x8000 | ((fixed_id as u16) & 0x7FFF),
        };
        let sounds = &self.world.audio_events;
        for (idx, &event) in sounds.iter().enumerate() {
            let key = sound_key(event);
            // The nth of its kind in this tick. Neither a slightly different position nor another
            // sound before it makes it a different sound, and equal sounds stay apart.
            let nth = sounds[..idx].iter().filter(|&&e| sound_key(e) == key);
            if let AudioAction::Play {
                voice_id,
                catchup_ticks,
            } = audio.emit(cur_tick, live_tick, nth.count() as u16, key)
            {
                self.emitted_audio.push(RollbackAudioTrigger {
                    tick: cur_tick,
                    voice_id,
                    catchup_ticks,
                    event,
                });
            }
        }

        // A tick that runs again replaces what it and the ticks after it did before.
        while self
            .pending_events
            .pop_back_if(|(tick, _)| *tick >= cur_tick)
            .is_some()
        {}
        if !self.world.world_events.is_empty() {
            self.pending_events
                .push_back((cur_tick, self.world.world_events.clone()));
        }
    }

    fn is_over(&self) -> bool {
        self.world.world_events.contains(&WorldEvent::ReturnToMenu)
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
