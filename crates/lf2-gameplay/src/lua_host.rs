//! Zero-`unsafe`, rollback-safe [`SimWorldBridge`] implementation connecting
//! [`WorldState`] + [`AssetDb`] to [`lf2_lua::LuaSandbox`].

use crate::events::{AudioEvent, HitSpark, InputState};
use crate::world::{LuaDialogueBanner, WorldEvent, WorldState};
use lf2_core::{GameMode, ObjSlot, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS, TYPE_CHARACTER};
use lf2_data::AssetDb;
use lf2_lua::{
    EntitySnapshot, EntityVars, HitContext, HookArgs, HookKind, HookOutcome, LuaSandbox,
    SimWorldBridge, StageHookKind, StageSpawnSpec, StageVars,
};

/// Synchronous bridge exposing live [`WorldState`] slots, POD `EntityVars`/`StageVars`,
/// deterministic PRNG, spawning, SFX/BGM, and camera/dialogue commands to `lf2-lua`.
pub struct WorldLuaBridge<'a> {
    pub world: &'a mut WorldState,
    pub db: &'a AssetDb,
    stage_id_cached: String,
}

impl<'a> WorldLuaBridge<'a> {
    pub fn new(world: &'a mut WorldState, db: &'a AssetDb) -> Self {
        let stage_id_cached = db
            .lua_stage_id_for_stage(world.stage_runtime.current_stage_id)
            .map(str::to_owned)
            .unwrap_or_else(|| world.stage_runtime.current_stage_id.to_string());
        Self {
            world,
            db,
            stage_id_cached,
        }
    }

    fn resolve_file_by_str(&self, id: &str) -> Option<(lf2_core::FileIdx, &lf2_data::FileDef)> {
        let nid = self.db.resolve_entity_numeric_id(id)?;
        self.db.file_by_id(nid)
    }
}

impl SimWorldBridge for WorldLuaBridge<'_> {
    fn tick(&self) -> u32 {
        self.world.tick_count as u32
    }

    fn stage_id(&self) -> &str {
        &self.stage_id_cached
    }

    fn stage_phase(&self) -> u32 {
        self.world.stage_runtime.current_phase
    }

    fn deterministic_rng(&mut self, tag: u32, range: u32) -> u32 {
        self.world.rng.next(tag, range.max(1) as i32).max(0) as u32
    }

    fn entity_get(&self, slot: u16) -> Option<EntitySnapshot> {
        let obj = self.world.pool.get(ObjSlot(slot))?;
        let file = self.db.file(obj.file_idx);
        let numeric_id = file.map(|f| f.id).unwrap_or(0);
        let entity_id = self
            .db
            .lua_entity_id_for_file(obj.file_idx)
            .map(str::to_owned)
            .unwrap_or_else(|| numeric_id.to_string());
        let state = file
            .and_then(|f| f.frames.get(obj.frame_id1 as usize))
            .map(|fr| fr.state as i32)
            .unwrap_or(0);
        Some(EntitySnapshot {
            slot,
            entity_id,
            numeric_id,
            tag: obj.tag_str().map(str::to_owned),
            team: obj.team,
            owner: obj.owner,
            x: obj.x_position,
            y: obj.y_position,
            z: obj.z_position,
            vx: obj.x_velocity,
            vy: obj.y_velocity,
            vz: obj.z_velocity,
            hp: obj.hp,
            max_hp: obj.max_hp,
            mp: obj.mp,
            facing: obj.facing,
            frame: obj.frame_id1,
            state,
            vars: obj.vars,
        })
    }

    fn entity_set_pos(&mut self, slot: u16, x: f64, y: f64, z: f64) {
        if let Some(obj) = self.world.pool.get_mut(ObjSlot(slot)) {
            obj.x_position = x;
            obj.y_position = y;
            obj.z_position = z;
            obj.x = x as i32;
            obj.y = y as i32;
            obj.z = z as i32;
        }
    }

    fn entity_set_vel(&mut self, slot: u16, vx: f64, vy: f64, vz: f64) {
        if let Some(obj) = self.world.pool.get_mut(ObjSlot(slot)) {
            obj.x_velocity = vx;
            obj.y_velocity = vy;
            obj.z_velocity = vz;
        }
    }

    fn entity_set_facing(&mut self, slot: u16, facing: u8) {
        if let Some(obj) = self.world.pool.get_mut(ObjSlot(slot)) {
            obj.facing = if facing == 0 {
                FACING_RIGHT
            } else {
                FACING_LEFT
            };
        }
    }

    fn entity_set_hp(&mut self, slot: u16, hp: i32) {
        if let Some(obj) = self.world.pool.get_mut(ObjSlot(slot)) {
            let clamped = hp.clamp(0, obj.max_hp.max(500));
            obj.hp = clamped;
            if obj.dark_hp < clamped {
                obj.dark_hp = clamped;
            }
        }
    }

    fn entity_set_mp(&mut self, slot: u16, mp: i32) {
        if let Some(obj) = self.world.pool.get_mut(ObjSlot(slot)) {
            obj.mp = mp.clamp(0, 500);
        }
    }

    fn entity_set_frame(&mut self, slot: u16, frame: u32) {
        if let Some(obj) = self.world.pool.get_mut(ObjSlot(slot)) {
            obj.frame_id1 = frame;
            obj.wait_counter = 0;
        }
    }

    fn entity_vars(&self, slot: u16) -> Option<EntityVars> {
        self.world.pool.get(ObjSlot(slot)).map(|o| o.vars)
    }

    fn entity_vars_mut(&mut self, slot: u16) -> Option<&mut EntityVars> {
        self.world.pool.get_mut(ObjSlot(slot)).map(|o| &mut o.vars)
    }

    fn stage_vars(&self) -> &StageVars {
        &self.world.stage_runtime.vars
    }

    fn stage_vars_mut(&mut self) -> &mut StageVars {
        &mut self.world.stage_runtime.vars
    }

    fn find_tagged(&self, tag: &str) -> Option<u16> {
        for i in 0..MAX_OBJECTS {
            if self.world.pool.exists[i] && self.world.pool.slots[i].tag_str() == Some(tag) {
                return Some(i as u16);
            }
        }
        None
    }

    fn find_nearest_enemy(&self, from_slot: u16, max_dist: f64) -> Option<u16> {
        let src = self.world.pool.get(ObjSlot(from_slot))?;
        let my_team = src.team;
        let sx = src.x_position;
        let sz = src.z_position;

        let mut best: Option<(u16, f64)> = None;
        for i in 0..MAX_OBJECTS {
            if i == from_slot as usize || !self.world.pool.exists[i] {
                continue;
            }
            let o = &self.world.pool.slots[i];
            if o.team == 0 || o.team == my_team || o.hp <= 0 {
                continue;
            }
            if let Some(f) = self.db.file(o.file_idx) {
                if f.obj_type != TYPE_CHARACTER {
                    continue;
                }
            }
            let dx = o.x_position - sx;
            let dz = o.z_position - sz;
            let dist = (dx * dx + dz * dz).sqrt();
            if dist <= max_dist && best.is_none_or(|(_, bd)| dist < bd) {
                best = Some((i as u16, dist));
            }
        }
        best.map(|(s, _)| s)
    }

    fn spawn_entity(&mut self, spec: &StageSpawnSpec) -> Option<u16> {
        let (fidx, file) = self.resolve_file_by_str(&spec.id)?;
        let weapon_hp = file.weapon_hp;
        let is_char = file.obj_type == TYPE_CHARACTER;
        let free = self.world.free_slot_for_script()?;
        let s = free.as_usize();
        let obj = &mut self.world.pool.slots[s];
        obj.reset();
        obj.file_idx = fidx;
        obj.weapon_hp = weapon_hp;
        let hp = spec.hp.unwrap_or(500);
        obj.hp = hp;
        obj.dark_hp = hp;
        obj.max_hp = hp;
        obj.mp = spec.mp.unwrap_or(500);
        obj.team = spec.team.unwrap_or(if is_char { 5 } else { 0 });
        obj.owner = s as i32;
        obj.x_position = spec.x;
        obj.y_position = spec.y;
        obj.z_position = spec.z;
        obj.x = spec.x as i32;
        obj.y = spec.y as i32;
        obj.z = spec.z as i32;
        obj.frame_id1 = spec.act.max(0) as u32;
        obj.facing = if spec.x > (self.world.bg_width as f64) * 0.5 {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };
        if let Some(ref tag) = spec.tag {
            obj.set_tag(tag);
        }
        self.world.pool.exists[s] = true;
        self.world.pool.clear_vrest_for_slot(free);
        Some(free.0)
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
        let (fidx, file) = self.resolve_file_by_str(projectile_id)?;
        let weapon_hp = file.weapon_hp;
        let (owner_team, owner_facing) = self
            .world
            .pool
            .get(ObjSlot(owner_slot))
            .map(|o| (o.team, o.facing))
            .unwrap_or((1, FACING_RIGHT));

        let free = self.world.free_slot_for_script()?;
        let s = free.as_usize();
        let obj = &mut self.world.pool.slots[s];
        obj.reset();
        obj.file_idx = fidx;
        obj.weapon_hp = weapon_hp;
        obj.team = owner_team;
        obj.owner = owner_slot as i32;
        obj.facing = if vx < 0.0 {
            FACING_LEFT
        } else if vx > 0.0 {
            FACING_RIGHT
        } else {
            owner_facing
        };
        obj.x_position = x;
        obj.y_position = y;
        obj.z_position = z;
        obj.x = x as i32;
        obj.y = y as i32;
        obj.z = z as i32;
        obj.x_velocity = vx;
        obj.z_velocity = vz;
        obj.frame_id1 = 0;
        self.world.pool.exists[s] = true;
        self.world.pool.clear_vrest_for_slot(free);
        Some(free.0)
    }

    fn spawn_effect(&mut self, name: &str, x: f64, y: f64, z: f64) {
        // If `name` matches a registered entity/effect in AssetDb, spawn it; otherwise emit a hit spark.
        if let Some((fidx, file)) = self.resolve_file_by_str(name) {
            let weapon_hp = file.weapon_hp;
            if let Some(free) = self.world.free_slot_for_script() {
                let s = free.as_usize();
                let obj = &mut self.world.pool.slots[s];
                obj.reset();
                obj.file_idx = fidx;
                obj.weapon_hp = weapon_hp;
                obj.x_position = x;
                obj.y_position = y;
                obj.z_position = z;
                obj.x = x as i32;
                obj.y = y as i32;
                obj.z = z as i32;
                self.world.pool.exists[s] = true;
                return;
            }
        }
        // Any object can carry the spark. Slot 0 is empty if the first player does not take part.
        if let Some(host) = (0..MAX_OBJECTS).find(|&slot| self.world.pool.exists[slot]) {
            let host = &mut self.world.pool.slots[host];
            if host.spark_count < host.sparks.len() {
                let idx = host.spark_count;
                host.sparks[idx] = HitSpark {
                    x: x as i32,
                    y: y as i32,
                    kind: 1,
                };
                host.spark_count += 1;
            }
        }
    }

    fn play_sfx(&mut self, slot: u16, sfx_path: &str) {
        let world_x = self
            .world
            .pool
            .get(ObjSlot(slot))
            .map(|o| o.x)
            .unwrap_or(self.world.camera_x + 397);
        let norm = lf2_core::to_lower_posix_path(sfx_path);
        if let Some(pos) = self.db.sound_paths.iter().position(|p| p == &norm) {
            self.world.audio_events.push(AudioEvent::ItemSound {
                world_x,
                sound_id: pos as i32,
            });
        } else {
            self.world.world_events.push(WorldEvent::SfxPath {
                world_x,
                path: norm,
            });
        }
    }

    fn play_bgm(&mut self, bgm_path: &str) {
        self.world
            .world_events
            .push(WorldEvent::BgmPlay(bgm_path.to_owned()));
    }

    fn camera_lock(&mut self, min_x: i32, max_x: i32) {
        self.world.lua_camera_lock = Some((min_x, max_x));
    }

    fn camera_unlock(&mut self) {
        self.world.lua_camera_lock = None;
    }

    fn camera_shake(&mut self, amplitude: i32, duration: u32) {
        self.world.lua_shake_amp = amplitude;
        self.world.lua_shake_timer = duration;
    }

    fn set_input_locked(&mut self, locked: bool) {
        self.world.stage_runtime.input_locked = locked;
    }

    fn show_dialogue(&mut self, speaker: &str, portrait: &str, text: &str, ticks: u32) {
        self.world.active_dialogue = Some(LuaDialogueBanner {
            speaker: speaker.to_owned(),
            portrait: portrait.to_owned(),
            text: text.to_owned(),
            ticks_remaining: ticks,
        });
    }

    fn advance_stage_phase(&mut self) {
        let (advanced, music) = self.world.stage_runtime.advance_phase_and_spawn(
            &mut self.world.pool,
            self.db,
            &mut self.world.rng,
        );
        if advanced {
            if let Some(m) = music {
                self.world.world_events.push(WorldEvent::BgmPlay(m));
            }
            if let Some(next_p) = self.world.stage_runtime.current_phase(&self.db.stages) {
                self.world.stage_player_x_bound = if next_p.bound > 0 { next_p.bound } else { 0 };
                self.world.stage_camera_bound = if next_p.bound > 794 {
                    next_p.bound - 794
                } else {
                    0
                };
            }
        }
    }
}

/// Pre-tick snapshot used to detect newly spawned entities, frame transitions, state exits,
/// and damage hits for Lua hook dispatch.
pub struct LuaTickSnapshot {
    pub active: bool,
    pub alive: [bool; MAX_OBJECTS],
    pub frame: [u32; MAX_OBJECTS],
    pub state: [u32; MAX_OBJECTS],
    pub hp: [i32; MAX_OBJECTS],
}

impl LuaTickSnapshot {
    /// Captures per-slot state before `step_battle_frame` (no-op when `sandbox` has no hooks).
    pub fn capture(world: &WorldState, db: &AssetDb, sandbox: &LuaSandbox) -> Self {
        if !sandbox.has_any_hooks() {
            return Self {
                active: false,
                alive: [false; MAX_OBJECTS],
                frame: [0; MAX_OBJECTS],
                state: [0; MAX_OBJECTS],
                hp: [0; MAX_OBJECTS],
            };
        }
        let mut alive = [false; MAX_OBJECTS];
        let mut frame = [0u32; MAX_OBJECTS];
        let mut state = [0u32; MAX_OBJECTS];
        let mut hp = [0i32; MAX_OBJECTS];
        for i in 0..MAX_OBJECTS {
            if !world.pool.exists[i] {
                continue;
            }
            alive[i] = true;
            let o = &world.pool.slots[i];
            frame[i] = o.frame_id1;
            hp[i] = o.hp;
            state[i] = db
                .file(o.file_idx)
                .and_then(|f| f.frames.get(o.frame_id1 as usize))
                .map(|fr| fr.state)
                .unwrap_or(0);
        }
        Self {
            active: true,
            alive,
            frame,
            state,
            hp,
        }
    }
}

/// Dispatches all active deterministic entity & stage Lua hooks for the current tick.
///
/// Zero-cost early return when no Lua hooks or cutscenes are registered.
pub fn step_lua_hooks_after_tick(
    world: &mut WorldState,
    db: &AssetDb,
    sandbox: &mut LuaSandbox,
    before: &LuaTickSnapshot,
) {
    if !before.active && !sandbox.has_any_hooks() {
        return;
    }

    // Collect active Lua-managed entity slots deterministically in ascending slot order (0..400).
    let mut lua_slots: Vec<(u16, String, u32, u32, i32, bool)> = Vec::new();
    for i in 0..MAX_OBJECTS {
        if !world.pool.exists[i] {
            continue;
        }
        let o = &world.pool.slots[i];
        let Some(eid) = db.lua_entity_id_for_file(o.file_idx) else {
            continue;
        };
        let cur_state = db
            .file(o.file_idx)
            .and_then(|f| f.frames.get(o.frame_id1 as usize))
            .map(|fr| fr.state)
            .unwrap_or(0);
        let is_cpu = i >= 8 || (world.slots[i].joined && !world.slots[i].is_human);
        lua_slots.push((
            i as u16,
            eid.to_owned(),
            o.frame_id1,
            cur_state,
            o.hp,
            is_cpu,
        ));
    }

    for (slot, eid, cur_frame, cur_state, cur_hp, is_cpu) in lua_slots {
        let idx = slot as usize;
        let was_alive = before.active && before.alive[idx];

        // 1. on_spawn (first tick entity exists in simulation)
        if !world.pool.slots[idx].lua_spawn_notified {
            world.pool.slots[idx].lua_spawn_notified = true;
            if sandbox.has_entity_hook(&eid, HookKind::OnSpawn) {
                let mut bridge = WorldLuaBridge::new(world, db);
                let _ = sandbox.call_entity_hook(
                    &eid,
                    HookKind::OnSpawn,
                    slot,
                    HookArgs::Spawn,
                    &mut bridge,
                );
            }
        }

        // 2. on_state_exit
        if was_alive
            && cur_state != before.state[idx]
            && sandbox.has_entity_hook(&eid, HookKind::OnStateExit)
        {
            let mut bridge = WorldLuaBridge::new(world, db);
            let _ = sandbox.call_entity_hook(
                &eid,
                HookKind::OnStateExit,
                slot,
                HookArgs::StateExit {
                    old_state: before.state[idx] as i32,
                    new_state: cur_state as i32,
                },
                &mut bridge,
            );
        }

        // 3. on_frame_enter
        if world.pool.slots[idx].lua_last_frame_notified != cur_frame {
            world.pool.slots[idx].lua_last_frame_notified = cur_frame;
            if sandbox.has_entity_hook(&eid, HookKind::OnFrameEnter) {
                let mut bridge = WorldLuaBridge::new(world, db);
                let _ = sandbox.call_entity_hook(
                    &eid,
                    HookKind::OnFrameEnter,
                    slot,
                    HookArgs::FrameEnter {
                        frame_id: cur_frame,
                    },
                    &mut bridge,
                );
            }
        }

        // 4. on_hit_incoming (when HP dropped this tick)
        if was_alive
            && cur_hp < before.hp[idx]
            && sandbox.has_entity_hook(&eid, HookKind::OnHitIncoming)
        {
            let dmg = before.hp[idx] - cur_hp;
            let hit = HitContext {
                target_slot: slot,
                attacker_slot: 0,
                itr_kind: 0,
                injury: dmg,
                fall: 0,
                bdefend: 0,
            };
            let mut bridge = WorldLuaBridge::new(world, db);
            if let Ok(HookOutcome::HitOverride { injury, cancel }) = sandbox.call_entity_hook(
                &eid,
                HookKind::OnHitIncoming,
                slot,
                HookArgs::HitIncoming(hit),
                &mut bridge,
            ) {
                if cancel {
                    bridge.entity_set_hp(slot, before.hp[idx]);
                } else if let Some(new_inj) = injury {
                    bridge.entity_set_hp(slot, before.hp[idx].saturating_sub(new_inj.max(0)));
                }
            }
        }

        // 5. on_hit_outgoing (if this entity registered hits on victims this tick)
        if sandbox.has_entity_hook(&eid, HookKind::OnHitOutgoing) {
            let hits: Vec<u16> = {
                let o = &world.pool.slots[idx];
                let n = (o.successful_attacks.max(0) as usize).min(o.injured_of_attack.len());
                o.injured_of_attack[..n]
                    .iter()
                    .filter_map(|&t| (t >= 0 && (t as usize) < MAX_OBJECTS).then_some(t as u16))
                    .collect()
            };
            for target_slot in hits {
                let prev_t_hp = if before.active {
                    before.hp[target_slot as usize]
                } else {
                    world.pool.slots[target_slot as usize].hp
                };
                let cur_t_hp = world.pool.slots[target_slot as usize].hp;
                let hit = HitContext {
                    target_slot,
                    attacker_slot: slot,
                    itr_kind: 0,
                    injury: (prev_t_hp - cur_t_hp).max(0),
                    fall: 0,
                    bdefend: 0,
                };
                let mut bridge = WorldLuaBridge::new(world, db);
                if let Ok(HookOutcome::HitOverride { injury, cancel }) = sandbox.call_entity_hook(
                    &eid,
                    HookKind::OnHitOutgoing,
                    slot,
                    HookArgs::HitOutgoing(hit),
                    &mut bridge,
                ) {
                    if cancel {
                        bridge.entity_set_hp(target_slot, prev_t_hp);
                    } else if let Some(new_inj) = injury {
                        bridge.entity_set_hp(target_slot, prev_t_hp.saturating_sub(new_inj.max(0)));
                    }
                }
            }
        }

        // 6. on_tick
        if sandbox.has_entity_hook(&eid, HookKind::OnTick) {
            let mut bridge = WorldLuaBridge::new(world, db);
            let _ =
                sandbox.call_entity_hook(&eid, HookKind::OnTick, slot, HookArgs::Tick, &mut bridge);
        }

        // 7. on_ai_decide (for CPU-controlled Lua characters)
        if is_cpu && sandbox.has_entity_hook(&eid, HookKind::OnAiDecide) {
            let mut bridge = WorldLuaBridge::new(world, db);
            if let Ok(HookOutcome::AiDecision { combo, input_mask }) = sandbox.call_entity_hook(
                &eid,
                HookKind::OnAiDecide,
                slot,
                HookArgs::AiDecide,
                &mut bridge,
            ) {
                if let Some(mask) = input_mask {
                    let inp = InputState::from_packed_byte(mask);
                    if let Some(obj) = world.pool.get_mut(ObjSlot(slot)) {
                        obj.click_up = inp.up;
                        obj.click_down = inp.down;
                        obj.click_left = inp.left;
                        obj.click_right = inp.right;
                        obj.click_attack = inp.attack;
                        obj.click_jump = inp.jump;
                        obj.click_defend = inp.defend;
                    }
                }
                if let Some(seq) = combo {
                    if let Some(def) = sandbox.registry().get_entity(&eid) {
                        if let Some(c) =
                            def.combos.iter().find(|c| c.seq.eq_ignore_ascii_case(&seq))
                        {
                            if let Some(obj) = world.pool.get_mut(ObjSlot(slot)) {
                                if obj.mp >= c.mp {
                                    obj.mp -= c.mp;
                                    obj.frame_id1 = c.frame;
                                    obj.wait_counter = 0;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 8. Stage cutscene & custom phase hooks (if active stage is registered in LuaSandbox)
    if world.mode == GameMode::Stage && !world.stage_runtime.cleared && !world.stage_runtime.failed
    {
        let stage_id_str = db
            .lua_stage_id_for_stage(world.stage_runtime.current_stage_id)
            .map(str::to_owned)
            .unwrap_or_else(|| world.stage_runtime.current_stage_id.to_string());
        if let Some(stage_def) = sandbox.registry().get_stage(&stage_id_str).cloned() {
            let phase_idx = world.stage_runtime.current_phase as usize;
            let has_phase_logic = stage_def.has_stage_on_tick
                || stage_def
                    .phases
                    .get(phase_idx)
                    .is_some_and(|p| p.cutscene.is_some() || p.has_on_tick || p.has_on_check_clear);
            if has_phase_logic {
                let mut bridge = WorldLuaBridge::new(world, db);
                let _ = sandbox.call_stage_phase_hook(
                    &stage_id_str,
                    phase_idx,
                    StageHookKind::OnTick,
                    &mut bridge,
                );
                if stage_def
                    .phases
                    .get(phase_idx)
                    .is_some_and(|p| p.has_on_check_clear)
                {
                    if let Ok(HookOutcome::Bool(true)) = sandbox.call_stage_phase_hook(
                        &stage_id_str,
                        phase_idx,
                        StageHookKind::OnCheckClear,
                        &mut bridge,
                    ) {
                        bridge.advance_stage_phase();
                    }
                }
            }
        }
    }
}
