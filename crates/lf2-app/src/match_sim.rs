//! What a rollback match simulates: the world alone if two players connect directly, or the world
//! under the rules of a room.

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::online::room_result;
use lf2_data::AssetDb;
use lf2_gameplay::{
    AudioEvent, FrameInput, InputState, RollbackAudioTrigger, WorldEvent, WorldRollbackSim,
    WorldState,
};
use lf2_net::{AudioAction, AudioRollbackTracker, RollbackSim, MAX_PLAYERS};

/// How a room match ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomOutcome {
    /// The tick that decided it, the same one as in lockstep.
    pub frame: u32,
    /// The state after that tick.
    pub hash: u32,
    /// The team that won, or -1. See [`room_result`].
    pub result: i32,
}

/// What the rules of a room need to know besides the world. It goes back with the world.
#[derive(Clone, Copy, Debug, Default)]
struct RoomProgress {
    /// The same number that the frame has in lockstep.
    ///
    /// It goes on after the end of the match, unlike the world. Somebody who did not know the last
    /// inputs yet has run past the end, and the others have acknowledged that. The session does
    /// not listen to a peer that knows of ticks which have not run here.
    tick: u32,
    board_ticks: u32,
    /// The tick that ended the match, and how.
    end: Option<(u32, i32)>,
}

/// The parts of a room match that [`WorldRollbackSim`] does not have.
#[derive(Default)]
struct Room {
    progress: RoomProgress,
    /// See `WorldRollbackSim::take_confirmed_events`.
    pending_events: VecDeque<(u32, Vec<WorldEvent>)>,
}

/// [`WorldRollbackSim`], with the rules of a room if the match belongs to one.
///
/// In a room only the host decides what follows a versus match, the score board does not wait
/// forever, and nothing moves once the match has a result, just as in lockstep. This is not a part
/// of [`WorldRollbackSim`] because its sources count for `ENGINE_FINGERPRINT`: builds with
/// different ones cannot share a room, not even for a match in lockstep.
pub struct MatchSim {
    base: WorldRollbackSim,
    room: Option<Room>,
}

/// A saved tick of [`MatchSim`].
pub struct MatchSnapshot {
    world: WorldState,
    progress: RoomProgress,
}

impl MatchSim {
    /// A match between players who connect directly.
    pub fn direct(world: WorldState, db: Arc<AssetDb>) -> Self {
        Self {
            base: WorldRollbackSim::new(world, db),
            room: None,
        }
    }

    /// A match of a room.
    pub fn room(world: WorldState, db: Arc<AssetDb>) -> Self {
        Self {
            base: WorldRollbackSim::new(world, db),
            room: Some(Room::default()),
        }
    }

    pub fn is_room(&self) -> bool {
        self.room.is_some()
    }

    /// How the match of a room ended, going by the inputs that are known or predicted.
    pub(crate) fn outcome(&self) -> Option<RoomOutcome> {
        let (frame, result) = self.room.as_ref()?.progress.end?;
        Some(RoomOutcome {
            frame,
            hash: self.fold_hash32(),
            result,
        })
    }

    /// See `WorldRollbackSim::take_confirmed_events`.
    pub(crate) fn take_confirmed_events(&mut self, confirmed_tick: u32) -> Vec<WorldEvent> {
        let Some(room) = self.room.as_mut() else {
            return self.base.take_confirmed_events(confirmed_tick);
        };
        let mut events = Vec::new();
        while let Some((_, of_tick)) = room
            .pending_events
            .pop_front_if(|(tick, _)| *tick <= confirmed_tick)
        {
            events.extend(of_tick);
        }
        events
    }
}

impl Deref for MatchSim {
    type Target = WorldRollbackSim;

    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

impl DerefMut for MatchSim {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.base
    }
}

impl Room {
    /// One tick, with the same inputs for the world as `Lf2App::online_step`.
    ///
    /// What becomes of its sounds and events is the same as in `WorldRollbackSim::step`.
    fn step(
        &mut self,
        base: &mut WorldRollbackSim,
        inputs: &[u8; MAX_PLAYERS],
        live_tick: u32,
        audio: &mut AudioRollbackTracker,
    ) {
        self.progress.tick += 1;
        let tick = self.progress.tick;
        // A tick that runs again replaces what it and the ticks after it did before.
        while self
            .pending_events
            .pop_back_if(|(of, _)| *of >= tick)
            .is_some()
        {}
        if self.progress.end.is_some() {
            return;
        }

        let world = &mut base.world;
        let slot_inputs = std::array::from_fn(|seat| {
            let config = &world.slots[seat];
            (config.joined && config.is_human).then(|| InputState::from_packed_byte(inputs[seat]))
        });
        let frame_in = FrameInput {
            slot_inputs,
            // What follows a versus match is for the host of the room to say, who has the first
            // seat.
            deciders: 1,
            ..Default::default()
        };
        world.advance_hit_sparks();
        let _ = world.step_frame(&base.db, &frame_in);
        let result = room_result(world, &mut self.progress.board_ticks);
        self.progress.end = (result != 0).then_some((tick, result));

        let sound_key = |event: AudioEvent| match event {
            AudioEvent::ItemSound { sound_id, .. } => (sound_id.max(0) as u16) & 0x7FFF,
            AudioEvent::FixedSound { fixed_id, .. } => 0x8000 | ((fixed_id as u16) & 0x7FFF),
        };
        let sounds = &world.audio_events;
        for (idx, &event) in sounds.iter().enumerate() {
            let key = sound_key(event);
            let nth = sounds[..idx].iter().filter(|&&e| sound_key(e) == key);
            if let AudioAction::Play {
                voice_id,
                catchup_ticks,
            } = audio.emit(tick, live_tick, nth.count() as u16, key)
            {
                base.emitted_audio.push(RollbackAudioTrigger {
                    tick,
                    voice_id,
                    catchup_ticks,
                    event,
                });
            }
        }
        if !world.world_events.is_empty() {
            self.pending_events
                .push_back((tick, world.world_events.clone()));
        }
    }
}

impl RollbackSim for MatchSim {
    type Snapshot = MatchSnapshot;

    fn alloc_snapshot(&self) -> Self::Snapshot {
        MatchSnapshot {
            world: self.base.alloc_snapshot(),
            progress: RoomProgress::default(),
        }
    }

    fn tick(&self) -> u32 {
        match &self.room {
            Some(room) => room.progress.tick,
            None => self.base.tick(),
        }
    }

    fn step(
        &mut self,
        inputs: &[u8; MAX_PLAYERS],
        live_tick: u32,
        audio: &mut AudioRollbackTracker,
    ) {
        match &mut self.room {
            Some(room) => room.step(&mut self.base, inputs, live_tick, audio),
            None => self.base.step(inputs, live_tick, audio),
        }
    }

    fn is_over(&self) -> bool {
        match &self.room {
            Some(room) => room.progress.end.is_some(),
            None => self.base.is_over(),
        }
    }

    fn capture_snapshot(&self, dst: &mut Self::Snapshot) {
        self.base.capture_snapshot(&mut dst.world);
        dst.progress = self
            .room
            .as_ref()
            .map_or_else(RoomProgress::default, |room| room.progress);
    }

    fn restore_snapshot(&mut self, src: &Self::Snapshot) {
        self.base.restore_snapshot(&src.world);
        if let Some(room) = &mut self.room {
            room.progress = src.progress;
        }
    }

    /// That of the world. The rest follows from the worlds up to here.
    fn state_hash64(&self) -> u64 {
        self.base.state_hash64()
    }
}
