//! Complete deterministic `WorldState` and 12-step battle simulation pipeline
//! (`app.cpp:2550..4100`, `0x0041bc90`, `0x0041b5d0`, `0x00419a60`).
//!
//! Zero mutable statics, zero OS/SDL/DOM dependencies, and `Clone`-based full snapshot/rollback
//! equivalence (`world_copy == world_stepped_from_snapshot`).

use crate::ai::{ai_control_object, ai_end_endless_move, AiWorldParams};
use crate::attack::attack_process;
use crate::battle::{
    step_battle_mode_spawner_and_hud, BattleHudContext, BattleHudResult, BattleSkirmishRuntime,
};
use crate::entity::{
    compute_opoint_spread_vx, object_frame_advance, object_input_tick_observed, object_is_stranded,
    object_physics_tick, object_process_hit_fa, slot_unpack_network_inputs,
    world_average_velocities, world_step_collisions,
};
use crate::events::{AudioEvent, InputState, NoopObserver, SimObserver};
use crate::grapple::{
    world_process_cpoint_chain_observed, world_process_cpoint_sync, world_process_firzen_fusion,
};
use crate::object::{Object, ObjectPool};
use crate::stage::{StageRuntime, FIRST_DYNAMIC_SLOT};
use crate::stage_flow::{ComputerTeam, StageOverlay, IDLE_COMPUTER_TICKS};
use crate::survival::{SurvivalDifficulty, SurvivalRuntime};
use crate::teleport::teleport_entity;
use crate::tournament::{TournamentManager, TournamentMatch};
use crate::weapon::{world_process_weapons, world_validate_weapon_holders};
use lf2_core::{
    Edition, FileIdx, GameMode, Lf2Prng, ObjSlot, ReplayFrame10, ReplayFuncBits, ReplayUnlockBits,
    UiSoundId, VirtualKey, VisualRng, BASEBALL_DAT, BEER_DAT, BOOMERANG_DAT, BROKEN_WEAPON_DAT,
    CRIMINAL_DAT, ETC_DAT, FACING_LEFT, FACING_RIGHT, FIREN_FLAME_DAT, HENRY_ARROW1_DAT, HOE_DAT,
    ICE_SWORD_DAT, ITR_HEAL, KNIFE_DAT, LOUISE_EX_DAT, LOUIS_ARMOUR_DAT, LOUIS_WRISTER_DAT,
    MAX_OBJECTS, MILK_DAT, STATE_BURNING, STATE_DRINKING, STATE_FALLING, STATE_FIRE_RUN, STATE_ICE,
    STATE_LYING, STATE_ROWING, STATE_SELF_DESPAWN, STATE_SELF_HEAL, STICK_DAT, STONE_DAT,
    TELEPORT_TO_ENEMY, TELEPORT_TO_TEAM, TYPE_ATTACK, TYPE_CHARACTER, TYPE_DRINK,
    TYPE_HEAVY_WEAPON, TYPE_LIGHT_WEAPON, TYPE_THROW_WEAPON, WOODEN_BOX_DAT,
};
use lf2_data::{AssetDb, BackgroundDef, FileDef};

/// What a state makes of the object that is in it when its tick begins. The numbers mean objects of the
/// edition that the object comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FormChange {
    /// State 9995: a character turns into LouisEX.
    LouisEx,
    /// States 4000 to 4999. Not part of 2.0a. Going by the data of NTSD, which is the only one to use
    /// it, the object goes on with the same frame of the other one.
    SameFrame(u32),
    /// States 8000 to 8999: the object starts over as the other one.
    Afresh(u32),
    /// State 9996: a character bursts out of the armour of Louis.
    ShedArmour,
}

impl FormChange {
    const fn of_state(state: u32) -> Option<Self> {
        match state {
            4000..=4999 => Some(Self::SameFrame(state - 4000)),
            8000..=8999 => Some(Self::Afresh(state - 8000)),
            9995 => Some(Self::LouisEx),
            9996 => Some(Self::ShedArmour),
            _ => None,
        }
    }
}

/// The file 998 or 999, with the effects that all objects share, for something that happens to an
/// object of `from`. That is the one of its own edition, or without it the one being played.
fn effect_file(db: &AssetDb, from: FileIdx, id: u32) -> Option<(FileIdx, &FileDef)> {
    db.file_by_ref(from, id).or_else(|| db.file_by_id(id))
}

/// Secret cheat virtual-key codes matching `app.cpp::dispatch_fkey_action`.
pub const FKEY_SECRET_LF2NET: u8 = 0xFE;
pub const FKEY_SECRET_HEROFIGHTER: u8 = 0xFF;

/// Stage mode: for how many ticks a dead enemy may be kept from lying down. After that it is treated
/// as lying, which removes it or lets it change sides or come back.
///
/// This is a safeguard of the port, not a rule of the original. There a phase ends only when no enemy
/// exists any more, and a dead one disappears only from a lying frame, so the stage hangs in 2.0a too
/// when attacks hold the body for good, when a computer's fighter never lets go of it, or when such
/// bodies fill all slots and the next enemies cannot come. Kate's editions have moves that hold
/// bodies, and NTSD's paper bombs leave a helper without HP behind that plays an endless frame.
/// Whether the executables they shipped with differ could not be checked.
///
/// Characters that came on with 0 HP count too while somebody holds them. Kate's Firzen catches
/// whoever is in front of him by merely standing there. Two such players take a victim from each
/// other on every tick, so that nobody holds it long enough to hit or to throw it.
///
/// The limit leaves ordinary fights alone. In 560 runs through the stages of all editions 25526
/// bodies lay down by themselves, all but 14 of them within 600 ticks. The limit ended 188 others, 187
/// of them in Kate's second and third edition, where Katian holds on to bodies.
pub const STUCK_CORPSE_TICKS: u16 = 1500;

/// For each object, the ticks counted towards [`STUCK_CORPSE_TICKS`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CorpseTimers(pub [u16; MAX_OBJECTS]);

impl Default for CorpseTimers {
    fn default() -> Self {
        Self([0; MAX_OBJECTS])
    }
}

/// Stage mode: for how many ticks in a row an enemy without HP may show itself where no player can
/// walk. After that it is treated as lying, as with [`STUCK_CORPSE_TICKS`].
///
/// This is a safeguard of the port as well. Kate's editions bring on enemies with 0 HP who perform a
/// move and are gone after it. A few of those moves only end when somebody hits them, and beyond the
/// bound hardly anything does, so the stage hangs in 2.0a too.
///
/// Ticks without a body do not count. The actors who time a scene stand beyond the bound as well, for
/// up to 900 ticks, but they are hidden and leave when the scene is over.
///
/// The limit is measured with this very count in 2960 games of all editions. The moves that end by
/// themselves show a body out there for 149 ticks at most, and whoever flew out of the stage and got
/// back in did so within 377. Beaten enemies who are about to vanish or to join can take longer, up to
/// 1560 ticks in 3820 later games without the limit. Most of them lie in stage 24 of Kate's first
/// edition, whose bound of 1 leaves everybody outside. The limit only brings that same end sooner.
pub const OUT_OF_REACH_TICKS: u16 = 450;

/// Stage mode: for how many ticks the only enemies left may be such that nobody can hit them, see
/// [`body_is_far`]. After that they are defeated.
///
/// This is a safeguard of the port too. In the last phase of Kate's second edition 5-7, Articuno has
/// its body 20000 pixels above its picture. A chest lets Dragonite out after 900 ticks, whose blow
/// reaches that far and ends the stage. But it flies past only once, and it lands too early when there
/// is nobody to hit in the four ticks before, for instance because the player is lying down. After
/// that nothing can hit Articuno any more, and the stage hangs in 2.0a too.
///
/// F9 does not help. It takes the HP of Articuno, which flies on all the same.
///
/// The count stands still while there are others to fight, and starts over when the enemy can be hit.
/// When Dragonite does strike, it is at 920 at most. In 8026 games of all editions nobody else got
/// beyond 247, and whoever got beyond 900 never went away without the limit.
pub const UNTOUCHABLE_TICKS: u16 = 1500;

/// How far away from a character its body is out of everybody's reach, in pixels. The whole picture
/// is 794 wide. Of those who stay like that for good, nobody has it nearer than 20000.
const FAR_BODY: i64 = 1000;

/// Ticks that a character may wait for a signal, see [`waits_for_signal`]. After that it stands.
///
/// NTSD's Itachi waits like this in frame 152 of his Tsukuyomi for the crow he sent out. If the
/// victim gets away just then, mostly by a blow from somebody else, the crow has nobody to hold,
/// vanishes and never gives the sign. He stands there for good, no key does anything and nobody can
/// hit him. When he is an enemy the stage hangs. 2.0a does the same with this data. The signal
/// takes 6 or 7 ticks when it comes, see `docs/original-parity.md`.
pub const LOST_SIGNAL_TICKS: u16 = 60;

/// Ticks that an enemy may go on after F9 took all its HP. Then it stops and falls.
///
/// Whoever has no HP left falls as soon as he stands or walks. Everybody gets there after his move,
/// unless the move leads back to itself. A key would end it, but nobody without HP presses one. So the
/// Ninetales and the Dragonair of Kate's editions breathe fire and ice for good, the bandits who hide
/// in the air stay there, and each of them holds up the stage until somebody hits it. 2.0a does the
/// same with this data. A blow that takes the last HP makes its victim fall, so without F9 nobody gets
/// into this.
///
/// In 2358 games of all editions, F9 took the HP of 97250 enemies. Those whose move ends by itself fell
/// after 506 ticks at most, and after 676 when put into every frame there is. See
/// `docs/original-parity.md`.
///
/// Whoever drinks does not wait that long. F9 also breaks the bottle, and without one the drink never
/// ends. He lets go of it at once, as when it is empty.
pub const SWEPT_TICKS: u16 = 900;

/// Whether only a signal ends this frame. It leads back to itself, has no body that somebody could
/// strike, and carries an attack that takes the attacker to another frame on contact (`kind: 8`).
/// The signal is an object that appears where that attack is, far away from the fight.
fn waits_for_signal(file: &FileDef, frame: u32) -> bool {
    file.frames.get(frame as usize).is_some_and(|data| {
        data.next == frame as i32
            && data.bdys(&file.frames).is_empty()
            && data
                .itrs(&file.frames)
                .iter()
                .any(|itr| itr.kind == ITR_HEAL)
    })
}

/// Ticks in a row that a character may spend in hit pauses before [`PAUSE_BREAK_TICKS`] set in.
///
/// Whoever hits and whoever is hit stand still for a few ticks. Nobody can act in that time, not
/// even fall. Attacks that follow each other fast enough renew the pause before it is over, so two
/// fighters can hold each other in the air for good, and a beam the one it bounces off. The original
/// has no limit, see `docs/original-parity.md`.
///
/// The number is measured. With it every move of Kate's fighters still ends the same way for somebody
/// who stands still: whom it would have killed dies, if a little later. 210 and 300 let some live.
/// What it does end are the pauses of those who block a beam and lose nothing.
pub const MAX_PAUSE_TICKS: i16 = 330;

/// Ticks without a pause that a character gets after [`MAX_PAUSE_TICKS`]. Hits count as always.
/// That is enough to drop from the air or to walk out of an attack.
pub const PAUSE_BREAK_TICKS: i16 = 15;

/// For each object, the ticks it has been in a hit pause, or as a negative number the ticks that are
/// left of its break.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PauseTimers(pub [i16; MAX_OBJECTS]);

impl Default for PauseTimers {
    fn default() -> Self {
        Self([0; MAX_OBJECTS])
    }
}

/// Ticks that a character may stand on the ground in a move that only a landing ends. After that the
/// character lands.
///
/// Fire, the roll in the air and a fall go on until the character comes down. Somebody who is already
/// down stays like that for good, loses nothing and cannot act. Weak fire sets people alight without
/// throwing them, some of Kate's fighters can turn from burning into the roll, and her Woody gets
/// into it when a jump is cut short. In all editions a throw begins with the victim below the ground,
/// and leaves them there when the thrower is struck down in that very tick. The flash of Kate's
/// Firce777 holds people a little below it too, where a flute can turn them into a fall. The
/// original has no limit, see `docs/original-parity.md`.
pub const OVERDUE_LANDING_TICKS: u16 = 60;

/// Whether only a landing ends this frame. The engine puts everybody into the same frames for that.
/// Moves with the same states in frames of their own end by themselves, or with a key.
const fn waits_for_landing(frame: u32, state: u32) -> bool {
    matches!(
        (state, frame),
        (STATE_ROWING, 100 | 101 | 108 | 109)
            | (STATE_BURNING, 203..=206)
            | (STATE_FALLING, 180..=191)
    )
}

/// How long somebody who is brought back in a versus match cannot be hit, like at its start.
const REVIVED_BLINK: i32 = 75;

/// What the players can do with a versus match that is decided. The first wins over the others.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum VersusChoice {
    Leave,
    Restart,
    Revive,
}

/// [`WorldState::round_counter`] when the music stops, a while after the last fighter fell.
pub(crate) const MUSIC_STOPS_AT: i32 = 80;

/// Seats of a match, for humans and computers together.
const SEATS: usize = 8;
/// The computer of seat 0 fights in this object slot, the others follow.
pub(crate) const FIRST_COMPUTER_SLOT: usize = 10;

/// The object slot of the fighter who starts the match from `seat`.
///
/// This is the rule of the original (`0x00429730`), and `Object::owner` of these fighters is the same
/// number. Its code tells humans from computers by it: a slot below 10 is a human.
pub const fn starting_slot(seat: usize, is_human: bool) -> usize {
    if is_human {
        seat
    } else {
        seat + FIRST_COMPUTER_SLOT
    }
}

/// What the player chose for a seat, used by input dispatch, Stage, Tournament, and Camera. See
/// [`starting_slot`] for where its fighter is.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct PlayerSlotConfig {
    pub joined: bool,
    pub is_human: bool,
    pub char_id: u32,
    pub team: u32,
}

/// Pure-data per-tick host input snapshot fed into `WorldState::step_battle_frame`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FrameInput {
    /// Live inputs of the humans in seats `0..8`.
    pub slot_inputs: [Option<InputState>; 8],
    /// Lets humans play in all eight seats, as in a rollback match. Otherwise the last four belong
    /// to the AI whatever their configuration says, because the original game has four players.
    pub eight_humans: bool,
    /// Optional 8-slot packed input bytes for replay playback or lockstep net sync.
    pub playback_inputs: Option<[u8; 8]>,
    /// The seats whose keys count once a versus match is decided, one bit for each. `0` stands
    /// for all of them. A room sets the bit of its host.
    pub deciders: u8,
    /// Optional replay function/unlock flags applied in phase 0 during playback.
    pub playback_func_flags: u8,
    pub playback_unlock_flags: u8,
    /// True when driving from a recorded `.lfr` playback stream.
    pub is_replay_playback: bool,
    /// True when recording or running lockstep (causes 2-phase input clear cadence).
    pub net_active: bool,
    /// Function/secret key triggers pressed this tick (`VirtualKey::F1..F9 as u8`, `0xFE`, `0xFF`).
    pub fkeys: Vec<u8>,
    /// True on the tick Space / Enter / Attack / Jump goes down, to turn a page of the ending.
    pub curtain_action_pressed: bool,
}

/// Active dialogue overlay triggered by a Lua stage script (`ctx.ui.dialogue` / `lf2.stage.sequence`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LuaDialogueBanner {
    pub speaker: String,
    pub portrait: String,
    pub text: String,
    pub ticks_remaining: u32,
}

/// Non-audio lifecycle/shell events emitted deterministically by `WorldState::step_battle_frame`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorldEvent {
    BgmPlay(String),
    BgmStageDefault(u32),
    BgmPause(bool),
    UiSound(UiSoundId),
    /// Dynamic path-based SFX requested by a Lua hook (`ctx.play_sfx(self, path)`).
    SfxPath {
        world_x: i32,
        path: String,
    },
    BackgroundChanged {
        bg_index: usize,
    },
    ReturnToMenu,
    /// A demo is over and nobody left it, so another one follows.
    NextDemo,
    /// The result is in `WorldState::tournament_mgr`.
    TournamentMatchFinished,
    /// A versus match started over on the same ground. Everybody stands somewhere else now.
    RoundRestarted,
}

/// Complete, self-contained deterministic LF2 simulation state (zero mutable statics).
#[derive(Clone, Debug)]
pub struct WorldState {
    pub pool: ObjectPool,
    pub rng: Lf2Prng,
    pub visual_rng: VisualRng,

    pub edition: Edition,
    pub mode: GameMode,
    pub difficulty: i32,
    pub slots: [PlayerSlotConfig; 8],

    // Active arena bounds & camera state
    pub bg_width: i32,
    pub bg_zmin: i32,
    pub bg_zmax: i32,
    pub bg_index: usize,
    pub camera_x: i32,
    pub camera_vx: i32,
    pub replay_panning: bool,
    pub replay_cam_x: i32,
    pub replay_cam_vx: i32,

    // Master battle loop state machine (0x0041BC90)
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
    pub f6_uses: u32,
    pub f7_uses: u32,
    pub f8_uses: u32,
    pub f9_uses: u32,
    pub cheat_lf2net: bool,
    pub cheat_herofighter: bool,

    pub shake: i32,
    pub counter_12: i32,
    pub counter_3: i32,
    pub round_counter: i32,
    pub winning_team: i32,
    pub battle_elapsed: u32,
    pub tick_count: u64,
    pub hud_visible: bool,

    // Stage & Survival director state
    pub stage_camera_bound: i32,
    pub stage_player_x_bound: i32,
    /// `DAT_00450bac`: the stage is won, and its right side is open.
    pub stage_exit_open: bool,
    /// `DAT_00450b9c`: runs down for the title of the stage and for the arrow, see `stage_flow`.
    pub stage_banner_counter: i32,
    /// `DAT_00450ba4`: ticks since the shutters began to close, `0` while there are none.
    pub stage_shutter: i32,
    /// Ticks since somebody pressed a key after "STAGE CLEAR!", else `0`. The next chapter follows
    /// once the screen has gone dark.
    pub stage_fade: i32,
    /// Follows from the fields above and is only drawn.
    pub stage_overlay: StageOverlay,
    pub is_survival_stage: bool,
    pub curtain_active: bool,
    pub stage_runtime: StageRuntime,
    pub survival_runtime: SurvivalRuntime,

    // Lua cutscene / camera / dialogue extensions (no-op when None/0)
    pub lua_camera_lock: Option<(i32, i32)>,
    pub lua_shake_amp: i32,
    pub lua_shake_timer: u32,
    pub active_dialogue: Option<LuaDialogueBanner>,

    // Battle & Tournament runtimes
    pub battle_runtime: BattleSkirmishRuntime,
    pub battle_hud_ctx: BattleHudContext,
    pub last_battle_hud: BattleHudResult,
    /// Slots with members of the two armies in battle mode who are dead, so that nobody is counted
    /// twice.
    pub army_fallen: [bool; MAX_OBJECTS],
    pub corpse_timers: CorpseTimers,
    pub pause_timers: PauseTimers,
    pub computer_team: ComputerTeam,
    pub tournament_mgr: TournamentManager,
    /// The championship match that is being played.
    pub tournament_active_match: Option<TournamentMatch>,

    // Per-tick deterministic output event buffers (drained/cleared each tick)
    pub audio_events: Vec<AudioEvent>,
    pub world_events: Vec<WorldEvent>,
}

impl Default for WorldState {
    fn default() -> Self {
        Self::new(Edition::Vanilla)
    }
}

/// Whether the frame has a body that can be hit where the object is drawn. Kate hides somebody by
/// leaving the body out or by moving it above or to the left of the picture.
fn shows_body(file: &FileDef, frame: u32) -> bool {
    file.frames.get(frame as usize).is_some_and(|frame| {
        let mut bodies = frame.bdys(&file.frames).iter();
        bodies.any(|body| body.x + body.w > 0 && body.y + body.h > 0)
    })
}

/// Whether the frame has a body, but so far away from the character that only an attack made for it
/// gets there. A frame without a body does not count. Scenes are full of those, and they end.
fn body_is_far(file: &FileDef, frame: u32) -> bool {
    /// The way from the character to a span that begins at `start`, along one axis.
    fn way(start: i32, center: i32, size: i32) -> i64 {
        let near = i64::from(start) - i64::from(center);
        near.max(-(near + i64::from(size)))
    }
    file.frames.get(frame as usize).is_some_and(|frame| {
        let bodies = frame.bdys(&file.frames);
        !bodies.is_empty()
            && bodies.iter().all(|body| {
                let across = way(body.x, frame.centerx, body.w);
                across.max(way(body.y, frame.centery, body.h)) >= FAR_BODY
            })
    })
}

/// Stops the object and puts it on the ground.
fn lay_down(object: &mut Object) {
    (object.y, object.y_position) = (0, 0.0);
    (object.x_velocity, object.y_velocity, object.z_velocity) = (0.0, 0.0, 0.0);
    (object.pic_x_gain, object.y_accl, object.z_accl) = (0.0, 0.0, 0.0);
}

impl WorldState {
    pub fn new(edition: Edition) -> Self {
        Self {
            pool: ObjectPool::new(),
            rng: Lf2Prng::new(),
            visual_rng: VisualRng::new(0x4C46_3252_5649_5331),
            edition,
            mode: GameMode::Vs,
            difficulty: 1,
            slots: [PlayerSlotConfig::default(); 8],
            bg_width: 2400,
            bg_zmin: 350,
            bg_zmax: 470,
            bg_index: 0,
            camera_x: 0,
            camera_vx: 0,
            replay_panning: false,
            replay_cam_x: -1000,
            replay_cam_vx: 0,
            input_phase: 0,
            pause_req: 0,
            pause_next: 0,
            pause_state: 0,
            battle_paused: false,
            fast_forward: false,
            fkey_state: 0,
            unlimited_mp: false,
            sky_weapon_cmd: 0,
            recover_cmd: 0,
            f6_uses: 0,
            f7_uses: 0,
            f8_uses: 0,
            f9_uses: 0,
            cheat_lf2net: false,
            cheat_herofighter: false,
            shake: 0,
            counter_12: 0,
            counter_3: 0,
            round_counter: 0,
            winning_team: -1,
            battle_elapsed: 0,
            tick_count: 0,
            hud_visible: true,
            stage_camera_bound: 0,
            stage_player_x_bound: 0,
            stage_exit_open: false,
            stage_banner_counter: 0,
            stage_shutter: 0,
            stage_fade: 0,
            stage_overlay: StageOverlay::default(),
            is_survival_stage: false,
            curtain_active: false,
            stage_runtime: StageRuntime::new(),
            survival_runtime: SurvivalRuntime::new(SurvivalDifficulty::Normal),
            lua_camera_lock: None,
            lua_shake_amp: 0,
            lua_shake_timer: 0,
            active_dialogue: None,
            battle_runtime: BattleSkirmishRuntime::new(),
            battle_hud_ctx: BattleHudContext::default(),
            last_battle_hud: BattleHudResult::default(),
            army_fallen: [false; MAX_OBJECTS],
            corpse_timers: CorpseTimers::default(),
            pause_timers: PauseTimers::default(),
            computer_team: ComputerTeam::default(),
            tournament_mgr: TournamentManager::new(),
            tournament_active_match: None,
            audio_events: Vec::with_capacity(32),
            world_events: Vec::with_capacity(8),
        }
    }

    /// Makes this world identical to `source`, what is left in unoccupied object slots included.
    ///
    /// Same result as `clone`, but it reuses the memory of the object pool. A rollback match copies
    /// its world several times per frame.
    pub fn copy_from(&mut self, source: &Self) {
        macro_rules! copy {
            ($($field:ident),+ $(,)?) => {
                // No `..`, so that a new field does not compile until it is listed below.
                let Self { $($field),+ } = source;
                $(self.$field.clone_from($field);)+
            };
        }
        copy!(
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
            stage_exit_open,
            stage_banner_counter,
            stage_shutter,
            stage_fade,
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
            audio_events,
            world_events,
        );
    }

    /// Resets battle simulation state for a fresh match (preserving edition & cheats).
    pub fn reset_match(&mut self) {
        self.pool.clear();
        self.input_phase = 0;
        self.pause_req = 0;
        self.pause_next = 0;
        self.pause_state = 0;
        self.battle_paused = false;
        self.fast_forward = false;
        self.fkey_state = 0;
        self.unlimited_mp = false;
        self.sky_weapon_cmd = 0;
        self.recover_cmd = 0;
        self.f6_uses = 0;
        self.f7_uses = 0;
        self.f8_uses = 0;
        self.f9_uses = 0;
        self.shake = 0;
        self.counter_12 = 0;
        self.counter_3 = 0;
        self.round_counter = 0;
        self.winning_team = -1;
        self.battle_elapsed = 0;
        self.tick_count = 0;
        self.hud_visible = true;
        self.camera_x = 0;
        self.camera_vx = 0;
        self.replay_panning = false;
        self.replay_cam_x = -1000;
        self.replay_cam_vx = 0;
        self.stage_camera_bound = 0;
        self.stage_player_x_bound = 0;
        self.stage_exit_open = false;
        self.stage_banner_counter = 0;
        self.stage_shutter = 0;
        self.stage_fade = 0;
        self.stage_overlay = StageOverlay::default();
        self.is_survival_stage = false;
        self.curtain_active = false;
        self.lua_camera_lock = None;
        self.lua_shake_amp = 0;
        self.lua_shake_timer = 0;
        self.active_dialogue = None;
        self.stage_runtime.vars.clear();
        self.stage_runtime.input_locked = false;
        self.battle_hud_ctx = BattleHudContext::default();
        self.last_battle_hud = BattleHudResult::default();
        self.army_fallen = [false; MAX_OBJECTS];
        self.corpse_timers = CorpseTimers::default();
        self.pause_timers = PauseTimers::default();
        self.computer_team = ComputerTeam::default();
        self.audio_events.clear();
        self.world_events.clear();
    }

    /// Configures arena geometry from a `BackgroundDef` and synchronizes `StageRuntime`.
    pub fn set_background(&mut self, bg: &BackgroundDef, bg_index: usize) {
        self.bg_width = bg.width;
        self.bg_zmin = bg.zboundary_min;
        self.bg_zmax = bg.zboundary_max;
        self.bg_index = bg_index;
        self.stage_runtime
            .set_bg_bounds(bg.width, bg.zboundary_min, bg.zboundary_max);
    }

    /// Spawns the fighter of a seat into its [`starting_slot`] and fills in `slots[seat]`.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_fighter(
        &mut self,
        db: &AssetDb,
        seat: usize,
        char_id: u32,
        team: u32,
        x: i32,
        z: i32,
        is_human: bool,
    ) -> bool {
        if seat >= SEATS {
            return false;
        }
        let Some((fidx, file)) = db.file_by_id(char_id) else {
            return false;
        };
        let slot = starting_slot(seat, is_human);
        let obj = &mut self.pool.slots[slot];
        obj.reset();
        obj.file_idx = fidx;
        obj.weapon_hp = file.weapon_hp;
        obj.team = team;
        obj.owner = slot as i32;
        obj.x = x;
        obj.z = z;
        obj.x_position = f64::from(x);
        obj.z_position = f64::from(z);
        obj.facing = if x > self.bg_width / 2 {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };
        self.pool.exists[slot] = true;
        self.pool.clear_vrest_for_slot(ObjSlot(slot as u16));

        self.slots[seat] = PlayerSlotConfig {
            joined: true,
            is_human,
            char_id,
            team,
        };
        true
    }

    #[inline]
    pub const fn can_use_battle_helpers(&self) -> bool {
        matches!(self.mode, GameMode::Vs) || self.cheat_herofighter
    }

    #[inline]
    pub const fn is_entity_visible(blink_time: i32) -> bool {
        let abs_blink = blink_time.abs();
        (abs_blink % 4) < 2 && blink_time > -25
    }

    pub fn is_shadow_visible(&self, db: &AssetDb, slot: ObjSlot) -> bool {
        if !slot.is_valid() || !self.pool.exists[slot.as_usize()] {
            return false;
        }
        let obj = &self.pool.slots[slot.as_usize()];
        let Some(file) = db.file(obj.file_idx) else {
            return false;
        };
        let without = db.traits(obj.file_idx);
        if obj.weapon_type < 0
            || obj.blink_time <= -70
            || without.is_some_and(|traits| traits.roster_meta.hide_shadow)
        {
            return false;
        }
        if let Some(fr) = file.frames.get(obj.frame_id1 as usize) {
            if fr.state == 0xbbd || fr.state == 0x270d {
                return false;
            }
        }
        (obj.blink_time.abs() % 4) < 2
    }

    /// Computes authentic 20-slot active HP sum (`0x0041BC90` `.lfr` / lockstep checksum).
    pub fn active_hp_sum(&self) -> i32 {
        let mut sum = 0i32;
        for i in 0..20usize {
            if self.pool.exists[i] {
                sum = sum.wrapping_add(self.pool.slots[i].hp);
            }
        }
        sum
    }

    /// Hash of everything that influences the rest of the match, for detecting that the two sides of
    /// a rollback match have drifted apart. Equal states hash the same on every platform.
    pub fn state_hash64(&self) -> u64 {
        crate::digest::hash_simulation(self)
    }

    /// Folded 32-bit state checksum (`(h ^ (h >> 32)) as u32`) for `lf2-net` datagrams.
    #[inline]
    pub fn state_hash32(&self) -> u32 {
        let h = self.state_hash64();
        (h ^ (h >> 32)) as u32
    }

    /// 1:1 Lift of `app.cpp::dispatch_fkey_action` (`0x00416c70..0x00416f60`).
    pub fn dispatch_fkey_action(&mut self, fkey_vk: u8, rec_out: &mut ReplayFrame10) {
        let stage_fkeys_ok = self.can_use_battle_helpers();
        // The ending is not a part of the match that could be paused (`0x00416dd0`, `0x00416df0`).
        let can_pause = !self.curtain_active;
        match fkey_vk {
            FKEY_SECRET_LF2NET => {
                rec_out.unlock_flags |= ReplayUnlockBits::LF2NET;
                self.cheat_lf2net = !self.cheat_lf2net;
                self.world_events.push(WorldEvent::UiSound(UiSoundId::Pass));
            }
            FKEY_SECRET_HEROFIGHTER => {
                rec_out.unlock_flags |= ReplayUnlockBits::HEROFIGHTER;
                self.cheat_herofighter = !self.cheat_herofighter;
                self.world_events.push(WorldEvent::UiSound(UiSoundId::End));
            }
            v if v == VirtualKey::F1 as u8 && can_pause => {
                self.pause_req = 1 - self.pause_state;
                self.pause_next = self.pause_req;
                self.battle_paused = self.pause_req == 1;
                self.world_events
                    .push(WorldEvent::BgmPause(self.battle_paused));
            }
            v if v == VirtualKey::F2 as u8 && can_pause => {
                self.pause_next = 1;
                self.pause_req = 0;
                self.battle_paused = false;
            }
            v if v == VirtualKey::F3 as u8 => {
                rec_out.func_flags |= ReplayFuncBits::F3;
                self.fkey_state = 2;
            }
            v if v == VirtualKey::F4 as u8 => {
                self.pause_state = 0;
                self.pause_req = 0;
                self.pause_next = 0;
                self.battle_paused = false;
                self.fast_forward = false;
                if !matches!(
                    self.mode,
                    GameMode::OneOnOne | GameMode::TwoOnTwo | GameMode::Demo
                ) {
                    self.round_counter = 350;
                } else {
                    self.round_counter = 0;
                    self.world_events.push(WorldEvent::ReturnToMenu);
                }
            }
            v if v == VirtualKey::F5 as u8 => {
                self.fast_forward = !self.fast_forward;
            }
            v if v == VirtualKey::F6 as u8 => {
                if self.fkey_state < 2 && stage_fkeys_ok {
                    rec_out.func_flags |= ReplayFuncBits::F6;
                    self.unlimited_mp = !self.unlimited_mp;
                    self.f6_uses += 1;
                    self.fkey_state = 1;
                }
            }
            v if v == VirtualKey::F7 as u8 => {
                if self.fkey_state < 2 && stage_fkeys_ok {
                    rec_out.func_flags |= ReplayFuncBits::F7;
                    if self.round_counter == 0 {
                        self.recover_cmd = 1 - self.recover_cmd;
                        self.f7_uses += 1;
                        self.fkey_state = 1;
                    }
                }
            }
            v if v == VirtualKey::F8 as u8 => {
                if self.fkey_state < 2 && stage_fkeys_ok {
                    rec_out.func_flags |= ReplayFuncBits::F8;
                    if self.round_counter == 0 {
                        self.f8_uses += 1;
                        self.sky_weapon_cmd = 1;
                        self.fkey_state = 1;
                    }
                }
            }
            v if v == VirtualKey::F9 as u8 && self.fkey_state < 2 && stage_fkeys_ok => {
                rec_out.func_flags |= ReplayFuncBits::F9;
                if self.round_counter == 0 {
                    self.f9_uses += 1;
                    self.sky_weapon_cmd = 2;
                    self.fkey_state = 1;
                }
            }
            _ => {}
        }
    }

    pub fn dispatch_replay_fkey_flags(
        &mut self,
        func_flags: u8,
        unlock_flags: u8,
        rec_out: &mut ReplayFrame10,
    ) {
        if (unlock_flags & ReplayUnlockBits::LF2NET) != 0 {
            self.dispatch_fkey_action(FKEY_SECRET_LF2NET, rec_out);
        }
        if (unlock_flags & ReplayUnlockBits::HEROFIGHTER) != 0 {
            self.dispatch_fkey_action(FKEY_SECRET_HEROFIGHTER, rec_out);
        }
        if (func_flags & ReplayFuncBits::F3) != 0 {
            self.dispatch_fkey_action(VirtualKey::F3 as u8, rec_out);
        }
        if (func_flags & ReplayFuncBits::F6) != 0 {
            self.dispatch_fkey_action(VirtualKey::F6 as u8, rec_out);
        }
        if (func_flags & ReplayFuncBits::F7) != 0 {
            self.dispatch_fkey_action(VirtualKey::F7 as u8, rec_out);
        }
        if (func_flags & ReplayFuncBits::F8) != 0 {
            self.dispatch_fkey_action(VirtualKey::F8 as u8, rec_out);
        }
        if (func_flags & ReplayFuncBits::F9) != 0 {
            self.dispatch_fkey_action(VirtualKey::F9 as u8, rec_out);
        }
    }

    /// The seat of the fighter in `slot`, for the slots of those who started the match.
    pub fn seat_in_slot(&self, slot: usize) -> Option<usize> {
        if slot < SEATS {
            return Some(slot);
        }
        // Lua scripts also put objects into these slots.
        slot.checked_sub(FIRST_COMPUTER_SLOT)
            .filter(|&seat| seat < SEATS && self.slots[seat].joined && !self.slots[seat].is_human)
    }

    /// The seat whose fighter started the match in `slot`: a human in the slot of the seat, a
    /// computer ten slots further on.
    fn starter_seat(&self, slot: usize) -> Option<usize> {
        let seat = self.seat_in_slot(slot)?;
        let config = &self.slots[seat];
        (config.joined && config.is_human == (slot < SEATS)).then_some(seat)
    }

    /// Same, but only if a human plays the seat.
    pub fn human_seat_in_slot(&self, slot: usize) -> Option<usize> {
        (slot < SEATS && self.slots[slot].joined && self.slots[slot].is_human).then_some(slot)
    }

    /// The object slots of everyone who started the match and is still there, humans first.
    pub fn starters(&self) -> impl Iterator<Item = usize> + '_ {
        (0..FIRST_COMPUTER_SLOT + SEATS)
            .filter(|&slot| self.pool.exists[slot] && self.seat_in_slot(slot).is_some())
    }

    /// A free slot for an object that a Lua script creates. The slot of a computer stays reserved
    /// while it is fused into Firzen, because it comes back there.
    pub(crate) fn free_slot_for_script(&self) -> Option<ObjSlot> {
        (FIRST_COMPUTER_SLOT..MAX_OBJECTS)
            .find(|&slot| !self.pool.exists[slot] && self.seat_in_slot(slot).is_none())
            .map(|slot| ObjSlot(slot as u16))
    }

    /// Whether the fighter in `slot` obeys a player.
    fn is_played(&self, slot: usize, input: &FrameInput) -> bool {
        let seats = if input.eight_humans { SEATS } else { 4 };
        slot < seats && self.human_seat_in_slot(slot).is_some()
    }

    /// 1:1 Lift of `0x00419a60` (`slot_dispatch_inputs_and_ai`):
    /// latches human inputs for `0..8` and runs AI / `object_process_hit_fa` across `10..400`.
    ///
    /// The original never runs the AI below slot 10. The port does if no human plays the seat there.
    /// No match starts that way, but the QA tools hand over a player's fighter like this.
    #[allow(clippy::too_many_arguments)]
    fn slot_dispatch_inputs_and_ai_observed<O: SimObserver>(
        &mut self,
        db: &AssetDb,
        input: &FrameInput,
        ai_params: &AiWorldParams,
        clear_mode: i32,
        local_rec: &mut ReplayFrame10,
        observer: &mut O,
    ) {
        if !input.is_replay_playback {
            for i in 0..8 {
                if !self.pool.exists[i] {
                    // As in the original (`0x004198f0`), the keys reach the slot even if no fighter
                    // is there. Those who only watch and those whose fighter is gone close the score
                    // board with them.
                    if clear_mode == 0 {
                        let keys = input.slot_inputs[i].unwrap_or_default();
                        let vacant = &mut self.pool.slots[i];
                        vacant.click_attack = keys.attack;
                        vacant.click_jump = keys.jump;
                    }
                    continue;
                }
                if self.is_played(i, input) && (input.net_active || self.mode != GameMode::Demo) {
                    let obj = &mut self.pool.slots[i];
                    obj.latch_holding_from_click();
                    if clear_mode == 0 {
                        let inp = if self.stage_runtime.input_locked {
                            InputState::default()
                        } else {
                            input.slot_inputs[i].unwrap_or_default()
                        };
                        obj.click_up = inp.up;
                        obj.click_down = inp.down;
                        obj.click_left = inp.left;
                        obj.click_right = inp.right;
                        obj.click_attack = inp.attack;
                        obj.click_jump = inp.jump;
                        obj.click_defend = inp.defend;
                        local_rec.inputs[i] = inp.to_packed_byte();
                    }
                } else if !input.net_active
                    && self.slots[i].joined
                    && db.file(self.pool.slots[i].file_idx).is_some()
                {
                    self.computer_decides(db, i, ai_params, observer);
                }
            }
        }

        for i in 10..MAX_OBJECTS {
            if !self.pool.exists[i] {
                continue;
            }
            let fidx = self.pool.slots[i].file_idx;
            let Some(file) = db.file(fidx) else {
                continue;
            };
            if file.obj_type == TYPE_CHARACTER {
                self.computer_decides(db, i, ai_params, observer);
            } else if file
                .frames
                .get(self.pool.slots[i].frame_id1 as usize)
                .is_some_and(|f| f.hit_fa > 0)
            {
                object_process_hit_fa(&mut self.pool, db, &mut self.rng, ObjSlot(i as u16));
            }
        }
    }

    /// Convenience non-observed tick (`step_battle_frame` with `&mut NoopObserver`).
    pub fn step_frame(&mut self, db: &AssetDb, input: &FrameInput) -> ReplayFrame10 {
        self.step_battle_frame(db, input, &mut NoopObserver)
    }

    /// Master 12-step battle simulation tick (`app.cpp:2550..4100`, `0x0041bc90`).
    ///
    /// Monomorphized over `O: SimObserver` so `NoopObserver` incurs zero runtime overhead while
    /// QA harnesses observe all 5 hook points without modifying simulation semantics.
    pub fn step_battle_frame<O: SimObserver>(
        &mut self,
        db: &AssetDb,
        input: &FrameInput,
        observer: &mut O,
    ) -> ReplayFrame10 {
        self.audio_events.clear();
        self.world_events.clear();
        debug_assert_eq!(self.edition, db.edition, "the match and the data");

        // 1. Two-frame input phase alternation (0 <-> 1) & phase-0 pause latch
        self.input_phase = (self.input_phase + 1) & 1;
        let prev_paused = self.pause_state == 1;
        if self.input_phase == 0 {
            self.pause_state = self.pause_req;
            self.pause_req = self.pause_next;
        }
        let paused = self.pause_state == 1;
        self.battle_paused = paused;
        if paused != prev_paused {
            self.world_events.push(WorldEvent::BgmPause(paused));
        }

        let mut local_rec = ReplayFrame10::default();
        let unlock_chars = i32::from(self.cheat_lf2net);
        let z_min = self.bg_zmin;
        let z_max = self.bg_zmax;
        let stage_w = self.bg_width;

        let ai_params = AiWorldParams {
            mode: self.mode as i32,
            difficulty: self.difficulty,
            stage_width: stage_w,
            zboundary_min: z_min,
            zboundary_max: z_max,
            stage_bound: if self.stage_player_x_bound > 0 {
                self.stage_player_x_bound
            } else {
                stage_w
            },
            stage_last_phase: i32::from(self.stage_exit_open),
            random_game: self.mode == GameMode::Demo,
            unlock_chars,
        };

        // 2. Per-slot human & AI input dispatch (0x00419a60)
        if !paused {
            let clear_mode = if input.net_active || input.is_replay_playback {
                self.input_phase
            } else {
                0
            };
            self.slot_dispatch_inputs_and_ai_observed(
                db,
                input,
                &ai_params,
                clear_mode,
                &mut local_rec,
                observer,
            );
        }

        // 3. Phase-0 F1-F9 & cheat flag dispatch
        if self.input_phase == 0 {
            if input.is_replay_playback {
                for &fk in &input.fkeys {
                    if fk == VirtualKey::F1 as u8
                        || fk == VirtualKey::F2 as u8
                        || fk == VirtualKey::F4 as u8
                        || fk == VirtualKey::F5 as u8
                    {
                        self.dispatch_fkey_action(fk, &mut local_rec);
                    }
                }
                self.dispatch_replay_fkey_flags(
                    input.playback_func_flags,
                    input.playback_unlock_flags,
                    &mut local_rec,
                );
            } else {
                for &fk in &input.fkeys {
                    self.dispatch_fkey_action(fk, &mut local_rec);
                }
            }
        }

        // 4. Remote/playback packed input unpack
        if !paused {
            if let Some(ref packed) = input.playback_inputs {
                slot_unpack_network_inputs(&mut self.pool, Some(packed), self.input_phase);
                local_rec.inputs = *packed;
            }
        }

        if paused {
            self.fast_forward = false;
            return local_rec;
        }
        if self.pause_state == 2 {
            self.pause_state = 1;
            self.battle_paused = true;
        }

        self.tick_count += 1;

        if self.lua_shake_timer > 0 {
            self.lua_shake_timer -= 1;
            if self.lua_shake_timer == 0 {
                self.lua_shake_amp = 0;
            }
        }
        if let Some(ref mut dlg) = self.active_dialogue {
            if dlg.ticks_remaining > 0 {
                dlg.ticks_remaining -= 1;
            }
            if dlg.ticks_remaining == 0 {
                self.active_dialogue = None;
            }
        }

        // 5. Modulo counters & mode round-end / stage progression state machine (0x0041BC90)
        self.shake = 1 - self.shake;
        self.counter_12 = (self.counter_12 + 1) % 12;
        self.counter_3 = (self.counter_3 + 1) % 3;

        if self.curtain_active {
            let mut action = input.curtain_action_pressed;
            if !action {
                for p in 0..8usize {
                    let slot = &self.pool.slots[p];
                    // A new press only, so holding the key does not skip through the pages.
                    if slot.click_attack && !slot.holding_attack {
                        action = true;
                        break;
                    }
                }
            }
            self.survival_runtime.update_curtain_step(action);
            if self.survival_runtime.is_curtain_finished() {
                self.curtain_active = false;
                self.round_counter = 0;
                self.world_events.push(WorldEvent::ReturnToMenu);
            }
            return local_rec;
        }

        self.step_mode_progression(db);

        // The score board waits for a player, except in a demo, where another one follows.
        if self.round_counter == 145 && self.mode != GameMode::Demo {
            self.round_counter = 144;
        } else if self.round_counter > 349 {
            self.handle_round_end_reverts(db);
            return local_rec;
        }

        if self.round_counter >= 144 && self.mode == GameMode::Vs {
            // A versus match can go on. Attack leaves it as in the original, where Jump did so
            // too. Here Jump brings everybody back where they are, and Defend starts over.
            match self.versus_choice(input) {
                Some(VersusChoice::Leave) => self.round_counter = 350,
                Some(VersusChoice::Restart) => self.restart_versus(db),
                Some(VersusChoice::Revive) => self.revive_everybody(),
                None => {}
            }
        } else if self.round_counter >= 144 {
            let cleared = self.mode == GameMode::Stage && self.stage_runtime.cleared;
            // Without a player nobody would press the key that leads to the next chapter.
            let unattended = cleared && !self.slots.iter().any(|seat| seat.joined && seat.is_human);
            let leave = unattended
                || self.pool.slots[..SEATS]
                    .iter()
                    .any(|player| player.click_attack || player.click_jump);
            if leave && self.mode == GameMode::Demo {
                self.world_events.push(WorldEvent::ReturnToMenu);
            } else if leave && cleared {
                self.stage_fade = 1;
            } else if leave {
                self.round_counter = 350;
            }
        }

        let injuries = self.injuries_without_players(db);

        // 6. Per-object Loop 1: control input tick + teleport + Rudolf transform
        self.step_loop_1(db, unlock_chars, observer);

        // 7. Per-object Loop 2: physics + 9998 removal + Battle troop death + join/reserve + Rudolf revert
        self.step_loop_2(db);

        // 8. Mid-frame combat & sky weapon drop
        if self.mode == GameMode::Battle {
            self.step_battle_combat(db, unlock_chars, observer);
        } else {
            self.step_mid_frame_combat(db, unlock_chars, observer);
        }

        // 9. Bounds and camera (0x0041b5d0), then the stage (0x00437860) or the troops of a battle
        // (0x0043a860). All of it comes before the frames advance, so whoever comes on in this tick
        // takes part in the rest of it.
        self.apply_camera_and_stage_bounds(db);
        match self.mode {
            GameMode::Stage => self.step_stage(db),
            GameMode::Battle => {
                self.battle_hud_ctx.bg_width = self.bg_width;
                self.battle_hud_ctx.bg_zmin = self.bg_zmin;
                self.battle_hud_ctx.bg_zmax = self.bg_zmax;
                self.last_battle_hud = step_battle_mode_spawner_and_hud(
                    &mut self.pool,
                    db,
                    &mut self.rng,
                    &mut self.battle_hud_ctx,
                );
            }
            _ => {}
        }
        world_average_velocities(&mut self.pool);
        self.break_endless_pauses(db);

        // 10. Per-object Loop 3: transforms, regen, frame advance, opoint fanout, weapon break, team orders, ice/fire FX
        self.step_loop_3(db, input, observer);

        // 11. F8 sky weapon rain
        if self.sky_weapon_cmd == 1 {
            self.spawn_f8_sky_weapons(db);
        }

        // 12. Per-object Loop 4: F9 destroy, F7 recover, state 1700 self-heal, Jan heal & distance reset
        self.step_loop_4(db);
        self.watch_computers_without_players(db, injuries);

        local_rec
    }

    fn step_mode_progression(&mut self, db: &AssetDb) {
        if self.mode == GameMode::Stage {
            let mut any_player_alive = false;
            for i in 0..MAX_OBJECTS {
                if !self.pool.exists[i] {
                    continue;
                }
                let fighter = &self.pool.slots[i];
                let is_char = db
                    .file(fighter.file_idx)
                    .is_some_and(|f| f.obj_type == TYPE_CHARACTER);
                if !is_char || fighter.team == 0 || fighter.team >= 40 || fighter.team == 5 {
                    continue;
                }
                // F7 is dispatched in step 3 and restores team-1 slots in Loop 4.
                if fighter.hp > 0 || (self.recover_cmd == 1 && i < 8 && fighter.team == 1) {
                    any_player_alive = true;
                    break;
                }
            }

            // F7 brings a player back in this tick.
            let given_up = self.computer_team.idle >= IDLE_COMPUTER_TICKS && self.recover_cmd != 1;
            if !any_player_alive || given_up || self.stage_runtime.cleared {
                self.round_counter += 1;
                if !self.stage_runtime.cleared && self.round_counter == MUSIC_STOPS_AT {
                    self.fast_forward = false;
                    self.world_events.push(WorldEvent::BgmPause(true));
                    self.world_events.push(WorldEvent::UiSound(UiSoundId::End));
                }
            }
        } else {
            let mut team_counts = [0i32; 40];
            for i in 0..MAX_OBJECTS {
                if !self.pool.exists[i] {
                    continue;
                }
                let o = &self.pool.slots[i];
                // Clones count as well, they may still win for a master who has fallen.
                if o.hp > 0
                    && db
                        .file(o.file_idx)
                        .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                {
                    let t = o.team as usize;
                    if t > 0 && t < 40 && t != 5 {
                        team_counts[t] += 1;
                    }
                }
            }
            let mut alive_teams = 0i32;
            for (t, &cnt) in team_counts.iter().enumerate() {
                if cnt > 0 {
                    self.winning_team = t as i32;
                    alive_teams += 1;
                }
            }
            // An army that has nobody left on the field may still have a reserve.
            let decided = self.mode != GameMode::Battle || self.battle_hud_ctx.battle_over != 0;
            if alive_teams < 2 && decided {
                if alive_teams == 0 {
                    self.winning_team = -1;
                }
                self.round_counter += 1;
                if self.round_counter == MUSIC_STOPS_AT {
                    if !matches!(
                        self.mode,
                        GameMode::Vs
                            | GameMode::OneOnOne
                            | GameMode::TwoOnTwo
                            | GameMode::Battle
                            | GameMode::Demo
                    ) {
                        self.world_events.push(WorldEvent::BgmPause(true));
                    }
                    if self.mode != GameMode::Demo {
                        self.fast_forward = false;
                    }
                    self.world_events.push(WorldEvent::UiSound(UiSoundId::End));
                }
            } else if !matches!(self.mode, GameMode::OneOnOne | GameMode::TwoOnTwo) {
                self.winning_team = -1;
            }
        }
    }

    /// What the players ask for while the score board of a versus match waits. If they press
    /// different keys in the same tick, leaving comes first and starting over second, so that
    /// nobody is kept in a match against their will.
    ///
    /// A fresh press only: whoever still holds the key from the fight does not choose by it.
    fn versus_choice(&self, input: &FrameInput) -> Option<VersusChoice> {
        let counts = |seat: usize| input.deciders == 0 || input.deciders & (1 << seat) != 0;
        let players = self.pool.slots[..SEATS].iter().enumerate();
        let players = players.filter(|&(seat, _)| counts(seat));
        let mut choice = None;
        for (seat, player) in players {
            // A seat without its fighter can only leave. Of what is left in its slot, the hash
            // covers the keys that the original looks at, and nothing is kept up to date.
            let here = self.pool.exists[seat];
            let pressed = if player.click_attack {
                VersusChoice::Leave
            } else if here && player.click_defend && !player.holding_defend {
                VersusChoice::Restart
            } else if here && player.click_jump && !player.holding_jump {
                VersusChoice::Revive
            } else {
                continue;
            };
            choice = Some(choice.map_or(pressed, |other: VersusChoice| other.min(pressed)));
        }
        choice
    }

    /// The match goes on where it stopped: whoever fell gets up, and everybody is as healthy as
    /// at the start, with all their mana. Weapons, forms and the score stay as they are.
    fn revive_everybody(&mut self) {
        for slot in 0..MAX_OBJECTS {
            if !self.pool.exists[slot] || self.starter_seat(slot).is_none() {
                continue;
            }
            let fighter = &mut self.pool.slots[slot];
            if fighter.hp <= 0 {
                // Time to get up before the others are on them again.
                fighter.blink_time = REVIVED_BLINK;
            }
            fighter.max_hp = fighter.max_hp.max(500);
            fighter.dark_hp = fighter.max_hp;
            fighter.hp = fighter.max_hp;
            fighter.mp = 500;
        }
        self.round_counter = 0;
        self.winning_team = -1;
    }

    /// Another round on the same ground: nothing lies around any more, everybody stands
    /// somewhere else as themselves, healthy and with all their mana, and the score starts anew.
    fn restart_versus(&mut self, db: &AssetDb) {
        self.revert_forms(db);
        for slot in 0..MAX_OBJECTS {
            // Everything else goes, and so does a fighter that the data no longer has.
            let config = self.starter_seat(slot).map(|seat| self.slots[seat]);
            let found = config.and_then(|config| Some((config, db.file_by_id(config.char_id)?)));
            let Some((config, (file_idx, file))) = found else {
                self.pool.exists[slot] = false;
                continue;
            };
            // The draws of the start of a match (`0x0042a240`).
            let (draw_x, draw_z) = if config.is_human {
                (0xdd, 0xde)
            } else {
                (0xdb, 0xdc)
            };
            let x = self.bg_width / 4 + self.rng.next(draw_x, self.bg_width / 2);
            let z = self.bg_zmin + self.rng.next(draw_z, self.bg_zmax - self.bg_zmin);
            let fighter = &mut self.pool.slots[slot];
            let health = fighter.max_hp.max(500);
            fighter.reset();
            fighter.file_idx = file_idx;
            fighter.weapon_hp = file.weapon_hp;
            fighter.team = config.team;
            fighter.owner = slot as i32;
            (fighter.hp, fighter.dark_hp, fighter.max_hp) = (health, health, health);
            fighter.mp = 500;
            fighter.blink_time = 75;
            (fighter.x, fighter.y, fighter.z) = (x, 0, z);
            fighter.x_position = f64::from(x);
            fighter.y_position = 0.0;
            fighter.z_position = f64::from(z);
            self.pool.exists[slot] = true;
        }
        self.round_counter = 0;
        self.winning_team = -1;
        self.world_events.push(WorldEvent::RoundRestarted);
        self.battle_elapsed = 0;
        self.camera_x = 0;
        self.camera_vx = 0;
        self.army_fallen = [false; MAX_OBJECTS];
        self.corpse_timers = CorpseTimers::default();
        self.pause_timers = PauseTimers::default();
        self.computer_team = ComputerTeam::default();
    }

    /// Undoes transformations and fusions.
    pub(crate) fn revert_forms(&mut self, db: &AssetDb) {
        for i in 0..MAX_OBJECTS {
            if !self.pool.exists[i] {
                continue;
            }
            let (uid, fidx, fusion_state, fusion_partner, fusion_self_id, fusion_partner_id) = {
                let obj = &self.pool.slots[i];
                (
                    obj.uid,
                    obj.file_idx,
                    obj.fusion_state,
                    obj.fusion_partner,
                    obj.fusion_self_id,
                    obj.fusion_partner_id,
                )
            };
            if db.file(fidx).is_none() {
                continue;
            }
            if uid < 0 {
                // LouisEX, who is somebody else in NTSD.
                let was = db
                    .traits(fidx)
                    .and_then(|traits| traits.transform_policy.revert_on_round_end_to)
                    .filter(|_| !self.cheat_lf2net);
                if let Some(id) = was {
                    if let Some(louis) = db.resolve_ref(fidx, id) {
                        self.pool.slots[i].file_idx = louis;
                    }
                } else if fusion_state >= 0 {
                    self.pool.slots[i].fusion_state = -1;
                    self.pool.slots[i].firen_counter = 900;
                    if let Some(sf) = (fusion_self_id >= 0)
                        .then(|| db.file_idx_by_id(fusion_self_id as u32))
                        .flatten()
                    {
                        self.pool.slots[i].file_idx = sf;
                    }
                    if let Some(pslot) = fusion_partner {
                        let pid = pslot.as_usize();
                        if pid < MAX_OBJECTS && pid != i {
                            let pf = (fusion_partner_id >= 0)
                                .then(|| db.file_by_id(fusion_partner_id as u32))
                                .flatten();
                            let (hp_half, dhp_half, full, ox, oz, ofacing, oteam) = {
                                let o = &mut self.pool.slots[i];
                                o.hp /= 2;
                                o.dark_hp /= 2;
                                o.x_velocity = 0.0;
                                o.frame_id1 = 112;
                                o.mp = 0;
                                (o.hp, o.dark_hp, o.max_hp, o.x, o.z, o.facing, o.team)
                            };
                            let partner = &mut self.pool.slots[pid];
                            let owner = partner.owner;
                            partner.reset_newborn();
                            partner.owner = owner;
                            if let Some((pf_idx, pf_def)) = pf {
                                partner.file_idx = pf_idx;
                                partner.weapon_hp = pf_def.weapon_hp;
                            }
                            self.pool.exists[pid] = true;
                            // Half of more than 1000 would be more than a newborn can have.
                            partner.max_hp = partner.max_hp.max(full);
                            partner.hp = hp_half;
                            partner.dark_hp = dhp_half;
                            partner.x = ox;
                            partner.z = oz;
                            partner.y = 0;
                            partner.x_position = f64::from(ox);
                            partner.z_position = f64::from(oz);
                            partner.y_position = 0.0;
                            partner.x_velocity = 0.0;
                            partner.facing = 1 - ofacing;
                            partner.frame_id1 = 112;
                            partner.mp = 0;
                            partner.team = oteam;
                        }
                    }
                }
            } else if let Some(orig) = db.file_idx_by_id(uid as u32) {
                self.pool.slots[i].file_idx = orig;
                self.pool.slots[i].uid = -1;
            }
        }
    }

    fn handle_round_end_reverts(&mut self, db: &AssetDb) {
        self.revert_forms(db);
        self.round_counter = 0;

        if matches!(self.mode, GameMode::OneOnOne | GameMode::TwoOnTwo) {
            if let Some(active_match) = self.tournament_active_match.take() {
                self.finish_tournament_match(active_match);
                self.world_events.push(WorldEvent::TournamentMatchFinished);
                return;
            }
        }
        self.world_events.push(if self.mode == GameMode::Demo {
            WorldEvent::NextDemo
        } else {
            WorldEvent::ReturnToMenu
        });
    }

    /// Enters the result into the bracket (`0x00432ab0` in state `0x1c`, `0x00434ab0` in state
    /// `0x80`).
    ///
    /// Everybody keeps the health that they could recover. In a match of two against two, whoever
    /// fell only keeps half of it.
    fn finish_tournament_match(&mut self, mut m: TournamentMatch) {
        for slot in 0..MAX_OBJECTS {
            let sitting = self.seat_in_slot(slot).filter(|_| self.pool.exists[slot]);
            let Some(seat) = sitting.and_then(|seat| m.seats[seat].as_mut()) else {
                continue;
            };
            let fighter = &self.pool.slots[slot];
            let fell = self.mode == GameMode::TwoOnTwo && fighter.hp < 1;
            let hp = fighter.dark_hp / if fell { 2 } else { 1 };
            self.tournament_mgr.contestants[seat.contestant as usize].hp = hp.max(1);
            seat.transformed_to_id = fighter.transformed_to_id;
        }
        let winner_team = match self.winning_team {
            team @ 1..=2 => team,
            // Nobody is left standing.
            _ => self.rng.next(0x100, 2) + 1,
        };
        self.tournament_mgr.complete_match(m, winner_team);
    }

    /// A computer player only presses its keys here. What they do is up to loop 1, as with anybody's.
    fn computer_decides<O: SimObserver>(
        &mut self,
        db: &AssetDb,
        slot: usize,
        params: &AiWorldParams,
        observer: &O,
    ) {
        if !observer.computers_decide() {
            return;
        }
        let id = ObjSlot(slot as u16);
        ai_control_object(&mut self.pool, db, &mut self.rng, id, params);
        let object = &mut self.pool.slots[slot];
        if let Some(file) = db.file(object.file_idx) {
            let edition = db.home_edition(object.file_idx);
            ai_end_endless_move(object, edition, file, &mut self.rng);
        }
    }

    fn step_loop_1<O: SimObserver>(&mut self, db: &AssetDb, unlock_chars: i32, observer: &mut O) {
        let moves_cost_mp = !self.unlimited_mp;

        for i in 0..MAX_OBJECTS {
            if !self.pool.exists[i] {
                continue;
            }
            let fidx = self.pool.slots[i].file_idx;
            let Some(file) = db.file(fidx) else {
                continue;
            };

            object_input_tick_observed(
                &mut self.pool.slots[i],
                ObjSlot(i as u16),
                file,
                db.traits(fidx),
                &mut self.rng,
                &mut self.audio_events,
                moves_cost_mp,
                unlock_chars,
                observer,
            );

            let fid1 = self.pool.slots[i].frame_id1 as usize;
            if let Some(fr) = file.frames.get(fid1) {
                let state = fr.state;
                if (state == 400 || state == 401) && self.shake == 0 {
                    let mode = if state == 400 {
                        TELEPORT_TO_ENEMY
                    } else {
                        TELEPORT_TO_TEAM
                    };
                    // Next to someone at the edge of the scene this ends outside of it. The end of
                    // the tick puts everybody back in, at the very edge.
                    teleport_entity(&mut self.pool, db, ObjSlot(i as u16), mode);
                }
                if state == 500
                    && (self.pool.slots[i].transformed_to_id == -1 || self.pool.slots[i].uid > -1)
                {
                    self.pool.slots[i].frame_id1 = 0;
                }
                if state == 501 && self.pool.slots[i].transformed_to_id > -1 {
                    let target_id = self.pool.slots[i].transformed_to_id as u32;
                    if let Some(tf_idx) = db.file_idx_by_id(target_id) {
                        self.pool.slots[i].uid = file.id as i32;
                        self.pool.slots[i].file_idx = tf_idx;
                        self.pool.slots[i].frame_id1 = 0;
                        for c in 0..MAX_OBJECTS {
                            if self.pool.exists[c]
                                && self.pool.slots[c].clone == i as i32
                                && self.pool.slots[c].hp > 0
                            {
                                self.pool.slots[c].file_idx = tf_idx;
                                self.pool.slots[c].frame_id1 =
                                    if self.pool.slots[c].y < 0 { 212 } else { 0 };
                            }
                        }
                    }
                }
            }
        }
    }

    fn step_loop_2(&mut self, db: &AssetDb) {
        for i in 0..MAX_OBJECTS {
            if !self.pool.exists[i] {
                self.corpse_timers.0[i] = 0;
                continue;
            }
            let fidx = self.pool.slots[i].file_idx;
            let Some(file) = db.file(fidx) else {
                continue;
            };
            let traits = db.traits(fidx);

            if file.obj_type == TYPE_CHARACTER {
                self.make_up_for_landing(i, file);
                self.stop_waiting_for_signal(i, file);
                self.stop_after_f9(i, file);
            }
            object_physics_tick(
                &mut self.pool.slots[i],
                file,
                traits,
                db.home_edition(fidx),
                &mut self.audio_events,
                self.counter_12,
            );

            let fid1 = self.pool.slots[i].frame_id1 as usize;
            let (state, held) = match file.frames.get(fid1) {
                Some(frame) => (frame.state, frame.cpoint.kind == 2),
                None => (0, false),
            };
            if state == STATE_SELF_DESPAWN {
                self.pool.exists[i] = false;
                continue;
            }

            let lying_dead = state == STATE_LYING
                && self.pool.slots[i].hp <= 0
                && (self.pool.slots[i].clone >= 0 || self.pool.slots[i].team == 5 || i >= 20)
                && self.pool.slots[i].blink_time > 0
                && self.pool.slots[i].blink_time < 5;
            if lying_dead
                || self.settle_stuck_corpse(i, file.obj_type, state, held)
                || self.settle_out_of_reach(i, file)
                || self.settle_untouchable(db, i, file)
            {
                if self.pool.slots[i].join_hp > 0 {
                    let (ox, oy, oz, place, oteam) = {
                        let obj = &mut self.pool.slots[i];
                        obj.team = 1;
                        obj.reserve = obj.join_reserve;
                        obj.max_hp = obj.join_hp;
                        obj.dark_hp = obj.join_hp;
                        obj.hp = obj.join_hp;
                        obj.join_hp = 0;
                        obj.mp = 0;
                        // Soldiers of the edition being played, whose guests have other numbers.
                        if (30..=36).contains(&file.id) {
                            obj.pic_no_gain = 140;
                        }
                        obj.frame_id1 = 219;
                        obj.shaking = 10;
                        (obj.x, obj.y, obj.z, obj.exact_place(), obj.team)
                    };
                    let marker_entry =
                        effect_file(db, fidx, ETC_DAT).filter(|(_, f)| f.frames.is_present(6));
                    if let (Some(ms), Some((ef_idx, ef_def))) =
                        (self.pool.find_free_slot(50), marker_entry)
                    {
                        let m = &mut self.pool.slots[ms.as_usize()];
                        m.reset();
                        m.file_idx = ef_idx;
                        m.weapon_hp = ef_def.weapon_hp;
                        m.x = ox;
                        m.y = oy;
                        m.z = oz + 1;
                        m.team = oteam;
                        m.set_exact_place(place);
                        m.frame_id1 = 6;
                        m.facing = FACING_RIGHT;
                        self.pool.exists[ms.as_usize()] = true;
                    }
                } else if self.pool.slots[i].reserve < 2 {
                    self.pool.exists[i] = false;
                    continue;
                } else {
                    let obj_team = self.pool.slots[i].team;
                    self.pool.slots[i].reserve -= 1;
                    let (mut sum_x, mut sum_z, mut count) = (0i32, 0i32, 0i32);
                    for t in 0..MAX_OBJECTS {
                        if self.pool.exists[t]
                            && self.pool.slots[t].team == obj_team
                            && self.pool.slots[t].hp > 0
                        {
                            sum_x += self.pool.slots[t].x;
                            sum_z += self.pool.slots[t].z;
                            count += 1;
                        }
                    }
                    let new_pos = (count > 0).then(|| {
                        let rx = (sum_x / count) + self.rng.next(0, 51) - 26;
                        let rz = (sum_z / count) + self.rng.next(0, 31) - 16;
                        (rx, rz)
                    });
                    let obj = &mut self.pool.slots[i];
                    if let Some((rx, rz)) = new_pos {
                        obj.x = rx;
                        obj.z = rz;
                        obj.x_position = f64::from(rx);
                        obj.z_position = f64::from(rz);
                    }
                    obj.y = -300;
                    obj.y_position = -300.0;
                    obj.mp = 500;
                    obj.dark_hp = obj.max_hp;
                    obj.hp = obj.max_hp;
                    obj.blink_time = 20;
                    obj.frame_id1 = 212;
                    obj.y_velocity = 0.0;
                }
            }

            // Rudolf revert via D+J+A while transformed
            if self.pool.slots[i].uid > -1
                && self.pool.slots[i].click_dja == 3
                && self.pool.slots[i].y == 0
                && self.pool.slots[i].hp > 0
            {
                let orig_id = self.pool.slots[i].uid as u32;
                self.pool.slots[i].click_dja = 0;
                if let Some(orig_fidx) = db.file_idx_by_id(orig_id) {
                    self.pool.slots[i].file_idx = orig_fidx;
                    self.pool.slots[i].frame_id1 = 245;
                    self.pool.slots[i].uid = -1;
                    // The colours of whoever he became along the way. Not so in the original, which
                    // shows him in the wrong poses from here on, see `docs/original-parity.md`.
                    self.pool.slots[i].pic_no_gain = 0;
                    for c in 0..MAX_OBJECTS {
                        if self.pool.exists[c]
                            && self.pool.slots[c].clone == i as i32
                            && self.pool.slots[c].hp > 0
                        {
                            self.pool.slots[c].file_idx = orig_fidx;
                            self.pool.slots[c].pic_no_gain = 0;
                            self.pool.slots[c].frame_id1 =
                                if self.pool.slots[c].y < 0 { 212 } else { 0 };
                        }
                    }
                }
            }
        }
    }

    /// Counts for [`STUCK_CORPSE_TICKS`]. Puts the body in `slot` on the ground and returns `true`
    /// once the limit is reached.
    ///
    /// Only ticks in the air, in a hit pause or in somebody's hands count, except for clones and
    /// helpers. The pause of whoever was hit is negative. Some of Kate's bosses play a scene of
    /// almost 600 ticks on the ground between their last hit and lying down. Characters that came on
    /// with 0 HP are not dead, and count only while held. Kate's editions time their scenes with them,
    /// or hide one in the air for the player to knock down when ready for the next round. None of them
    /// gets into a caught pose by itself.
    fn settle_stuck_corpse(&mut self, slot: usize, obj_type: u32, state: u32, held: bool) -> bool {
        let obj = &mut self.pool.slots[slot];
        let waits_to_lie = self.mode == GameMode::Stage
            && obj_type == TYPE_CHARACTER
            && obj.team == 5
            && obj.hp <= 0
            && (obj.max_hp > 0 || held)
            && state != STATE_LYING;
        let timer = &mut self.corpse_timers.0[slot];
        if !waits_to_lie {
            *timer = 0;
        } else if obj.y < 0 || obj.shaking != 0 || held || obj.clone >= 0 {
            *timer += 1;
        }
        if *timer < STUCK_CORPSE_TICKS {
            return false;
        }
        *timer = 0;
        lay_down(obj);
        true
    }

    /// Counts for [`OUT_OF_REACH_TICKS`]. Puts the enemy in `slot` on the ground and returns `true`
    /// once the limit is reached.
    fn settle_out_of_reach(&mut self, slot: usize, file: &FileDef) -> bool {
        let reach = if self.stage_player_x_bound > 0 {
            self.stage_player_x_bound.min(self.bg_width)
        } else {
            self.bg_width
        };
        let obj = &mut self.pool.slots[slot];
        let unreachable = self.mode == GameMode::Stage
            && slot >= FIRST_DYNAMIC_SLOT
            && file.obj_type == TYPE_CHARACTER
            && obj.team == 5
            && obj.hp <= 0
            && !(0..=reach).contains(&obj.x);
        if !unreachable {
            obj.out_of_reach.0 = 0;
            return false;
        }
        if shows_body(file, obj.frame_id1) {
            obj.out_of_reach.0 += 1;
        }
        if obj.out_of_reach.0 < OUT_OF_REACH_TICKS {
            return false;
        }
        obj.out_of_reach.0 = 0;
        lay_down(obj);
        true
    }

    /// Counts for [`UNTOUCHABLE_TICKS`]. Defeats the enemy in `slot`, puts it on the ground and
    /// returns `true` once the limit is reached.
    ///
    /// Everybody else on the side of the enemies has to be gone or just as untouchable. Dragonite is
    /// one of them while it flies past, so the count only waits for it and goes on afterwards.
    ///
    /// The HP do not matter, because F9 takes them and Articuno flies on. Only the dead who lie are
    /// left out. They vanish by themselves, and NTSD puts the body of whoever lies far away.
    fn settle_untouchable(&mut self, db: &AssetDb, slot: usize, file: &FileDef) -> bool {
        let is_untouchable = |object: &Object, file: &FileDef| {
            let state = (file.frames.get(object.frame_id1 as usize)).map_or(0, |frame| frame.state);
            let is_about_to_go = object.hp <= 0 && state == STATE_LYING;
            !is_about_to_go && body_is_far(file, object.frame_id1)
        };
        if self.mode != GameMode::Stage
            || slot < FIRST_DYNAMIC_SLOT
            || !StageRuntime::is_enemy(&self.pool, db, slot)
            || !is_untouchable(&self.pool.slots[slot], file)
        {
            self.pool.slots[slot].untouchable.0 = 0;
            return false;
        }
        let somebody_else = (FIRST_DYNAMIC_SLOT..MAX_OBJECTS).any(|other| {
            let object = &self.pool.slots[other];
            StageRuntime::is_enemy(&self.pool, db, other)
                && !(db.file(object.file_idx)).is_some_and(|file| is_untouchable(object, file))
        });
        if somebody_else {
            return false;
        }
        let obj = &mut self.pool.slots[slot];
        obj.untouchable.0 += 1;
        if obj.untouchable.0 < UNTOUCHABLE_TICKS {
            return false;
        }
        obj.untouchable.0 = 0;
        obj.hp = 0;
        lay_down(obj);
        true
    }

    /// Counts for [`OVERDUE_LANDING_TICKS`]. Then the character in `slot` gets the speed of a short
    /// fall, and lands in this tick like everybody else. Hit pauses neither count nor start it over.
    fn make_up_for_landing(&mut self, slot: usize, file: &FileDef) {
        let obj = &mut self.pool.slots[slot];
        let state = file
            .frames
            .get(obj.frame_id1 as usize)
            .map_or(0, |f| f.state);
        let is_down = obj.y_position > -0.0001 && obj.y_velocity == 0.0;
        if !(is_down && waits_for_landing(obj.frame_id1, state)) {
            obj.overdue_landing.0 = 0;
        } else if obj.shaking == 0 {
            obj.overdue_landing.0 += 1;
        }
        if obj.overdue_landing.0 >= OVERDUE_LANDING_TICKS {
            obj.overdue_landing.0 = 0;
            obj.y_velocity = 1.0;
        }
    }

    /// Counts for [`LOST_SIGNAL_TICKS`], and lets the character in `slot` stand up at the limit.
    fn stop_waiting_for_signal(&mut self, slot: usize, file: &FileDef) {
        let obj = &mut self.pool.slots[slot];
        if !waits_for_signal(file, obj.frame_id1) {
            obj.lost_signal.0 = 0;
            return;
        }
        obj.lost_signal.0 += 1;
        if obj.lost_signal.0 >= LOST_SIGNAL_TICKS {
            obj.lost_signal.0 = 0;
            obj.frame_id1 = 0;
        }
    }

    /// Counts for [`SWEPT_TICKS`], and lets the enemy in `slot` stand still at the limit, or as soon as
    /// the bottle it drinks from is gone. In the same tick it falls, like everybody who stands without
    /// HP.
    ///
    /// The count starts over with every fall, because some of Kate's bosses play a scene before they
    /// lie down. Hit pauses and the hands of somebody else hold it up, and so does a body that is far
    /// away. [`UNTOUCHABLE_TICKS`] are for that one.
    fn stop_after_f9(&mut self, slot: usize, file: &FileDef) {
        let obj = &mut self.pool.slots[slot];
        if obj.swept.0 == 0 {
            return;
        }
        if obj.hp > 0 || obj.team != 5 {
            obj.swept.0 = 0;
            return;
        }
        let Some(frame) = file.frames.get(obj.frame_id1 as usize) else {
            return;
        };
        if matches!(frame.state, STATE_FALLING | STATE_LYING) {
            obj.swept.0 = 1;
            return;
        }
        let held = frame.cpoint.kind == 2;
        if obj.shaking == 0 && !held && !body_is_far(file, obj.frame_id1) {
            obj.swept.0 += 1;
        }
        let bottle_is_gone = frame.state == STATE_DRINKING && obj.weapon_type == 0;
        if bottle_is_gone || obj.swept.0 > SWEPT_TICKS {
            obj.swept.0 = 1;
            obj.frame_id1 = 0;
            obj.wait_counter = 0;
        }
    }

    /// Counts for [`MAX_PAUSE_TICKS`] and ends the pauses of everybody who has a break. Runs right
    /// after the attacks of the tick, so that nothing sees the pause they just renewed.
    fn break_endless_pauses(&mut self, db: &AssetDb) {
        for (slot, timer) in self.pause_timers.0.iter_mut().enumerate() {
            let object = &mut self.pool.slots[slot];
            let is_character = self.pool.exists[slot]
                && (db.file(object.file_idx)).is_some_and(|f| f.obj_type == TYPE_CHARACTER);
            if !is_character {
                *timer = 0;
            } else if *timer < 0 {
                *timer += 1;
                object.shaking = 0;
            } else if object.shaking == 0 {
                *timer = 0;
            } else if *timer < MAX_PAUSE_TICKS {
                *timer += 1;
            } else {
                *timer = 1 - PAUSE_BREAK_TICKS;
                object.shaking = 0;
            }
        }
    }

    /// Which of the two armies in battle mode the object in `slot` belongs to.
    fn army_of(&self, slot: usize) -> Option<usize> {
        let army = usize::try_from(self.pool.slots[slot].player_index).ok()?;
        (self.pool.exists[slot] && matches!(army, 1 | 2)).then(|| army - 1)
    }

    /// Runs the attacks of a battle and counts what they do to the armies (`0x0042e100`,
    /// `0x004187b0`). Leaders count like everybody else. Those who die of a fall or of the flute do
    /// not count, and neither do the doubles of Rudolf.
    fn step_battle_combat<O: SimObserver>(
        &mut self,
        db: &AssetDb,
        unlock_chars: i32,
        observer: &mut O,
    ) {
        for slot in 0..MAX_OBJECTS {
            self.army_fallen[slot] = self.army_of(slot).is_some() && self.pool.slots[slot].hp <= 0;
        }
        let lost_before: Vec<u32> = self.pool.slots.iter().map(|o| o.hp_lost).collect();

        self.step_mid_frame_combat(db, unlock_chars, observer);

        for (slot, before) in lost_before.into_iter().enumerate() {
            let Some(army) = self.army_of(slot) else {
                continue;
            };
            let o = &self.pool.slots[slot];
            let hud = &mut self.battle_hud_ctx;
            hud.damage_taken.0[army] += o.hp_lost.wrapping_sub(before) as i32;
            let is_character = db
                .file(o.file_idx)
                .is_some_and(|f| f.obj_type == TYPE_CHARACTER);
            if o.hp <= 0 && !self.army_fallen[slot] && is_character && o.clone == -1 {
                self.army_fallen[slot] = true;
                if army == 0 {
                    hud.team1_kills_or_deaths += 1;
                } else {
                    hud.team2_kills_or_deaths += 1;
                }
            }
        }
    }

    /// Where a weapon comes down, on x and z. A stage that is not open to its end gets the weapons in
    /// the part that players can reach. In the order of the original, whose random numbers it takes.
    fn draw_sky_drop(&mut self) -> (i32, i32) {
        let width = match self.stage_player_x_bound {
            0 => self.bg_width,
            bound => bound,
        };
        let mut place = |length: i32| {
            let cell = self.rng.next(0, 30);
            self.rng.next(0, 30) + 30 + cell * ((length - 60) / 30)
        };
        let x = place(width);
        (x, self.bg_zmin + place(self.bg_zmax - self.bg_zmin))
    }

    /// Whether the character in `slot` is a clone that falls because its master has fallen or left.
    ///
    /// The original has no such rule, and only clones from NTSD go by it. There some clones
    /// call on more clones, Naruto's above all. With full MP each, they would fill the arena long
    /// after whoever started it has fallen. See `docs/original-parity.md`.
    ///
    /// The master may be an object that brought the character on, such as the wind (204) that brings
    /// some of Naruto's clones. Leaving those out would let the arena fill all the same. Such an
    /// object is gone within a few ticks, and its slot soon belongs to something else.
    fn falls_with_master(&self, db: &AssetDb, slot: usize) -> bool {
        let clone = &self.pool.slots[slot];
        let Ok(master) = usize::try_from(clone.clone) else {
            return false;
        };
        db.home_edition(clone.file_idx) == Edition::Ntsd
            && clone.hp > 0
            && !(self.pool.exists[master]
                && self.pool.slots[master].births == clone.master_births
                && self.pool.slots[master].hp > 0)
    }

    fn step_mid_frame_combat<O: SimObserver>(
        &mut self,
        db: &AssetDb,
        unlock_chars: i32,
        observer: &mut O,
    ) {
        let game_mode = self.mode as u32;
        world_process_weapons(&mut self.pool, db, &mut self.rng);

        for i in 0..MAX_OBJECTS {
            if self.pool.exists[i] {
                let o = &mut self.pool.slots[i];
                o.successful_attacks = 0;
                o.attackable_distance = 1000;
                o.vulnerable_distance = 1000;
                o.flag_eb = 0;
            }
        }

        // Authentic double firzen_fusion cadence:
        // #1 inside world_step_collisions (unlock_chars = 0)
        // #2 directly after (unlock_chars)
        world_step_collisions(&mut self.pool, db, &mut self.rng, game_mode);
        world_process_firzen_fusion(&mut self.pool, db, unlock_chars);

        let mut weapon_count = 0i32;
        for i in 0..MAX_OBJECTS {
            if !self.pool.exists[i] {
                continue;
            }
            let Some(t) = db.file(self.pool.slots[i].file_idx).map(|f| f.obj_type) else {
                continue;
            };
            if matches!(
                t,
                TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
            ) {
                weapon_count += 1;
            }
            if t == TYPE_CHARACTER {
                attack_process(
                    &mut self.pool,
                    db,
                    &mut self.rng,
                    &mut self.visual_rng,
                    &mut self.audio_events,
                    ObjSlot(i as u16),
                    self.counter_12,
                );
            }
        }

        // Random sky weapon drop (weapon_count < 4 && rng(0, 200) == 0). Only weapons of the edition
        // being played, whose guests have other numbers.
        if weapon_count < 4 && self.rng.next(0, 200) == 0 {
            let mut cands = Vec::new();
            for (idx, fp) in db.files.iter().enumerate() {
                if fp.id >= 100
                    && fp.id < 200
                    && ((fp.id != MILK_DAT && fp.id != BEER_DAT)
                        || (self.rng.next(0, 2) != 0
                            && db.edition != Edition::Ntsd
                            && !matches!(
                                self.mode,
                                GameMode::Stage
                                    | GameMode::OneOnOne
                                    | GameMode::TwoOnTwo
                                    | GameMode::Battle
                            )))
                    && fp.frames.is_present(0)
                {
                    cands.push(FileIdx(idx as u16));
                }
            }
            if !cands.is_empty() {
                if let Some(fs) = self.pool.find_free_slot(50) {
                    let (sx, sz) = self.draw_sky_drop();
                    let wf_idx = cands[self.rng.next(0, cands.len() as i32) as usize];
                    let wf = db.file(wf_idx).unwrap();
                    let w = &mut self.pool.slots[fs.as_usize()];
                    w.reset();
                    w.file_idx = wf_idx;
                    w.weapon_hp = wf.weapon_hp;
                    w.x = sx;
                    w.y = -500;
                    w.z = sz;
                    w.x_position = f64::from(sx);
                    w.y_position = -500.0;
                    w.z_position = f64::from(sz);
                    w.owner = 99;
                    if wf.id == MILK_DAT {
                        w.hp = 200;
                    }
                    self.pool.exists[fs.as_usize()] = true;
                    self.pool.clear_vrest_for_slot(fs);
                }
            }
        }

        for i in 0..MAX_OBJECTS {
            if !self.pool.exists[i] {
                continue;
            }
            if db
                .file(self.pool.slots[i].file_idx)
                .is_some_and(|f| f.obj_type > TYPE_CHARACTER)
            {
                attack_process(
                    &mut self.pool,
                    db,
                    &mut self.rng,
                    &mut self.visual_rng,
                    &mut self.audio_events,
                    ObjSlot(i as u16),
                    self.counter_12,
                );
            }
        }

        world_process_cpoint_chain_observed(&mut self.pool, db, observer);
        world_process_cpoint_sync(&mut self.pool, db);
        world_validate_weapon_holders(&mut self.pool);
        world_process_weapons(&mut self.pool, db, &mut self.rng);

        if self.mode == GameMode::Battle {
            self.battle_runtime.step_simulation();
        }
    }

    fn step_loop_3<O: SimObserver>(&mut self, db: &AssetDb, input: &FrameInput, observer: &mut O) {
        for i in 0..MAX_OBJECTS {
            // Objects released earlier in this loop are among them if their slot comes later.
            if !self.pool.exists[i] {
                continue;
            }
            let pre_fidx = self.pool.slots[i].file_idx;
            let Some(pre_file) = db.file(pre_fidx) else {
                continue;
            };

            if pre_file.obj_type == TYPE_CHARACTER && self.falls_with_master(db, i) {
                let clone = &mut self.pool.slots[i];
                (clone.hp, clone.dark_hp) = (0, 0);
            }

            let is_character = pre_file.obj_type == TYPE_CHARACTER;
            let pre_frame = pre_file.frames.get(self.pool.slots[i].frame_id1 as usize);
            match pre_frame.and_then(|frame| FormChange::of_state(frame.state)) {
                Some(FormChange::LouisEx) if is_character => {
                    if let Some(lex) = db.resolve_ref(pre_fidx, LOUISE_EX_DAT) {
                        self.pool.slots[i].file_idx = lex;
                    }
                    self.pool.slots[i].frame_id1 = 0;
                }
                Some(FormChange::SameFrame(id)) => {
                    if let Some((form, file)) = db.file_by_ref(pre_fidx, id) {
                        let obj = &mut self.pool.slots[i];
                        obj.file_idx = form;
                        if !file.frames.is_present(obj.frame_id1 as i32) {
                            obj.frame_id1 = 0;
                        }
                        obj.pic_no_gain = 0;
                    }
                }
                Some(FormChange::Afresh(id)) => {
                    if let Some(form) = db.resolve_ref(pre_fidx, id) {
                        self.pool.slots[i].file_idx = form;
                    }
                    self.pool.slots[i].frame_id1 = 0;
                    self.pool.slots[i].pic_no_gain = 140;
                }
                Some(FormChange::ShedArmour)
                    if is_character && self.pool.slots[i].wait_counter == 1 =>
                {
                    let wrister = db.file_by_ref(pre_fidx, LOUIS_WRISTER_DAT);
                    let armour = db.file_by_ref(pre_fidx, LOUIS_ARMOUR_DAT);
                    let (ox, oy, oz) = (
                        self.pool.slots[i].x,
                        self.pool.slots[i].y,
                        self.pool.slots[i].z,
                    );
                    for p in 0..5i32 {
                        let Some(s) = self.pool.find_free_slot(50) else {
                            break;
                        };
                        let Some((pf_idx, pf_def)) = (if p == 4 { armour } else { wrister }) else {
                            continue;
                        };
                        let sx = ox + self.rng.next(0x9b, 7) - 3;
                        let sy = oy + self.rng.next(0x9c, 7) - 9;
                        let sz = oz + 1;
                        let vy = -f64::from(self.rng.next(0x9d, 15) / 2) - 5.0;
                        let vz = if p == 0 || p == 2 {
                            f64::from(self.rng.next(0, 4)) + 3.0
                        } else if p == 1 || p == 3 {
                            -3.0 - f64::from(self.rng.next(0, 4))
                        } else {
                            1.0
                        };
                        let vx = if p < 2 {
                            -10.0 - f64::from(self.rng.next(0, 4))
                        } else if p < 4 {
                            f64::from(self.rng.next(0, 4)) + 10.0
                        } else {
                            f64::from(self.rng.next(0, 7)) - 3.0
                        };
                        let fid = self.rng.next(0, 4) as u32;
                        let face = self.rng.next(0, 2) as u8;
                        if !pf_def.frames.is_present(fid as i32) {
                            continue;
                        }

                        let sh = &mut self.pool.slots[s.as_usize()];
                        sh.reset_newborn();
                        sh.file_idx = pf_idx;
                        sh.weapon_hp = pf_def.weapon_hp;
                        sh.x = sx;
                        sh.y = sy;
                        sh.z = sz;
                        sh.x_position = f64::from(sx);
                        sh.y_position = f64::from(sy);
                        sh.z_position = f64::from(sz);
                        sh.x_velocity = vx;
                        sh.y_velocity = vy;
                        sh.z_velocity = vz;
                        sh.arest = 6;
                        sh.frame_id1 = fid;
                        sh.facing = face;
                        self.pool.exists[s.as_usize()] = true;
                    }
                }
                _ => {}
            }

            // Re-fetch active file after potential 9995/4xxx/8xxx transform
            let fidx = self.pool.slots[i].file_idx;
            let Some(file) = db.file(fidx) else {
                continue;
            };

            if file.obj_type == TYPE_CHARACTER {
                let obj = &mut self.pool.slots[i];
                if obj.hp > 0 && obj.hp < obj.dark_hp && self.counter_12 == 0 {
                    obj.hp += 1;
                }
                if obj.thrown_injury < 0 && self.counter_12 == 0 {
                    let loss = if obj.armor_multiplier > 0 {
                        900 / (obj.armor_multiplier as i32)
                    } else {
                        9
                    };
                    obj.hp = (obj.hp - loss).max(0);
                    obj.dark_hp = (obj.dark_hp - loss / 3).max(0);
                    obj.hp_lost = obj.hp_lost.wrapping_add(9);
                }
                if (obj.clone == -1 || obj.mp < 150)
                    && obj.mp < 500
                    && self.counter_3 == 0
                    && obj.blink_time >= 0
                {
                    // The less health is left of 500, the faster the mana comes back. A versus
                    // match that starts with more health counts the same share of it instead,
                    // or the fighters would be nearly dead before it made a difference.
                    let mut eff_hp = if self.mode == GameMode::Vs && obj.max_hp > 500 {
                        obj.hp.min(obj.max_hp) * 500 / obj.max_hp
                    } else {
                        obj.hp.min(500)
                    };
                    // Bosses recover it as if they had half as much.
                    eff_hp /= db
                        .traits(fidx)
                        .map_or(1, |traits| traits.mp_regen.hp_divisor);
                    obj.mp += (500 - eff_hp) / 100 + 1;
                }
                if self.unlimited_mp && obj.mp < 500 {
                    obj.mp = 500;
                }
            }

            let was_frozen = {
                let obj = &self.pool.slots[i];
                obj.is_frozen_in(obj.frame_id3)
            };
            object_frame_advance(
                &mut self.pool.slots[i],
                file,
                db.traits(fidx),
                &mut self.audio_events,
                self.mode as i32,
                i,
                self.difficulty,
                !self.unlimited_mp,
            );

            let mut curr_f = self.pool.slots[i].frame_id1 as i32;
            if curr_f / 100 == 11 || curr_f / 100 == 12 {
                for c in 0..MAX_OBJECTS {
                    if self.pool.exists[c] && self.pool.slots[c].clone == i as i32 {
                        self.pool.slots[c].blink_time = 1100 - curr_f;
                    }
                }
                self.pool.slots[i].blink_time = 1100 - curr_f;
                self.pool.slots[i].frame_id1 = 0;
                continue;
            }

            if !(0..=399).contains(&curr_f) {
                // protect_living_primary_fighter_curr_f_oob_p6
                let keep_primary_fighter = self.seat_in_slot(i).is_some()
                    && file.obj_type == TYPE_CHARACTER
                    && self.pool.slots[i].clone < 0
                    && self.pool.slots[i].hp > 0;
                self.pool.slots[i].frame_id1 = if keep_primary_fighter && self.pool.slots[i].y < 0 {
                    212
                } else {
                    0
                };
                self.pool.slots[i].wait_counter = 0;
                if !keep_primary_fighter {
                    self.pool.exists[i] = false;
                }
                continue;
            }

            if file.obj_type == TYPE_CHARACTER
                && self.pool.slots[i].hp < 1
                && (curr_f < 12 || curr_f == 110 || curr_f == 111)
            {
                let obj = &mut self.pool.slots[i];
                obj.frame_id1 = 186;
                obj.y_velocity = -3.0;
                obj.y_accl = -3.0;
                obj.y_position = -1.0;
                obj.y = -1;
                curr_f = 186;
            }

            if file.obj_type == TYPE_CHARACTER
                && self.pool.slots[i].y == 0
                && self.pool.slots[i].y_position == 0.0
                && self.pool.slots[i].y_velocity == 0.0
                && self.pool.slots[i].y_accl == 0.0
                && (((180..190).contains(&curr_f) && curr_f != 184) || (212..215).contains(&curr_f))
            {
                let obj = &mut self.pool.slots[i];
                obj.frame_id1 = 186;
                obj.y_velocity = -3.0;
                obj.y_accl = -3.0;
                obj.y_position = -1.0;
                obj.y = -1;
            }

            // held_weapon_opoint_and_kind2_release_p4
            if self.pool.slots[i].weapon_type < 0 {
                self.pool.slots[i].wait_counter = 0;
            }

            let cur_fid1 = self.pool.slots[i].frame_id1 as usize;
            let opoint_opt = file
                .frames
                .get(cur_fid1)
                .filter(|cf| {
                    cf.opoint.kind > 0
                        && cf.opoint.oid > 0
                        && self.pool.slots[i].wait_counter == 0
                        && !(self.pool.slots[i].shaking != 0 && file.obj_type == TYPE_CHARACTER)
                })
                .map(|cf| (cf.centerx, cf.centery, cf.state, &cf.opoint));

            if let Some((cf_cx, cf_cy, cf_state, op)) = opoint_opt {
                let mut count = 1usize;
                let mut face_mode = op.facing;
                if face_mode > 10 {
                    count = (face_mode / 10) as usize;
                    face_mode %= 10;
                }
                let spawned = db.file_by_ref(fidx, op.oid);
                // Those of a volley do not hit each other. Most spawn a single object.
                let mut volley = Vec::new();

                let (
                    obj_owner,
                    obj_facing,
                    obj_x,
                    obj_y,
                    obj_z_pos,
                    obj_team,
                    obj_click_up,
                    obj_click_down,
                    obj_clone,
                    obj_blink,
                ) = {
                    let o = &self.pool.slots[i];
                    (
                        o.owner,
                        o.facing,
                        o.x,
                        o.y,
                        o.z_position,
                        o.team,
                        o.click_up,
                        o.click_down,
                        (o.clone, o.master_births),
                        o.blink_time,
                    )
                };

                for k in 0..count {
                    let (Some(ns_slot), Some((of_idx, of))) =
                        (self.pool.find_free_slot(50), spawned)
                    else {
                        break;
                    };
                    let ns = ns_slot.as_usize();
                    if count > 1 {
                        volley.push(ns);
                    }

                    let no = &mut self.pool.slots[ns];
                    no.reset_newborn();
                    no.file_idx = of_idx;
                    no.weapon_hp = of.weapon_hp;
                    no.owner = obj_owner;
                    self.pool.exists[ns] = true;
                    self.pool.clear_vrest_for_slot(ns_slot);

                    let no = &mut self.pool.slots[ns];
                    no.x = if obj_facing == FACING_RIGHT {
                        (obj_x - cf_cx) + op.x
                    } else {
                        (cf_cx - op.x) + obj_x
                    };
                    no.y = (obj_y - cf_cy) + op.y;
                    no.team = obj_team;
                    no.z_position = obj_z_pos + 1.0;
                    no.y_position = f64::from(no.y);
                    no.x_position = f64::from(no.x);
                    no.z = no.z_position as i32;

                    // QA hook #5
                    observer.on_opoint_spawn(no.owner, of.id);

                    // Only the current frame: the object was not burning a tick ago, and starting on
                    // frame 0 is no change of frame, so that frame's sound stays silent.
                    no.frame_id1 = op.action;
                    no.y_velocity = f64::from(op.dvy);
                    no.z_velocity = 0.0;

                    if let Some(nfr) = of.frames.get(no.frame_id1 as usize) {
                        let nstate = nfr.state;
                        let traits = db.traits(of_idx);
                        if (nstate == 3000 || nstate == 1002 || nstate == 3006)
                            && !traits.is_some_and(|traits| traits.roster_meta.exclude_z_aim)
                        {
                            if obj_click_up && !obj_click_down {
                                no.z_velocity = -2.5;
                            } else if obj_click_down {
                                no.z_velocity = 2.5;
                            }
                            if of.original_id == FIREN_FLAME_DAT {
                                no.z_velocity *= 0.25;
                            }
                        }
                    }

                    let mut master = if obj_clone.0 < 0 {
                        (i as i32, self.pool.slots[i].births)
                    } else {
                        obj_clone
                    };
                    // ntsd_shadow_clone_master: wind relays (id=204) only survive a few ticks;
                    // owner is a player seat, not necessarily the packed world slot index.
                    if of.obj_type == TYPE_CHARACTER
                        && db.home_edition(fidx) == Edition::Ntsd
                        && of.original_id == 33
                        && file.obj_type == TYPE_ATTACK
                        && file.original_id == 204
                    {
                        for k_slot in 0..MAX_OBJECTS {
                            if !self.pool.exists[k_slot] || k_slot == ns {
                                continue;
                            }
                            let caster = &self.pool.slots[k_slot];
                            if caster.clone < 0
                                && caster.owner == obj_owner
                                && caster.team == obj_team
                                && db
                                    .file(caster.file_idx)
                                    .is_some_and(|cf| cf.obj_type == TYPE_CHARACTER)
                            {
                                master = (k_slot as i32, caster.births);
                                break;
                            }
                        }
                    }

                    let no = &mut self.pool.slots[ns];
                    if of.obj_type == TYPE_CHARACTER {
                        (no.clone, no.master_births) = master;
                        no.blink_time = obj_blink;
                    }

                    no.facing = if face_mode == 0 {
                        obj_facing
                    } else if face_mode == 1 {
                        1 - obj_facing
                    } else {
                        FACING_RIGHT
                    };

                    let base_vx = if no.facing == FACING_RIGHT {
                        f64::from(op.dvx)
                    } else {
                        -f64::from(op.dvx)
                    };
                    no.x_velocity = base_vx;

                    if count > 1 {
                        let spread = (k as f64 * 10.0) / ((count as f64) - 1.0) - 5.0;
                        no.z_velocity += spread;
                        no.x_velocity = compute_opoint_spread_vx(base_vx, spread);
                    }

                    if file.obj_type == TYPE_ATTACK && cf_state == 3003 {
                        no.vrest_of_objects[i] = 10;
                    }

                    // clone_hp_and_opoint_kind2_old_weapon_p4
                    if of.obj_type == TYPE_CHARACTER {
                        let policy = db.traits(of_idx).map(|traits| traits.clone_policy);
                        let illusion = policy
                            .filter(|policy| of_idx == fidx && policy.is_illusion_on_self_spawn);
                        if let Some(policy) = illusion {
                            no.hp = policy.clone_hp;
                            no.max_hp = policy.clone_hp;
                            no.dark_hp = policy.clone_hp;
                            no.mp = policy.clone_mp;
                        }
                    }

                    if op.kind == 2 {
                        let old_wt = self.pool.slots[i].weapon_type;
                        let old_wid = self.pool.slots[i].weapon_id;
                        if old_wt != 0
                            && old_wid >= 0
                            && (old_wid as usize) < MAX_OBJECTS
                            && self.pool.exists[old_wid as usize]
                        {
                            // opoint_kind2_old_weapon_frame0_reset_p5
                            let ow_idx = old_wid as usize;
                            let ow_fidx = self.pool.slots[ow_idx].file_idx;
                            self.pool.slots[ow_idx].weapon_type = 0;
                            self.pool.slots[ow_idx].holder_id = 0;
                            self.pool.slots[ow_idx].frame_id1 = 0;
                            if let Some(ow_file) = db.file(ow_fidx) {
                                let next_oob =
                                    ow_file.frames.get(0).is_some_and(|f0| f0.next >= 1000);
                                let ntsd_token = db.home_edition(ow_fidx) == Edition::Ntsd
                                    && matches!(ow_file.original_id, BEER_DAT | MILK_DAT);
                                if next_oob || ntsd_token {
                                    self.pool.exists[ow_idx] = false;
                                }
                            }
                        }
                        self.pool.slots[i].weapon_type = 1;
                        self.pool.slots[i].weapon_id = ns as i32;
                        self.pool.slots[ns].weapon_type = -1;
                        self.pool.slots[ns].holder_id = i as i32;
                        self.pool.slots[ns].team = obj_team;
                    }
                }

                let spawned_count = volley.len();
                if spawned_count > 1 {
                    for a in 0..spawned_count {
                        let sid = volley[a];
                        if (spawned_count & 1) == 0 {
                            if a + 1 < spawned_count / 2 {
                                self.pool.slots[sid].arest =
                                    ((spawned_count / 2 - a) * 2 - 2) as i32;
                            } else if a > spawned_count / 2 {
                                self.pool.slots[sid].arest = ((a - spawned_count / 2) * 2) as i32;
                            }
                        } else if a < spawned_count / 2 {
                            self.pool.slots[sid].arest = ((spawned_count / 2 - a) * 2) as i32;
                        } else if a > spawned_count / 2 {
                            self.pool.slots[sid].arest = ((a - spawned_count / 2) * 2) as i32;
                        }
                        for &prev_sid in &volley[..a] {
                            self.pool.slots[sid].vrest_of_objects[prev_sid] = 40;
                            self.pool.slots[prev_sid].vrest_of_objects[sid] = 40;
                        }
                    }
                }
            } else if matches!(
                file.obj_type,
                TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
            ) && self.pool.slots[i].weapon_hp < 0
            {
                self.pool.slots[i].weapon_hp = 0;
                let wid = file.original_id;
                let pieces = match wid {
                    HOE_DAT | LOUIS_ARMOUR_DAT => 7,
                    STICK_DAT | ICE_SWORD_DAT | LOUIS_WRISTER_DAT => 5,
                    HENRY_ARROW1_DAT | KNIFE_DAT | BOOMERANG_DAT => 3,
                    STONE_DAT => 13,
                    WOODEN_BOX_DAT => 15,
                    BASEBALL_DAT => 4,
                    MILK_DAT | BEER_DAT => 9,
                    _ => 0,
                };
                if file.weapon_broken_sound_id >= 0 {
                    self.audio_events.push(AudioEvent::ItemSound {
                        world_x: self.pool.slots[i].x,
                        sound_id: file.weapon_broken_sound_id,
                    });
                }
                let (ox, oy, oz) = (
                    self.pool.slots[i].x,
                    self.pool.slots[i].y,
                    self.pool.slots[i].z,
                );
                if let Some((bw_idx, bw_def)) = effect_file(db, fidx, BROKEN_WEAPON_DAT) {
                    for p in 0..pieces {
                        let Some(s) = self.pool.find_free_slot(50) else {
                            break;
                        };
                        let sx = ox + self.rng.next(0, 7) - 3;
                        let sy = oy + self.rng.next(0, 7) - 3;
                        let mut vy = if matches!(wid, STONE_DAT | WOODEN_BOX_DAT | ICE_SWORD_DAT) {
                            -f64::from(self.rng.next(0, 11) / 2) - 8.0
                        } else {
                            -f64::from(self.rng.next(0, 11) / 2) - 6.0
                        };
                        let vx = f64::from(self.rng.next(0, 11)) - 5.0;
                        let fid = match wid {
                            STONE_DAT => {
                                if p < 5 {
                                    self.rng.next(0, 4) as u32
                                } else {
                                    (self.rng.next(0, 4) + 4) as u32
                                }
                            }
                            STICK_DAT => {
                                if p < 2 {
                                    (self.rng.next(0, 4) + 10) as u32
                                } else {
                                    (self.rng.next(0, 4) + 14) as u32
                                }
                            }
                            ICE_SWORD_DAT => {
                                if p < 2 {
                                    (self.rng.next(0, 4) + 150) as u32
                                } else {
                                    (self.rng.next(0, 4) + 154) as u32
                                }
                            }
                            HOE_DAT => {
                                if p < 5 {
                                    (self.rng.next(0, 2) * 4 + 20 + self.rng.next(0, 2)) as u32
                                } else {
                                    (self.rng.next(0, 2) + 30) as u32
                                }
                            }
                            WOODEN_BOX_DAT => {
                                if p < 2 {
                                    (self.rng.next(0, 4) + 40) as u32
                                } else if p < 5 {
                                    (self.rng.next(0, 4) + 44) as u32
                                } else if p < 8 {
                                    (self.rng.next(0, 4) + 50) as u32
                                } else {
                                    (self.rng.next(0, 4) + 54) as u32
                                }
                            }
                            KNIFE_DAT => {
                                if p < 2 {
                                    (self.rng.next(0, 2) + 54) as u32
                                } else {
                                    (self.rng.next(0, 2) + 30) as u32
                                }
                            }
                            BOOMERANG_DAT => (self.rng.next(0, 2) + 170) as u32,
                            BASEBALL_DAT => (self.rng.next(0, 4) + 60) as u32,
                            MILK_DAT => {
                                if p < 1 {
                                    (self.rng.next(0, 4) + 70) as u32
                                } else if p < 3 {
                                    (self.rng.next(0, 4) + 80) as u32
                                } else {
                                    let f = (self.rng.next(0, 4) + 74) as u32;
                                    vy = -f64::from(self.rng.next(0, 11) / 2) - 4.0;
                                    f
                                }
                            }
                            BEER_DAT => {
                                if p < 1 {
                                    (self.rng.next(0, 4) + 160) as u32
                                } else if p < 3 {
                                    (self.rng.next(0, 4) + 164) as u32
                                } else {
                                    let f = (self.rng.next(0, 4) + 74) as u32;
                                    vy = -f64::from(self.rng.next(0, 11) / 2) - 4.0;
                                    f
                                }
                            }
                            LOUIS_WRISTER_DAT | LOUIS_ARMOUR_DAT => {
                                (self.rng.next(0, 4) + 174) as u32
                            }
                            _ => 0,
                        };
                        if !bw_def.frames.is_present(fid as i32) {
                            continue;
                        }
                        let sh = &mut self.pool.slots[s.as_usize()];
                        // It is given no speed in depth, and so drifts a little towards the viewer.
                        sh.reset_newborn();
                        sh.file_idx = bw_idx;
                        sh.weapon_hp = bw_def.weapon_hp;
                        sh.x = sx;
                        sh.y = sy;
                        sh.z = oz;
                        sh.x_position = f64::from(sx);
                        sh.y_position = f64::from(sy);
                        sh.z_position = f64::from(oz);
                        sh.x_velocity = vx;
                        sh.y_velocity = vy;
                        sh.frame_id1 = fid;
                        self.pool.exists[s.as_usize()] = true;
                    }
                }
                self.pool.exists[i] = false;
                continue;
            } else if self.is_played(i, input)
                && self.pool.slots[i].hp > 0
                && file.obj_type == TYPE_CHARACTER
                && self.mode != GameMode::Demo
            {
                // human_only_team_order_commands_p6: D-J-D-J (100 Come!), D-D-D-D (102 Stay!), D-A-D-A (104 Move!)
                let hist = self.pool.slots[i].input_history;
                let cmd = if hist[1] == 9 {
                    if hist[2] == 0 && hist[3] == 9 && hist[4] == 0 {
                        100
                    } else if hist[2] == 9 && hist[3] == 9 && hist[4] == 9 {
                        102
                    } else if hist[2] == 5 && hist[3] == 9 && hist[4] == 5 {
                        104
                    } else {
                        0
                    }
                } else {
                    0
                };
                if cmd != 0 {
                    self.pool.slots[i].input_history = [0; 5];
                    let (ox, oz, oteam) = (
                        self.pool.slots[i].x,
                        self.pool.slots[i].z,
                        self.pool.slots[i].team,
                    );
                    if let (Some(ms), Some((ef_idx, ef_def))) =
                        (self.pool.find_free_slot(50), effect_file(db, fidx, ETC_DAT))
                    {
                        let marker = cmd - 100;
                        if ef_def.frames.is_present(marker) {
                            let m = &mut self.pool.slots[ms.as_usize()];
                            m.reset_newborn();
                            (m.x_velocity, m.y_velocity) = (0.0, 0.0);
                            m.file_idx = ef_idx;
                            m.weapon_hp = ef_def.weapon_hp;
                            m.x = ox;
                            m.y = 0;
                            m.z = oz;
                            m.frame_id1 = marker as u32;
                            m.x_position = f64::from(ox);
                            m.y_position = 0.0;
                            m.z_position = f64::from(oz);
                            self.pool.exists[ms.as_usize()] = true;
                        }

                        for t in 0..MAX_OBJECTS {
                            if self.pool.exists[t]
                                && self.pool.slots[t].hp > 0
                                && self.pool.slots[t].team == oteam
                                && db
                                    .file(self.pool.slots[t].file_idx)
                                    .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                            {
                                if cmd == 100 {
                                    let tx = ox + self.rng.next(0, 81) - 40;
                                    let tz = oz + self.rng.next(0, 81) - 40;
                                    self.pool.slots[t].ai_target_x = tx;
                                    self.pool.slots[t].ai_target_z = tz;
                                } else if cmd == 102 {
                                    self.pool.slots[t].follow_order = 1;
                                } else if cmd == 104 {
                                    self.pool.slots[t].follow_order = 0;
                                }
                            }
                        }
                    }
                }
            }

            // Ice shatter (fixed sound 15) & Fire smoke FX comparing frame_id3 vs frame_id1
            let pf = self.pool.slots[i].frame_id3 as usize;
            let cf_id = self.pool.slots[i].frame_id1 as usize;
            if let (Some(pfr), Some(cfr)) = (
                file.frames.get_or_blank(pf),
                file.frames.get_or_blank(cf_id),
            ) {
                let pstate = pfr.state;
                let cstate = cfr.state;
                let (ox, oy, oz, oxp, oyp, ozp, opxg, ovx) = {
                    let o = &self.pool.slots[i];
                    (
                        o.x,
                        o.y,
                        o.z,
                        o.x_position,
                        o.y_position,
                        o.z_position,
                        o.pic_x_gain,
                        o.x_velocity,
                    )
                };

                let thawed = was_frozen && !self.pool.slots[i].is_frozen_in(cf_id as u32);
                if ((pstate == STATE_ICE || pf == 200) && cstate != STATE_ICE && cf_id != 200)
                    || thawed
                {
                    self.audio_events.push(AudioEvent::FixedSound {
                        world_x: ox,
                        fixed_id: 15,
                    });
                    if let Some((bw_idx, bw_def)) = effect_file(db, fidx, BROKEN_WEAPON_DAT) {
                        for k in 0..15i32 {
                            let Some(s) = self.pool.find_free_slot(50) else {
                                break;
                            };
                            let yp = oyp - f64::from(self.rng.next(0xc7, 29));
                            let xp = f64::from(self.rng.next(0xc8, 39) - 19) + oxp;
                            let vy = -f64::from(self.rng.next(0xc9, 20) / 2) - 8.0;
                            let vx = opxg * 0.5 + (f64::from(self.rng.next(0xca, 11)) - 5.0);
                            let fid = if k < 2 {
                                120
                            } else if k < 5 {
                                130
                            } else if k < 9 {
                                125
                            } else {
                                135
                            };
                            if !bw_def.frames.is_present(fid as i32) {
                                continue;
                            }
                            let sh = &mut self.pool.slots[s.as_usize()];
                            sh.reset_newborn();
                            sh.file_idx = bw_idx;
                            sh.weapon_hp = bw_def.weapon_hp;
                            sh.x = ox;
                            sh.y = oy;
                            sh.z = oz;
                            sh.x_position = xp;
                            sh.y_position = yp;
                            sh.z_position = ozp;
                            sh.y_velocity = vy;
                            sh.x_velocity = vx;
                            sh.frame_id1 = fid;
                            self.pool.exists[s.as_usize()] = true;
                        }
                    }
                }

                let on_fire = |state| state == STATE_BURNING || state == STATE_FIRE_RUN;
                if on_fire(pstate) {
                    let puffs = if on_fire(cstate) {
                        if self.rng.next(0xcb, 4) == 0 {
                            1
                        } else {
                            0
                        }
                    } else {
                        7
                    };
                    if puffs > 0 {
                        if let Some((bw_idx, bw_def)) = effect_file(db, fidx, BROKEN_WEAPON_DAT) {
                            for _ in 0..puffs {
                                let Some(s) = self.pool.find_free_slot(50) else {
                                    break;
                                };
                                let yp = oyp - f64::from(self.rng.next(0xcc, 29));
                                let xp = f64::from(self.rng.next(0xcd, 59) - 29) + oxp;
                                let vx = (f64::from(self.rng.next(0xce, 11)) - 5.0) + ovx;
                                // Always 140, but the roll moves the random numbers on.
                                let fid = self.rng.next(0xcf, 1) + 140;
                                if !bw_def.frames.is_present(fid) {
                                    continue;
                                }
                                let sm = &mut self.pool.slots[s.as_usize()];
                                sm.reset_newborn();
                                sm.file_idx = bw_idx;
                                sm.weapon_hp = bw_def.weapon_hp;
                                sm.x = ox;
                                sm.y = oy;
                                sm.z = oz;
                                sm.x_position = xp;
                                sm.y_position = yp;
                                sm.z_position = ozp;
                                sm.y_velocity = -1.0;
                                sm.x_velocity = vx;
                                sm.frame_id1 = fid as u32;
                                self.pool.exists[s.as_usize()] = true;
                            }
                        }
                    }
                }
            }
            self.pool.slots[i].frame_id3 = self.pool.slots[i].frame_id1;

            if object_is_stranded(&self.pool.slots[i], file) {
                self.pool.exists[i] = false;
            }
        }
    }

    fn spawn_f8_sky_weapons(&mut self, db: &AssetDb) {
        let zw = if self.bg_zmax > self.bg_zmin + 60 {
            self.bg_zmax - self.bg_zmin - 60
        } else {
            60
        };
        for (idx, wf) in db.files.iter().enumerate() {
            // As above, no weapons of guests.
            // f8_rain_skip_ntsd_chakra_tokens_p5
            if wf.id >= 100
                && wf.id < 200
                && !(db.edition == Edition::Ntsd && (wf.id == MILK_DAT || wf.id == BEER_DAT))
                && (wf.id != MILK_DAT || self.rng.next(0, 2) != 0)
                && wf.frames.is_present(0)
            {
                let Some(s) = self.pool.find_free_slot(50) else {
                    break;
                };
                let sx = self.rng.next(0xd2, 30)
                    + 30
                    + self.rng.next(0xd1, 30) * ((self.bg_width - 60) / 30);
                let sz = self.rng.next(0xd4, 30)
                    + self.bg_zmin
                    + 30
                    + self.rng.next(0xd3, 30) * (zw / 30);
                let w = &mut self.pool.slots[s.as_usize()];
                w.reset();
                w.file_idx = FileIdx(idx as u16);
                w.weapon_hp = wf.weapon_hp;
                w.x = sx;
                w.y = -500;
                w.z = sz;
                w.x_position = f64::from(sx);
                w.y_position = -500.0;
                w.z_position = f64::from(sz);
                if wf.id == MILK_DAT {
                    w.hp = 200;
                }
                self.pool.exists[s.as_usize()] = true;
                self.pool.clear_vrest_for_slot(s);
            }
        }
    }

    fn step_loop_4(&mut self, db: &AssetDb) {
        for i in 0..MAX_OBJECTS {
            if !self.pool.exists[i] {
                continue;
            }
            let Some(file) = db.file(self.pool.slots[i].file_idx) else {
                continue;
            };
            let obj = &mut self.pool.slots[i];

            if self.sky_weapon_cmd == 2 {
                let t = file.obj_type;
                if matches!(
                    t,
                    TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
                ) {
                    obj.weapon_hp = -1;
                } else if self.mode == GameMode::Stage
                    && obj.team == 5
                    && t == TYPE_CHARACTER
                    && file.id != CRIMINAL_DAT
                {
                    if obj.hp > 0 {
                        obj.swept.0 = 1;
                    }
                    obj.hp = 0;
                    obj.mp = 0;
                    // Nothing brings down somebody without a body whose frame never ends. In the
                    // original they stay for good, and the music room of Kate's third edition has
                    // no way out.
                    let id = obj.frame_id1 as usize;
                    let endless = file.frames.get(id).is_some_and(|frame| {
                        frame.next == id as i32 && frame.bdys(&file.frames).is_empty()
                    });
                    if endless {
                        self.pool.exists[i] = false;
                        continue;
                    }
                }
            }

            if self.recover_cmd == 1 && (self.mode != GameMode::Stage || (i < 8 && obj.team == 1)) {
                if obj.max_hp < 500 {
                    obj.max_hp = 500;
                }
                obj.dark_hp = obj.max_hp;
                obj.hp = obj.dark_hp;
                obj.mp = 500;
            }

            if obj.curing_hp / 1000 == 1 && obj.hp > 0 {
                obj.curing_hp -= 1;
                if obj.curing_hp % 8 == 0 {
                    if obj.hp < obj.dark_hp {
                        obj.hp = (obj.hp + 8).min(obj.dark_hp);
                    } else {
                        obj.curing_hp = 0;
                    }
                }
                if obj.curing_hp % 1000 == 0 {
                    obj.curing_hp = 0;
                }
            }

            if obj.heal_timer > 0 && obj.hp > 0 {
                obj.heal_timer -= 1;
                if obj.heal_timer % 8 == 0 && obj.hp < obj.dark_hp {
                    obj.hp += 8;
                    if obj.hp > obj.dark_hp {
                        obj.hp = obj.dark_hp;
                        obj.heal_timer = 0;
                    }
                }
            }

            if file
                .frames
                .get(obj.frame_id1 as usize)
                .is_some_and(|f| f.state == STATE_SELF_HEAL)
            {
                obj.curing_hp = 1100;
            }

            obj.attackable_distance = 1000;
            obj.vulnerable_distance = 1000;
            obj.successful_attacks = 0;
            obj.flag_eb = 0;
        }

        self.recover_cmd = 0;
        self.sky_weapon_cmd = 0;

        if self.round_counter < 100 {
            self.battle_elapsed += 1;
        }
    }

    /// 1:1 Lift of `app.cpp::apply_camera_and_stage_bounds` (`0x0041b5d0`).
    pub fn apply_camera_and_stage_bounds(&mut self, db: &AssetDb) {
        let bg_width = self.bg_width;
        let bg_zmin = self.bg_zmin;
        let bg_zmax = self.bg_zmax;
        let d_bg_w = f64::from(bg_width);

        // Pass 1: Z/X bounds, stage player_x_bound & despawns. Speeds stay as they are, however high.
        for idx in 0..MAX_OBJECTS {
            if !self.pool.exists[idx] {
                continue;
            }
            let Some(file) = db.file(self.pool.slots[idx].file_idx) else {
                continue;
            };
            let obj = &mut self.pool.slots[idx];

            if file.obj_type == TYPE_CHARACTER {
                obj.z_position = obj.z_position.clamp(f64::from(bg_zmin), f64::from(bg_zmax));
            } else {
                obj.z_position = obj
                    .z_position
                    .clamp(f64::from(bg_zmin) - 1.0, f64::from(bg_zmax) + 1.0);
            }
            obj.z = obj.z_position as i32;

            if file.obj_type == TYPE_ATTACK {
                if obj.x_position < -300.0 || d_bg_w + 300.0 < obj.x_position {
                    self.pool.exists[idx] = false;
                }
            } else if file.obj_type == TYPE_CHARACTER {
                let (min_x, max_x) = match idx {
                    20.. => (-100.0, d_bg_w + 100.0),
                    _ if obj.team == 5 => (-300.0, d_bg_w),
                    _ => (0.0, d_bg_w),
                };
                obj.x_position = obj.x_position.clamp(min_x, max_x);

                if self.stage_player_x_bound > 0
                    && f64::from(self.stage_player_x_bound) < obj.x_position
                    && obj.team != 5
                    && obj.blink_time == 0
                {
                    obj.x_position = f64::from(self.stage_player_x_bound);
                }
            } else if matches!(file.original_id, MILK_DAT | BEER_DAT)
                && (obj.player_index > 0
                    || (self.mode == GameMode::Stage && self.is_survival_stage))
            {
                obj.x_position = obj.x_position.clamp(10.0, d_bg_w - 10.0);
            } else if (obj.x_position < 0.0 || d_bg_w < obj.x_position) && obj.y == 0 {
                self.pool.exists[idx] = false;
            }
            obj.x = obj.x_position as i32;
        }

        // Pass 2: Smooth camera focus across the living human players with facing lookahead
        let mut sum_x = 0i32;
        let mut count = 0i32;
        for i in 0..8usize {
            if self.pool.exists[i] && self.human_seat_in_slot(i).is_some() {
                let obj = &self.pool.slots[i];
                if obj.hp > 0 {
                    let is_lying = db
                        .file(obj.file_idx)
                        .and_then(|f| f.frames.get(obj.frame_id1 as usize))
                        .is_some_and(|fr| fr.state == STATE_LYING);
                    if is_lying {
                        sum_x += obj.x;
                    } else {
                        sum_x += 0x82 + obj.x - i32::from(obj.facing as i8) * 0x104;
                    }
                    count += 1;
                }
            }
        }

        if count == 0 {
            for i in 0..MAX_OBJECTS {
                if self.pool.exists[i] {
                    let obj = &self.pool.slots[i];
                    if obj.hp > 0
                        && db
                            .file(obj.file_idx)
                            .is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                    {
                        sum_x += obj.x;
                        count += 1;
                    }
                }
            }
            if count == 0 {
                sum_x = 800;
                count = 1;
            }
        }

        let max_cam = (bg_width - 0x31a).max(0);
        let mut target = ((sum_x / count) - 0x18d).clamp(0, max_cam);
        if self.stage_camera_bound != 0 && target > self.stage_camera_bound {
            target = self.stage_camera_bound;
        }
        if let Some((min_x, max_x)) = self.lua_camera_lock {
            let lo = min_x.clamp(0, max_cam);
            let hi = max_x.clamp(lo, max_cam);
            target = target.clamp(lo, hi);
        }

        self.camera_vx = ((target - self.camera_x) / 14 + self.camera_vx * 6) / 7;
        if self.camera_vx == 0 {
            if self.camera_x < target {
                self.camera_vx = 1;
            } else if target < self.camera_x {
                self.camera_vx = -1;
            }
        }

        self.camera_x += self.camera_vx;
        if self.replay_panning {
            self.camera_x = self.replay_cam_x;
        }
        self.camera_x = self.camera_x.clamp(0, max_cam);
        if let Some((min_x, max_x)) = self.lua_camera_lock {
            let lo = min_x.clamp(0, max_cam);
            let hi = max_x.clamp(lo, max_cam);
            self.camera_x = self.camera_x.clamp(lo, hi);
        }
        if self.replay_panning {
            self.replay_cam_x = self.camera_x;
        }
    }
}
