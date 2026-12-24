//! `lf2-lua` — 100% pure-Rust sandboxed Lua 5.4 scripting engine (`piccolo 0.3.3`)
//! with rollback-safe POD blackboards ([`EntityVars`] `72 B`, [`StageVars`] `64 B`),
//! full character/item/projectile/stage/cutscene DSL, all 10 deterministic entity
//! hooks, and tick-boundary state-preserving hot reload.

#![forbid(unsafe_code)]

pub mod bridge;
pub mod dsl;
pub mod hot_reload;
pub mod sandbox;
mod stable;
pub mod vars;

pub use bridge::{
    ComboGateContext, EntitySnapshot, HitContext, HookArgs, HookOutcome, SimWorldBridge,
};
pub use dsl::{
    BdyDef, ComboDef, CompiledSequence, EntityHeadDef, EntityKind, EntityScriptDef, FrameDef,
    HookKind, ItrDef, OpointDef, ScriptRegistry, SpriteSheetDef, StageHookKind, StagePhaseDef,
    StageScriptDef, StageSequenceStep, StageSpawnSpec,
};
pub use hot_reload::{HotReloadManager, HotReloadReport, PendingScriptReload};
pub use sandbox::{LuaSandbox, SandboxConfig, SandboxError};
pub use vars::{
    EntityVars, StageVars, VarError, VarValue, ENTITY_VARS_CAPACITY, STAGE_FLAG_INPUT_LOCKED,
    STAGE_FLAG_SEQ_FINISHED, STAGE_VARS_CAPACITY,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Clone, Default)]
    struct MockWorld {
        tick: u32,
        stage_id: String,
        stage_phase: u32,
        stage_vars: StageVars,
        entities: BTreeMap<u16, EntitySnapshot>,
        next_spawn_slot: u16,
        camera_bounds: Option<(i32, i32)>,
        camera_shakes: Vec<(i32, u32)>,
        input_locked: bool,
        bgm: String,
        dialogues: Vec<(String, String, String, u32)>,
        sfx_log: Vec<(u16, String)>,
        effects: Vec<(String, f64, f64, f64)>,
    }

    impl MockWorld {
        fn new(stage_id: &str) -> Self {
            Self {
                tick: 1,
                stage_id: stage_id.to_owned(),
                stage_phase: 0,
                stage_vars: StageVars::new(),
                entities: BTreeMap::new(),
                next_spawn_slot: 30,
                camera_bounds: None,
                camera_shakes: Vec::new(),
                input_locked: false,
                bgm: "bgm/stage5.mp3".to_owned(),
                dialogues: Vec::new(),
                sfx_log: Vec::new(),
                effects: Vec::new(),
            }
        }

        fn insert_entity(&mut self, snap: EntitySnapshot) {
            self.entities.insert(snap.slot, snap);
        }
    }

    impl SimWorldBridge for MockWorld {
        fn tick(&self) -> u32 {
            self.tick
        }
        fn stage_id(&self) -> &str {
            &self.stage_id
        }
        fn stage_phase(&self) -> u32 {
            self.stage_phase
        }
        fn deterministic_rng(&mut self, tag: u32, range: u32) -> u32 {
            if range <= 1 {
                return 0;
            }
            (self.tick.wrapping_mul(31).wrapping_add(tag)) % range
        }
        fn entity_get(&self, slot: u16) -> Option<EntitySnapshot> {
            self.entities.get(&slot).cloned()
        }
        fn entity_set_pos(&mut self, slot: u16, x: f64, y: f64, z: f64) {
            if let Some(e) = self.entities.get_mut(&slot) {
                e.x = x;
                e.y = y;
                e.z = z;
            }
        }
        fn entity_set_vel(&mut self, slot: u16, vx: f64, vy: f64, vz: f64) {
            if let Some(e) = self.entities.get_mut(&slot) {
                e.vx = vx;
                e.vy = vy;
                e.vz = vz;
            }
        }
        fn entity_set_facing(&mut self, slot: u16, facing: u8) {
            if let Some(e) = self.entities.get_mut(&slot) {
                e.facing = facing;
            }
        }
        fn entity_set_hp(&mut self, slot: u16, hp: i32) {
            if let Some(e) = self.entities.get_mut(&slot) {
                e.hp = hp;
            }
        }
        fn entity_set_mp(&mut self, slot: u16, mp: i32) {
            if let Some(e) = self.entities.get_mut(&slot) {
                e.mp = mp;
            }
        }
        fn entity_set_frame(&mut self, slot: u16, frame: u32) {
            if let Some(e) = self.entities.get_mut(&slot) {
                e.frame = frame;
            }
        }
        fn entity_vars(&self, slot: u16) -> Option<EntityVars> {
            self.entities.get(&slot).map(|e| e.vars)
        }
        fn entity_vars_mut(&mut self, slot: u16) -> Option<&mut EntityVars> {
            self.entities.get_mut(&slot).map(|e| &mut e.vars)
        }
        fn stage_vars(&self) -> &StageVars {
            &self.stage_vars
        }
        fn stage_vars_mut(&mut self) -> &mut StageVars {
            &mut self.stage_vars
        }
        fn find_tagged(&self, tag: &str) -> Option<u16> {
            self.entities
                .values()
                .find(|e| e.tag.as_deref() == Some(tag))
                .map(|e| e.slot)
        }
        fn find_nearest_enemy(&self, from_slot: u16, max_dist: f64) -> Option<u16> {
            let me = self.entities.get(&from_slot)?;
            let mut best: Option<(u16, f64)> = None;
            for e in self.entities.values() {
                if e.slot != from_slot && e.team != 0 && e.team != me.team && e.hp > 0 {
                    let d = (e.x - me.x).abs();
                    if d <= max_dist && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((e.slot, d));
                    }
                }
            }
            best.map(|(s, _)| s)
        }
        fn spawn_entity(&mut self, spec: &StageSpawnSpec) -> Option<u16> {
            let slot = self.next_spawn_slot;
            self.next_spawn_slot += 1;
            let hp = spec.hp.unwrap_or(500);
            self.entities.insert(
                slot,
                EntitySnapshot {
                    slot,
                    entity_id: spec.id.clone(),
                    tag: spec.tag.clone(),
                    team: spec.team.unwrap_or(5),
                    x: spec.x,
                    y: spec.y,
                    z: spec.z,
                    hp,
                    max_hp: hp,
                    mp: spec.mp.unwrap_or(500),
                    ..EntitySnapshot::default()
                },
            );
            Some(slot)
        }
        fn spawn_projectile(
            &mut self,
            owner_slot: u16,
            projectile_id: &str,
            x: f64,
            y: f64,
            z: f64,
            vx: f64,
            vz: f64,
        ) -> Option<u16> {
            let team = self.entities.get(&owner_slot).map_or(1, |e| e.team);
            let slot = self.next_spawn_slot;
            self.next_spawn_slot += 1;
            self.entities.insert(
                slot,
                EntitySnapshot {
                    slot,
                    entity_id: projectile_id.to_owned(),
                    team,
                    owner: owner_slot as i32,
                    x,
                    y,
                    z,
                    vx,
                    vz,
                    hp: 1,
                    max_hp: 1,
                    ..EntitySnapshot::default()
                },
            );
            Some(slot)
        }
        fn spawn_effect(&mut self, name: &str, x: f64, y: f64, z: f64) {
            self.effects.push((name.to_owned(), x, y, z));
        }
        fn play_sfx(&mut self, slot: u16, sfx_path: &str) {
            self.sfx_log.push((slot, sfx_path.to_owned()));
        }
        fn play_bgm(&mut self, bgm_path: &str) {
            self.bgm = bgm_path.to_owned();
        }
        fn camera_lock(&mut self, min_x: i32, max_x: i32) {
            self.camera_bounds = Some((min_x, max_x));
        }
        fn camera_unlock(&mut self) {
            self.camera_bounds = None;
        }
        fn camera_shake(&mut self, amplitude: i32, duration: u32) {
            self.camera_shakes.push((amplitude, duration));
        }
        fn set_input_locked(&mut self, locked: bool) {
            self.input_locked = locked;
        }
        fn show_dialogue(&mut self, speaker: &str, portrait: &str, text: &str, ticks: u32) {
            self.dialogues.push((
                speaker.to_owned(),
                portrait.to_owned(),
                text.to_owned(),
                ticks,
            ));
        }
        fn advance_stage_phase(&mut self) {
            self.stage_phase += 1;
        }
    }

    const SHADOW_BLADE_LUA: &str = r#"
return lf2.register_character({
  id = "mod:shadow_blade",
  name = "Shadow Blade",
  version = 1,
  traits = { "wall_bounce", "run_attack_cancel" },
  head = { walking_speed = 5.2, running_speed = 9.5, heavy_walking_speed = 3.5 },
  sheets = { { file = "sprites/shadow_0.zst", w = 79, h = 79, row = 10, col = 7 } },
  combos = { { seq = "D>A", mp = 75, frame = 240, name = "Shadow Kunai" }, { seq = "D^J", mp = 120, frame = 260, name = "Blink" } },
  frames = {
    [0]   = { pic = 0,  state = 0, wait = 5, next = 1, bdy = { { x = 21, y = 18, w = 38, h = 60 } } },
    [240] = { pic = 40, state = 3, wait = 3, next = 241, itr = { { kind = 0, x = 35, y = 20, w = 55, h = 40, injury = 45, fall = 70, dvx = 8 } } },
    [260] = { pic = 60, state = 3000, wait = 4, next = 261, mp = 100 },
    [261] = { pic = 61, state = 3000, wait = 6, next = 999, itr = { { kind = 0, x = 35, y = 20, w = 44, h = 56, injury = 35, fall = 70, dvx = 6 } } },
  },
  hooks = {
    on_asset_patch = function(ctx, self)
      self.vars.patched = true
    end,
    on_spawn = function(ctx, self)
      self.vars.spawned_tick = ctx.tick
    end,
    on_frame_enter = function(ctx, self, frame_id)
      if frame_id == 260 then
        local target = ctx.find_nearest_enemy(self, 420)
        if target then
          local offset = (target.facing == 0) and -48 or 48
          self.x = target.x + offset
          self.z = target.z
          self.facing = (target.x >= self.x) and 0 or 1
          self.vars.blink_count = (self.vars.blink_count or 0) + 1
          self.vars.blink_strike = 2
          ctx.spawn_projectile("mod:shadow_kunai", { owner = self.slot, x = self.x + self.facing_dir * 36, y = self.y - 28, z = self.z, vx = 14.0, vz = 0.0 })
          ctx.play_sfx(self.slot, "data/065.wav")
        end
      end
    end,
    on_tick = function(ctx, self)
      if (self.vars.blink_strike or 0) > 0 then
        self.vars.blink_strike = self.vars.blink_strike - 1
        self:set_vel(self.facing_dir * 16.0, self.vy, 0.0)
      end
    end,
    on_combo_gate = function(ctx, self, gate)
      return self.mp >= gate.mp_cost
    end,
    on_hit_outgoing = function(ctx, self, target, itr)
      local stacks = (self.vars.mark_stacks or 0) + 1
      if stacks >= 3 then
        self.vars.mark_stacks = 0
        target.hp = math.max(0, target.hp - 40)
        ctx.spawn_effect("shadow_burst", target.x, target.y - 40, target.z)
        return { injury = itr.injury + 20, cancel = false }
      else
        self.vars.mark_stacks = stacks
      end
    end,
    on_hit_incoming = function(ctx, self, attacker, itr)
      if self.vars.shield == true then
        return { injury = itr.injury // 2, cancel = false }
      end
    end,
    on_state_exit = function(ctx, self, old_state, new_state)
      self.vars.last_exit_state = old_state
    end,
    on_weapon_break = function(ctx, self, holder)
      self.vars.weapon_broke = true
      return true
    end,
    on_ai_decide = function(ctx, self)
      local enemy = ctx.find_nearest_enemy(self, 600)
      if enemy and self.mp >= 120 then
        return { combo = "D^J", input = 0x18 }
      end
      return nil
    end,
  },
})
"#;

    const ITEM_AND_PROJ_LUA: &str = r#"
local kunai = lf2.register_projectile({
  id = "mod:shadow_kunai",
  name = "Shadow Kunai",
  traits = { "homing_3d" },
  frames = { [0] = { pic = 0, state = 3000, wait = 2, next = 0 } },
  hooks = {
    on_tick = function(ctx, self)
      self.vars.age = (self.vars.age or 0) + 1
      local target = ctx.find_nearest_enemy(self, 360)
      if target then
        local dz = target.z - self.z
        if dz > 4 then self.vz = 2.0 elseif dz < -4 then self.vz = -2.0 else self.vz = 0.0 end
      end
    end,
  },
})

local elixir = lf2.register_item({
  id = "mod:thunder_elixir",
  name = "Thunder Elixir",
  kind = "drink",
  weapon_hp = 100,
  frames = { [0] = { pic = 0, state = 1004, wait = 10, next = 0 } },
  hooks = {
    on_use = function(ctx, item, holder)
      holder.hp = math.min(holder.max_hp, holder.hp + 150)
      holder.mp = math.min(500, holder.mp + 200)
      holder.vars.thunder_ticks = 180
      ctx.spawn_projectile("mod:shadow_kunai", holder, holder.x + 20, holder.y - 35, holder.z, 12, 0)
      ctx.play_sfx(holder.slot, "data/057.wav")
      return true
    end,
  },
})

return { kunai = kunai, elixir = elixir }
"#;

    const STAGE_CUTSCENE_LUA: &str = r#"
return lf2.register_stage({
  id = 60,
  name = "5-8 Shadow Sanctum",
  background = "bg/sys/ft/bg.dat",
  bgm = "bgm/stage5.mp3",
  phases = {
    {
      bound = 950,
      music = "bgm/stage5.mp3",
      cutscene = lf2.stage.sequence({
        { lock_camera = { min_x = 0, max_x = 950 }, lock_input = true },
        { spawn = { id = "mod:shadow_blade", x = 760, y = 0, hp = 1200, boss = true, tag = "boss" } },
        { dialogue = { speaker = "Shadow Blade", portrait = "shadow_f", text = "Face the Void!", ticks = 3 } },
        { wait = 3 },
        { music = "bgm/boss2.mp3", unlock_input = true },
      }),
      on_tick = function(ctx, stage)
        local boss = ctx.find_tagged("boss")
        if not boss or boss.hp <= 0 then return end
        if not stage.vars.enraged and boss.hp < (boss.max_hp // 2) then
          stage.vars.enraged = true
          stage.vars.enrage_tick = ctx.tick
          ctx.camera.lock(150, 950)
          ctx.camera.shake(12, 18)
          ctx.bgm.play("bgm/boss1.mp3")
          boss.vars.enraged = true
          boss.mp = 500
        end
      end,
      on_check_clear = function(ctx, stage)
        local boss = ctx.find_tagged("boss")
        return stage.vars.enraged == true and (boss == nil or boss.hp <= 0)
      end,
    },
  },
})
"#;

    #[test]
    fn pod_vars_sizes_and_rollback_determinism() {
        assert_eq!(core::mem::size_of::<EntityVars>(), 72);
        assert_eq!(core::mem::size_of::<StageVars>(), 64);

        let mut ev = EntityVars::new();
        ev.set("count", VarValue::Int(42)).unwrap();
        ev.set("speed", VarValue::Float(12.5)).unwrap();
        ev.set("enraged", VarValue::Bool(true)).unwrap();
        assert_eq!(ev.get_int("count"), Some(42));
        assert_eq!(ev.get_float("speed"), Some(12.5));
        assert_eq!(ev.get_bool("enraged"), Some(true));
        let copy_ev = ev; // Copy POD!
        ev.remove("count");
        assert_eq!(ev.get("count"), None);
        assert_eq!(copy_ev.get_int("count"), Some(42));

        let mut sv = StageVars::new();
        sv.set("_seq_pc", VarValue::Int(3)).unwrap();
        sv.set("_seq_wait", VarValue::Int(15)).unwrap();
        sv.set("enraged", VarValue::Bool(true)).unwrap();
        assert_eq!(sv.seq_pc, 3);
        assert_eq!(sv.seq_wait, 15);
        assert_eq!(sv.get_int("_seq_pc"), Some(3));
        assert_eq!(sv.get_bool("enraged"), Some(true));
    }

    #[test]
    fn custom_character_item_projectile_and_all_10_hooks() {
        let mut sb = LuaSandbox::default();
        sb.load_script("shadow_blade.lua", SHADOW_BLADE_LUA)
            .unwrap();
        sb.load_script("items.lua", ITEM_AND_PROJ_LUA).unwrap();

        let char_def = sb.registry().get_entity("mod:shadow_blade").unwrap();
        assert_eq!(char_def.kind, EntityKind::Character);
        assert_eq!(char_def.combos.len(), 2);
        assert_eq!(char_def.frames.len(), 4);
        assert_eq!(char_def.installed_hooks.len(), 10);

        let mut world = MockWorld::new("60");
        world.insert_entity(EntitySnapshot {
            slot: 1,
            entity_id: "davis".into(),
            team: 1,
            x: 200.0,
            z: 400.0,
            hp: 500,
            max_hp: 500,
            mp: 200,
            facing: 0,
            ..EntitySnapshot::default()
        });
        world.insert_entity(EntitySnapshot {
            slot: 20,
            entity_id: "mod:shadow_blade".into(),
            team: 5,
            x: 500.0,
            z: 410.0,
            hp: 1200,
            max_hp: 1200,
            mp: 300,
            facing: 1,
            ..EntitySnapshot::default()
        });
        world.insert_entity(EntitySnapshot {
            slot: 25,
            entity_id: "mod:thunder_elixir".into(),
            team: 0,
            x: 210.0,
            z: 400.0,
            ..EntitySnapshot::default()
        });

        // 1. on_asset_patch + 2. on_spawn
        sb.call_entity_hook(
            "mod:shadow_blade",
            HookKind::OnAssetPatch,
            20,
            HookArgs::AssetPatch,
            &mut world,
        )
        .unwrap();
        sb.call_entity_hook(
            "mod:shadow_blade",
            HookKind::OnSpawn,
            20,
            HookArgs::Spawn,
            &mut world,
        )
        .unwrap();
        assert_eq!(
            world.entity_vars(20).unwrap().get_bool("patched"),
            Some(true)
        );
        assert_eq!(
            world.entity_vars(20).unwrap().get_int("spawned_tick"),
            Some(1)
        );

        // 3. on_frame_enter (teleport behind slot 1, spawn projectile, play sfx)
        sb.call_entity_hook(
            "mod:shadow_blade",
            HookKind::OnFrameEnter,
            20,
            HookArgs::FrameEnter { frame_id: 260 },
            &mut world,
        )
        .unwrap();
        let boss = world.entity_get(20).unwrap();
        assert_eq!(boss.x, 152.0);
        assert_eq!(boss.z, 400.0);
        assert_eq!(boss.facing, 0);
        assert_eq!(boss.vars.get_int("blink_count"), Some(1));
        assert_eq!(world.sfx_log.len(), 1);
        assert_eq!(
            world.entities.get(&30).unwrap().entity_id,
            "mod:shadow_kunai"
        );

        // 4. on_tick (velocity burst via self:set_vel)
        sb.call_entity_hook(
            "mod:shadow_blade",
            HookKind::OnTick,
            20,
            HookArgs::Tick,
            &mut world,
        )
        .unwrap();
        assert_eq!(world.entity_get(20).unwrap().vx, 16.0);
        assert_eq!(
            world.entity_vars(20).unwrap().get_int("blink_strike"),
            Some(1)
        );

        // 5. on_combo_gate
        let gate_ok = sb
            .call_entity_hook(
                "mod:shadow_blade",
                HookKind::OnComboGate,
                20,
                HookArgs::ComboGate(ComboGateContext {
                    seq: "D^J".into(),
                    target_frame: 260,
                    mp_cost: 120,
                }),
                &mut world,
            )
            .unwrap();
        assert_eq!(gate_ok, HookOutcome::Bool(true));

        // 6. on_hit_outgoing (3rd hit procs -40 bonus damage + effect + injury override)
        let hit = HitContext {
            attacker_slot: 20,
            target_slot: 1,
            itr_kind: 0,
            injury: 35,
            fall: 70,
            bdefend: 30,
        };
        sb.call_entity_hook(
            "mod:shadow_blade",
            HookKind::OnHitOutgoing,
            20,
            HookArgs::HitOutgoing(hit),
            &mut world,
        )
        .unwrap();
        sb.call_entity_hook(
            "mod:shadow_blade",
            HookKind::OnHitOutgoing,
            20,
            HookArgs::HitOutgoing(hit),
            &mut world,
        )
        .unwrap();
        let out3 = sb
            .call_entity_hook(
                "mod:shadow_blade",
                HookKind::OnHitOutgoing,
                20,
                HookArgs::HitOutgoing(hit),
                &mut world,
            )
            .unwrap();
        assert_eq!(
            out3,
            HookOutcome::HitOverride {
                injury: Some(55),
                cancel: false
            }
        );
        assert_eq!(world.entity_get(1).unwrap().hp, 460);
        assert_eq!(world.effects.len(), 1);

        // 7. on_hit_incoming
        world
            .entity_vars_mut(20)
            .unwrap()
            .set("shield", VarValue::Bool(true))
            .unwrap();
        let inc = sb
            .call_entity_hook(
                "mod:shadow_blade",
                HookKind::OnHitIncoming,
                20,
                HookArgs::HitIncoming(HitContext {
                    attacker_slot: 1,
                    target_slot: 20,
                    injury: 40,
                    ..HitContext::default()
                }),
                &mut world,
            )
            .unwrap();
        assert_eq!(
            inc,
            HookOutcome::HitOverride {
                injury: Some(20),
                cancel: false
            }
        );

        // 8. on_state_exit
        sb.call_entity_hook(
            "mod:shadow_blade",
            HookKind::OnStateExit,
            20,
            HookArgs::StateExit {
                old_state: 3000,
                new_state: 0,
            },
            &mut world,
        )
        .unwrap();
        assert_eq!(
            world.entity_vars(20).unwrap().get_int("last_exit_state"),
            Some(3000)
        );

        // 9. on_weapon_break (character + item drink alias on_use)
        let wb = sb
            .call_entity_hook(
                "mod:shadow_blade",
                HookKind::OnWeaponBreak,
                20,
                HookArgs::WeaponBreak {
                    holder_slot: Some(1),
                },
                &mut world,
            )
            .unwrap();
        assert_eq!(wb, HookOutcome::Bool(true));

        let consumed = sb
            .call_entity_hook(
                "mod:thunder_elixir",
                HookKind::OnWeaponBreak,
                25,
                HookArgs::WeaponBreak {
                    holder_slot: Some(1),
                },
                &mut world,
            )
            .unwrap();
        assert_eq!(consumed, HookOutcome::Bool(true));
        assert_eq!(world.entity_get(1).unwrap().hp, 500);
        assert_eq!(
            world.entity_vars(1).unwrap().get_int("thunder_ticks"),
            Some(180)
        );

        // 10. on_ai_decide
        let ai = sb
            .call_entity_hook(
                "mod:shadow_blade",
                HookKind::OnAiDecide,
                20,
                HookArgs::AiDecide,
                &mut world,
            )
            .unwrap();
        assert_eq!(
            ai,
            HookOutcome::AiDecision {
                combo: Some("D^J".into()),
                input_mask: Some(0x18),
            }
        );

        // Homing projectile tick
        world.entities.get_mut(&30).unwrap().z = 380.0;
        sb.call_entity_hook(
            "mod:shadow_kunai",
            HookKind::OnTick,
            30,
            HookArgs::Tick,
            &mut world,
        )
        .unwrap();
        assert_eq!(world.entity_get(30).unwrap().vz, 2.0);
        assert_eq!(world.entity_vars(30).unwrap().get_int("age"), Some(1));
    }

    #[test]
    fn stage_cutscene_sequence_and_legacy_ir_rollback_determinism() {
        let mut sb = LuaSandbox::default();
        sb.load_script("stage_boss.lua", STAGE_CUTSCENE_LUA)
            .unwrap();
        sb.load_script(
            "legacy_stage.lua",
            r#"
            return lf2.stage.from_legacy_ir({
              id = 10,
              name = "1-1 Legacy",
              phases = { { bound = 800, enemies = { { id = 30, hp = 150, x = 600, times = 3 } } } }
            })
            "#,
        )
        .unwrap();
        assert!(sb.registry().get_stage("10").unwrap().from_legacy_ir);

        let mut world = MockWorld::new("60");
        // Tick 1: runs lock_camera + spawn boss + dialogue + enters wait(3)
        sb.call_stage_phase_hook("60", 0, StageHookKind::OnTick, &mut world)
            .unwrap();
        assert_eq!(world.camera_bounds, Some((0, 950)));
        assert!(world.input_locked);
        assert!(world.find_tagged("boss").is_some());
        assert_eq!(world.dialogues.len(), 1);
        assert_eq!(world.stage_vars.seq_pc, 3);
        assert_eq!(world.stage_vars.seq_wait, 3);
        assert!(!world.stage_vars.is_sequence_finished());

        // Snapshot entire Rust world BEFORE ticks 2..5 (Lua VM untouched!)
        let snap = world.clone();
        for _ in 0..4 {
            world.tick += 1;
            sb.call_stage_phase_hook("60", 0, StageHookKind::OnTick, &mut world)
                .unwrap();
        }
        assert!(world.stage_vars.is_sequence_finished());
        assert!(!world.input_locked);
        assert_eq!(world.bgm, "bgm/boss2.mp3");
        let hash1 = world.stage_vars.state_hash64();

        // Rollback ONLY Rust WorldState -> re-run ticks 2..5 -> exact same hash!
        world = snap;
        for _ in 0..4 {
            world.tick += 1;
            sb.call_stage_phase_hook("60", 0, StageHookKind::OnTick, &mut world)
                .unwrap();
        }
        assert_eq!(world.stage_vars.state_hash64(), hash1);

        // Drop boss HP below 50% -> Phase II enrage + check_clear
        let boss_slot = world.find_tagged("boss").unwrap();
        world.entity_set_hp(boss_slot, 550);
        world.tick += 1;
        sb.call_stage_phase_hook("60", 0, StageHookKind::OnTick, &mut world)
            .unwrap();
        assert_eq!(world.stage_vars.get_bool("enraged"), Some(true));
        assert_eq!(world.bgm, "bgm/boss1.mp3");
        assert_eq!(
            sb.call_stage_phase_hook("60", 0, StageHookKind::OnCheckClear, &mut world)
                .unwrap(),
            HookOutcome::Bool(false)
        );
        world.entity_set_hp(boss_slot, 0);
        assert_eq!(
            sb.call_stage_phase_hook("60", 0, StageHookKind::OnCheckClear, &mut world)
                .unwrap(),
            HookOutcome::Bool(true)
        );
    }

    #[test]
    fn hot_reload_preserves_live_state_and_rolls_back_bad_scripts() {
        let mut sb = LuaSandbox::default();
        sb.load_script("shadow_v1.lua", SHADOW_BLADE_LUA).unwrap();

        let mut world = MockWorld::new("60");
        world.insert_entity(EntitySnapshot {
            slot: 20,
            entity_id: "mod:shadow_blade".into(),
            team: 5,
            x: 333.5,
            y: -12.0,
            z: 405.0,
            hp: 880,
            max_hp: 1200,
            mp: 240,
            frame: 261,
            ..EntitySnapshot::default()
        });
        world
            .entity_vars_mut(20)
            .unwrap()
            .set("blink_count", VarValue::Int(7))
            .unwrap();
        world
            .stage_vars_mut()
            .set("enraged", VarValue::Bool(true))
            .unwrap();

        let mut hot = HotReloadManager::new();
        // Queue a broken script AND a valid v2 script where frame 261 is removed and injury bumped!
        hot.queue_reload("broken.lua", "evil_global = 123");
        let v2_src = SHADOW_BLADE_LUA
            .replace("version = 1", "version = 2")
            .replace("injury = 45", "injury = 90")
            .replace(
                "[261] = { pic = 61, state = 3000, wait = 6, next = 999, itr = { { kind = 0, x = 35, y = 20, w = 44, h = 56, injury = 35, fall = 70, dvx = 6 } } },",
                "",
            );
        hot.queue_reload("shadow_v2.lua", v2_src);

        let report = hot.apply_at_tick_boundary(&mut sb, &mut world, &[20]);
        assert_eq!(report.failed.len(), 1);
        assert!(matches!(
            report.failed[0].1,
            SandboxError::RollbackSafetyViolation(_)
        ));
        assert_eq!(report.reloaded_ids, vec!["mod:shadow_blade".to_owned()]);
        assert_eq!(report.reset_frame_slots, vec![20]);
        assert_eq!(hot.generation(), 1);

        // Verify new definition is active while live EntityVars, StageVars, pos, HP, MP are preserved!
        let def = sb.registry().get_entity("mod:shadow_blade").unwrap();
        assert_eq!(def.version, 2);
        assert_eq!(def.frames.get(&240).unwrap().itrs[0].injury, 90);
        let live = world.entity_get(20).unwrap();
        assert_eq!(live.x, 333.5);
        assert_eq!(live.y, -12.0);
        assert_eq!(live.hp, 880);
        assert_eq!(live.mp, 240);
        assert_eq!(live.frame, 0); // Removed frame 261 safely clamped to 0!
        assert_eq!(live.vars.get_int("blink_count"), Some(7));
        assert_eq!(world.stage_vars.get_bool("enraged"), Some(true));
    }

    #[test]
    fn sandbox_security_fuel_memory_proxy_and_string_rep_guards() {
        let mut sb = LuaSandbox::default();

        // 1. Unsafe globals stripped + safe helpers present + getmetatable locked
        let globals_ok = sb
            .eval_sandboxed(
                "check_globals.lua",
                r#"
                return io == nil and os == nil and debug == nil and package == nil
                   and require == nil and dofile == nil and loadfile == nil and load == nil
                   and rawset == nil and setmetatable == nil and collectgarbage == nil
                   and math.random == nil and math.randomseed == nil
                   and string.rep("ab", 3, "-") == "ab-ab-ab"
                   and tonumber("42") == 42
                   and getmetatable(_ENV) == "locked"
                   and getmetatable(lf2) == "locked"
                "#,
            )
            .unwrap();
        assert_eq!(globals_ok, HookOutcome::Bool(true));

        // 2. Empty-proxy overwrite rejection on NEW globals, EXISTING globals, and EXISTING lf2 keys!
        for (label, attack) in [
            ("new_global", "evil_global = 1"),
            ("overwrite_existing_global_lf2", "lf2 = 123"),
            ("overwrite_existing_global_math", "math = nil"),
            (
                "overwrite_existing_lf2_key",
                "lf2.register_character = function() end",
            ),
            ("new_lf2_key", "lf2.backdoor = true"),
            ("overwrite_lf2_stage_key", "lf2.stage.sequence = nil"),
            ("overwrite_math_min", "math.min = function() return 0 end"),
            ("overwrite_string_rep", "string.rep = nil"),
        ] {
            let res = sb.eval_sandboxed(label, attack);
            assert!(
                matches!(res, Err(SandboxError::RollbackSafetyViolation(_))),
                "attack `{label}` ({attack}) MUST fail with RollbackSafetyViolation, got {res:?}"
            );
        }

        // 3. Bounded string.rep cap rejects allocation bombs immediately
        let rep_bomb = sb.eval_sandboxed("rep_bomb.lua", r#"return string.rep("A", 1000000)"#);
        assert!(matches!(rep_bomb, Err(SandboxError::Runtime(_))));

        // 4. Infinite loop fuel abort (`while true do end` ~10,000 fuel)
        let loop_res = sb.eval_sandboxed("inf_loop.lua", "while true do end");
        assert!(
            matches!(loop_res, Err(SandboxError::FuelExhausted { fuel_used }) if (10_000..=10_512).contains(&fuel_used)),
            "expected FuelExhausted near 10,000 fuel, got {loop_res:?}"
        );

        // 5. 512 KiB memory bomb abort (gc_collect called before aborting)
        let mut mem_sb = LuaSandbox::new(SandboxConfig {
            max_hook_fuel: 500_000,
            ..SandboxConfig::default()
        });
        let mem_bomb = r#"
            local chunk = string.rep("0123456789abcdef", 256)
            local t = {}
            while true do
                t[#t + 1] = chunk .. tostring(#t)
            end
        "#;
        let mem_res = mem_sb.eval_sandboxed("mem_bomb.lua", mem_bomb);
        assert!(
            matches!(mem_res, Err(SandboxError::MemoryLimitExceeded { mem_bytes }) if mem_bytes > 512 * 1024),
            "expected MemoryLimitExceeded > 512 KiB, got {mem_res:?}"
        );
    }

    #[test]
    fn utf8_bom_prefixed_lua_scripts_load_and_hot_reload_cleanly() {
        let mut sb = LuaSandbox::default();
        let bom_v1 = "\u{feff}lf2.register_character({\n  id = \"win_bom_hero\",\n  name = \"BOM Hero v1\",\n  frames = { [0] = { pic = 0, state = 0, wait = 5, next = 0 } },\n  hooks = { on_tick = function(ctx, self) self.vars.v = 1 end },\n})\n";
        let ids = sb
            .load_script("win_bom_hero.lua", bom_v1)
            .expect("UTF-8 BOM script must load cleanly");
        assert_eq!(ids, vec!["win_bom_hero".to_owned()]);
        assert_eq!(
            sb.registry().get_entity("win_bom_hero").unwrap().name,
            "BOM Hero v1"
        );

        assert_eq!(
            sb.eval_sandboxed("bom_eval.lua", "\u{feff}return 42")
                .unwrap(),
            HookOutcome::Int(42)
        );

        let mut world = MockWorld::new("0");
        world.insert_entity(EntitySnapshot {
            slot: 0,
            entity_id: "win_bom_hero".into(),
            team: 1,
            x: 200.0,
            z: 380.0,
            ..EntitySnapshot::default()
        });
        sb.call_entity_hook(
            "win_bom_hero",
            HookKind::OnTick,
            0,
            HookArgs::Tick,
            &mut world,
        )
        .unwrap();
        assert_eq!(world.entity_vars(0).unwrap().get_int("v"), Some(1));

        let mut hrm = HotReloadManager::new();
        let bom_v2 = "\u{feff}lf2.register_character({\n  id = \"win_bom_hero\",\n  name = \"BOM Hero v2\",\n  frames = { [0] = { pic = 0, state = 0, wait = 5, next = 0 } },\n  hooks = { on_tick = function(ctx, self) self.vars.v = (self.vars.v or 0) + 10 end },\n})\n";
        hrm.queue_reload("win_bom_hero.lua", bom_v2);
        let report = hrm.apply_at_tick_boundary(&mut sb, &mut world, &[0]);
        assert!(report.failed.is_empty());
        assert_eq!(report.reloaded_ids, vec!["win_bom_hero".to_owned()]);
        assert_eq!(
            sb.registry().get_entity("win_bom_hero").unwrap().name,
            "BOM Hero v2"
        );
        sb.call_entity_hook(
            "win_bom_hero",
            HookKind::OnTick,
            0,
            HookArgs::Tick,
            &mut world,
        )
        .unwrap();
        assert_eq!(world.entity_vars(0).unwrap().get_int("v"), Some(11));
    }
}
