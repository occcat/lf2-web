//! Zero-`unsafe` [`lf2_net::RollbackSim`] adapter over [`WorldState`] using
//! compact active-slot snapshots (`CompactSlotSnapshot<Object, WorldAuxSnapshot>`)
//! so 8-frame GGPO rollback re-simulation copies only live entities plus POD
//! PRNG/stage/Lua blackboards.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::battle::{BattleHudContext, BattleHudResult, BattleSkirmishRuntime};
use crate::events::{AudioEvent, InputState};
use crate::object::Object;
use crate::stage::StageRuntime;
use crate::survival::SurvivalRuntime;
use crate::world::{FrameInput, LuaDialogueBanner, PlayerSlotConfig, WorldEvent, WorldState};
use lf2_core::{Edition, GameMode, Lf2Prng, VisualRng, MAX_OBJECTS};
use lf2_data::AssetDb;
use lf2_net::{AudioAction, AudioRollbackTracker, CompactSlotSnapshot, RollbackSim, MAX_PLAYERS};

/// Rollback-tracked audio trigger emitted during [`WorldRollbackSim::step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackAudioTrigger {
    /// Tick the sound belongs to.
    pub tick: u32,
    pub voice_id: u32,
    pub catchup_ticks: u32,
    pub event: AudioEvent,
}

/// Non-object simulation fields captured alongside active [`Object`] slots in
/// [`WorldCompactSnapshot`].
#[derive(Clone, Debug)]
pub struct WorldAuxSnapshot {
    pub rng: Lf2Prng,
    pub visual_rng: VisualRng,
    pub edition: Edition,
    pub mode: GameMode,
    pub difficulty: i32,
    pub slots: [PlayerSlotConfig; 8],
    pub bg_width: i32,
    pub bg_zmin: i32,
    pub bg_zmax: i32,
    pub bg_index: usize,
    pub camera_x: i32,
    pub camera_vx: i32,
    pub input_phase: i32,
    pub pause_req: i32,
    pub pause_next: i32,
    pub pause_state: i32,
    pub battle_paused: bool,
    pub fast_forward: bool,
    pub fkey_state: i32,
    pub unlimited_mp: bool,
    pub sky_weapon_cmd: i32,
    pub recover_cmd: i32,
    pub shake: i32,
    pub counter_12: i32,
    pub counter_3: i32,
    pub round_counter: i32,
    pub winning_team: i32,
    pub battle_elapsed: u32,
    pub tick_count: u64,
    pub hud_visible: bool,
    pub stage_camera_bound: i32,
    pub stage_player_x_bound: i32,
    pub stage_go_indicator: bool,
    pub stage_go_blink: i32,
    pub stage_banner_timer: i32,
    pub stage_clear_timer: i32,
    pub is_survival_stage: bool,
    pub curtain_active: bool,
    pub stage_runtime: StageRuntime,
    pub survival_runtime: SurvivalRuntime,
    pub battle_runtime: BattleSkirmishRuntime,
    pub battle_hud_ctx: BattleHudContext,
    pub last_battle_hud: BattleHudResult,
    pub battle_troop_death_counted: [bool; MAX_OBJECTS],
    pub lua_camera_lock: Option<(i32, i32)>,
    pub lua_shake_amp: i32,
    pub lua_shake_timer: u32,
    pub active_dialogue: Option<LuaDialogueBanner>,
}

impl Default for WorldAuxSnapshot {
    fn default() -> Self {
        let w = WorldState::new(Edition::Vanilla);
        Self::from_world(&w)
    }
}

impl WorldAuxSnapshot {
    pub fn from_world(w: &WorldState) -> Self {
        Self {
            rng: w.rng.clone(),
            visual_rng: w.visual_rng,
            edition: w.edition,
            mode: w.mode,
            difficulty: w.difficulty,
            slots: w.slots,
            bg_width: w.bg_width,
            bg_zmin: w.bg_zmin,
            bg_zmax: w.bg_zmax,
            bg_index: w.bg_index,
            camera_x: w.camera_x,
            camera_vx: w.camera_vx,
            input_phase: w.input_phase,
            pause_req: w.pause_req,
            pause_next: w.pause_next,
            pause_state: w.pause_state,
            battle_paused: w.battle_paused,
            fast_forward: w.fast_forward,
            fkey_state: w.fkey_state,
            unlimited_mp: w.unlimited_mp,
            sky_weapon_cmd: w.sky_weapon_cmd,
            recover_cmd: w.recover_cmd,
            shake: w.shake,
            counter_12: w.counter_12,
            counter_3: w.counter_3,
            round_counter: w.round_counter,
            winning_team: w.winning_team,
            battle_elapsed: w.battle_elapsed,
            tick_count: w.tick_count,
            hud_visible: w.hud_visible,
            stage_camera_bound: w.stage_camera_bound,
            stage_player_x_bound: w.stage_player_x_bound,
            stage_go_indicator: w.stage_go_indicator,
            stage_go_blink: w.stage_go_blink,
            stage_banner_timer: w.stage_banner_timer,
            stage_clear_timer: w.stage_clear_timer,
            is_survival_stage: w.is_survival_stage,
            curtain_active: w.curtain_active,
            stage_runtime: w.stage_runtime.clone(),
            survival_runtime: w.survival_runtime.clone(),
            battle_runtime: w.battle_runtime.clone(),
            battle_hud_ctx: w.battle_hud_ctx.clone(),
            last_battle_hud: w.last_battle_hud.clone(),
            battle_troop_death_counted: w.battle_troop_death_counted,
            lua_camera_lock: w.lua_camera_lock,
            lua_shake_amp: w.lua_shake_amp,
            lua_shake_timer: w.lua_shake_timer,
            active_dialogue: w.active_dialogue.clone(),
        }
    }

    pub fn apply_to_world(&self, w: &mut WorldState) {
        w.rng = self.rng.clone();
        w.visual_rng = self.visual_rng;
        w.edition = self.edition;
        w.mode = self.mode;
        w.difficulty = self.difficulty;
        w.slots = self.slots;
        w.bg_width = self.bg_width;
        w.bg_zmin = self.bg_zmin;
        w.bg_zmax = self.bg_zmax;
        w.bg_index = self.bg_index;
        w.camera_x = self.camera_x;
        w.camera_vx = self.camera_vx;
        w.input_phase = self.input_phase;
        w.pause_req = self.pause_req;
        w.pause_next = self.pause_next;
        w.pause_state = self.pause_state;
        w.battle_paused = self.battle_paused;
        w.fast_forward = self.fast_forward;
        w.fkey_state = self.fkey_state;
        w.unlimited_mp = self.unlimited_mp;
        w.sky_weapon_cmd = self.sky_weapon_cmd;
        w.recover_cmd = self.recover_cmd;
        w.shake = self.shake;
        w.counter_12 = self.counter_12;
        w.counter_3 = self.counter_3;
        w.round_counter = self.round_counter;
        w.winning_team = self.winning_team;
        w.battle_elapsed = self.battle_elapsed;
        w.tick_count = self.tick_count;
        w.hud_visible = self.hud_visible;
        w.stage_camera_bound = self.stage_camera_bound;
        w.stage_player_x_bound = self.stage_player_x_bound;
        w.stage_go_indicator = self.stage_go_indicator;
        w.stage_go_blink = self.stage_go_blink;
        w.stage_banner_timer = self.stage_banner_timer;
        w.stage_clear_timer = self.stage_clear_timer;
        w.is_survival_stage = self.is_survival_stage;
        w.curtain_active = self.curtain_active;
        w.stage_runtime = self.stage_runtime.clone();
        w.survival_runtime = self.survival_runtime.clone();
        w.battle_runtime = self.battle_runtime.clone();
        w.battle_hud_ctx = self.battle_hud_ctx.clone();
        w.last_battle_hud = self.last_battle_hud.clone();
        w.battle_troop_death_counted = self.battle_troop_death_counted;
        w.lua_camera_lock = self.lua_camera_lock;
        w.lua_shake_amp = self.lua_shake_amp;
        w.lua_shake_timer = self.lua_shake_timer;
        w.active_dialogue = self.active_dialogue.clone();
    }
}

/// Compact active-slot snapshot storing only live `Object` entries + [`WorldAuxSnapshot`].
pub type WorldCompactSnapshot = CompactSlotSnapshot<Object, WorldAuxSnapshot>;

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
    type Snapshot = WorldCompactSnapshot;

    fn alloc_snapshot(&self) -> Self::Snapshot {
        CompactSlotSnapshot::with_capacity(64)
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
        dst.clear_preserving_capacity();
        for i in 0..MAX_OBJECTS {
            if self.world.pool.exists[i] {
                dst.active_slots.push(i as u16);
                dst.dense_objects.push(self.world.pool.slots[i].clone());
            }
        }
        dst.aux = WorldAuxSnapshot::from_world(&self.world);
    }

    fn restore_snapshot(&mut self, src: &Self::Snapshot) {
        self.world.pool.clear();
        for (&slot_idx, obj) in src.active_slots.iter().zip(src.dense_objects.iter()) {
            let i = slot_idx as usize;
            if i < MAX_OBJECTS {
                self.world.pool.exists[i] = true;
                self.world.pool.slots[i].clone_from(obj);
            }
        }
        src.aux.apply_to_world(&mut self.world);
    }

    fn state_hash64(&self) -> u64 {
        self.world.state_hash64()
    }
}
