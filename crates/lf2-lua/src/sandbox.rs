//! Capability-less `piccolo 0.3.3` Lua 5.4 sandbox with empty-proxy read-only
//! `_ENV`/`lf2`, chunked fuel & memory-bomb enforcement, transactional DSL
//! registration, and zero-`unsafe` synchronous [`SimWorldBridge`] dispatch.

use core::fmt;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use piccolo::{
    Callback, CallbackReturn, Closure, Context, Error as PiccoloError, Executor, ExecutorMode,
    FromValue, Fuel, Function, Lua, MetaMethod, StashedClosure, StashedExecutor, StashedTable,
    Table, UserData, Value,
};

use crate::bridge::{EntitySnapshot, HookArgs, HookOutcome, SimWorldBridge};
use crate::dsl::{
    BdyDef, ComboDef, CompiledSequence, EntityHeadDef, EntityKind, EntityScriptDef, FrameDef,
    HookKind, ItrDef, OpointDef, ScriptRegistry, SpriteSheetDef, StageHookKind, StagePhaseDef,
    StageScriptDef, StageSequenceStep, StageSpawnSpec,
};
use crate::stable;
use crate::vars::VarValue;

/// Execution fuel & memory budget parameters for [`LuaSandbox`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SandboxConfig {
    /// Fuel step size per `Executor::step` iteration (default: `2_048`).
    pub fuel_chunk: i32,
    /// Maximum fuel allowed per individual hook invocation (default: `10_000`).
    pub max_hook_fuel: i32,
    /// Maximum fuel allowed while executing a top-level registration script (default: `50_000`).
    pub max_load_fuel: i32,
    /// Hard Lua GC heap ceiling in bytes (default: `512 * 1024` = 512 KiB).
    pub max_memory_bytes: usize,
    /// Hard output byte cap for `string.rep` (default: `64 * 1024` = 64 KiB).
    pub max_string_rep_bytes: usize,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            fuel_chunk: 2_048,
            max_hook_fuel: 10_000,
            max_load_fuel: 50_000,
            max_memory_bytes: 512 * 1024,
            max_string_rep_bytes: 64 * 1024,
        }
    }
}

/// Errors produced during sandboxed Lua compilation, loading, or hook execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SandboxError {
    Syntax(String),
    Runtime(String),
    RollbackSafetyViolation(String),
    FuelExhausted { fuel_used: i32 },
    MemoryLimitExceeded { mem_bytes: usize },
    UnknownEntity(String),
    UnknownStage(String),
    UnexpectedYield,
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(msg) => write!(f, "Lua syntax error: {msg}"),
            Self::Runtime(msg) => write!(f, "Lua runtime error: {msg}"),
            Self::RollbackSafetyViolation(msg) => write!(f, "ROLLBACK_SAFETY_VIOLATION: {msg}"),
            Self::FuelExhausted { fuel_used } => {
                write!(f, "Lua hook exhausted fuel budget ({fuel_used} fuel)")
            }
            Self::MemoryLimitExceeded { mem_bytes } => {
                write!(f, "Lua sandbox memory limit exceeded ({mem_bytes} bytes)")
            }
            Self::UnknownEntity(id) => write!(f, "unknown Lua entity id '{id}'"),
            Self::UnknownStage(id) => write!(f, "unknown Lua stage id '{id}'"),
            Self::UnexpectedYield => write!(f, "unexpected Lua coroutine yield"),
        }
    }
}

impl std::error::Error for SandboxError {}

// --- UserData tags for zero-allocation proxy handles ---

#[derive(Clone, Copy, Debug)]
struct EntityHandle(u16);

#[derive(Clone, Copy, Debug)]
struct EntityVarsHandle(u16);

#[derive(Clone, Copy, Debug)]
struct StageHandle;

#[derive(Clone, Copy, Debug)]
struct StageVarsHandle;

// --- Synchronous zero-unsafe bridge mailbox ---

#[derive(Clone, Debug)]
enum BridgeValue {
    Int(i64),
    Float(f64),
    Other,
}

#[derive(Clone, Debug)]
enum BridgeOp {
    GetTick,
    Rng {
        tag: u32,
        range: u32,
    },
    EntityGetField {
        slot: u16,
        field: String,
    },
    EntitySetField {
        slot: u16,
        field: String,
        value: BridgeValue,
    },
    EntitySetPos {
        slot: u16,
        x: f64,
        y: f64,
        z: f64,
    },
    EntitySetVel {
        slot: u16,
        vx: f64,
        vy: f64,
        vz: f64,
    },
    EntityVarGet {
        slot: u16,
        key: String,
    },
    EntityVarSet {
        slot: u16,
        key: String,
        value: Option<VarValue>,
    },
    StageGetField {
        field: String,
    },
    StageVarGet {
        key: String,
    },
    StageVarSet {
        key: String,
        value: Option<VarValue>,
    },
    FindTagged {
        tag: String,
    },
    FindNearestEnemy {
        from_slot: u16,
        max_dist: f64,
    },
    SpawnEntity(StageSpawnSpec),
    SpawnProjectile {
        owner_slot: u16,
        id: String,
        x: f64,
        y: f64,
        z: f64,
        vx: f64,
        vz: f64,
    },
    SpawnEffect {
        name: String,
        x: f64,
        y: f64,
        z: f64,
    },
    PlaySfx {
        slot: u16,
        path: String,
    },
    PlayBgm {
        path: String,
    },
    CameraLock {
        min_x: i32,
        max_x: i32,
    },
    CameraUnlock,
    CameraShake {
        amplitude: i32,
        duration: u32,
    },
    ShowDialogue {
        speaker: String,
        portrait: String,
        text: String,
        ticks: u32,
    },
    AdvanceStagePhase,
}

enum BridgeReply {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Entity(u16),
}

type StagedStageEntry = (
    StageScriptDef,
    Option<StashedClosure>,
    HashMap<(usize, StageHookKind), StashedClosure>,
);

/// Staged transactional registrations collected during a single `load_script` call.
#[derive(Default)]
struct StagingRegistrations {
    entities: Vec<(EntityScriptDef, HashMap<HookKind, StashedClosure>)>,
    stages: Vec<StagedStageEntry>,
}

/// Sandboxed pure-Rust Lua 5.4 scripting engine (`piccolo 0.3.3`).
pub struct LuaSandbox {
    lua: Lua,
    config: SandboxConfig,
    exec: StashedExecutor,
    frozen_env: StashedTable,
    ctx_table: StashedTable,
    entity_mt: StashedTable,
    stage_mt: StashedTable,
    pending_op: Rc<RefCell<Option<BridgeOp>>>,
    staging: Rc<RefCell<StagingRegistrations>>,
    registry: ScriptRegistry,
    entity_hooks: HashMap<String, HashMap<HookKind, StashedClosure>>,
    stage_tick_hooks: HashMap<String, StashedClosure>,
    stage_phase_hooks: HashMap<(String, usize, StageHookKind), StashedClosure>,
}

impl Default for LuaSandbox {
    fn default() -> Self {
        Self::new(SandboxConfig::default())
    }
}

impl LuaSandbox {
    /// Creates a new capability-less Lua 5.4 sandbox with empty-proxy read-only
    /// `_ENV` and `lf2` API tables.
    pub fn new(config: SandboxConfig) -> Self {
        #[cfg(target_arch = "wasm32")]
        lf2_wasm_rng::ensure_linked();

        let mut lua = Lua::core();
        let pending_op: Rc<RefCell<Option<BridgeOp>>> = Rc::new(RefCell::new(None));
        let staging: Rc<RefCell<StagingRegistrations>> =
            Rc::new(RefCell::new(StagingRegistrations::default()));

        let (exec, frozen_env, ctx_table, entity_mt, stage_mt) = lua.enter(|ctx| {
            // 1. Strip unsafe globals from ctx.globals() so nothing can ever reach them.
            const BANNED_GLOBALS: &[&str] = &[
                "io",
                "os",
                "debug",
                "package",
                "require",
                "dofile",
                "loadfile",
                "load",
                "rawset",
                "setmetatable",
                "collectgarbage",
            ];
            for &name in BANNED_GLOBALS {
                let _ = ctx.set_global(name, Value::Nil);
            }

            // Shared deny-write callback for ALL empty read-only proxy tables.
            let deny_write = Callback::from_fn(&ctx, |ctx, _exec, stack| {
                let key_desc = match stack.get(1) {
                    Value::String(s) => String::from_utf8_lossy(s.as_bytes()).into_owned(),
                    Value::Integer(i) => i.to_string(),
                    other => other.type_name().to_owned(),
                };
                let msg = format!(
                    "ROLLBACK_SAFETY_VIOLATION: writing key '{key_desc}' on frozen table is forbidden; use self.vars or stage.vars"
                );
                Err(PiccoloError::from_value(ctx.intern(msg.as_bytes()).into()))
            });

            // 2. Build safe `string` table (adding bounded `string.rep`) wrapped in empty proxy.
            let string_backing = Table::new(&ctx);
            if let Value::Table(orig_string) = ctx.get_global("string") {
                copy_table_entries(ctx, orig_string, string_backing);
            }
            let max_rep = config.max_string_rep_bytes;
            string_backing
                .set(
                    ctx,
                    "rep",
                    Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                        let (val, count, sep): (Value, i64, Option<Value>) = stack.consume(ctx)?;
                        let s_bytes = value_to_lua_string_bytes(val).ok_or_else(|| {
                            PiccoloError::from_value(
                                ctx.intern_static(b"bad argument #1 to 'string.rep'").into(),
                            )
                        })?;
                        if count <= 0 {
                            stack.replace(ctx, ctx.intern_static(b""));
                            return Ok(CallbackReturn::Return);
                        }
                        let sep_bytes = match sep {
                            Some(Value::Nil) | None => Vec::new(),
                            Some(v) => value_to_lua_string_bytes(v).ok_or_else(|| {
                                PiccoloError::from_value(
                                    ctx.intern_static(b"bad argument #3 to 'string.rep'").into(),
                                )
                            })?,
                        };
                        let n = count as usize;
                        let part_total = s_bytes.len().checked_mul(n);
                        let sep_total = sep_bytes.len().checked_mul(n.saturating_sub(1));
                        let total_len = part_total
                            .and_then(|a| sep_total.and_then(|b| a.checked_add(b)))
                            .unwrap_or(usize::MAX);
                        if total_len > max_rep {
                            let msg = format!(
                                "string.rep length ({total_len} bytes) exceeds sandbox cap ({max_rep} bytes)"
                            );
                            return Err(PiccoloError::from_value(ctx.intern(msg.as_bytes()).into()));
                        }
                        let mut out = Vec::with_capacity(total_len);
                        for i in 0..n {
                            if i > 0 && !sep_bytes.is_empty() {
                                out.extend_from_slice(&sep_bytes);
                            }
                            out.extend_from_slice(&s_bytes);
                        }
                        stack.replace(ctx, ctx.intern(&out));
                        Ok(CallbackReturn::Return)
                    }),
                )
                .unwrap();
            let string_proxy = make_readonly_proxy(ctx, string_backing, deny_write);

            // 3. Build deterministic `math` table (strip non-deterministic random/randomseed) wrapped in empty proxy.
            let math_backing = Table::new(&ctx);
            if let Value::Table(orig_math) = ctx.get_global("math") {
                copy_table_entries(ctx, orig_math, math_backing);
            }
            let _ = math_backing.set(ctx, "random", Value::Nil);
            let _ = math_backing.set(ctx, "randomseed", Value::Nil);
            let math_proxy = make_readonly_proxy(ctx, math_backing, deny_write);

            // 4. Wrap `table` stdlib in empty read-only proxy.
            let table_backing = Table::new(&ctx);
            if let Value::Table(orig_table) = ctx.get_global("table") {
                copy_table_entries(ctx, orig_table, table_backing);
            }
            let table_proxy = make_readonly_proxy(ctx, table_backing, deny_write);

            // 5. Safe `getmetatable` honoring `__metatable` lock (piccolo 0.3.3's built-in skips `__metatable`).
            let safe_getmetatable = Callback::from_fn(&ctx, |ctx, _exec, mut stack| {
                let mt = match stack.get(0) {
                    Value::Table(t) => t.metatable(),
                    Value::UserData(u) => u.metatable(),
                    _ => None,
                };
                let result = match mt {
                    Some(m) => {
                        let locked = m.get(ctx, "__metatable");
                        if !locked.is_nil() {
                            locked
                        } else {
                            Value::Table(m)
                        }
                    }
                    None => Value::Nil,
                };
                stack.replace(ctx, result);
                Ok(CallbackReturn::Return)
            });

            // 6. Safe `tonumber(v [, base])` helper (missing from piccolo 0.3.3 base stdlib).
            let safe_tonumber = Callback::from_fn(&ctx, |ctx, _exec, mut stack| {
                let (val, base): (Value, Option<i64>) = stack.consume(ctx)?;
                let out = match base {
                    None => match val {
                        Value::Integer(i) => Value::Integer(i),
                        Value::Number(n) => Value::Number(n),
                        Value::String(s) => {
                            let trimmed = String::from_utf8_lossy(s.as_bytes()).trim().to_owned();
                            if let Ok(i) = trimmed.parse::<i64>() {
                                Value::Integer(i)
                            } else if let Ok(n) = trimmed.parse::<f64>() {
                                if n.is_finite() {
                                    Value::Number(n)
                                } else {
                                    Value::Nil
                                }
                            } else {
                                Value::Nil
                            }
                        }
                        _ => Value::Nil,
                    },
                    Some(b) if (2..=36).contains(&b) => match val {
                        Value::String(s) => {
                            let trimmed = String::from_utf8_lossy(s.as_bytes()).trim().to_owned();
                            match i64::from_str_radix(&trimmed, b as u32) {
                                Ok(i) => Value::Integer(i),
                                Err(_) => Value::Nil,
                            }
                        }
                        _ => Value::Nil,
                    },
                    Some(_) => {
                        return Err(PiccoloError::from_value(
                            ctx.intern_static(b"bad argument #2 to 'tonumber' (base out of range)")
                                .into(),
                        ));
                    }
                };
                stack.replace(ctx, out);
                Ok(CallbackReturn::Return)
            });

            // 7. Build `lf2` & `lf2.stage` DSL API wrapped in empty read-only proxies.
            let lf2_stage_backing = Table::new(&ctx);
            let staging_legacy = staging.clone();
            lf2_stage_backing
                .set(
                    ctx,
                    "from_legacy_ir",
                    Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                        let tbl: Table = stack.consume(ctx)?;
                        let _ = tbl.set(ctx, "_from_legacy_ir", true);
                        // Also allow direct `lf2.stage.from_legacy_ir({ id = ..., phases = ... })`
                        // without wrapping in `lf2.register_stage(...)`.
                        if !tbl.get(ctx, "id").is_nil() {
                            let (def, stage_hook, phase_hooks) = parse_stage_table(ctx, tbl, true)?;
                            staging_legacy
                                .borrow_mut()
                                .stages
                                .push((def, stage_hook, phase_hooks));
                        }
                        stack.replace(ctx, tbl);
                        Ok(CallbackReturn::Return)
                    }),
                )
                .unwrap();

            let staging_add_phase = staging.clone();
            lf2_stage_backing
                .set(
                    ctx,
                    "add_phase",
                    Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                        let (stage_id_val, phase_tbl): (Value, Table) = stack.consume(ctx)?;
                        let (sid, _) = parse_id_pair(stage_id_val).ok_or_else(|| {
                            PiccoloError::from_value(
                                ctx.intern_static(
                                    b"lf2.stage.add_phase requires string or integer stage id",
                                )
                                .into(),
                            )
                        })?;
                        let mut st = staging_add_phase.borrow_mut();
                        let Some((def, _, phase_hooks)) =
                            st.stages.iter_mut().rev().find(|(d, _, _)| d.id == sid)
                        else {
                            return Err(PiccoloError::from_value(
                                ctx.intern_static(
                                    b"lf2.stage.add_phase: stage not started in current script",
                                )
                                .into(),
                            ));
                        };
                        let phase_idx = def.phases.len();
                        let phase_def =
                            parse_single_phase_table(ctx, phase_idx, phase_tbl, phase_hooks)?;
                        def.phases.push(phase_def);
                        stack.replace(ctx, Value::Nil);
                        Ok(CallbackReturn::Return)
                    }),
                )
                .unwrap();

            lf2_stage_backing
                .set(
                    ctx,
                    "sequence",
                    Callback::from_fn(&ctx, |ctx, _exec, mut stack| {
                        let steps: Table = stack.consume(ctx)?;
                        // Validate steps early so malformed cutscenes fail at load time.
                        let _ = parse_sequence_steps(ctx, steps)?;
                        let wrapper = Table::new(&ctx);
                        wrapper.set(ctx, "_kind", ctx.intern_static(b"sequence")).unwrap();
                        wrapper.set(ctx, "steps", steps).unwrap();
                        stack.replace(ctx, wrapper);
                        Ok(CallbackReturn::Return)
                    }),
                )
                .unwrap();
            let lf2_stage_proxy = make_readonly_proxy(ctx, lf2_stage_backing, deny_write);

            let lf2_backing = Table::new(&ctx);
            lf2_backing.set(ctx, "stage", lf2_stage_proxy).unwrap();

            let register_entity_cb = |kind: EntityKind, st: Rc<RefCell<StagingRegistrations>>| {
                Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                    let tbl: Table = stack.consume(ctx)?;
                    let (def, hooks) = parse_entity_table(ctx, tbl, kind)?;
                    st.borrow_mut().entities.push((def, hooks));
                    stack.replace(ctx, tbl);
                    Ok(CallbackReturn::Return)
                })
            };
            lf2_backing
                .set(
                    ctx,
                    "register_character",
                    register_entity_cb(EntityKind::Character, staging.clone()),
                )
                .unwrap();
            lf2_backing
                .set(
                    ctx,
                    "register_item",
                    register_entity_cb(EntityKind::Item, staging.clone()),
                )
                .unwrap();
            lf2_backing
                .set(
                    ctx,
                    "register_projectile",
                    register_entity_cb(EntityKind::Projectile, staging.clone()),
                )
                .unwrap();

            let staging_stage = staging.clone();
            lf2_backing
                .set(
                    ctx,
                    "register_stage",
                    Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                        let tbl: Table = stack.consume(ctx)?;
                        let is_legacy = matches!(tbl.get(ctx, "_from_legacy_ir"), Value::Boolean(true));
                        let (def, stage_hook, phase_hooks) = parse_stage_table(ctx, tbl, is_legacy)?;
                        staging_stage
                            .borrow_mut()
                            .stages
                            .push((def, stage_hook, phase_hooks));
                        stack.replace(ctx, tbl);
                        Ok(CallbackReturn::Return)
                    }),
                )
                .unwrap();

            let lf2_proxy = make_readonly_proxy(ctx, lf2_backing, deny_write);

            // 8. Build `_ENV` empty read-only proxy delegating to `env_backing`.
            let env_backing = Table::new(&ctx);
            for &safe_name in &[
                "assert", "error", "ipairs", "pcall", "rawget", "select", "type",
            ] {
                let v = ctx.get_global(safe_name);
                if !v.is_nil() {
                    env_backing.set(ctx, safe_name, v).unwrap();
                }
            }
            env_backing
                .set(ctx, "getmetatable", safe_getmetatable)
                .unwrap();
            env_backing.set(ctx, "tonumber", safe_tonumber).unwrap();
            stable::install(ctx, env_backing, math_backing, table_backing);
            env_backing.set(ctx, "math", math_proxy).unwrap();
            env_backing.set(ctx, "string", string_proxy).unwrap();
            env_backing.set(ctx, "table", table_proxy).unwrap();
            env_backing.set(ctx, "lf2", lf2_proxy).unwrap();

            let frozen_env = make_readonly_proxy(ctx, env_backing, deny_write);
            env_backing.set(ctx, "_G", frozen_env).unwrap();
            env_backing.set(ctx, "_ENV", frozen_env).unwrap();

            // 9. Build shared metatables for EntityHandle, EntityVarsHandle, StageHandle, StageVarsHandle.
            let entity_vars_mt = build_entity_vars_metatable(ctx, pending_op.clone());
            let entity_mt = build_entity_metatable(ctx, entity_vars_mt, pending_op.clone());
            let stage_vars_mt = build_stage_vars_metatable(ctx, pending_op.clone());
            let stage_mt = build_stage_metatable(ctx, stage_vars_mt, pending_op.clone());

            // 10. Build reusable read-only `ctx` hook proxy table.
            let ctx_table = build_hook_ctx_proxy(ctx, pending_op.clone(), deny_write);

            // 11. Reusable main executor. `Closure::load_with_env` would do as well, but it brings a
            // second copy of the whole Lua compiler into the binary.
            let dummy = stable::compile(ctx, "init", b"return nil", frozen_env)
                .expect("init chunk must compile");
            let exec = Executor::start(ctx, dummy.into(), ());

            (
                ctx.stash(exec),
                ctx.stash(frozen_env),
                ctx.stash(ctx_table),
                ctx.stash(entity_mt),
                ctx.stash(stage_mt),
            )
        });

        Self {
            lua,
            config,
            exec,
            frozen_env,
            ctx_table,
            entity_mt,
            stage_mt,
            pending_op,
            staging,
            registry: ScriptRegistry::new(),
            entity_hooks: HashMap::new(),
            stage_tick_hooks: HashMap::new(),
            stage_phase_hooks: HashMap::new(),
        }
    }

    /// Returns the sandbox configuration.
    #[inline]
    pub fn config(&self) -> SandboxConfig {
        self.config
    }

    /// Returns the read-only registry of all committed characters, items,
    /// projectiles, and stages.
    #[inline]
    pub fn registry(&self) -> &ScriptRegistry {
        &self.registry
    }

    /// Current Lua GC arena memory allocation in bytes.
    #[inline]
    pub fn total_memory(&self) -> usize {
        self.lua.total_memory()
    }

    /// Forces a full Lua GC collection cycle.
    #[inline]
    pub fn gc_collect(&mut self) {
        self.lua.gc_collect();
    }

    /// Returns `true` if `entity_id` has registered a Lua closure for `hook`.
    #[inline]
    pub fn has_entity_hook(&self, entity_id: &str, hook: HookKind) -> bool {
        self.entity_hooks
            .get(entity_id)
            .is_some_and(|m| m.contains_key(&hook))
    }

    /// Returns `true` if any Lua hooks or stage cutscenes are registered.
    #[inline]
    pub fn has_any_hooks(&self) -> bool {
        !self.entity_hooks.is_empty()
            || !self.stage_tick_hooks.is_empty()
            || !self.stage_phase_hooks.is_empty()
            || self
                .registry
                .stages()
                .any(|s| s.phases.iter().any(|p| p.cutscene.is_some()))
    }

    /// Loads and executes a registration script inside the frozen read-only `_ENV`.
    ///
    /// Transactional: if compilation fails, runtime error / rollback-safety violation
    /// occurs, fuel runs out, or the 512 KiB memory cap is exceeded, previously
    /// registered characters/items/projectiles/stages and their hooks remain untouched.
    pub fn load_script(&mut self, name: &str, source: &str) -> Result<Vec<String>, SandboxError> {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        self.staging.borrow_mut().entities.clear();
        self.staging.borrow_mut().stages.clear();
        self.pending_op.borrow_mut().take();

        let compile_res = self.lua.try_enter(|ctx| {
            let env = ctx.fetch(&self.frozen_env);
            let closure = stable::compile(ctx, name, source.as_bytes(), env)?;
            ctx.fetch(&self.exec).restart(ctx, closure.into(), ());
            Ok(())
        });
        if let Err(err) = compile_res {
            return Err(SandboxError::Syntax(err.to_string()));
        }

        let exec_res = self.drive_executor(self.config.max_load_fuel, None);
        if let Err(e) = exec_res {
            self.staging.borrow_mut().entities.clear();
            self.staging.borrow_mut().stages.clear();
            self.lua.gc_collect();
            return Err(e);
        }

        // Commit staged registrations atomically!
        let mut committed_ids = Vec::new();
        let mut staged = self.staging.borrow_mut();
        for (def, hooks) in staged.entities.drain(..) {
            let id = def.id.clone();
            committed_ids.push(id.clone());
            self.registry.insert_entity(def);
            self.entity_hooks.insert(id, hooks);
        }
        for (def, stage_hook, phase_hooks) in staged.stages.drain(..) {
            let id = def.id.clone();
            committed_ids.push(format!("stage:{id}"));
            self.registry.insert_stage(def);
            if let Some(sh) = stage_hook {
                self.stage_tick_hooks.insert(id.clone(), sh);
            } else {
                self.stage_tick_hooks.remove(&id);
            }
            self.stage_phase_hooks.retain(|(sid, _, _), _| sid != &id);
            for ((phase_idx, hkind), closure) in phase_hooks {
                self.stage_phase_hooks
                    .insert((id.clone(), phase_idx, hkind), closure);
            }
        }
        Ok(committed_ids)
    }

    /// Evaluates an arbitrary Lua expression or snippet inside the frozen `_ENV`
    /// using the hook fuel budget (useful for security tests and validation).
    pub fn eval_sandboxed(
        &mut self,
        name: &str,
        source: &str,
    ) -> Result<HookOutcome, SandboxError> {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        self.pending_op.borrow_mut().take();
        let compile_res = self.lua.try_enter(|ctx| {
            let env = ctx.fetch(&self.frozen_env);
            let closure = stable::compile(ctx, name, source.as_bytes(), env)?;
            ctx.fetch(&self.exec).restart(ctx, closure.into(), ());
            Ok(())
        });
        if let Err(err) = compile_res {
            return Err(SandboxError::Syntax(err.to_string()));
        }
        self.drive_executor(self.config.max_hook_fuel, None)
    }

    /// Invokes one of the 10 deterministic entity hooks on `entity_id` for `slot`,
    /// bridging all world reads/writes synchronously through `bridge`.
    pub fn call_entity_hook(
        &mut self,
        entity_id: &str,
        hook: HookKind,
        slot: u16,
        args: HookArgs,
        bridge: &mut dyn SimWorldBridge,
    ) -> Result<HookOutcome, SandboxError> {
        let Some(hooks_map) = self.entity_hooks.get(entity_id) else {
            return if self.registry.get_entity(entity_id).is_some() {
                Ok(HookOutcome::None)
            } else {
                Err(SandboxError::UnknownEntity(entity_id.to_owned()))
            };
        };
        let Some(stashed_fn) = hooks_map.get(&hook).cloned() else {
            return Ok(HookOutcome::None);
        };

        self.pending_op.borrow_mut().take();
        self.lua.enter(|ctx| {
            let func: Function = ctx.fetch(&stashed_fn).into();
            let ctx_val = Value::Table(ctx.fetch(&self.ctx_table));
            let entity_mt = ctx.fetch(&self.entity_mt);
            let self_ud = make_entity_userdata(ctx, slot, entity_mt);
            let ex = ctx.fetch(&self.exec);

            match args {
                HookArgs::AssetPatch | HookArgs::Spawn | HookArgs::Tick | HookArgs::AiDecide => {
                    ex.restart(ctx, func, (ctx_val, self_ud));
                }
                HookArgs::FrameEnter { frame_id } => {
                    ex.restart(ctx, func, (ctx_val, self_ud, frame_id as i64));
                }
                HookArgs::ComboGate(cg) => {
                    let info = Table::new(&ctx);
                    info.set(ctx, "seq", ctx.intern(cg.seq.as_bytes())).unwrap();
                    info.set(ctx, "target_frame", cg.target_frame as i64)
                        .unwrap();
                    info.set(ctx, "mp_cost", cg.mp_cost as i64).unwrap();
                    ex.restart(ctx, func, (ctx_val, self_ud, info));
                }
                HookArgs::HitOutgoing(hit) => {
                    let target_ud = make_entity_userdata(ctx, hit.target_slot, entity_mt);
                    let itr_tbl = make_hit_table(ctx, hit);
                    ex.restart(ctx, func, (ctx_val, self_ud, target_ud, itr_tbl));
                }
                HookArgs::HitIncoming(hit) => {
                    let attacker_ud = make_entity_userdata(ctx, hit.attacker_slot, entity_mt);
                    let itr_tbl = make_hit_table(ctx, hit);
                    ex.restart(ctx, func, (ctx_val, self_ud, attacker_ud, itr_tbl));
                }
                HookArgs::StateExit {
                    old_state,
                    new_state,
                } => {
                    ex.restart(
                        ctx,
                        func,
                        (ctx_val, self_ud, old_state as i64, new_state as i64),
                    );
                }
                HookArgs::WeaponBreak { holder_slot } => {
                    let holder_val = match holder_slot {
                        Some(hs) => make_entity_userdata(ctx, hs, entity_mt),
                        None => Value::Nil,
                    };
                    ex.restart(ctx, func, (ctx_val, self_ud, holder_val));
                }
            }
        });

        self.drive_executor(self.config.max_hook_fuel, Some(bridge))
    }

    /// Invokes a stage phase hook (`OnTick` or `OnCheckClear`) or advances the
    /// phase's compiled `lf2.stage.sequence` cutscene state machine.
    pub fn call_stage_phase_hook(
        &mut self,
        stage_id: &str,
        phase_idx: usize,
        hook: StageHookKind,
        bridge: &mut dyn SimWorldBridge,
    ) -> Result<HookOutcome, SandboxError> {
        let Some(stage_def) = self.registry.get_stage(stage_id).cloned() else {
            return Err(SandboxError::UnknownStage(stage_id.to_owned()));
        };

        // On OnTick, automatically step the phase's compiled cutscene sequence first.
        if hook == StageHookKind::OnTick {
            if let Some(phase) = stage_def.phases.get(phase_idx) {
                if let Some(seq) = &phase.cutscene {
                    seq.step_tick(bridge);
                }
            }
        }

        let maybe_fn = self
            .stage_phase_hooks
            .get(&(stage_id.to_owned(), phase_idx, hook))
            .cloned()
            .or_else(|| {
                if hook == StageHookKind::OnTick {
                    self.stage_tick_hooks.get(stage_id).cloned()
                } else {
                    None
                }
            });

        let Some(stashed_fn) = maybe_fn else {
            return Ok(HookOutcome::None);
        };

        self.pending_op.borrow_mut().take();
        self.lua.enter(|ctx| {
            let func: Function = ctx.fetch(&stashed_fn).into();
            let ctx_val = Value::Table(ctx.fetch(&self.ctx_table));
            let stage_mt = ctx.fetch(&self.stage_mt);
            let stage_ud = make_stage_userdata(ctx, stage_mt);
            ctx.fetch(&self.exec)
                .restart(ctx, func, (ctx_val, stage_ud));
        });

        self.drive_executor(self.config.max_hook_fuel, Some(bridge))
    }

    /// Steps the active executor in `fuel_chunk` (`2,048`) increments up to `max_fuel`,
    /// enforcing `lua.total_memory() <= max_memory_bytes` (with GC collection before
    /// abort) and fulfilling synchronous [`BridgeOp`] yields on `bridge`.
    fn drive_executor(
        &mut self,
        max_fuel: i32,
        mut bridge: Option<&mut dyn SimWorldBridge>,
    ) -> Result<HookOutcome, SandboxError> {
        let mut remaining = max_fuel;
        let chunk = self.config.fuel_chunk.max(1);
        let max_mem = self.config.max_memory_bytes;

        while remaining > 0 {
            let slice = remaining.min(chunk);
            let mut fuel = Fuel::with(slice);
            let halted = self
                .lua
                .enter(|ctx| ctx.fetch(&self.exec).step(ctx, &mut fuel));
            let spent = (slice - fuel.remaining()).max(1);
            remaining -= spent;

            // Enforce memory cap before continuing or returning from long loops.
            if self.lua.total_memory() > max_mem {
                // A cycle that is already running keeps what it has marked, even if that has become
                // garbage since. Only a second one frees all of it, whatever came before.
                self.lua.gc_collect();
                self.lua.gc_collect();
                if self.lua.total_memory() > max_mem {
                    self.lua.enter(|ctx| ctx.fetch(&self.exec).stop(&ctx));
                    return Err(SandboxError::MemoryLimitExceeded {
                        mem_bytes: self.lua.total_memory(),
                    });
                }
            }

            if !halted {
                continue;
            }

            // Check if execution paused because a bridge callback yielded a BridgeOp.
            if let Some(op) = self.pending_op.borrow_mut().take() {
                let Some(b) = bridge.as_deref_mut() else {
                    self.lua.enter(|ctx| ctx.fetch(&self.exec).stop(&ctx));
                    return Err(SandboxError::Runtime(
                        "world bridge API called outside of a hook context".into(),
                    ));
                };

                // Drain yielded dummy result so Executor transitions Result -> Suspended.
                let mode_after_drain = self.lua.enter(|ctx| {
                    let ex = ctx.fetch(&self.exec);
                    let _ = ex.take_result::<()>(ctx);
                    ex.mode()
                });
                if mode_after_drain != ExecutorMode::Suspended {
                    return Err(SandboxError::UnexpectedYield);
                }

                let reply = execute_bridge_op(b, op);
                self.lua.enter(|ctx| {
                    let ex = ctx.fetch(&self.exec);
                    match reply {
                        Ok(BridgeReply::Nil) => {
                            let _ = ex.resume(ctx, Value::Nil);
                        }
                        Ok(BridgeReply::Bool(v)) => {
                            let _ = ex.resume(ctx, Value::Boolean(v));
                        }
                        Ok(BridgeReply::Int(v)) => {
                            let _ = ex.resume(ctx, Value::Integer(v));
                        }
                        Ok(BridgeReply::Float(v)) => {
                            let _ = ex.resume(ctx, Value::Number(v));
                        }
                        Ok(BridgeReply::Str(s)) => {
                            let _ = ex.resume(ctx, ctx.intern(s.as_bytes()));
                        }
                        Ok(BridgeReply::Entity(slot)) => {
                            let mt = ctx.fetch(&self.entity_mt);
                            let ud = make_entity_userdata(ctx, slot, mt);
                            let _ = ex.resume(ctx, ud);
                        }
                        Err(msg) => {
                            let err = PiccoloError::from_value(ctx.intern(msg.as_bytes()).into());
                            let _ = ex.resume_err(&ctx, err);
                        }
                    }
                });
                continue;
            }

            // Execution finished (or errored) cleanly.
            let final_res = self.lua.enter(|ctx| -> Result<HookOutcome, SandboxError> {
                let ex = ctx.fetch(&self.exec);
                match ex.mode() {
                    ExecutorMode::Result => match ex.take_result::<Value>(ctx) {
                        Ok(Ok(val)) => {
                            if ex.mode() == ExecutorMode::Suspended {
                                ex.stop(&ctx);
                                return Err(SandboxError::UnexpectedYield);
                            }
                            Ok(parse_hook_outcome(ctx, val))
                        }
                        Ok(Err(err)) => {
                            let msg = err.to_string();
                            if msg.contains("ROLLBACK_SAFETY_VIOLATION") {
                                Err(SandboxError::RollbackSafetyViolation(msg))
                            } else {
                                Err(SandboxError::Runtime(msg))
                            }
                        }
                        Err(bad) => Err(SandboxError::Runtime(bad.to_string())),
                    },
                    ExecutorMode::Stopped => Ok(HookOutcome::None),
                    ExecutorMode::Suspended => {
                        ex.stop(&ctx);
                        Err(SandboxError::UnexpectedYield)
                    }
                    other => Err(SandboxError::Runtime(format!(
                        "unexpected executor mode: {other:?}"
                    ))),
                }
            });
            return final_res;
        }

        self.lua.enter(|ctx| ctx.fetch(&self.exec).stop(&ctx));
        Err(SandboxError::FuelExhausted {
            fuel_used: max_fuel - remaining,
        })
    }
}

// ============================================================================
// Bridge Operation Execution
// ============================================================================

/// Lets only finite numbers into the world. Processors disagree about the sign of the NaN that
/// calculations with the others end in, and peers would no longer compare equal.
fn finite<const N: usize>(values: [f64; N]) -> Result<[f64; N], String> {
    match values.iter().find(|value| !value.is_finite()) {
        Some(value) => Err(format!("cannot use {value} as a position or velocity")),
        None => Ok(values),
    }
}

fn execute_bridge_op(bridge: &mut dyn SimWorldBridge, op: BridgeOp) -> Result<BridgeReply, String> {
    match op {
        BridgeOp::GetTick => Ok(BridgeReply::Int(bridge.tick() as i64)),
        BridgeOp::Rng { tag, range } => {
            Ok(BridgeReply::Int(bridge.deterministic_rng(tag, range) as i64))
        }
        BridgeOp::EntityGetField { slot, field } => {
            let Some(snap) = bridge.entity_get(slot) else {
                return Ok(BridgeReply::Nil);
            };
            Ok(read_entity_field(&snap, &field))
        }
        BridgeOp::EntitySetField { slot, field, value } => {
            let Some(snap) = bridge.entity_get(slot) else {
                return Ok(BridgeReply::Nil);
            };
            let as_f64 = |v: &BridgeValue| -> Result<f64, String> {
                match *v {
                    BridgeValue::Int(i) => Ok(i as f64),
                    BridgeValue::Float(f) => finite([f]).map(|[f]| f),
                    _ => Err(format!("expected number for entity.{field}")),
                }
            };
            let as_i32 = |v: &BridgeValue| -> Result<i32, String> {
                match *v {
                    BridgeValue::Int(i) => Ok(i as i32),
                    BridgeValue::Float(f) => Ok(f as i32),
                    _ => Err(format!("expected integer for entity.{field}")),
                }
            };
            match field.as_str() {
                "x" => bridge.entity_set_pos(slot, as_f64(&value)?, snap.y, snap.z),
                "y" => bridge.entity_set_pos(slot, snap.x, as_f64(&value)?, snap.z),
                "z" => bridge.entity_set_pos(slot, snap.x, snap.y, as_f64(&value)?),
                "vx" => bridge.entity_set_vel(slot, as_f64(&value)?, snap.vy, snap.vz),
                "vy" => bridge.entity_set_vel(slot, snap.vx, as_f64(&value)?, snap.vz),
                "vz" => bridge.entity_set_vel(slot, snap.vx, snap.vy, as_f64(&value)?),
                "hp" => bridge.entity_set_hp(slot, as_i32(&value)?),
                "mp" => bridge.entity_set_mp(slot, as_i32(&value)?),
                "facing" => bridge.entity_set_facing(slot, as_i32(&value)?.clamp(0, 1) as u8),
                "frame" => bridge.entity_set_frame(slot, as_i32(&value)?.max(0) as u32),
                other => {
                    return Err(format!(
                        "ROLLBACK_SAFETY_VIOLATION: entity field '{other}' is read-only; use self.vars"
                    ));
                }
            }
            Ok(BridgeReply::Nil)
        }
        BridgeOp::EntitySetPos { slot, x, y, z } => {
            let [x, y, z] = finite([x, y, z])?;
            bridge.entity_set_pos(slot, x, y, z);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::EntitySetVel { slot, vx, vy, vz } => {
            let [vx, vy, vz] = finite([vx, vy, vz])?;
            bridge.entity_set_vel(slot, vx, vy, vz);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::EntityVarGet { slot, key } => {
            let val = bridge.entity_vars(slot).and_then(|v| v.get(&key));
            Ok(var_value_to_reply(val))
        }
        BridgeOp::EntityVarSet { slot, key, value } => {
            let Some(vars) = bridge.entity_vars_mut(slot) else {
                return Err(format!("entity slot {slot} not active"));
            };
            match value {
                Some(v) => vars.set(&key, v).map_err(|e| e.to_string())?,
                None => vars.remove(&key),
            }
            Ok(BridgeReply::Nil)
        }
        BridgeOp::StageGetField { field } => match field.as_str() {
            "id" => Ok(BridgeReply::Str(bridge.stage_id().to_owned())),
            "phase" => Ok(BridgeReply::Int(bridge.stage_phase() as i64)),
            "tick" => Ok(BridgeReply::Int(bridge.tick() as i64)),
            _ => Ok(BridgeReply::Nil),
        },
        BridgeOp::StageVarGet { key } => Ok(var_value_to_reply(bridge.stage_vars().get(&key))),
        BridgeOp::StageVarSet { key, value } => {
            match value {
                Some(v) => bridge
                    .stage_vars_mut()
                    .set(&key, v)
                    .map_err(|e| e.to_string())?,
                None => bridge.stage_vars_mut().remove(&key),
            }
            Ok(BridgeReply::Nil)
        }
        BridgeOp::FindTagged { tag } => Ok(match bridge.find_tagged(&tag) {
            Some(slot) => BridgeReply::Entity(slot),
            None => BridgeReply::Nil,
        }),
        BridgeOp::FindNearestEnemy {
            from_slot,
            max_dist,
        } => Ok(match bridge.find_nearest_enemy(from_slot, max_dist) {
            Some(slot) => BridgeReply::Entity(slot),
            None => BridgeReply::Nil,
        }),
        BridgeOp::SpawnEntity(spec) => Ok(match bridge.spawn_entity(&spec) {
            Some(slot) => BridgeReply::Entity(slot),
            None => BridgeReply::Nil,
        }),
        BridgeOp::SpawnProjectile {
            owner_slot,
            id,
            x,
            y,
            z,
            vx,
            vz,
        } => {
            let [x, y, z, vx, vz] = finite([x, y, z, vx, vz])?;
            let spawned = bridge.spawn_projectile(owner_slot, &id, x, y, z, vx, vz);
            Ok(match spawned {
                Some(slot) => BridgeReply::Entity(slot),
                None => BridgeReply::Nil,
            })
        }
        BridgeOp::SpawnEffect { name, x, y, z } => {
            let [x, y, z] = finite([x, y, z])?;
            bridge.spawn_effect(&name, x, y, z);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::PlaySfx { slot, path } => {
            bridge.play_sfx(slot, &path);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::PlayBgm { path } => {
            bridge.play_bgm(&path);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::CameraLock { min_x, max_x } => {
            bridge.camera_lock(min_x, max_x);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::CameraUnlock => {
            bridge.camera_unlock();
            Ok(BridgeReply::Nil)
        }
        BridgeOp::CameraShake {
            amplitude,
            duration,
        } => {
            bridge.camera_shake(amplitude, duration);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::ShowDialogue {
            speaker,
            portrait,
            text,
            ticks,
        } => {
            bridge.show_dialogue(&speaker, &portrait, &text, ticks);
            Ok(BridgeReply::Nil)
        }
        BridgeOp::AdvanceStagePhase => {
            bridge.advance_stage_phase();
            Ok(BridgeReply::Nil)
        }
    }
}

fn read_entity_field(snap: &EntitySnapshot, field: &str) -> BridgeReply {
    match field {
        "slot" => BridgeReply::Int(snap.slot as i64),
        "id" => BridgeReply::Str(snap.entity_id.clone()),
        "numeric_id" => BridgeReply::Int(snap.numeric_id as i64),
        "team" => BridgeReply::Int(snap.team as i64),
        "owner" => BridgeReply::Int(snap.owner as i64),
        "x" => BridgeReply::Float(snap.x),
        "y" => BridgeReply::Float(snap.y),
        "z" => BridgeReply::Float(snap.z),
        "vx" => BridgeReply::Float(snap.vx),
        "vy" => BridgeReply::Float(snap.vy),
        "vz" => BridgeReply::Float(snap.vz),
        "hp" => BridgeReply::Int(snap.hp as i64),
        "max_hp" => BridgeReply::Int(snap.max_hp as i64),
        "mp" => BridgeReply::Int(snap.mp as i64),
        "facing" => BridgeReply::Int(snap.facing as i64),
        "facing_dir" => BridgeReply::Int(if snap.facing == 0 { 1 } else { -1 }),
        "frame" => BridgeReply::Int(snap.frame as i64),
        "state" => BridgeReply::Int(snap.state as i64),
        "tag" => match &snap.tag {
            Some(t) => BridgeReply::Str(t.clone()),
            None => BridgeReply::Nil,
        },
        _ => BridgeReply::Nil,
    }
}

fn var_value_to_reply(v: Option<VarValue>) -> BridgeReply {
    match v {
        None => BridgeReply::Nil,
        Some(VarValue::Int(i)) => BridgeReply::Int(i as i64),
        Some(VarValue::Float(f)) => BridgeReply::Float(f as f64),
        Some(VarValue::Bool(b)) => BridgeReply::Bool(b),
    }
}

// ============================================================================
// Lua Proxy & Metatable Construction Helpers
// ============================================================================

fn copy_table_entries<'gc>(ctx: Context<'gc>, src: Table<'gc>, dst: Table<'gc>) {
    let mut cursor = Value::Nil;
    while let piccolo::table::NextValue::Found { key, value } = src.next(cursor) {
        let _ = dst.set(ctx, key, value);
        cursor = key;
    }
}

/// Wraps `backing` in an **empty** proxy table so BOTH new keys and existing
/// keys hit `__newindex` -> `ROLLBACK_SAFETY_VIOLATION` and `__metatable` is locked.
fn make_readonly_proxy<'gc>(
    ctx: Context<'gc>,
    backing: Table<'gc>,
    deny_write: Callback<'gc>,
) -> Table<'gc> {
    let mt = Table::new(&ctx);
    mt.set(ctx, MetaMethod::Index, backing).unwrap();
    mt.set(ctx, MetaMethod::NewIndex, deny_write).unwrap();
    mt.set(ctx, "__metatable", ctx.intern_static(b"locked"))
        .unwrap();
    let proxy = Table::new(&ctx);
    proxy.set_metatable(&ctx, Some(mt));
    proxy
}

fn make_entity_userdata<'gc>(ctx: Context<'gc>, slot: u16, mt: Table<'gc>) -> Value<'gc> {
    let ud = UserData::new_static(&ctx, EntityHandle(slot));
    ud.set_metatable(&ctx, Some(mt));
    Value::UserData(ud)
}

fn make_stage_userdata<'gc>(ctx: Context<'gc>, mt: Table<'gc>) -> Value<'gc> {
    let ud = UserData::new_static(&ctx, StageHandle);
    ud.set_metatable(&ctx, Some(mt));
    Value::UserData(ud)
}

fn make_hit_table<'gc>(ctx: Context<'gc>, hit: crate::bridge::HitContext) -> Table<'gc> {
    let t = Table::new(&ctx);
    t.set(ctx, "kind", hit.itr_kind as i64).unwrap();
    t.set(ctx, "injury", hit.injury as i64).unwrap();
    t.set(ctx, "fall", hit.fall as i64).unwrap();
    t.set(ctx, "bdefend", hit.bdefend as i64).unwrap();
    t.set(ctx, "attacker_slot", hit.attacker_slot as i64)
        .unwrap();
    t.set(ctx, "target_slot", hit.target_slot as i64).unwrap();
    t
}

fn yield_op<'gc>(
    pending: &Rc<RefCell<Option<BridgeOp>>>,
    op: BridgeOp,
) -> Result<CallbackReturn<'gc>, PiccoloError<'gc>> {
    *pending.borrow_mut() = Some(op);
    Ok(CallbackReturn::Yield {
        to_thread: None,
        then: None,
    })
}

fn extract_slot(val: Value<'_>) -> Option<u16> {
    match val {
        Value::Integer(i) if i >= 0 => Some(i as u16),
        Value::Number(n) if n >= 0.0 => Some(n as u16),
        Value::UserData(u) => u.downcast_static::<EntityHandle>().ok().map(|h| h.0),
        _ => None,
    }
}

fn lua_value_to_var_value<'gc>(
    ctx: Context<'gc>,
    val: Value<'gc>,
) -> Result<Option<VarValue>, PiccoloError<'gc>> {
    match val {
        Value::Nil => Ok(None),
        Value::Integer(i) => Ok(Some(VarValue::Int(i as i32))),
        Value::Number(n) => Ok(Some(VarValue::Float(n as f32))),
        Value::Boolean(b) => Ok(Some(VarValue::Bool(b))),
        other => {
            let msg = format!(
                "ROLLBACK_SAFETY_VIOLATION: POD vars only accept i32/f32/bool/nil, got {}",
                other.type_name()
            );
            Err(PiccoloError::from_value(ctx.intern(msg.as_bytes()).into()))
        }
    }
}

fn build_entity_vars_metatable<'gc>(
    ctx: Context<'gc>,
    pending: Rc<RefCell<Option<BridgeOp>>>,
) -> Table<'gc> {
    let mt = Table::new(&ctx);
    let p_get = pending.clone();
    mt.set(
        ctx,
        MetaMethod::Index,
        Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
            let (ud, key): (UserData, piccolo::String) = stack.consume(ctx)?;
            let slot = ud
                .downcast_static::<EntityVarsHandle>()
                .map_err(|_| {
                    PiccoloError::from_value(
                        ctx.intern_static(b"invalid entity vars handle").into(),
                    )
                })?
                .0;
            let key_str = String::from_utf8_lossy(key.as_bytes()).into_owned();
            yield_op(&p_get, BridgeOp::EntityVarGet { slot, key: key_str })
        }),
    )
    .unwrap();

    let p_set = pending;
    mt.set(
        ctx,
        MetaMethod::NewIndex,
        Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
            let (ud, key, val): (UserData, piccolo::String, Value) = stack.consume(ctx)?;
            let slot = ud
                .downcast_static::<EntityVarsHandle>()
                .map_err(|_| {
                    PiccoloError::from_value(
                        ctx.intern_static(b"invalid entity vars handle").into(),
                    )
                })?
                .0;
            let key_str = String::from_utf8_lossy(key.as_bytes()).into_owned();
            let pod_val = lua_value_to_var_value(ctx, val)?;
            yield_op(
                &p_set,
                BridgeOp::EntityVarSet {
                    slot,
                    key: key_str,
                    value: pod_val,
                },
            )
        }),
    )
    .unwrap();
    mt.set(ctx, "__metatable", ctx.intern_static(b"locked"))
        .unwrap();
    mt
}

fn build_entity_metatable<'gc>(
    ctx: Context<'gc>,
    vars_mt: Table<'gc>,
    pending: Rc<RefCell<Option<BridgeOp>>>,
) -> Table<'gc> {
    let p_vel = pending.clone();
    let set_vel_cb = Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
        let (me, vx, vy, vz): (Value, f64, f64, f64) = stack.consume(ctx)?;
        let slot = extract_slot(me).ok_or_else(|| {
            PiccoloError::from_value(ctx.intern_static(b"self:set_vel expects entity").into())
        })?;
        yield_op(&p_vel, BridgeOp::EntitySetVel { slot, vx, vy, vz })
    });

    let p_pos = pending.clone();
    let set_pos_cb = Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
        let (me, x, y, z): (Value, f64, f64, f64) = stack.consume(ctx)?;
        let slot = extract_slot(me).ok_or_else(|| {
            PiccoloError::from_value(ctx.intern_static(b"self:set_pos expects entity").into())
        })?;
        yield_op(&p_pos, BridgeOp::EntitySetPos { slot, x, y, z })
    });

    let mt = Table::new(&ctx);
    let p_get = pending.clone();
    mt.set(
        ctx,
        MetaMethod::Index,
        Callback::from_fn_with(
            &ctx,
            (vars_mt, set_vel_cb, set_pos_cb),
            move |(vmt, set_vel, set_pos), ctx, _exec, mut stack| {
                let (ud, key): (UserData, piccolo::String) = stack.consume(ctx)?;
                let slot = ud
                    .downcast_static::<EntityHandle>()
                    .map_err(|_| {
                        PiccoloError::from_value(ctx.intern_static(b"invalid entity handle").into())
                    })?
                    .0;
                match key.as_bytes() {
                    b"slot" => {
                        stack.replace(ctx, slot as i64);
                        Ok(CallbackReturn::Return)
                    }
                    b"vars" => {
                        let v_ud = UserData::new_static(&ctx, EntityVarsHandle(slot));
                        v_ud.set_metatable(&ctx, Some(*vmt));
                        stack.replace(ctx, v_ud);
                        Ok(CallbackReturn::Return)
                    }
                    b"set_vel" => {
                        stack.replace(ctx, *set_vel);
                        Ok(CallbackReturn::Return)
                    }
                    b"set_pos" => {
                        stack.replace(ctx, *set_pos);
                        Ok(CallbackReturn::Return)
                    }
                    other => {
                        let field = String::from_utf8_lossy(other).into_owned();
                        yield_op(&p_get, BridgeOp::EntityGetField { slot, field })
                    }
                }
            },
        ),
    )
    .unwrap();

    let p_set = pending;
    mt.set(
        ctx,
        MetaMethod::NewIndex,
        Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
            let (ud, key, val): (UserData, piccolo::String, Value) = stack.consume(ctx)?;
            let slot = ud
                .downcast_static::<EntityHandle>()
                .map_err(|_| {
                    PiccoloError::from_value(ctx.intern_static(b"invalid entity handle").into())
                })?
                .0;
            let field = String::from_utf8_lossy(key.as_bytes()).into_owned();
            let bv = match val {
                Value::Integer(i) => BridgeValue::Int(i),
                Value::Number(n) => BridgeValue::Float(n),
                Value::Nil | Value::Boolean(_) | Value::String(_) => BridgeValue::Other,
                other => {
                    let msg = format!(
                        "unsupported entity field assignment type: {}",
                        other.type_name()
                    );
                    return Err(PiccoloError::from_value(ctx.intern(msg.as_bytes()).into()));
                }
            };
            yield_op(
                &p_set,
                BridgeOp::EntitySetField {
                    slot,
                    field,
                    value: bv,
                },
            )
        }),
    )
    .unwrap();
    mt.set(ctx, "__metatable", ctx.intern_static(b"locked"))
        .unwrap();
    mt
}

fn build_stage_vars_metatable<'gc>(
    ctx: Context<'gc>,
    pending: Rc<RefCell<Option<BridgeOp>>>,
) -> Table<'gc> {
    let mt = Table::new(&ctx);
    let p_get = pending.clone();
    mt.set(
        ctx,
        MetaMethod::Index,
        Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
            let (_ud, key): (UserData, piccolo::String) = stack.consume(ctx)?;
            let key_str = String::from_utf8_lossy(key.as_bytes()).into_owned();
            yield_op(&p_get, BridgeOp::StageVarGet { key: key_str })
        }),
    )
    .unwrap();

    let p_set = pending;
    mt.set(
        ctx,
        MetaMethod::NewIndex,
        Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
            let (_ud, key, val): (UserData, piccolo::String, Value) = stack.consume(ctx)?;
            let key_str = String::from_utf8_lossy(key.as_bytes()).into_owned();
            let pod_val = lua_value_to_var_value(ctx, val)?;
            yield_op(
                &p_set,
                BridgeOp::StageVarSet {
                    key: key_str,
                    value: pod_val,
                },
            )
        }),
    )
    .unwrap();
    mt.set(ctx, "__metatable", ctx.intern_static(b"locked"))
        .unwrap();
    mt
}

fn build_stage_metatable<'gc>(
    ctx: Context<'gc>,
    stage_vars_mt: Table<'gc>,
    pending: Rc<RefCell<Option<BridgeOp>>>,
) -> Table<'gc> {
    let mt = Table::new(&ctx);
    let p_get = pending;
    mt.set(
        ctx,
        MetaMethod::Index,
        Callback::from_fn_with(&ctx, stage_vars_mt, move |vmt, ctx, _exec, mut stack| {
            let (_ud, key): (UserData, piccolo::String) = stack.consume(ctx)?;
            if key.as_bytes() == b"vars" {
                let v_ud = UserData::new_static(&ctx, StageVarsHandle);
                v_ud.set_metatable(&ctx, Some(*vmt));
                stack.replace(ctx, v_ud);
                Ok(CallbackReturn::Return)
            } else {
                let field = String::from_utf8_lossy(key.as_bytes()).into_owned();
                yield_op(&p_get, BridgeOp::StageGetField { field })
            }
        }),
    )
    .unwrap();
    mt.set(
        ctx,
        MetaMethod::NewIndex,
        Callback::from_fn(&ctx, |ctx, _exec, _stack| {
            Err(PiccoloError::from_value(
                ctx.intern_static(
                    b"ROLLBACK_SAFETY_VIOLATION: stage fields are read-only; use stage.vars",
                )
                .into(),
            ))
        }),
    )
    .unwrap();
    mt.set(ctx, "__metatable", ctx.intern_static(b"locked"))
        .unwrap();
    mt
}

fn build_hook_ctx_proxy<'gc>(
    ctx: Context<'gc>,
    pending: Rc<RefCell<Option<BridgeOp>>>,
    deny_write: Callback<'gc>,
) -> Table<'gc> {
    // camera sub-table
    let cam_backing = Table::new(&ctx);
    let p_cam_lock = pending.clone();
    cam_backing
        .set(
            ctx,
            "lock",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let (min_x, max_x): (i64, i64) = stack.consume(ctx)?;
                yield_op(
                    &p_cam_lock,
                    BridgeOp::CameraLock {
                        min_x: min_x as i32,
                        max_x: max_x as i32,
                    },
                )
            }),
        )
        .unwrap();
    let p_cam_unlock = pending.clone();
    cam_backing
        .set(
            ctx,
            "unlock",
            Callback::from_fn(&ctx, move |_ctx, _exec, _stack| {
                yield_op(&p_cam_unlock, BridgeOp::CameraUnlock)
            }),
        )
        .unwrap();
    let p_cam_shake = pending.clone();
    cam_backing
        .set(
            ctx,
            "shake",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let (amp, dur): (i64, i64) = stack.consume(ctx)?;
                yield_op(
                    &p_cam_shake,
                    BridgeOp::CameraShake {
                        amplitude: amp as i32,
                        duration: dur.max(0) as u32,
                    },
                )
            }),
        )
        .unwrap();
    let cam_proxy = make_readonly_proxy(ctx, cam_backing, deny_write);

    // bgm sub-table
    let bgm_backing = Table::new(&ctx);
    let p_bgm = pending.clone();
    bgm_backing
        .set(
            ctx,
            "play",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let path: piccolo::String = stack.consume(ctx)?;
                yield_op(
                    &p_bgm,
                    BridgeOp::PlayBgm {
                        path: String::from_utf8_lossy(path.as_bytes()).into_owned(),
                    },
                )
            }),
        )
        .unwrap();
    let bgm_proxy = make_readonly_proxy(ctx, bgm_backing, deny_write);

    // ui sub-table
    let ui_backing = Table::new(&ctx);
    let p_dlg = pending.clone();
    ui_backing
        .set(
            ctx,
            "dialogue",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let (speaker, portrait, text, ticks): (
                    piccolo::String,
                    piccolo::String,
                    piccolo::String,
                    i64,
                ) = stack.consume(ctx)?;
                yield_op(
                    &p_dlg,
                    BridgeOp::ShowDialogue {
                        speaker: String::from_utf8_lossy(speaker.as_bytes()).into_owned(),
                        portrait: String::from_utf8_lossy(portrait.as_bytes()).into_owned(),
                        text: String::from_utf8_lossy(text.as_bytes()).into_owned(),
                        ticks: ticks.max(0) as u32,
                    },
                )
            }),
        )
        .unwrap();
    let ui_proxy = make_readonly_proxy(ctx, ui_backing, deny_write);

    // Main ctx methods backing table
    let backing = Table::new(&ctx);
    backing.set(ctx, "camera", cam_proxy).unwrap();
    backing.set(ctx, "bgm", bgm_proxy).unwrap();
    backing.set(ctx, "ui", ui_proxy).unwrap();

    let p_rng = pending.clone();
    backing
        .set(
            ctx,
            "rng",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let (tag, range): (i64, i64) = stack.consume(ctx)?;
                yield_op(
                    &p_rng,
                    BridgeOp::Rng {
                        tag: tag as u32,
                        range: range.max(1) as u32,
                    },
                )
            }),
        )
        .unwrap();

    let p_tag = pending.clone();
    backing
        .set(
            ctx,
            "find_tagged",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let tag: piccolo::String = stack.consume(ctx)?;
                yield_op(
                    &p_tag,
                    BridgeOp::FindTagged {
                        tag: String::from_utf8_lossy(tag.as_bytes()).into_owned(),
                    },
                )
            }),
        )
        .unwrap();

    let p_near = pending.clone();
    backing
        .set(
            ctx,
            "find_nearest_enemy",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let (me, max_dist): (Value, f64) = stack.consume(ctx)?;
                let from_slot = extract_slot(me).ok_or_else(|| {
                    PiccoloError::from_value(
                        ctx.intern_static(b"ctx.find_nearest_enemy expects entity or slot")
                            .into(),
                    )
                })?;
                yield_op(
                    &p_near,
                    BridgeOp::FindNearestEnemy {
                        from_slot,
                        max_dist,
                    },
                )
            }),
        )
        .unwrap();

    let p_spawn = pending.clone();
    backing
        .set(
            ctx,
            "spawn",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let tbl: Table = stack.consume(ctx)?;
                let spec = parse_spawn_spec(ctx, tbl)?;
                yield_op(&p_spawn, BridgeOp::SpawnEntity(spec))
            }),
        )
        .unwrap();

    let p_proj = pending.clone();
    backing
        .set(
            ctx,
            "spawn_projectile",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let id_s: piccolo::String = stack.get(0).to_string_lossy_or_err(ctx)?;
                let id = String::from_utf8_lossy(id_s.as_bytes()).into_owned();
                let second = stack.get(1);
                let op = if let Value::Table(spec) = second {
                    let owner_slot = extract_slot(spec.get(ctx, "owner")).unwrap_or(0);
                    let x = opt_f64(spec.get(ctx, "x")).unwrap_or(0.0);
                    let y = opt_f64(spec.get(ctx, "y")).unwrap_or(0.0);
                    let z = opt_f64(spec.get(ctx, "z")).unwrap_or(380.0);
                    let vx = opt_f64(spec.get(ctx, "vx")).unwrap_or(0.0);
                    let vz = opt_f64(spec.get(ctx, "vz")).unwrap_or(0.0);
                    BridgeOp::SpawnProjectile {
                        owner_slot,
                        id,
                        x,
                        y,
                        z,
                        vx,
                        vz,
                    }
                } else {
                    let owner_slot = extract_slot(second).unwrap_or(0);
                    let x = opt_f64(stack.get(2)).unwrap_or(0.0);
                    let y = opt_f64(stack.get(3)).unwrap_or(0.0);
                    let z = opt_f64(stack.get(4)).unwrap_or(380.0);
                    let vx = opt_f64(stack.get(5)).unwrap_or(0.0);
                    let vz = opt_f64(stack.get(6)).unwrap_or(0.0);
                    BridgeOp::SpawnProjectile {
                        owner_slot,
                        id,
                        x,
                        y,
                        z,
                        vx,
                        vz,
                    }
                };
                stack.clear();
                yield_op(&p_proj, op)
            }),
        )
        .unwrap();

    let p_fx = pending.clone();
    backing
        .set(
            ctx,
            "spawn_effect",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let (name, x, y, z): (piccolo::String, f64, f64, f64) = stack.consume(ctx)?;
                yield_op(
                    &p_fx,
                    BridgeOp::SpawnEffect {
                        name: String::from_utf8_lossy(name.as_bytes()).into_owned(),
                        x,
                        y,
                        z,
                    },
                )
            }),
        )
        .unwrap();

    let p_sfx = pending.clone();
    backing
        .set(
            ctx,
            "play_sfx",
            Callback::from_fn(&ctx, move |ctx, _exec, mut stack| {
                let (slot_val, path): (Value, piccolo::String) = stack.consume(ctx)?;
                let slot = extract_slot(slot_val).unwrap_or(0);
                yield_op(
                    &p_sfx,
                    BridgeOp::PlaySfx {
                        slot,
                        path: String::from_utf8_lossy(path.as_bytes()).into_owned(),
                    },
                )
            }),
        )
        .unwrap();

    let p_adv = pending.clone();
    backing
        .set(
            ctx,
            "advance_stage_phase",
            Callback::from_fn(&ctx, move |_ctx, _exec, _stack| {
                yield_op(&p_adv, BridgeOp::AdvanceStagePhase)
            }),
        )
        .unwrap();

    // Dynamic `ctx.tick` + fallback to `backing` via custom `__index`!
    let p_tick = pending;
    let ctx_mt = Table::new(&ctx);
    ctx_mt
        .set(
            ctx,
            MetaMethod::Index,
            Callback::from_fn_with(&ctx, backing, move |b, ctx, _exec, mut stack| {
                let key = stack.get(1);
                if matches!(key, Value::String(s) if s.as_bytes() == b"tick") {
                    stack.clear();
                    return yield_op(&p_tick, BridgeOp::GetTick);
                }
                let val = b.get(ctx, key);
                stack.replace(ctx, val);
                Ok(CallbackReturn::Return)
            }),
        )
        .unwrap();
    ctx_mt.set(ctx, MetaMethod::NewIndex, deny_write).unwrap();
    ctx_mt
        .set(ctx, "__metatable", ctx.intern_static(b"locked"))
        .unwrap();

    let proxy = Table::new(&ctx);
    proxy.set_metatable(&ctx, Some(ctx_mt));
    proxy
}

// ============================================================================
// Lua DSL Table Parsing Helpers
// ============================================================================

trait ValueExt<'gc> {
    fn to_string_lossy_or_err(
        self,
        ctx: Context<'gc>,
    ) -> Result<piccolo::String<'gc>, PiccoloError<'gc>>;
}

impl<'gc> ValueExt<'gc> for Value<'gc> {
    fn to_string_lossy_or_err(
        self,
        ctx: Context<'gc>,
    ) -> Result<piccolo::String<'gc>, PiccoloError<'gc>> {
        match self {
            Value::String(s) => Ok(s),
            Value::Integer(i) => Ok(ctx.intern(i.to_string().as_bytes())),
            _ => Err(PiccoloError::from_value(
                ctx.intern_static(b"expected string or integer identifier")
                    .into(),
            )),
        }
    }
}

fn value_to_lua_string_bytes(v: Value<'_>) -> Option<Vec<u8>> {
    match v {
        Value::String(s) => Some(s.as_bytes().to_vec()),
        Value::Integer(i) => Some(i.to_string().into_bytes()),
        Value::Number(n) => Some(n.to_string().into_bytes()),
        _ => None,
    }
}

fn opt_i32(v: Value<'_>) -> Option<i32> {
    match v {
        Value::Integer(i) => Some(i as i32),
        Value::Number(n) => Some(n as i32),
        _ => None,
    }
}

/// A finite number, see [`finite`].
fn opt_f64(v: Value<'_>) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(i as f64),
        Value::Number(n) if n.is_finite() => Some(n),
        _ => None,
    }
}

fn opt_string(v: Value<'_>) -> Option<String> {
    match v {
        Value::String(s) => Some(String::from_utf8_lossy(s.as_bytes()).into_owned()),
        Value::Integer(i) => Some(i.to_string()),
        _ => None,
    }
}

fn opt_bool(v: Value<'_>) -> Option<bool> {
    match v {
        Value::Boolean(b) => Some(b),
        _ => None,
    }
}

fn parse_id_pair(v: Value<'_>) -> Option<(String, Option<u32>)> {
    match v {
        Value::String(s) => {
            let str_id = String::from_utf8_lossy(s.as_bytes()).into_owned();
            let numeric = str_id.parse::<u32>().ok();
            Some((str_id, numeric))
        }
        Value::Integer(i) if i >= 0 => Some((i.to_string(), Some(i as u32))),
        _ => None,
    }
}

fn parse_entity_table<'gc>(
    ctx: Context<'gc>,
    tbl: Table<'gc>,
    kind: EntityKind,
) -> Result<(EntityScriptDef, HashMap<HookKind, StashedClosure>), PiccoloError<'gc>> {
    let (id, numeric_id) = parse_id_pair(tbl.get(ctx, "id")).ok_or_else(|| {
        PiccoloError::from_value(
            ctx.intern_static(b"register_* requires string or non-negative integer 'id'")
                .into(),
        )
    })?;
    let name = opt_string(tbl.get(ctx, "name")).unwrap_or_else(|| id.clone());
    let version = opt_i32(tbl.get(ctx, "version")).unwrap_or(1).max(1) as u32;
    let item_kind = opt_string(tbl.get(ctx, "kind"));
    let max_hp = opt_i32(tbl.get(ctx, "max_hp")).unwrap_or(500);
    let max_mp = opt_i32(tbl.get(ctx, "max_mp")).unwrap_or(500);

    // Parse traits (supports array `{ "wall_bounce" }` OR map `{ super_armor = { ... } }`).
    let mut traits = Vec::new();
    if let Value::Table(tt) = tbl.get(ctx, "traits") {
        let mut cursor = Value::Nil;
        while let piccolo::table::NextValue::Found { key, value } = tt.next(cursor) {
            match (key, value) {
                (Value::Integer(_), Value::String(s)) => {
                    traits.push(String::from_utf8_lossy(s.as_bytes()).into_owned());
                }
                (Value::String(k), _) => {
                    traits.push(String::from_utf8_lossy(k.as_bytes()).into_owned());
                }
                _ => {}
            }
            cursor = key;
        }
        traits.sort();
    }

    // Parse head metadata
    let mut head = EntityHeadDef::default();
    if let Some(whp) = opt_i32(tbl.get(ctx, "weapon_hp")) {
        head.weapon_hp = whp;
    }
    if let Value::Table(ht) = tbl.get(ctx, "head") {
        head.small = opt_string(ht.get(ctx, "small")).unwrap_or_default();
        head.face = opt_string(ht.get(ctx, "face")).unwrap_or_default();
        head.walking_frame_rate = opt_i32(ht.get(ctx, "walking_frame_rate")).unwrap_or(0);
        head.walking_speed = opt_f64(ht.get(ctx, "walking_speed")).unwrap_or(0.0);
        head.walking_speedz = opt_f64(ht.get(ctx, "walking_speedz")).unwrap_or(0.0);
        head.running_frame_rate = opt_i32(ht.get(ctx, "running_frame_rate")).unwrap_or(0);
        head.running_speed = opt_f64(ht.get(ctx, "running_speed")).unwrap_or(0.0);
        head.running_speedz = opt_f64(ht.get(ctx, "running_speedz")).unwrap_or(0.0);
        head.heavy_walking_speed = opt_f64(ht.get(ctx, "heavy_walking_speed")).unwrap_or(0.0);
        head.heavy_walking_speedz = opt_f64(ht.get(ctx, "heavy_walking_speedz")).unwrap_or(0.0);
        head.heavy_running_speed = opt_f64(ht.get(ctx, "heavy_running_speed")).unwrap_or(0.0);
        head.heavy_running_speedz = opt_f64(ht.get(ctx, "heavy_running_speedz")).unwrap_or(0.0);
        head.jump_height = opt_f64(ht.get(ctx, "jump_height")).unwrap_or(0.0);
        head.jump_distance = opt_f64(ht.get(ctx, "jump_distance")).unwrap_or(0.0);
        head.jump_distancez = opt_f64(ht.get(ctx, "jump_distancez")).unwrap_or(0.0);
        head.dash_height = opt_f64(ht.get(ctx, "dash_height")).unwrap_or(0.0);
        head.dash_distance = opt_f64(ht.get(ctx, "dash_distance")).unwrap_or(0.0);
        head.dash_distancez = opt_f64(ht.get(ctx, "dash_distancez")).unwrap_or(0.0);
        head.rowing_height = opt_f64(ht.get(ctx, "rowing_height")).unwrap_or(0.0);
        head.rowing_distance = opt_f64(ht.get(ctx, "rowing_distance")).unwrap_or(0.0);
        if let Some(whp) = opt_i32(ht.get(ctx, "weapon_hp")) {
            head.weapon_hp = whp;
        }
    }

    // Parse sprite sheets
    let mut sheets = Vec::new();
    if let Value::Table(st) = tbl.get(ctx, "sheets") {
        let len = stable::border(st);
        for i in 1..=len {
            if let Value::Table(item) = st.get(ctx, i) {
                sheets.push(SpriteSheetDef {
                    file: opt_string(item.get(ctx, "file")).unwrap_or_default(),
                    w: opt_i32(item.get(ctx, "w")).unwrap_or(0).max(0) as u32,
                    h: opt_i32(item.get(ctx, "h")).unwrap_or(0).max(0) as u32,
                    row: opt_i32(item.get(ctx, "row")).unwrap_or(0).max(0) as u32,
                    col: opt_i32(item.get(ctx, "col")).unwrap_or(0).max(0) as u32,
                });
            }
        }
    }

    // Parse combos
    let mut combos = Vec::new();
    if let Value::Table(ct) = tbl.get(ctx, "combos") {
        let len = stable::border(ct);
        for i in 1..=len {
            if let Value::Table(item) = ct.get(ctx, i) {
                combos.push(ComboDef {
                    seq: opt_string(item.get(ctx, "seq")).unwrap_or_default(),
                    mp: opt_i32(item.get(ctx, "mp")).unwrap_or(0),
                    frame: opt_i32(item.get(ctx, "frame")).unwrap_or(0).max(0) as u32,
                    name: opt_string(item.get(ctx, "name")).unwrap_or_default(),
                });
            }
        }
    }

    // Parse sparse frames: supports BOTH map style `{ [0] = {...}, [240] = {...} }`
    // AND array style `{ { id = 0, ... }, { id = 235, ... } }`.
    let mut frames = BTreeMap::new();
    if let Value::Table(ft) = tbl.get(ctx, "frames") {
        // In key order, so that the same one of two entries with equal ids wins everywhere.
        for key in stable::sorted_keys(ctx, ft)? {
            if let Value::Table(f) = ft.get_value(key) {
                let explicit_id = opt_i32(f.get(ctx, "id")).map(|v| v.max(0) as u32);
                let key_id = match key {
                    Value::Integer(k) if k >= 0 => Some(k as u32),
                    _ => None,
                };
                if let Some(frame_id) = explicit_id.or(key_id) {
                    frames.insert(frame_id, parse_frame_table(ctx, frame_id, f));
                }
            }
        }
    }

    // Parse all 10 entity hooks from `hooks = { ... }` (and top-level fallback like `on_tick = fn`).
    let mut hooks = HashMap::new();
    let mut installed_hooks = Vec::new();
    let hooks_tbl = match tbl.get(ctx, "hooks") {
        Value::Table(t) => Some(t),
        _ => None,
    };
    for hook in HookKind::ALL {
        let mut found: Option<Closure<'gc>> = None;
        for &alias in hook.lua_aliases() {
            if let Some(ht) = hooks_tbl {
                if let Ok(cl) = Closure::from_value(ctx, ht.get(ctx, alias)) {
                    found = Some(cl);
                    break;
                }
            }
            if let Ok(cl) = Closure::from_value(ctx, tbl.get(ctx, alias)) {
                found = Some(cl);
                break;
            }
        }
        if let Some(cl) = found {
            hooks.insert(hook, ctx.stash(cl));
            installed_hooks.push(hook);
        }
    }

    Ok((
        EntityScriptDef {
            id,
            numeric_id,
            kind,
            name,
            version,
            item_kind,
            max_hp,
            max_mp,
            traits,
            head,
            sheets,
            combos,
            frames,
            installed_hooks,
        },
        hooks,
    ))
}

fn parse_frame_table<'gc>(ctx: Context<'gc>, frame_id: u32, f: Table<'gc>) -> FrameDef {
    let mut itrs = Vec::new();
    if let Value::Table(it) = f.get(ctx, "itr") {
        let len = stable::border(it);
        for i in 1..=len {
            if let Value::Table(e) = it.get(ctx, i) {
                itrs.push(ItrDef {
                    kind: opt_i32(e.get(ctx, "kind")).unwrap_or(0),
                    x: opt_i32(e.get(ctx, "x")).unwrap_or(0),
                    y: opt_i32(e.get(ctx, "y")).unwrap_or(0),
                    w: opt_i32(e.get(ctx, "w")).unwrap_or(0),
                    h: opt_i32(e.get(ctx, "h")).unwrap_or(0),
                    dvx: opt_i32(e.get(ctx, "dvx")).unwrap_or(0),
                    dvy: opt_i32(e.get(ctx, "dvy")).unwrap_or(0),
                    fall: opt_i32(e.get(ctx, "fall")).unwrap_or(0),
                    vrest: opt_i32(e.get(ctx, "vrest")).unwrap_or(0),
                    arest: opt_i32(e.get(ctx, "arest")).unwrap_or(0),
                    bdefend: opt_i32(e.get(ctx, "bdefend")).unwrap_or(0),
                    injury: opt_i32(e.get(ctx, "injury")).unwrap_or(0),
                    effect: opt_i32(e.get(ctx, "effect")).unwrap_or(0),
                });
            }
        }
    }

    let mut bdys = Vec::new();
    if let Value::Table(bt) = f.get(ctx, "bdy") {
        let len = stable::border(bt);
        for i in 1..=len {
            if let Value::Table(e) = bt.get(ctx, i) {
                bdys.push(BdyDef {
                    kind: opt_i32(e.get(ctx, "kind")).unwrap_or(0),
                    x: opt_i32(e.get(ctx, "x")).unwrap_or(0),
                    y: opt_i32(e.get(ctx, "y")).unwrap_or(0),
                    w: opt_i32(e.get(ctx, "w")).unwrap_or(0),
                    h: opt_i32(e.get(ctx, "h")).unwrap_or(0),
                });
            }
        }
    }

    let opoint = match f.get(ctx, "opoint") {
        Value::Table(o) => Some(OpointDef {
            kind: opt_i32(o.get(ctx, "kind")).unwrap_or(1),
            x: opt_i32(o.get(ctx, "x")).unwrap_or(0),
            y: opt_i32(o.get(ctx, "y")).unwrap_or(0),
            action: opt_i32(o.get(ctx, "action")).unwrap_or(0),
            dvx: opt_i32(o.get(ctx, "dvx")).unwrap_or(0),
            dvy: opt_i32(o.get(ctx, "dvy")).unwrap_or(0),
            oid: opt_string(o.get(ctx, "oid")).unwrap_or_default(),
            facing: opt_i32(o.get(ctx, "facing")).unwrap_or(0),
        }),
        _ => None,
    };

    FrameDef {
        id: frame_id,
        name: opt_string(f.get(ctx, "name")).unwrap_or_default(),
        pic: opt_i32(f.get(ctx, "pic")).unwrap_or(0),
        state: opt_i32(f.get(ctx, "state")).unwrap_or(0),
        wait: opt_i32(f.get(ctx, "wait")).unwrap_or(0),
        next: opt_i32(f.get(ctx, "next")).unwrap_or(0),
        dvx: opt_i32(f.get(ctx, "dvx")).unwrap_or(0),
        dvy: opt_i32(f.get(ctx, "dvy")).unwrap_or(0),
        dvz: opt_i32(f.get(ctx, "dvz")).unwrap_or(0),
        mp: opt_i32(f.get(ctx, "mp")).unwrap_or(0),
        centerx: opt_i32(f.get(ctx, "centerx")).unwrap_or(0),
        centery: opt_i32(f.get(ctx, "centery")).unwrap_or(0),
        hit_a: opt_i32(f.get(ctx, "hit_a")).unwrap_or(0),
        hit_d: opt_i32(f.get(ctx, "hit_d")).unwrap_or(0),
        hit_j: opt_i32(f.get(ctx, "hit_j")).unwrap_or(0),
        hit_da: opt_i32(f.get(ctx, "hit_Da")).unwrap_or(0),
        hit_dj: opt_i32(f.get(ctx, "hit_Dj")).unwrap_or(0),
        hit_ua: opt_i32(f.get(ctx, "hit_Ua")).unwrap_or(0),
        hit_uj: opt_i32(f.get(ctx, "hit_Uj")).unwrap_or(0),
        hit_fa: opt_i32(f.get(ctx, "hit_Fa")).unwrap_or(0),
        hit_fj: opt_i32(f.get(ctx, "hit_Fj")).unwrap_or(0),
        hit_ja: opt_i32(f.get(ctx, "hit_Ja"))
            .or_else(|| opt_i32(f.get(ctx, "hit_ja")))
            .unwrap_or(0),
        sound: opt_string(f.get(ctx, "sound")).unwrap_or_default(),
        opoint,
        itrs,
        bdys,
    }
}

fn parse_spawn_spec<'gc>(
    ctx: Context<'gc>,
    tbl: Table<'gc>,
) -> Result<StageSpawnSpec, PiccoloError<'gc>> {
    let id = opt_string(tbl.get(ctx, "id")).ok_or_else(|| {
        PiccoloError::from_value(ctx.intern_static(b"spawn spec requires 'id'").into())
    })?;
    Ok(StageSpawnSpec {
        id,
        hp: opt_i32(tbl.get(ctx, "hp")),
        mp: opt_i32(tbl.get(ctx, "mp")),
        x: opt_f64(tbl.get(ctx, "x")).unwrap_or(0.0),
        y: opt_f64(tbl.get(ctx, "y")).unwrap_or(0.0),
        z: opt_f64(tbl.get(ctx, "z")).unwrap_or(380.0),
        act: opt_i32(tbl.get(ctx, "act")).unwrap_or(0),
        team: opt_i32(tbl.get(ctx, "team")).map(|v| v.max(0) as u32),
        times: opt_i32(tbl.get(ctx, "times")).unwrap_or(1).max(0) as u32,
        ratio: opt_f64(tbl.get(ctx, "ratio")).unwrap_or(0.0),
        boss: opt_bool(tbl.get(ctx, "boss")).unwrap_or(false),
        soldier: opt_bool(tbl.get(ctx, "soldier")).unwrap_or(false),
        reserve: opt_i32(tbl.get(ctx, "reserve")).unwrap_or(0),
        join: opt_i32(tbl.get(ctx, "join")),
        join_reserve: opt_i32(tbl.get(ctx, "join_reserve")).unwrap_or(0),
        tag: opt_string(tbl.get(ctx, "tag")),
    })
}

fn parse_sequence_steps<'gc>(
    ctx: Context<'gc>,
    steps_tbl: Table<'gc>,
) -> Result<CompiledSequence, PiccoloError<'gc>> {
    let mut steps = Vec::new();
    let len = stable::border(steps_tbl);
    for i in 1..=len {
        let Value::Table(item) = steps_tbl.get(ctx, i) else {
            return Err(PiccoloError::from_value(
                ctx.intern_static(b"lf2.stage.sequence expects an array of step tables")
                    .into(),
            ));
        };

        if let Value::Table(cam) = item.get(ctx, "lock_camera") {
            let min_x = opt_i32(cam.get(ctx, "min_x")).unwrap_or(0);
            let max_x = opt_i32(cam.get(ctx, "max_x")).unwrap_or(2400);
            let lock_input = opt_bool(item.get(ctx, "lock_input"));
            steps.push(StageSequenceStep::LockCamera {
                min_x,
                max_x,
                lock_input,
            });
        } else if matches!(item.get(ctx, "unlock_camera"), Value::Boolean(true)) {
            let unlock_input = opt_bool(item.get(ctx, "unlock_input"));
            steps.push(StageSequenceStep::UnlockCamera { unlock_input });
        } else if let Value::Table(sp) = item.get(ctx, "spawn") {
            steps.push(StageSequenceStep::Spawn(parse_spawn_spec(ctx, sp)?));
        } else if let Value::Table(dlg) = item.get(ctx, "dialogue") {
            steps.push(StageSequenceStep::Dialogue {
                speaker: opt_string(dlg.get(ctx, "speaker")).unwrap_or_default(),
                portrait: opt_string(dlg.get(ctx, "portrait")).unwrap_or_default(),
                text: opt_string(dlg.get(ctx, "text")).unwrap_or_default(),
                ticks: opt_i32(dlg.get(ctx, "ticks")).unwrap_or(60).max(0) as u32,
            });
        } else if let Some(wait_ticks) = opt_i32(item.get(ctx, "wait")) {
            steps.push(StageSequenceStep::Wait {
                ticks: wait_ticks.max(0) as u32,
            });
        } else if let Some(track) = opt_string(item.get(ctx, "music")) {
            let unlock_input = opt_bool(item.get(ctx, "unlock_input"));
            steps.push(StageSequenceStep::Music {
                track,
                unlock_input,
            });
        } else if let Value::Table(sh) = item.get(ctx, "camera_shake") {
            steps.push(StageSequenceStep::CameraShake {
                amplitude: opt_i32(sh.get(ctx, "amplitude")).unwrap_or(8),
                duration: opt_i32(sh.get(ctx, "duration")).unwrap_or(12).max(0) as u32,
            });
        } else if let Some(lock) = opt_bool(item.get(ctx, "lock_input")) {
            steps.push(StageSequenceStep::SetInputLock(lock));
        } else if let Some(unlock) = opt_bool(item.get(ctx, "unlock_input")) {
            steps.push(StageSequenceStep::SetInputLock(!unlock));
        } else {
            return Err(PiccoloError::from_value(
                ctx.intern_static(b"unknown step in lf2.stage.sequence")
                    .into(),
            ));
        }
    }
    Ok(CompiledSequence { steps })
}

type ParsedStageResult = (
    StageScriptDef,
    Option<StashedClosure>,
    HashMap<(usize, StageHookKind), StashedClosure>,
);

fn parse_single_phase_table<'gc>(
    ctx: Context<'gc>,
    phase_idx: usize,
    p: Table<'gc>,
    phase_hooks: &mut HashMap<(usize, StageHookKind), StashedClosure>,
) -> Result<StagePhaseDef, PiccoloError<'gc>> {
    let cutscene = match p.get(ctx, "cutscene") {
        Value::Table(ct) => {
            if let Value::Table(steps) = ct.get(ctx, "steps") {
                Some(parse_sequence_steps(ctx, steps)?)
            } else {
                Some(parse_sequence_steps(ctx, ct)?)
            }
        }
        _ => None,
    };
    let mut enemies = Vec::new();
    if let Value::Table(et) = p.get(ctx, "enemies") {
        let elen = stable::border(et);
        for j in 1..=elen {
            if let Value::Table(e) = et.get(ctx, j) {
                enemies.push(parse_spawn_spec(ctx, e)?);
            }
        }
    }
    let has_on_tick = if let Ok(cl) = Closure::from_value(ctx, p.get(ctx, "on_tick")) {
        phase_hooks.insert((phase_idx, StageHookKind::OnTick), ctx.stash(cl));
        true
    } else {
        false
    };
    let has_on_check_clear = if let Ok(cl) = Closure::from_value(ctx, p.get(ctx, "on_check_clear"))
    {
        phase_hooks.insert((phase_idx, StageHookKind::OnCheckClear), ctx.stash(cl));
        true
    } else {
        false
    };
    Ok(StagePhaseDef {
        index: phase_idx,
        bound: opt_i32(p.get(ctx, "bound")).unwrap_or(0),
        music: opt_string(p.get(ctx, "music")).unwrap_or_default(),
        when_clear_goto_phase: opt_i32(p.get(ctx, "when_clear_goto_phase")),
        cutscene,
        enemies,
        has_on_tick,
        has_on_check_clear,
    })
}

fn parse_stage_table<'gc>(
    ctx: Context<'gc>,
    tbl: Table<'gc>,
    from_legacy_ir: bool,
) -> Result<ParsedStageResult, PiccoloError<'gc>> {
    let (id, numeric_id) = parse_id_pair(tbl.get(ctx, "id")).ok_or_else(|| {
        PiccoloError::from_value(
            ctx.intern_static(b"register_stage requires string or non-negative integer 'id'")
                .into(),
        )
    })?;
    let name = opt_string(tbl.get(ctx, "name")).unwrap_or_else(|| id.clone());
    let background = opt_string(tbl.get(ctx, "background")).unwrap_or_default();
    let bgm = opt_string(tbl.get(ctx, "bgm")).unwrap_or_default();

    let stage_hook = Closure::from_value(ctx, tbl.get(ctx, "on_stage_tick"))
        .or_else(|_| Closure::from_value(ctx, tbl.get(ctx, "on_tick")))
        .ok()
        .map(|cl| ctx.stash(cl));

    let mut phases = Vec::new();
    let mut phase_hooks = HashMap::new();
    if let Value::Table(pt) = tbl.get(ctx, "phases") {
        let len = stable::border(pt);
        for i in 1..=len {
            let phase_idx = (i - 1) as usize;
            if let Value::Table(p) = pt.get(ctx, i) {
                phases.push(parse_single_phase_table(
                    ctx,
                    phase_idx,
                    p,
                    &mut phase_hooks,
                )?);
            }
        }
    }

    Ok((
        StageScriptDef {
            id,
            numeric_id,
            name,
            background,
            bgm,
            from_legacy_ir,
            phases,
            has_stage_on_tick: stage_hook.is_some(),
        },
        stage_hook,
        phase_hooks,
    ))
}

fn parse_hook_outcome<'gc>(ctx: Context<'gc>, val: Value<'gc>) -> HookOutcome {
    match val {
        Value::Nil => HookOutcome::None,
        Value::Boolean(b) => HookOutcome::Bool(b),
        Value::Integer(i) => HookOutcome::Int(i as i32),
        Value::Number(n) => HookOutcome::Int(n as i32),
        Value::Table(t) => {
            if !t.get(ctx, "combo").is_nil() || !t.get(ctx, "input").is_nil() {
                HookOutcome::AiDecision {
                    combo: opt_string(t.get(ctx, "combo")),
                    input_mask: opt_i32(t.get(ctx, "input")).map(|v| v as u8),
                }
            } else if !t.get(ctx, "injury").is_nil() || !t.get(ctx, "cancel").is_nil() {
                HookOutcome::HitOverride {
                    injury: opt_i32(t.get(ctx, "injury")),
                    cancel: opt_bool(t.get(ctx, "cancel")).unwrap_or(false),
                }
            } else {
                HookOutcome::None
            }
        }
        _ => HookOutcome::None,
    }
}
