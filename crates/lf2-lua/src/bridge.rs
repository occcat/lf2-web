//! Clean trait boundary decouples `lf2-lua` from `lf2-gameplay` so Stage-2
//! integration onto `main` requires only implementing [`SimWorldBridge`] on
//! `WorldState`.

use crate::dsl::StageSpawnSpec;
use crate::vars::{EntityVars, StageVars};

/// Read-only snapshot of one entity slot exposed to Lua hooks.
#[derive(Clone, Debug, PartialEq)]
pub struct EntitySnapshot {
    pub slot: u16,
    pub entity_id: String,
    pub numeric_id: u32,
    pub tag: Option<String>,
    pub team: u32,
    pub owner: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub hp: i32,
    pub max_hp: i32,
    pub mp: i32,
    pub facing: u8,
    pub frame: u32,
    pub state: i32,
    pub vars: EntityVars,
}

impl Default for EntitySnapshot {
    fn default() -> Self {
        Self {
            slot: 0,
            entity_id: String::new(),
            numeric_id: 0,
            tag: None,
            team: 1,
            owner: 0,
            x: 0.0,
            y: 0.0,
            z: 380.0,
            vx: 0.0,
            vy: 0.0,
            vz: 0.0,
            hp: 500,
            max_hp: 500,
            mp: 500,
            facing: 0,
            frame: 0,
            state: 0,
            vars: EntityVars::new(),
        }
    }
}

/// Hit event metadata passed into `on_hit_outgoing` and `on_hit_incoming`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitContext {
    pub target_slot: u16,
    pub attacker_slot: u16,
    pub itr_kind: i32,
    pub injury: i32,
    pub fall: i32,
    pub bdefend: i32,
}

/// Combo gate query passed into `on_combo_gate`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComboGateContext {
    pub seq: String,
    pub target_frame: u32,
    pub mp_cost: i32,
}

/// Hook-specific invocation arguments for all 10 entity hooks.
#[derive(Clone, Debug)]
pub enum HookArgs {
    AssetPatch,
    Spawn,
    FrameEnter { frame_id: u32 },
    Tick,
    ComboGate(ComboGateContext),
    HitOutgoing(HitContext),
    HitIncoming(HitContext),
    StateExit { old_state: i32, new_state: i32 },
    WeaponBreak { holder_slot: Option<u16> },
    AiDecide,
}

/// Typed return value parsed from a Lua hook call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HookOutcome {
    /// Hook returned `nil` or no meaningful override.
    #[default]
    None,
    /// Boolean result (e.g., `on_combo_gate` allow/deny, `on_weapon_break` consume, `on_check_clear`).
    Bool(bool),
    /// Integer override (e.g., adjusted damage or next frame).
    Int(i32),
    /// AI decision returned by `on_ai_decide` (`{ combo = "D^J", input = 0x18 }`).
    AiDecision {
        combo: Option<String>,
        input_mask: Option<u8>,
    },
    /// Hit modification returned by `on_hit_outgoing` / `on_hit_incoming` (`{ injury = ..., cancel = ... }`).
    HitOverride {
        injury: Option<i32>,
        cancel: bool,
    },
}

/// Host world bridge implemented by `lf2-gameplay`'s `WorldState` (or unit-test mocks).
///
/// All mutable entity/stage state lives on the Rust side of this trait so
/// `lf2-lua` stays 100% rollback-safe with zero Lua GC cloning.
pub trait SimWorldBridge {
    /// Current deterministic simulation tick counter.
    fn tick(&self) -> u32;

    /// Active stage identifier (string form, e.g. `"60"` or `"shadow_sanctum"`).
    fn stage_id(&self) -> &str;

    /// Active stage phase index (0-based).
    fn stage_phase(&self) -> u32;

    /// Deterministic PRNG backed by `WorldState.prng` (never OS entropy!).
    fn deterministic_rng(&mut self, tag: u32, range: u32) -> u32;

    /// Reads an entity snapshot by slot index (`0..400`).
    fn entity_get(&self, slot: u16) -> Option<EntitySnapshot>;

    /// Updates entity world position `(x, y, z)`.
    fn entity_set_pos(&mut self, slot: u16, x: f64, y: f64, z: f64);

    /// Updates entity velocity `(vx, vy, vz)`.
    fn entity_set_vel(&mut self, slot: u16, vx: f64, vy: f64, vz: f64);

    /// Updates entity facing (`0 = right`, `1 = left`).
    fn entity_set_facing(&mut self, slot: u16, facing: u8);

    /// Updates entity hit points (caller clamps as needed).
    fn entity_set_hp(&mut self, slot: u16, hp: i32);

    /// Updates entity mana points.
    fn entity_set_mp(&mut self, slot: u16, mp: i32);

    /// Updates entity frame index.
    fn entity_set_frame(&mut self, slot: u16, frame: u32);

    /// Reads POD `EntityVars` for an entity slot.
    fn entity_vars(&self, slot: u16) -> Option<EntityVars>;

    /// Mutably borrows POD `EntityVars` for an entity slot.
    fn entity_vars_mut(&mut self, slot: u16) -> Option<&mut EntityVars>;

    /// Reads POD `StageVars` for the active stage.
    fn stage_vars(&self) -> &StageVars;

    /// Mutably borrows POD `StageVars` for the active stage.
    fn stage_vars_mut(&mut self) -> &mut StageVars;

    /// Finds the first active entity carrying `tag` (e.g. `"boss"`).
    fn find_tagged(&self, tag: &str) -> Option<u16>;

    /// Finds the nearest living enemy slot within `max_dist` (horizontal distance) of `from_slot`.
    fn find_nearest_enemy(&self, from_slot: u16, max_dist: f64) -> Option<u16>;

    /// Spawns a character, enemy, or item from a [`StageSpawnSpec`], returning its assigned slot.
    fn spawn_entity(&mut self, spec: &StageSpawnSpec) -> Option<u16>;

    /// Spawns a projectile owned by `owner_slot`, returning its assigned slot.
    #[allow(clippy::too_many_arguments)]
    fn spawn_projectile(
        &mut self,
        owner_slot: u16,
        projectile_id: &str,
        x: f64,
        y: f64,
        z: f64,
        vx: f64,
        vz: f64,
    ) -> Option<u16>;

    /// Spawns a visual effect at world coordinates `(x, y, z)`.
    fn spawn_effect(&mut self, name: &str, x: f64, y: f64, z: f64);

    /// Queues a deterministic rollback-tracked sound effect on `slot`.
    fn play_sfx(&mut self, slot: u16, sfx_path: &str);

    /// Switches background music track.
    fn play_bgm(&mut self, bgm_path: &str);

    /// Locks camera horizontal scroll bounds.
    fn camera_lock(&mut self, min_x: i32, max_x: i32);

    /// Releases camera lock.
    fn camera_unlock(&mut self);

    /// Triggers screen shake `(amplitude, duration_ticks)`.
    fn camera_shake(&mut self, amplitude: i32, duration: u32);

    /// Locks or unlocks human player input during cutscenes.
    fn set_input_locked(&mut self, locked: bool);

    /// Displays a cutscene dialogue overlay.
    fn show_dialogue(&mut self, speaker: &str, portrait: &str, text: &str, ticks: u32);

    /// Advances the active stage to its next phase.
    fn advance_stage_phase(&mut self);
}
