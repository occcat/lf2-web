//! Pure-Rust DSL data definitions registered by Lua character, item, projectile,
//! and stage scripts, plus the rollback-safe `lf2.stage.sequence` state machine.

use std::collections::{BTreeMap, HashMap};

use crate::bridge::SimWorldBridge;
use crate::vars::{STAGE_FLAG_INPUT_LOCKED, STAGE_FLAG_SEQ_FINISHED};

/// Classification of an entity registered via the Lua DSL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Character,
    Item,
    Projectile,
}

/// All 10 deterministic entity lifecycle hooks supported by `lf2-lua`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookKind {
    OnAssetPatch,
    OnSpawn,
    OnFrameEnter,
    OnTick,
    OnComboGate,
    OnHitOutgoing,
    OnHitIncoming,
    OnStateExit,
    OnWeaponBreak,
    OnAiDecide,
}

impl HookKind {
    /// Canonical hook name in Lua `hooks = { ... }`.
    pub const fn lua_name(self) -> &'static str {
        match self {
            Self::OnAssetPatch => "on_asset_patch",
            Self::OnSpawn => "on_spawn",
            Self::OnFrameEnter => "on_frame_enter",
            Self::OnTick => "on_tick",
            Self::OnComboGate => "on_combo_gate",
            Self::OnHitOutgoing => "on_hit_outgoing",
            Self::OnHitIncoming => "on_hit_incoming",
            Self::OnStateExit => "on_state_exit",
            Self::OnWeaponBreak => "on_weapon_break",
            Self::OnAiDecide => "on_ai_decide",
        }
    }

    /// Accepted DSL aliases for ergonomic compatibility with compact scripts.
    pub const fn lua_aliases(self) -> &'static [&'static str] {
        match self {
            Self::OnHitOutgoing => &["on_hit_outgoing", "on_hit"],
            Self::OnWeaponBreak => &["on_weapon_break", "on_use"],
            Self::OnAiDecide => &["on_ai_decide", "on_ai"],
            Self::OnAssetPatch => &["on_asset_patch"],
            Self::OnSpawn => &["on_spawn"],
            Self::OnFrameEnter => &["on_frame_enter"],
            Self::OnTick => &["on_tick"],
            Self::OnComboGate => &["on_combo_gate"],
            Self::OnHitIncoming => &["on_hit_incoming"],
            Self::OnStateExit => &["on_state_exit"],
        }
    }

    /// All 10 hook variants in fixed order.
    pub const ALL: [Self; 10] = [
        Self::OnAssetPatch,
        Self::OnSpawn,
        Self::OnFrameEnter,
        Self::OnTick,
        Self::OnComboGate,
        Self::OnHitOutgoing,
        Self::OnHitIncoming,
        Self::OnStateExit,
        Self::OnWeaponBreak,
        Self::OnAiDecide,
    ];
}

/// Stage-level deterministic Lua hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StageHookKind {
    OnTick,
    OnCheckClear,
}

/// Movement and portrait metadata from `head = { ... }`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntityHeadDef {
    pub small: String,
    pub face: String,
    pub walking_frame_rate: i32,
    pub walking_speed: f64,
    pub walking_speedz: f64,
    pub running_frame_rate: i32,
    pub running_speed: f64,
    pub running_speedz: f64,
    pub heavy_walking_speed: f64,
    pub heavy_walking_speedz: f64,
    pub heavy_running_speed: f64,
    pub heavy_running_speedz: f64,
    pub jump_height: f64,
    pub jump_distance: f64,
    pub jump_distancez: f64,
    pub dash_height: f64,
    pub dash_distance: f64,
    pub dash_distancez: f64,
    pub rowing_height: f64,
    pub rowing_distance: f64,
    pub weapon_hp: i32,
}

/// Sprite sheet declaration inside `sheets = { ... }`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpriteSheetDef {
    pub file: String,
    pub w: u32,
    pub h: u32,
    pub row: u32,
    pub col: u32,
}

/// Declarative combo entry inside `combos = { ... }`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComboDef {
    pub seq: String,
    pub mp: i32,
    pub frame: u32,
    pub name: String,
}

/// Attack hitbox (`itr`) definition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItrDef {
    pub kind: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dvx: i32,
    pub dvy: i32,
    pub fall: i32,
    pub vrest: i32,
    pub arest: i32,
    pub bdefend: i32,
    pub injury: i32,
    pub effect: i32,
}

/// Hurtbox (`bdy`) definition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BdyDef {
    pub kind: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Object spawn point (`opoint`) definition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpointDef {
    pub kind: i32,
    pub x: i32,
    pub y: i32,
    pub action: i32,
    pub dvx: i32,
    pub dvy: i32,
    pub oid: String,
    pub facing: i32,
}

/// Sparse frame entry registered via Lua `frames = { [id] = { ... } }`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameDef {
    pub id: u32,
    pub name: String,
    pub pic: i32,
    pub state: i32,
    pub wait: i32,
    pub next: i32,
    pub dvx: i32,
    pub dvy: i32,
    pub dvz: i32,
    pub mp: i32,
    pub centerx: i32,
    pub centery: i32,
    pub hit_a: i32,
    pub hit_d: i32,
    pub hit_j: i32,
    pub hit_da: i32,
    pub hit_dj: i32,
    pub hit_ua: i32,
    pub hit_uj: i32,
    pub hit_fa: i32,
    pub hit_fj: i32,
    pub hit_ja: i32,
    pub sound: String,
    pub opoint: Option<OpointDef>,
    pub itrs: Vec<ItrDef>,
    pub bdys: Vec<BdyDef>,
}

/// Complete Lua-defined character, item, or projectile blueprint.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityScriptDef {
    pub id: String,
    pub numeric_id: Option<u32>,
    pub kind: EntityKind,
    pub name: String,
    pub version: u32,
    pub item_kind: Option<String>,
    pub max_hp: i32,
    pub max_mp: i32,
    pub traits: Vec<String>,
    pub head: EntityHeadDef,
    pub sheets: Vec<SpriteSheetDef>,
    pub combos: Vec<ComboDef>,
    pub frames: BTreeMap<u32, FrameDef>,
    pub installed_hooks: Vec<HookKind>,
}

impl EntityScriptDef {
    /// Returns `true` if `frame_id` exists in this entity's sparse frame table.
    #[inline]
    pub fn has_frame(&self, frame_id: u32) -> bool {
        self.frames.contains_key(&frame_id)
    }

    /// Returns `true` if the entity declared the given hook.
    #[inline]
    pub fn has_hook(&self, hook: HookKind) -> bool {
        self.installed_hooks.contains(&hook)
    }
}

/// Enemy or item spawn specification used in stage phases and `lf2.stage.sequence`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageSpawnSpec {
    pub id: String,
    pub hp: Option<i32>,
    pub mp: Option<i32>,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub act: i32,
    pub team: Option<u32>,
    pub times: u32,
    pub ratio: f64,
    pub boss: bool,
    pub soldier: bool,
    pub reserve: i32,
    pub join: Option<i32>,
    pub join_reserve: i32,
    pub tag: Option<String>,
}

/// A single deterministic instruction in a compiled `lf2.stage.sequence` cutscene.
#[derive(Clone, Debug, PartialEq)]
pub enum StageSequenceStep {
    LockCamera {
        min_x: i32,
        max_x: i32,
        lock_input: Option<bool>,
    },
    UnlockCamera {
        unlock_input: Option<bool>,
    },
    SetInputLock(bool),
    CameraShake {
        amplitude: i32,
        duration: u32,
    },
    Spawn(StageSpawnSpec),
    Dialogue {
        speaker: String,
        portrait: String,
        text: String,
        ticks: u32,
    },
    Wait {
        ticks: u32,
    },
    Music {
        track: String,
        unlock_input: Option<bool>,
    },
}

/// Compiled rollback-safe sequence definition produced by `lf2.stage.sequence(...)`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompiledSequence {
    pub steps: Vec<StageSequenceStep>,
}

impl CompiledSequence {
    /// Advances the compiled cutscene sequence by one 30.3 Hz tick using ONLY
    /// integer registers `stage_vars.seq_pc` and `stage_vars.seq_wait`.
    ///
    /// Instantaneous steps (`LockCamera`, `Spawn`, `Dialogue`, `Music`, etc.)
    /// execute sequentially until a `Wait { ticks }` step or the end of the
    /// sequence is reached, guaranteeing `0 µs` Lua VM rollback state.
    pub fn step_tick(&self, bridge: &mut dyn SimWorldBridge) -> bool {
        if bridge.stage_vars().is_sequence_finished() {
            return true;
        }
        if self.steps.is_empty() {
            bridge.stage_vars_mut().flags |= STAGE_FLAG_SEQ_FINISHED;
            return true;
        }

        // Handle active wait countdown first.
        if bridge.stage_vars().seq_wait > 0 {
            let sv = bridge.stage_vars_mut();
            sv.seq_wait -= 1;
            if sv.seq_wait > 0 {
                return false;
            }
            // Wait completed -> advance PC past the Wait instruction.
            sv.seq_pc += 1;
        }

        while (bridge.stage_vars().seq_pc as usize) < self.steps.len() {
            let pc = bridge.stage_vars().seq_pc as usize;
            match &self.steps[pc] {
                StageSequenceStep::LockCamera {
                    min_x,
                    max_x,
                    lock_input,
                } => {
                    bridge.camera_lock(*min_x, *max_x);
                    if let Some(lock) = *lock_input {
                        bridge.set_input_locked(lock);
                        if lock {
                            bridge.stage_vars_mut().flags |= STAGE_FLAG_INPUT_LOCKED;
                        } else {
                            bridge.stage_vars_mut().flags &= !STAGE_FLAG_INPUT_LOCKED;
                        }
                    }
                    bridge.stage_vars_mut().seq_pc += 1;
                }
                StageSequenceStep::UnlockCamera { unlock_input } => {
                    bridge.camera_unlock();
                    if let Some(true) = *unlock_input {
                        bridge.set_input_locked(false);
                        bridge.stage_vars_mut().flags &= !STAGE_FLAG_INPUT_LOCKED;
                    }
                    bridge.stage_vars_mut().seq_pc += 1;
                }
                StageSequenceStep::SetInputLock(lock) => {
                    bridge.set_input_locked(*lock);
                    if *lock {
                        bridge.stage_vars_mut().flags |= STAGE_FLAG_INPUT_LOCKED;
                    } else {
                        bridge.stage_vars_mut().flags &= !STAGE_FLAG_INPUT_LOCKED;
                    }
                    bridge.stage_vars_mut().seq_pc += 1;
                }
                StageSequenceStep::CameraShake {
                    amplitude,
                    duration,
                } => {
                    bridge.camera_shake(*amplitude, *duration);
                    bridge.stage_vars_mut().seq_pc += 1;
                }
                StageSequenceStep::Spawn(spec) => {
                    let _ = bridge.spawn_entity(spec);
                    bridge.stage_vars_mut().seq_pc += 1;
                }
                StageSequenceStep::Dialogue {
                    speaker,
                    portrait,
                    text,
                    ticks,
                } => {
                    bridge.show_dialogue(speaker, portrait, text, *ticks);
                    bridge.stage_vars_mut().seq_pc += 1;
                }
                StageSequenceStep::Music {
                    track,
                    unlock_input,
                } => {
                    bridge.play_bgm(track);
                    if let Some(true) = *unlock_input {
                        bridge.set_input_locked(false);
                        bridge.stage_vars_mut().flags &= !STAGE_FLAG_INPUT_LOCKED;
                    }
                    bridge.stage_vars_mut().seq_pc += 1;
                }
                StageSequenceStep::Wait { ticks } => {
                    if *ticks == 0 {
                        bridge.stage_vars_mut().seq_pc += 1;
                    } else {
                        bridge.stage_vars_mut().seq_wait = *ticks as i32;
                        return false;
                    }
                }
            }
        }

        bridge.stage_vars_mut().flags |= STAGE_FLAG_SEQ_FINISHED;
        true
    }
}

/// One phase within a registered Lua stage or legacy IR stage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StagePhaseDef {
    pub index: usize,
    pub bound: i32,
    pub music: String,
    pub when_clear_goto_phase: Option<i32>,
    pub cutscene: Option<CompiledSequence>,
    pub enemies: Vec<StageSpawnSpec>,
    pub has_on_tick: bool,
    pub has_on_check_clear: bool,
}

/// Complete Lua-defined or legacy-IR-compiled stage blueprint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageScriptDef {
    pub id: String,
    pub numeric_id: Option<u32>,
    pub name: String,
    pub background: String,
    pub bgm: String,
    pub from_legacy_ir: bool,
    pub phases: Vec<StagePhaseDef>,
    pub has_stage_on_tick: bool,
}

/// Authoritative registry of all parsed Lua entity & stage definitions.
#[derive(Clone, Debug, Default)]
pub struct ScriptRegistry {
    entities: HashMap<String, EntityScriptDef>,
    entity_numeric_index: HashMap<u32, String>,
    stages: HashMap<String, StageScriptDef>,
    stage_numeric_index: HashMap<u32, String>,
}

impl ScriptRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_entity(&mut self, def: EntityScriptDef) {
        if let Some(nid) = def.numeric_id {
            self.entity_numeric_index.insert(nid, def.id.clone());
        }
        self.entities.insert(def.id.clone(), def);
    }

    pub fn insert_stage(&mut self, def: StageScriptDef) {
        if let Some(nid) = def.numeric_id {
            self.stage_numeric_index.insert(nid, def.id.clone());
        }
        self.stages.insert(def.id.clone(), def);
    }

    pub fn get_entity(&self, id: &str) -> Option<&EntityScriptDef> {
        self.entities.get(id)
    }

    pub fn get_entity_by_numeric_id(&self, nid: u32) -> Option<&EntityScriptDef> {
        self.entity_numeric_index
            .get(&nid)
            .and_then(|s| self.entities.get(s))
    }

    pub fn get_stage(&self, id: &str) -> Option<&StageScriptDef> {
        self.stages.get(id)
    }

    pub fn get_stage_by_numeric_id(&self, nid: u32) -> Option<&StageScriptDef> {
        self.stage_numeric_index
            .get(&nid)
            .and_then(|s| self.stages.get(s))
    }

    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    pub fn entities(&self) -> impl Iterator<Item = &EntityScriptDef> {
        self.entities.values()
    }

    pub fn stages(&self) -> impl Iterator<Item = &StageScriptDef> {
        self.stages.values()
    }
}
