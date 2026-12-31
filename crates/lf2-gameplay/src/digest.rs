//! Walks over the complete simulation state, field by field.
//!
//! Every struct is taken apart without a `..` rest pattern. A new field in the engine therefore
//! does not compile until someone lists it here, and with it decides whether the simulation reads
//! it, so neither [`WorldState::state_hash64`] nor the golden hashes can silently fall behind.

use crate::{
    ArmyDamage, AudioEvent, BattleArchetype, BattleArmy, BattleHudContext, BattleHudResult,
    BattleSkirmishRuntime, BattleUnitSlot, ComputerTeam, CorpseTimers, HitSpark, LostSignal,
    LuaDialogueBanner, Object, ObjectPool, OutOfReach, OverdueLanding, PauseTimers,
    PlayerSlotConfig, StageActiveQueueSlot, StageRuntime, StageUnitSpawnState, SurvivalDifficulty,
    SurvivalRuntime, Swept, TournamentContestant, TournamentController, TournamentDifficulty,
    TournamentManager, TournamentMatch, TournamentMatchType, TournamentRound, TournamentSeat,
    TournamentState, Untouchable, WorldEvent, WorldState, IDLE_COMPUTER_TICKS, LATE_COMPUTER_TICKS,
    LOST_SIGNAL_TICKS, MAX_PAUSE_TICKS, OUT_OF_REACH_TICKS, OVERDUE_LANDING_TICKS,
    STUCK_CORPSE_TICKS, UNTOUCHABLE_TICKS,
};
use lf2_core::{Edition, FileIdx, GameMode, Lf2Prng, ObjSlot, ReplayFrame10, VisualRng};

/// Receives the flattened state, one leaf at a time.
pub trait Sink {
    fn word(&mut self, value: u64);
    fn bytes(&mut self, value: &[u8]);

    /// Whether to include the fields marked `#[output]`. They hold what the simulation hands to the
    /// screen and the speakers, and it never reads them back.
    fn wants_output(&self) -> bool {
        true
    }

    fn enter(&mut self, _name: &'static str) {}
    fn enter_index(&mut self, _index: usize) {}
    fn leave(&mut self) {}
}

/// 64-bit mixing hash. Takes whole words, because the state consists of a lot of small numbers.
#[derive(Clone, Debug)]
pub struct Hasher(u64);

impl Default for Hasher {
    fn default() -> Self {
        Self(0x6C66_325F_676F_6C64)
    }
}

impl Hasher {
    pub fn finish(&self) -> u64 {
        let mut h = self.0;
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^ (h >> 31)
    }
}

impl Sink for Hasher {
    fn word(&mut self, value: u64) {
        let h = (self.0 ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 32);
    }

    fn bytes(&mut self, value: &[u8]) {
        self.word(value.len() as u64);
        let mut chunks = value.chunks_exact(8);
        for chunk in &mut chunks {
            let mut word = [0; 8];
            word.copy_from_slice(chunk);
            self.word(u64::from_le_bytes(word));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut word = [0; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.word(u64::from_le_bytes(word));
        }
    }
}

/// Leaves out what cannot influence the rest of the match.
#[derive(Default)]
struct SimulationHasher(Hasher);

impl Sink for SimulationHasher {
    fn word(&mut self, value: u64) {
        self.0.word(value);
    }

    fn bytes(&mut self, value: &[u8]) {
        self.0.bytes(value);
    }

    fn wants_output(&self) -> bool {
        false
    }
}

/// State that can be flattened into a [`Sink`].
pub trait Digest {
    fn digest(&self, sink: &mut impl Sink);
}

/// Digests `value` under `name`.
pub fn field<T: Digest + ?Sized>(sink: &mut impl Sink, name: &'static str, value: &T) {
    sink.enter(name);
    value.digest(sink);
    sink.leave();
}

/// Destructures `$value` exhaustively and digests the fields in the order written here.
macro_rules! digest_fields {
    ($sink:ident, $value:expr, $ty:ident { $($(#[$kind:ident])? $name:ident),+ $(,)? }) => {
        let $ty { $($name),+ } = $value;
        $(digest_fields!(@one $sink, $name $(, $kind)?);)+
    };
    (@one $sink:ident, $name:ident) => {
        field($sink, stringify!($name), $name)
    };
    (@one $sink:ident, $name:ident, output) => {
        if $sink.wants_output() {
            field($sink, stringify!($name), $name);
        }
    };
    (@one $sink:ident, $name:ident, separate) => {
        let _ = $name;
    };
    // Written before it is read on every tick, so nothing carries over to the next one.
    (@one $sink:ident, $name:ident, within_tick) => {
        let _ = $name;
    };
    // Tells the objects apart. The numbers may differ between two computers in a match, so only
    // whether they agree counts. Golden hashes leave them out as well.
    (@one $sink:ident, $name:ident, identity) => {
        let _ = $name;
    };
    // Follows from the fields that are digested.
    (@one $sink:ident, $name:ident, derived) => {
        let _ = $name;
    };
}

macro_rules! digest_structs {
    ($($ty:ident { $($(#[$kind:ident])? $name:ident),+ $(,)? })+) => {$(
        impl Digest for $ty {
            fn digest(&self, sink: &mut impl Sink) {
                digest_fields!(sink, self, $ty { $($(#[$kind])? $name),+ });
            }
        }
    )+};
}

macro_rules! digest_ints {
    ($($ty:ty),+) => {$(
        impl Digest for $ty {
            fn digest(&self, sink: &mut impl Sink) {
                sink.word(*self as i64 as u64);
            }
        }
    )+};
}

digest_ints!(u8, i8, u16, i16, i32, u32, u64, usize, bool);
digest_ints!(
    Edition,
    GameMode,
    BattleArchetype,
    SurvivalDifficulty,
    TournamentController,
    TournamentDifficulty,
    TournamentMatchType,
    TournamentRound,
    TournamentState
);

impl Digest for f64 {
    fn digest(&self, sink: &mut impl Sink) {
        // NaN payloads are the one part of f64 arithmetic that Wasm leaves unspecified.
        let value = if self.is_nan() { f64::NAN } else { *self };
        sink.word(value.to_bits());
    }
}

impl Digest for str {
    fn digest(&self, sink: &mut impl Sink) {
        sink.bytes(self.as_bytes());
    }
}

impl Digest for String {
    fn digest(&self, sink: &mut impl Sink) {
        self.as_str().digest(sink);
    }
}

impl<const N: usize> Digest for [u8; N] {
    fn digest(&self, sink: &mut impl Sink) {
        sink.bytes(self);
    }
}

impl<const N: usize> Digest for [bool; N] {
    fn digest(&self, sink: &mut impl Sink) {
        sink.bytes(&self.map(u8::from));
    }
}

fn digest_items<T: Digest>(sink: &mut impl Sink, items: &[T]) {
    for (index, item) in items.iter().enumerate() {
        sink.enter_index(index);
        item.digest(sink);
        sink.leave();
    }
}

macro_rules! digest_arrays {
    ($($ty:ty),+) => {$(
        impl<const N: usize> Digest for [$ty; N] {
            fn digest(&self, sink: &mut impl Sink) {
                digest_items(sink, self);
            }
        }
    )+};
}

digest_arrays!(i32, u32, HitSpark, PlayerSlotConfig, Option<TournamentSeat>);

impl<T: Digest> Digest for Vec<T> {
    fn digest(&self, sink: &mut impl Sink) {
        field(sink, "len", &self.len());
        digest_items(sink, self);
    }
}

impl<T: Digest> Digest for Option<T> {
    fn digest(&self, sink: &mut impl Sink) {
        field(sink, "is_some", &self.is_some());
        if let Some(value) = self {
            value.digest(sink);
        }
    }
}

impl Digest for (i32, i32) {
    fn digest(&self, sink: &mut impl Sink) {
        digest_items(sink, &[self.0, self.1]);
    }
}

impl Digest for ObjSlot {
    fn digest(&self, sink: &mut impl Sink) {
        self.0.digest(sink);
    }
}

impl Digest for FileIdx {
    fn digest(&self, sink: &mut impl Sink) {
        self.0.digest(sink);
    }
}

/// A timer is written from half of its limit onwards. Below that it only counts how long ordinary
/// falls last, and leaving it out keeps the hashes of matches without a stuck body as they were. Two
/// machines that disagree about a timer still find out long before the limit can act on it.
impl Digest for CorpseTimers {
    fn digest(&self, sink: &mut impl Sink) {
        for (slot, &ticks) in self.0.iter().enumerate() {
            if ticks >= STUCK_CORPSE_TICKS / 2 {
                sink.enter_index(slot);
                ticks.digest(sink);
                sink.leave();
            }
        }
    }
}

/// Written from half of the limit onwards, for the reasons given above.
impl Digest for OutOfReach {
    fn digest(&self, sink: &mut impl Sink) {
        if self.0 >= OUT_OF_REACH_TICKS / 2 {
            self.0.digest(sink);
        }
    }
}

/// Written from half of the limit onwards, for the reasons given above.
impl Digest for Untouchable {
    fn digest(&self, sink: &mut impl Sink) {
        if self.0 >= UNTOUCHABLE_TICKS / 2 {
            self.0.digest(sink);
        }
    }
}

/// Written from half of the limit onwards, for the reasons given above.
impl Digest for OverdueLanding {
    fn digest(&self, sink: &mut impl Sink) {
        if self.0 >= OVERDUE_LANDING_TICKS / 2 {
            self.0.digest(sink);
        }
    }
}

/// Written from half of the limit onwards, for the reasons given above.
impl Digest for LostSignal {
    fn digest(&self, sink: &mut impl Sink) {
        if self.0 >= LOST_SIGNAL_TICKS / 2 {
            self.0.digest(sink);
        }
    }
}

/// Adds nothing without F9. Afterwards every tick counts, because the first one already decides what
/// becomes of an enemy who drinks.
impl Digest for Swept {
    fn digest(&self, sink: &mut impl Sink) {
        if *self != Self::default() {
            self.0.digest(sink);
        }
    }
}

/// Written from half of the limit onwards and during a break, for the reasons given above.
impl Digest for PauseTimers {
    fn digest(&self, sink: &mut impl Sink) {
        for (slot, &ticks) in self.0.iter().enumerate() {
            if !(0..MAX_PAUSE_TICKS / 2).contains(&ticks) {
                sink.enter_index(slot);
                ticks.digest(sink);
                sink.leave();
            }
        }
    }
}

/// The same again: only computers who are about to be left behind or given up show up in the hash.
impl Digest for ComputerTeam {
    fn digest(&self, sink: &mut impl Sink) {
        let Self { late, idle } = self;
        if *late >= LATE_COMPUTER_TICKS / 2 {
            field(sink, "late", late);
        }
        if *idle >= IDLE_COMPUTER_TICKS / 2 {
            field(sink, "idle", idle);
        }
    }
}

impl Digest for Lf2Prng {
    fn digest(&self, sink: &mut impl Sink) {
        field(sink, "table", self.table());
        field(sink, "i", &self.index_i());
        field(sink, "j", &self.index_j());
        field(sink, "reseed_flag", &self.reseed_flag());
    }
}

impl Digest for VisualRng {
    fn digest(&self, sink: &mut impl Sink) {
        // The state is private, but one xorshift step maps it to its output one-to-one.
        let mut copy = *self;
        copy.next_u64().digest(sink);
    }
}

impl Digest for AudioEvent {
    fn digest(&self, sink: &mut impl Sink) {
        match self {
            Self::ItemSound { world_x, sound_id } => {
                sink.word(0);
                field(sink, "world_x", world_x);
                field(sink, "sound_id", sound_id);
            }
            Self::FixedSound { world_x, fixed_id } => {
                sink.word(1);
                field(sink, "world_x", world_x);
                field(sink, "fixed_id", fixed_id);
            }
        }
    }
}

impl Digest for WorldEvent {
    fn digest(&self, sink: &mut impl Sink) {
        match self {
            Self::BgmPlay(path) => {
                sink.word(0);
                field(sink, "path", path);
            }
            Self::BgmStageDefault(stage) => {
                sink.word(1);
                field(sink, "stage", stage);
            }
            Self::BgmPause(paused) => {
                sink.word(2);
                field(sink, "paused", paused);
            }
            Self::UiSound(id) => {
                sink.word(3);
                field(sink, "id", &(*id as i32));
            }
            Self::SfxPath { world_x, path } => {
                sink.word(4);
                field(sink, "world_x", world_x);
                field(sink, "path", path);
            }
            Self::BackgroundChanged { bg_index } => {
                sink.word(5);
                field(sink, "bg_index", bg_index);
            }
            Self::ReturnToMenu => sink.word(6),
            Self::NextDemo => sink.word(8),
            Self::TournamentMatchFinished => sink.word(7),
            Self::RoundRestarted => sink.word(9),
        }
    }
}

type EntityVars = lf2_lua::EntityVars;
type StageVars = lf2_lua::StageVars;

digest_structs! {
    HitSpark { x, y, kind }
    PlayerSlotConfig { joined, is_human, char_id, team }
    EntityVars { keys, vals, kinds }
    StageVars { seq_pc, seq_wait, keys, vals, kinds, flags }
    LuaDialogueBanner { speaker, portrait, text, ticks_remaining }
    ReplayFrame10 { inputs, func_flags, unlock_flags }
    StageUnitSpawnState {
        spawned_count, spawned_slots, id, spawn_x, hp, reserve, join_hp, join_reserve, act, spawn_y,
    }
    StageActiveQueueSlot {
        unit_state, total, instances, is_boss, is_soldier,
    }
    StageRuntime {
        active_queue, current_stage_id, current_phase, phase_ticks, cleared, boss_alive, phase_spawned,
        phase_clear, difficulty, human_players, bound, bg_zmin, bg_zmax, hero_bag,
        hero_bag_cursor, vars, input_locked,
    }
    SurvivalRuntime {
        current_wave, difficulty, curtain_state, curtain_wipe, curtain_wait, anim_tick,
    }
    BattleUnitSlot { unit_id, active_count, reserve_count, total_quota, unit_hp }
    BattleArmy {
        army_id, team_id, multiplier, archetype, slots, casualties, target_max_active,
    }
    BattleSkirmishRuntime { armies, battle_over, winning_team }
    BattleHudContext {
        slot_count, unit_ids, reserve_counts, active_caps, bg_width, bg_zmin, bg_zmax,
        team1_kills_or_deaths, team2_kills_or_deaths, #[output] damage_taken, team1_formation,
        team2_formation,
        team1_ratio_mode, team2_ratio_mode, team1_defense, team2_defense, battle_over,
    }
    BattleHudResult {
        team1_men, team2_men, team1_hp, team2_hp, team1_reserve_total, team2_reserve_total,
        spawned_count, team1_line, team2_line, team1_formation_line, team2_formation_line,
        team2_formation_x,
    }
    TournamentContestant { slot_id, char_id, controller, hp, max_hp, progress, is_boss, name }
    TournamentSeat { contestant, transformed_to_id }
    TournamentMatch {
        match_id, round, team1_slots, team2_slots, seats, is_cpu_vs_cpu, completed, winner_team,
    }
    TournamentManager {
        state, match_type, difficulty, current_round, contestants, seed_order, match_history,
    }
    Object {
        #[identity] births, #[identity] master_births,
        file_idx, move_counter, dash_counter, blink_time, x, y, z, attacks, pic_x_gain, y_accl,
        z_accl, x_velocity, y_velocity, z_velocity, x_position, y_position, z_position, frame_id1,
        frame_id2, frame_id3, frame_id4, facing, cpoint_hurt, wait_counter, cpoint_catcher,
        cpoint_caught, cpoint_hold_timer, weapon_type, weapon_id, holder_id, fall, shaking, bdefend,
        attack_press, jump_press, defend_press, defend_lock, right_press, left_press, up_press,
        down_press, holding_up, holding_down, holding_left, holding_right, holding_attack,
        holding_jump, holding_defend, click_up, click_down, click_left, click_right, click_attack,
        click_jump, click_defend, click_dra, click_dla, click_dua, click_dda, click_drj, click_dlj,
        click_duj, click_ddj, click_dja, curing_hp, heal_timer, flag_e8, has_arest, can_hit_flag,
        flag_eb, arest, vrest_of_objects, injured_of_attack, itr_of_attack, successful_attacks,
        attackable_distance, vulnerable_distance, clone, thrower_slot, hp, dark_hp, max_hp, mp,
        reserve, join_reserve, join_hp, pic_no_gain, weapon_hp, thrown_injury, uid, fusion_state,
        fusion_partner, fusion_self_id, fusion_partner_id, firen_counter, transformed_to_id,
        armor_multiplier, player_index, total_attack, hp_lost, mp_used, owner, kills,
        get_weapon_counter, enemy, team, #[output] spark_count, #[output] sparks, blocked_up, blocked_down,
        blocked_left, blocked_right, chase_target, ai_target_x, ai_target_z, follow_order,
        input_history, out_of_reach, untouchable, overdue_landing, lost_signal, swept, vars, tag, tag_len, lua_spawn_notified, lua_last_frame_notified,
        #[within_tick] walk_frame,
    }
}

/// Adds nothing while no army was hurt, so that the other modes hash as they did without it.
impl Digest for ArmyDamage {
    fn digest(&self, sink: &mut impl Sink) {
        if *self != Self::default() {
            self.0.digest(sink);
        }
    }
}

/// Everything in a [`WorldState`] except the object pool.
pub fn digest_outside_the_pool(world: &WorldState, sink: &mut impl Sink) {
    digest_fields!(
        sink,
        world,
        WorldState {
            #[separate]
            pool,
            rng,
            #[output]
            visual_rng,
            edition,
            mode,
            difficulty,
            slots,
            bg_width,
            bg_zmin,
            bg_zmax,
            bg_index,
            camera_x,
            camera_vx,
            replay_panning,
            replay_cam_x,
            replay_cam_vx,
            input_phase,
            pause_req,
            pause_next,
            pause_state,
            battle_paused,
            fast_forward,
            fkey_state,
            unlimited_mp,
            sky_weapon_cmd,
            recover_cmd,
            f6_uses,
            f7_uses,
            f8_uses,
            f9_uses,
            cheat_lf2net,
            cheat_herofighter,
            shake,
            counter_12,
            counter_3,
            round_counter,
            winning_team,
            battle_elapsed,
            tick_count,
            #[output]
            hud_visible,
            stage_camera_bound,
            stage_player_x_bound,
            stage_exit_open,
            stage_banner_counter,
            stage_shutter,
            stage_fade,
            #[derived]
            stage_overlay,
            is_survival_stage,
            curtain_active,
            stage_runtime,
            survival_runtime,
            lua_camera_lock,
            lua_shake_amp,
            lua_shake_timer,
            active_dialogue,
            battle_runtime,
            battle_hud_ctx,
            last_battle_hud,
            army_fallen,
            corpse_timers,
            pause_timers,
            computer_team,
            tournament_mgr,
            tournament_active_match,
            #[output]
            audio_events,
            #[output]
            world_events,
        }
    );
}

/// Hashes what the engine still reads from a slot after its object is gone.
///
/// The original game follows stored slot numbers without checking that the slot is in use, and the
/// port keeps that behaviour. Add a field here when code starts to read it from such a slot.
/// `tests/rollback_state.rs` in `lf2-golden` looks for missing ones, but its matches do not run into
/// all of these cases.
fn hash_vacant_slot(object: &Object, hasher: &mut Hasher) {
    let mut pair = |a: i32, b: i32| hasher.word(u64::from(a as u32) << 32 | u64::from(b as u32));
    // Target of a homing projectile. Several of the cases below need `file_idx` as well.
    pair(object.x, object.y);
    pair(object.z, object.hp);
    pair(i32::from(object.file_idx.0), object.frame_id1 as i32);
    // Holder or held weapon of an object in a fight.
    pair(object.holder_id, object.weapon_type);
    // Catcher of a caught fighter.
    pair(object.cpoint_catcher, object.frame_id4 as i32);
    // Buttons of the first eight slots, which skip the end of a round.
    pair(object.click_attack.into(), object.click_jump.into());
    object.y_position.digest(hasher);
}

/// See [`WorldState::state_hash64`].
pub(crate) fn hash_simulation(world: &WorldState) -> u64 {
    let mut hasher = SimulationHasher::default();
    digest_outside_the_pool(world, &mut hasher);
    let ObjectPool {
        exists,
        slots,
        // Never read, or rebuilt by every frame before use.
        spawned_this_tick: _,
        active_attackers: _,
        active_targets: _,
    } = &world.pool;
    exists.digest(&mut hasher);
    for (object, &occupied) in slots.iter().zip(exists) {
        if occupied {
            object.digest(&mut hasher);
            // Tells where the score of the partner counts after the split.
            if let Some(partner) = object.hidden_partner().and_then(|slot| slots.get(slot)) {
                partner.owner.digest(&mut hasher);
            }
        } else {
            hash_vacant_slot(object, &mut hasher.0);
        }
    }
    hasher.0.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies one change to a fresh world with a single fighter and tells whether the hash moves.
    fn notices(change: impl FnOnce(&mut WorldState)) -> bool {
        let mut world = WorldState::new(Edition::Vanilla);
        world.pool.exists[3] = true;
        let before = world.state_hash64();
        change(&mut world);
        world.state_hash64() != before
    }

    #[test]
    fn hash_covers_what_the_simulation_reads() {
        assert!(notices(|w| {
            let table = *w.rng.table();
            w.rng.load_table(&table, 0, 1);
        }));
        assert!(notices(|w| w.input_phase = 1));
        assert!(notices(|w| w.slots[7].is_human = true));
        assert!(notices(|w| w.stage_runtime.phase_clear = true));
        assert!(notices(|w| w.pool.exists[4] = true));
        assert!(notices(|w| w.pool.slots[3].vrest_of_objects[399] = 1));
        assert!(notices(|w| w.pool.slots[3].holding_jump = true));
        assert!(notices(|w| w.corpse_timers.0[20] = STUCK_CORPSE_TICKS / 2));
        assert!(notices(|w| w.pause_timers.0[3] = MAX_PAUSE_TICKS / 2));
        assert!(notices(|w| w.pause_timers.0[3] = -1));
        assert!(notices(
            |w| w.pool.slots[3].out_of_reach.0 = OUT_OF_REACH_TICKS / 2
        ));
        assert!(notices(
            |w| w.pool.slots[3].untouchable.0 = UNTOUCHABLE_TICKS / 2
        ));
        assert!(notices(
            |w| w.pool.slots[3].overdue_landing.0 = OVERDUE_LANDING_TICKS / 2
        ));
        assert!(notices(
            |w| w.pool.slots[3].lost_signal.0 = LOST_SIGNAL_TICKS / 2
        ));
        assert!(notices(|w| w.pool.slots[3].swept.0 = 1));
        assert!(notices(|w| w.computer_team.late = LATE_COMPUTER_TICKS / 2));
        assert!(notices(|w| w.computer_team.idle = IDLE_COMPUTER_TICKS / 2));
        // Slots without an object still count where the engine looks at them.
        assert!(notices(|w| w.pool.slots[5].x = 1));
        assert!(notices(|w| w.pool.slots[5].click_jump = true));
        // So does where the score of a fighter counts who is part of a fusion.
        let fused_with_owner = |owner| {
            let mut world = WorldState::new(Edition::Vanilla);
            world.pool.exists[3] = true;
            world.pool.slots[3].fusion_state = 1;
            world.pool.slots[3].fusion_partner = Some(ObjSlot(5));
            world.pool.slots[5].owner = owner;
            world.state_hash64()
        };
        assert_ne!(fused_with_owner(1), fused_with_owner(2));
    }

    #[test]
    fn hash_ignores_output_and_unused_leftovers() {
        assert!(!notices(|w| w.visual_rng = VisualRng::new(1)));
        assert!(!notices(|w| w.hud_visible = false));
        assert!(!notices(|w| w.world_events.push(WorldEvent::ReturnToMenu)));
        assert!(!notices(|w| w.pool.slots[3].spark_count = 1));
        assert!(!notices(|w| w.pool.slots[3].births = 1));
        assert!(!notices(|w| w.pool.slots[3].master_births = 1));
        assert!(!notices(|w| w.pool.slots[5].kills = 1));
        assert!(!notices(
            |w| w.corpse_timers.0[20] = STUCK_CORPSE_TICKS / 2 - 1
        ));
        assert!(!notices(|w| w.pause_timers.0[3] = MAX_PAUSE_TICKS / 2 - 1));
        assert!(!notices(
            |w| w.pool.slots[3].out_of_reach.0 = OUT_OF_REACH_TICKS / 2 - 1
        ));
        assert!(!notices(
            |w| w.pool.slots[3].untouchable.0 = UNTOUCHABLE_TICKS / 2 - 1
        ));
        assert!(!notices(
            |w| w.pool.slots[3].overdue_landing.0 = OVERDUE_LANDING_TICKS / 2 - 1
        ));
        assert!(!notices(
            |w| w.pool.slots[3].lost_signal.0 = LOST_SIGNAL_TICKS / 2 - 1
        ));
        assert!(!notices(
            |w| w.computer_team.late = LATE_COMPUTER_TICKS / 2 - 1
        ));
        assert!(!notices(
            |w| w.computer_team.idle = IDLE_COMPUTER_TICKS / 2 - 1
        ));
    }
}
