//! Digests over the complete simulation state.
//!
//! Every struct is taken apart field by field without a `..` rest pattern. A new field in the
//! engine therefore stops this crate from compiling until someone decides which column it belongs
//! to, so the digest cannot silently fall behind the state it is meant to cover.

use lf2_core::{Edition, FileIdx, GameMode, Lf2Prng, ObjSlot, ReplayFrame10, VisualRng};
use lf2_gameplay::{
    AudioEvent, BattleArchetype, BattleArmy, BattleHudContext, BattleHudResult,
    BattleSkirmishRuntime, BattleUnitSlot, HitSpark, LuaDialogueBanner, Object, ObjectPool,
    PlayerSlotConfig, StageActiveQueueSlot, StageRuntime, StageUnitSpawnState, SurvivalDifficulty,
    SurvivalRuntime, TournamentContestant, TournamentController, TournamentDifficulty,
    TournamentManager, TournamentMatch, TournamentMatchType, TournamentRound, TournamentState,
    WorldEvent, WorldState,
};
use std::fmt::Write as _;

/// Receives the flattened state, one leaf at a time.
pub trait Sink {
    fn word(&mut self, value: u64);
    fn bytes(&mut self, value: &[u8]);
    fn enter(&mut self, name: &'static str);
    fn enter_index(&mut self, index: usize);
    fn leave(&mut self);
}

/// 64-bit mixing hash. Takes whole words so that debug builds stay fast enough to hash the 400-slot
/// pool at every checkpoint.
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

    fn enter(&mut self, _name: &'static str) {}
    fn enter_index(&mut self, _index: usize) {}
    fn leave(&mut self) {}
}

/// Hashes a byte string, eight bytes at a time.
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = Hasher::default();
    hasher.bytes(bytes);
    hasher.finish()
}

/// Records every leaf as `(path, value)`, for naming the fields in which two states differ.
#[derive(Default)]
struct Listing {
    path: String,
    marks: Vec<usize>,
    leaves: Vec<(String, String)>,
}

impl Sink for Listing {
    fn word(&mut self, value: u64) {
        let value = value as i64;
        self.leaves.push((self.path.clone(), value.to_string()));
    }

    fn bytes(&mut self, value: &[u8]) {
        self.leaves.push((self.path.clone(), format!("{value:?}")));
    }

    fn enter(&mut self, name: &'static str) {
        self.marks.push(self.path.len());
        if !self.path.is_empty() {
            self.path.push('.');
        }
        self.path.push_str(name);
    }

    fn enter_index(&mut self, index: usize) {
        self.marks.push(self.path.len());
        let _ = write!(self.path, "[{index}]");
    }

    fn leave(&mut self) {
        if let Some(mark) = self.marks.pop() {
            self.path.truncate(mark);
        }
    }
}

/// State that can be flattened into a [`Sink`].
pub trait Digest {
    fn digest(&self, sink: &mut impl Sink);
}

fn field<T: Digest + ?Sized>(sink: &mut impl Sink, name: &'static str, value: &T) {
    sink.enter(name);
    value.digest(sink);
    sink.leave();
}

/// Destructures `$value` exhaustively and digests the fields in the order written here.
macro_rules! digest_fields {
    ($sink:ident, $value:expr, $ty:ident { $($name:ident),+ $(,)? }) => {
        let $ty { $($name),+ } = $value;
        $(field($sink, stringify!($name), $name);)+
    };
}

macro_rules! digest_structs {
    ($($ty:ident { $($name:ident),+ $(,)? })+) => {$(
        impl Digest for $ty {
            fn digest(&self, sink: &mut impl Sink) {
                digest_fields!(sink, self, $ty { $($name),+ });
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

digest_ints!(u8, i8, u16, i32, u32, u64, usize, bool);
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

digest_arrays!(i32, u32, HitSpark, PlayerSlotConfig);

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
            Self::TournamentMatchFinished {
                winner_team,
                survivor_hps,
            } => {
                sink.word(7);
                field(sink, "winner_team", winner_team);
                field(sink, "survivor_hps", survivor_hps);
            }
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
        unit_state, remaining_times, active_obj_slot, cooldown, is_boss, is_soldier,
        is_ambient_loop,
    }
    StageRuntime {
        active_queue, current_stage_id, current_phase, phase_ticks, cleared, failed, phase_spawned,
        phase_has_boss, difficulty, human_players, bg_width, bg_zmin, bg_zmax, hero_bag,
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
        team1_kills_or_deaths, team2_kills_or_deaths, team1_formation, team2_formation,
        team1_ratio_mode, team2_ratio_mode, team1_defense, team2_defense, battle_over,
    }
    BattleHudResult {
        team1_men, team2_men, team1_hp, team2_hp, team1_reserve_total, team2_reserve_total,
        spawned_count, team1_line, team2_line, team1_formation_line, team2_formation_line,
        team2_formation_x,
    }
    TournamentContestant { slot_id, char_id, controller, hp, max_hp, progress, is_boss, name }
    TournamentMatch {
        match_id, round, team1_slots, team2_slots, is_cpu_vs_cpu, completed, winner_team,
        replay_filename,
    }
    TournamentManager {
        state, match_type, difficulty, current_round, contestants, seed_order, match_history,
    }
    Object {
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
        get_weapon_counter, enemy, team, spark_count, sparks, blocked_up, blocked_down,
        blocked_left, blocked_right, chase_target, ai_target_x, ai_target_z, follow_order,
        input_history, vars, tag, tag_len, lua_spawn_notified, lua_last_frame_notified,
    }
}

/// Splits [`WorldState`] into the three parts that get separate digests.
fn visit_world(
    world: &WorldState,
    rest: &mut impl Sink,
    live: &mut impl Sink,
    residue: &mut impl Sink,
) {
    let WorldState {
        pool,
        rng,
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
        hud_visible,
        stage_camera_bound,
        stage_player_x_bound,
        stage_go_indicator,
        stage_go_blink,
        stage_banner_timer,
        stage_clear_timer,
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
        battle_troop_death_counted,
        tournament_mgr,
        tournament_active_match,
        audio_events,
        world_events,
    } = world;

    macro_rules! rest_fields {
        ($($name:ident),+ $(,)?) => { $(field(rest, stringify!($name), $name);)+ };
    }
    rest_fields!(
        rng,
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
        hud_visible,
        stage_camera_bound,
        stage_player_x_bound,
        stage_go_indicator,
        stage_go_blink,
        stage_banner_timer,
        stage_clear_timer,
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
        battle_troop_death_counted,
        tournament_mgr,
        tournament_active_match,
        audio_events,
        world_events,
    );

    let ObjectPool {
        exists,
        spawned_this_tick,
        active_attackers,
        active_targets,
        slots: objects,
    } = pool;
    field(live, "exists", exists);
    field(residue, "spawned_this_tick", spawned_this_tick);
    field(residue, "active_attackers", active_attackers);
    field(residue, "active_targets", active_targets);
    for (index, object) in objects.iter().enumerate() {
        if exists[index] {
            live.enter_index(index);
            object.digest(live);
            live.leave();
        } else {
            residue.enter_index(index);
            object.digest(residue);
            residue.leave();
        }
    }
}

/// Digest of a [`WorldState`], split so that a mismatch already tells which part moved.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct WorldDigest {
    /// Everything outside the object pool, including both random number generators.
    pub world: u64,
    /// Which slots are occupied and every field of the objects in them.
    pub live: u64,
    /// Leftovers in unoccupied slots and the pool's per-tick scratch lists. The engine should not
    /// depend on these, but nothing enforces that, so they are recorded as well.
    pub residue: u64,
}

impl WorldDigest {
    pub fn of(world: &WorldState) -> Self {
        let (mut rest, mut live, mut residue) =
            (Hasher::default(), Hasher::default(), Hasher::default());
        visit_world(world, &mut rest, &mut live, &mut residue);
        Self {
            world: rest.finish(),
            live: live.finish(),
            residue: residue.finish(),
        }
    }
}

/// Lists the leaves in which two worlds differ, as `part path: left != right`.
///
/// Slow, meant for failure messages. Compare [`WorldDigest`]s first.
pub fn world_differences(left: &WorldState, right: &WorldState) -> Vec<String> {
    let list = |world: &WorldState| {
        let mut parts = [Listing::default(), Listing::default(), Listing::default()];
        let [rest, live, residue] = &mut parts;
        visit_world(world, rest, live, residue);
        parts.map(|part| part.leaves)
    };
    let mut out = Vec::new();
    for ((name, left), right) in ["world", "live", "residue"]
        .into_iter()
        .zip(list(left))
        .zip(list(right))
    {
        let left: std::collections::BTreeMap<_, _> = left.into_iter().collect();
        let mut right: std::collections::BTreeMap<_, _> = right.into_iter().collect();
        for (path, value) in &left {
            match right.remove(path) {
                Some(other) if other == *value => {}
                Some(other) => out.push(format!("{name} {path}: {value} != {other}")),
                None => out.push(format!("{name} {path}: {value} != (absent)")),
            }
        }
        for (path, other) in right {
            out.push(format!("{name} {path}: (absent) != {other}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest_of(value: &impl Digest) -> u64 {
        let mut hasher = Hasher::default();
        value.digest(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn floats_are_compared_by_bits_except_for_nan_payloads() {
        assert_ne!(digest_of(&0.0f64), digest_of(&-0.0f64));
        let other_nan = f64::from_bits(f64::NAN.to_bits() ^ (1 << 63) ^ 1);
        assert_eq!(digest_of(&f64::NAN), digest_of(&other_nan));
    }

    #[test]
    fn collections_do_not_run_into_each_other() {
        let split = |a: &[u32], b: &[u32]| {
            let mut hasher = Hasher::default();
            a.to_vec().digest(&mut hasher);
            b.to_vec().digest(&mut hasher);
            hasher.finish()
        };
        assert_ne!(split(&[1, 2], &[]), split(&[1], &[2]));
        assert_ne!(digest_of(&"ab\0".to_string()), digest_of(&"ab".to_string()));
    }

    #[test]
    fn each_part_of_the_world_has_its_own_digest() {
        let mut base = WorldState::new(Edition::Vanilla);
        base.pool.exists[3] = true;
        let before = WorldDigest::of(&base);
        assert!(world_differences(&base, &base.clone()).is_empty());

        let mut world = base.clone();
        world.f6_uses = 1;
        let after = WorldDigest::of(&world);
        assert_ne!(after.world, before.world);
        assert_eq!((after.live, after.residue), (before.live, before.residue));
        assert_eq!(world_differences(&base, &world), ["world f6_uses: 0 != 1"]);

        let mut world = base.clone();
        world.pool.slots[3].vrest_of_objects[399] = 7;
        let after = WorldDigest::of(&world);
        assert_ne!(after.live, before.live);
        assert_eq!((after.world, after.residue), (before.world, before.residue));

        let mut world = base.clone();
        world.pool.slots[4].hp = 1;
        let after = WorldDigest::of(&world);
        assert_ne!(after.residue, before.residue);
        assert_eq!((after.world, after.live), (before.world, before.live));
    }
}
