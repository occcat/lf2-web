//! Stage Mode spawner & director (`0x00437400`, `0x0041b5d0`, `qa_stage_patches.py`).
//!
//! All 9 Stage Mode parity invariants are preserved without any global mutable statics:
//! `hero_bag` (`[1, 2, 4, 5, 6, 11, 9, 10, 8, 7]`) and `hero_bag_cursor` live inside
//! `StageRuntime` so snapshot/rollback is 100% deterministic.

use crate::object::ObjectPool;
use lf2_core::{
    Lf2Prng, ObjSlot, CRIMINAL_DAT, FACING_LEFT, FACING_RIGHT, MAX_FRAMES, MAX_OBJECTS, MILK_DAT,
    STAGE_META_BANDIT_HUNTER_ID, STAGE_META_HERO_ID, STAGE_META_MARK_BANDIT_HUNTER_ID,
    STATE_INJURED_2, STATE_LYING, STATE_SELF_DESPAWN, TYPE_CHARACTER, TYPE_CRIMINAL,
};
use lf2_data::{AssetDb, EnemySpawnIr, PhaseIr, StageCatalog, StageIr};
use lf2_lua::StageVars;

/// Default LF2 Hero-Bag (`id: 1000` random hero rotation inside `StageRuntime`).
pub const DEFAULT_HERO_BAG: [u32; 10] = lf2_core::STAGE_HERO_IDS;

/// Speed in every direction of an object that `0x004061D0` has just built.
const NEWBORN_VELOCITY: f64 = 0.1;

/// Mutable spawn state tracked per `stage.dat` enemy entry (`0x00437400`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageUnitSpawnState {
    pub spawned_count: i32,
    pub spawned_slots: [i32; 40],
    pub id: i32,
    pub spawn_x: i32,
    pub hp: i32,
    pub reserve: i32,
    pub join_hp: i32,
    pub join_reserve: i32,
    pub act: i32,
    pub spawn_y: i32,
}

impl Default for StageUnitSpawnState {
    fn default() -> Self {
        Self {
            spawned_count: 0,
            spawned_slots: [0; 40],
            id: 0,
            spawn_x: 500,
            hp: 500,
            reserve: 0,
            join_hp: 0,
            join_reserve: 0,
            act: 9,
            spawn_y: 0,
        }
    }
}

/// Environment bounds & reservation mask passed to `spawn_unit`.
#[derive(Copy, Clone, Debug)]
pub struct StageSpawnEnv<'a> {
    pub difficulty: i32,
    /// See [`StageRuntime::bound`].
    pub bound: i32,
    pub bg_zmin: i32,
    pub bg_zmax: i32,
    pub slot_reserved: Option<&'a [bool; MAX_OBJECTS]>,
}

impl Default for StageSpawnEnv<'_> {
    fn default() -> Self {
        Self {
            difficulty: 0,
            bound: 2400,
            bg_zmin: 350,
            bg_zmax: 470,
            slot_reserved: None,
        }
    }
}

/// Single sequential spawner slot (`0x0041B5D0` + `0x00437400`):
/// at most 1 active object per entry; replenishes after 18-tick cadence upon death/conversion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StageActiveQueueSlot {
    pub unit_state: StageUnitSpawnState,
    pub remaining_times: u32,
    pub active_obj_slot: i32,
    pub cooldown: i32,
    pub is_boss: bool,
    pub is_soldier: bool,
    pub is_ambient_loop: bool,
}

/// Complete, rollback-safe Stage Mode director (replaces `stage_manager_t` + file-static `s_hero_bag`).
#[derive(Clone, Debug)]
pub struct StageRuntime {
    pub active_queue: Vec<StageActiveQueueSlot>,
    pub current_stage_id: u32,
    pub current_phase: u32,
    pub phase_ticks: u32,
    pub cleared: bool,
    pub failed: bool,
    pub phase_spawned: bool,
    pub phase_has_boss: bool,
    pub difficulty: i32,
    pub human_players: i32,
    /// `bound:` of the phase being played (`DAT_00450bb4`), which decides where units come on and
    /// which way they face. The width of the background until a phase sets it.
    pub bound: i32,
    pub bg_zmin: i32,
    pub bg_zmax: i32,
    /// Rollback-safe hero bag (previously file-static `s_hero_bag` in `stage.cpp`).
    pub hero_bag: [u32; 10],
    /// Rollback-safe hero bag cursor (previously file-static `s_hero_bag_cursor`).
    pub hero_bag_cursor: i32,
    /// Rollback-safe POD stage blackboard (`64 B`, `Copy`) for `lf2-lua` stage hooks & sequences.
    pub vars: StageVars,
    /// True while a Lua cutscene (`lf2.stage.sequence`) holds player input locked.
    pub input_locked: bool,
}

impl Default for StageRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl StageRuntime {
    pub fn new() -> Self {
        Self {
            active_queue: Vec::new(),
            current_stage_id: 0,
            current_phase: 0,
            phase_ticks: 0,
            cleared: false,
            failed: false,
            phase_spawned: false,
            phase_has_boss: false,
            difficulty: 1,
            human_players: 1,
            bound: 2400,
            bg_zmin: 350,
            bg_zmax: 470,
            hero_bag: DEFAULT_HERO_BAG,
            hero_bag_cursor: -1,
            vars: StageVars::new(),
            input_locked: false,
        }
    }

    /// Resets the deterministic `id: 1000` hero bag (`reset_spawn_hero_bag`).
    pub fn reset_hero_bag(&mut self) {
        self.hero_bag = DEFAULT_HERO_BAG;
        self.hero_bag_cursor = -1;
    }

    pub fn set_human_player_count(&mut self, count: i32) {
        self.human_players = count.clamp(1, 4);
    }

    pub fn set_difficulty(&mut self, difficulty: i32) {
        self.difficulty = difficulty;
    }

    pub fn set_bg_bounds(&mut self, width: i32, zmin: i32, zmax: i32) {
        self.bound = width;
        self.bg_zmin = zmin;
        self.bg_zmax = zmax;
    }

    pub fn mark_stage_cleared(&mut self) {
        self.cleared = true;
        self.active_queue.clear();
    }

    pub fn current_stage<'a>(&self, catalog: &'a StageCatalog) -> Option<&'a StageIr> {
        catalog.get(self.current_stage_id)
    }

    pub fn current_phase<'a>(&self, catalog: &'a StageCatalog) -> Option<&'a PhaseIr> {
        let stage = catalog.get(self.current_stage_id)?;
        stage.phases.get(self.current_phase as usize)
    }

    /// Returns `true` if `id` is a meta-hero/bandit spawn (`1000/3000/3001`) or a loaded `TYPE_CHARACTER`.
    pub fn is_character_spawn_id(db: &AssetDb, id: i32) -> bool {
        if id < 0 {
            return false;
        }
        let uid = id as u32;
        if uid == STAGE_META_HERO_ID
            || uid == STAGE_META_BANDIT_HUNTER_ID
            || uid == STAGE_META_MARK_BANDIT_HUNTER_ID
        {
            return true;
        }
        db.file_by_id(uid)
            .map(|(_, f)| f.obj_type == TYPE_CHARACTER)
            .unwrap_or(false)
    }

    /// 1:1 Lift of `0x00437400` (`spawn_unit`), using instance-owned `hero_bag` and `Lf2Prng`.
    ///
    /// The `original_parity` example runs both on every entry of every stage: which draws are made,
    /// in which order and over which range, and every field written here come from the original.
    pub fn spawn_unit(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
        entry: &mut StageUnitSpawnState,
        instance_idx: i32,
        env: StageSpawnEnv<'_>,
    ) -> i32 {
        let mut slot = 20usize;
        while slot < MAX_OBJECTS
            && (pool.exists[slot] || env.slot_reserved.map(|mask| mask[slot]).unwrap_or(false))
        {
            slot += 1;
        }
        if slot >= MAX_OBJECTS {
            if (0..40).contains(&instance_idx) {
                entry.spawned_slots[instance_idx as usize] = -1;
            }
            return -1;
        }

        let mut target_id = entry.id;
        let mut hp = entry.hp;

        // Invariant #3: difficulty HP scaling (1.5x CRAZY / 0.75x Easy), exempting id == 300 (criminal)
        if (env.difficulty == -1 || env.difficulty == 2) && target_id != CRIMINAL_DAT as i32 {
            let mult = if env.difficulty == -1 { 1.5 } else { 0.75 };
            hp = (f64::from(hp) * mult) as i32;
        }

        // Invariant #4: meta-spawn resolution (1000 hero bag, 3000 bandit/hunter, 3001 mark/bandit/hunter)
        if target_id == STAGE_META_HERO_ID as i32 {
            if self.hero_bag_cursor == 10 || self.hero_bag_cursor == -1 {
                for _ in 0..50 {
                    let i1 = rng.next(0x10f, 10) as usize;
                    let i2 = rng.next(0x110, 10) as usize;
                    self.hero_bag.swap(i1, i2);
                }
                self.hero_bag_cursor = 0;
            }
            target_id = self.hero_bag[self.hero_bag_cursor as usize] as i32;
            self.hero_bag_cursor += 1;
        } else if target_id == STAGE_META_BANDIT_HUNTER_ID as i32 {
            target_id = rng.next(0x111, 2) + 30;
        } else if target_id == STAGE_META_MARK_BANDIT_HUNTER_ID as i32 {
            if rng.next(0x112, 7) == 0 {
                target_id = 32;
                hp *= 4;
            } else {
                target_id = rng.next(0x113, 2) + 30;
            }
        }

        let Some((file_idx, matched_file)) = (target_id >= 0)
            .then(|| db.file_by_id(target_id as u32))
            .flatten()
        else {
            if (0..40).contains(&instance_idx) {
                entry.spawned_slots[instance_idx as usize] = -1;
            }
            return -1;
        };

        if (0..40).contains(&instance_idx) {
            entry.spawned_slots[instance_idx as usize] = slot as i32;
        }
        pool.exists[slot] = true;

        let obj = &mut pool.slots[slot];
        obj.reset();
        obj.file_idx = file_idx;
        obj.weapon_hp = matched_file.weapon_hp;

        obj.x_position = 350.0;
        obj.y_position = 0.0;
        obj.z_position = 300.0;
        // What the original's constructor leaves behind. The first tick adds it to the position.
        obj.x_velocity = NEWBORN_VELOCITY;
        obj.y_velocity = NEWBORN_VELOCITY;
        obj.z_velocity = NEWBORN_VELOCITY;

        let z_span = env.bg_zmax - env.bg_zmin;
        obj.z = (if z_span > 0 {
            rng.next(0x114, z_span)
        } else {
            0
        }) + env.bg_zmin;

        if entry.spawn_x == -1000 {
            if rng.next(0x116, 2) == 0 {
                obj.x = rng.next(0x117, 300) + 150 + env.bound;
            } else {
                obj.x = -150 - rng.next(0x118, 300);
            }
        } else {
            obj.x = rng.next(0x115, 300) + entry.spawn_x;
        }

        obj.reserve = entry.reserve;
        obj.join_hp = entry.join_hp;
        obj.join_reserve = entry.join_reserve;
        obj.x_position = f64::from(obj.x);
        obj.z_position = f64::from(obj.z);

        obj.mp = 500;
        obj.dark_hp = hp;
        obj.hp = hp;
        obj.max_hp = hp;
        obj.owner = slot as i32;

        if matched_file.obj_type == TYPE_CHARACTER || matched_file.obj_type == TYPE_CRIMINAL {
            obj.blink_time = 20;
            // To the left from anywhere on the last screen of the phase or beyond it.
            obj.facing = if env.bound - 794 < obj.x {
                FACING_LEFT
            } else {
                FACING_RIGHT
            };
            obj.frame_id1 = entry.act as u32;
            obj.team = 5;
            obj.y = entry.spawn_y;
            obj.y_position = f64::from(obj.y);
            obj.y_velocity = 0.0;
        } else {
            obj.blink_time = 0;
            obj.team = 0;
            obj.y = -300;
            obj.y_position = -300.0;
        }

        if matched_file.id == MILK_DAT {
            obj.hp = 200;
        }

        entry.spawned_count += 1;
        slot as i32
    }

    /// Invariant #7 (`qa_stage_patches.py`): spawns a queued unit; if the 380-slot dynamic pool
    /// (`20..400`) is full and a required character spawn is blocked, evicts an expiring actor, else
    /// the weakest clone, else the weakest ordinary team-1 recruit (`id in 30..=37`,
    /// `max_hp <= 200`, ungrabbed).
    ///
    /// The original evicts nobody: its stage waits until a slot becomes free. With unlimited MP,
    /// fighters who summon clones refill the slots faster than those run out, and the enemy the
    /// stage waits for never appears.
    pub fn spawn_queued_unit(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
        queue_idx: usize,
        instance_idx: i32,
        env: StageSpawnEnv<'_>,
    ) -> i32 {
        let (is_soldier, is_ambient_loop, unit_id) = {
            let q = &self.active_queue[queue_idx];
            (q.is_soldier, q.is_ambient_loop, q.unit_state.id)
        };
        let mut unit_state = self.active_queue[queue_idx].unit_state.clone();
        let spawned = self.spawn_unit(pool, db, rng, &mut unit_state, instance_idx, env);
        self.active_queue[queue_idx].unit_state = unit_state;

        if spawned >= 0
            || is_soldier
            || is_ambient_loop
            || !Self::is_character_spawn_id(db, unit_id)
        {
            return spawned;
        }

        const FIRST_DYNAMIC_SLOT: usize = 20;
        for slot in FIRST_DYNAMIC_SLOT..MAX_OBJECTS {
            if !pool.exists[slot] {
                return -1;
            }
        }

        let mut queued_slots = [false; MAX_OBJECTS];
        for item in &self.active_queue {
            if item.active_obj_slot >= 0 && (item.active_obj_slot as usize) < MAX_OBJECTS {
                queued_slots[item.active_obj_slot as usize] = true;
            }
        }

        const MAX_RECRUIT_HP: i32 = 200;
        let mut replace: i32 = -1;
        // Clones sort before recruits, then the lowest `max_hp` wins.
        let mut weakest = (true, MAX_RECRUIT_HP + 1);

        for slot in FIRST_DYNAMIC_SLOT..MAX_OBJECTS {
            if queued_slots[slot] || env.slot_reserved.map(|mask| mask[slot]).unwrap_or(false) {
                continue;
            }
            let obj = &pool.slots[slot];
            let Some(file) = db.file(obj.file_idx) else {
                continue;
            };
            if obj.reserve >= 2 || obj.join_hp > 0 || obj.weapon_type != 0 {
                continue;
            }

            let expiring = (obj.frame_id1 as usize) >= MAX_FRAMES
                || file
                    .frames
                    .get(obj.frame_id1 as usize)
                    .map(|f| {
                        f.state == STATE_SELF_DESPAWN
                            || (file.obj_type == TYPE_CHARACTER
                                && obj.hp <= 0
                                && obj.blink_time > 0
                                && f.state == STATE_LYING)
                    })
                    .unwrap_or(true);
            if expiring {
                replace = slot as i32;
                break;
            }

            let (cpoint_kind, state) = file
                .frames
                .get(obj.frame_id1 as usize)
                .map_or((0, 0), |f| (f.cpoint.kind, f.state));
            if file.obj_type != TYPE_CHARACTER || cpoint_kind != 0 {
                continue;
            }
            // Moves run through helpers that count as clones. Their frames have this state.
            let is_clone = obj.clone >= 0 && state != STATE_INJURED_2;
            let is_recruit = obj.team == 1
                && obj.owner == slot as i32
                && obj.clone < 0
                && (30..=37).contains(&file.id);
            let rank = (is_recruit, obj.max_hp);
            if (is_clone || is_recruit) && rank < weakest {
                weakest = rank;
                replace = slot as i32;
            }
        }

        if replace < 0 {
            return -1;
        }
        pool.exists[replace as usize] = false;
        let mut retry_state = self.active_queue[queue_idx].unit_state.clone();
        let retried = self.spawn_unit(pool, db, rng, &mut retry_state, instance_idx, env);
        self.active_queue[queue_idx].unit_state = retry_state;
        if retried < 0 {
            pool.exists[replace as usize] = true;
        }
        retried
    }

    /// Starts `stage_id` from phase 0, spawning its enemies and returning any phase music path.
    pub fn start_stage(
        &mut self,
        stage_id: u32,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
    ) -> Option<String> {
        self.current_stage_id = stage_id;
        self.current_phase = 0;
        self.phase_ticks = 0;
        self.cleared = false;
        self.failed = false;
        self.phase_spawned = false;
        self.active_queue.clear();
        self.vars.clear();
        self.input_locked = false;
        if stage_id.is_multiple_of(10) {
            // `0x00437860` has the heroes shuffled again at the start of every chapter.
            self.hero_bag_cursor = -1;
        }

        let phase = db.stages.get(stage_id)?.phases.first()?.clone();
        self.spawn_phase_enemies(pool, db, rng, &phase);
        self.phase_spawned = true;
        (!phase.music.is_empty()).then_some(phase.music)
    }

    /// Spawns a custom wave (e.g. Survival procedural wave) into `active_queue`, within the current
    /// [`Self::bound`].
    pub fn spawn_custom_wave(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
        spawns: &[EnemySpawnIr],
    ) {
        let phase = PhaseIr {
            enemies: spawns.to_vec(),
            ..Default::default()
        };
        self.spawn_phase_enemies(pool, db, rng, &phase);
    }

    /// Advances to `when_clear_goto_phase` (or `current_phase + 1`), spawns enemies, and returns
    /// `(advanced, optional_music)`.
    pub fn advance_phase_and_spawn(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
    ) -> (bool, Option<String>) {
        let Some(stage) = db.stages.get(self.current_stage_id) else {
            self.cleared = true;
            return (false, None);
        };
        let goto_p = stage
            .phases
            .get(self.current_phase as usize)
            .map(|p| p.when_clear_goto_phase)
            .unwrap_or(-1);
        if goto_p >= 0 && (goto_p as usize) < stage.phases.len() {
            self.current_phase = goto_p as u32;
        } else {
            self.current_phase += 1;
        }
        let Some(next_phase) = stage.phases.get(self.current_phase as usize).cloned() else {
            self.cleared = true;
            self.active_queue.clear();
            return (false, None);
        };
        self.vars.reset_sequence();
        self.input_locked = false;
        self.spawn_phase_enemies(pool, db, rng, &next_phase);
        let music = (!next_phase.music.is_empty()).then_some(next_phase.music);
        (true, music)
    }

    /// Sequential single-slot phase spawner (`0x0041B5D0` + `0x00437400`).
    pub fn spawn_phase_enemies(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
        phase: &PhaseIr,
    ) {
        self.active_queue.clear();
        self.phase_ticks = 0;
        self.phase_has_boss = false;
        if phase.bound > 0 {
            self.bound = phase.bound;
        }

        if !db.files.is_empty() {
            let env = StageSpawnEnv {
                difficulty: self.difficulty,
                bound: self.bound,
                bg_zmin: self.bg_zmin,
                bg_zmax: self.bg_zmax,
                slot_reserved: None,
            };

            for enemy in &phase.enemies {
                if enemy.is_boss {
                    self.phase_has_boss = true;
                }
                // Invariant #2: total_times = floor(max(1, times) * ratio * H) when ratio > 0
                let base_times = enemy.times.max(1);
                let total_times = if enemy.ratio > 0.0 {
                    let h_players = self.human_players.max(1);
                    let scaled = f64::from(base_times) * enemy.ratio * f64::from(h_players);
                    if scaled >= 1.0 {
                        scaled.floor() as u32
                    } else {
                        0
                    }
                } else {
                    base_times
                };
                if total_times == 0 {
                    continue;
                }

                let q = StageActiveQueueSlot {
                    unit_state: StageUnitSpawnState {
                        id: enemy.id as i32,
                        spawn_x: enemy.spawn_x,
                        hp: enemy.hp,
                        reserve: enemy.reserve,
                        join_hp: enemy.join,
                        join_reserve: enemy.join_reserve,
                        act: enemy.act,
                        spawn_y: enemy.spawn_y,
                        ..Default::default()
                    },
                    remaining_times: total_times - 1,
                    active_obj_slot: -1,
                    cooldown: 0,
                    is_boss: enemy.is_boss,
                    is_soldier: enemy.is_soldier,
                    is_ambient_loop: !Self::is_character_spawn_id(db, enemy.id as i32)
                        && total_times >= 50,
                };
                let q_idx = self.active_queue.len();
                self.active_queue.push(q);
                let spawned_slot = self.spawn_queued_unit(pool, db, rng, q_idx, 0, env);
                let slot_ref = &mut self.active_queue[q_idx];
                slot_ref.active_obj_slot = spawned_slot;
                if spawned_slot < 0
                    && !slot_ref.is_soldier
                    && !slot_ref.is_ambient_loop
                    && Self::is_character_spawn_id(db, slot_ref.unit_state.id)
                {
                    slot_ref.remaining_times += 1;
                }
            }
            return;
        }

        // Minimal fallback when db.files is empty (synthetic tests without .dat files)
        let mut current_slot = 10usize;
        for enemy in &phase.enemies {
            while current_slot < MAX_OBJECTS && pool.exists[current_slot] {
                current_slot += 1;
            }
            if current_slot >= MAX_OBJECTS {
                break;
            }
            let obj = &mut pool.slots[current_slot];
            obj.reset();
            obj.hp = enemy.hp;
            obj.max_hp = enemy.hp;
            obj.dark_hp = enemy.hp;
            obj.team = 5;
            obj.facing = FACING_LEFT;
            let base_x = if enemy.spawn_x > 0 {
                enemy.spawn_x
            } else {
                600
            };
            obj.x = base_x + rng.next(0xC0 + current_slot as u32, 200);
            obj.y = 0;
            obj.z = 150 + rng.next(0xD0 + current_slot as u32, 150);
            obj.x_position = f64::from(obj.x);
            obj.y_position = 0.0;
            obj.z_position = f64::from(obj.z);
            pool.exists[current_slot] = true;
            current_slot += 1;
        }
    }

    fn is_slot_alive(pool: &ObjectPool, db: &AssetDb, s: i32) -> bool {
        if s < 0 || (s as usize) >= MAX_OBJECTS {
            return false;
        }
        let idx = s as usize;
        if !pool.exists[idx] {
            return false;
        }
        let o = &pool.slots[idx];
        if let Some(f) = db.file(o.file_idx) {
            if f.obj_type == TYPE_CHARACTER {
                if o.team != 5 {
                    return false;
                }
                if o.hp <= 0 && o.reserve < 2 && o.join_hp <= 0 {
                    return false;
                }
            }
        }
        true
    }

    /// Ticks active single-slot spawners, boss-kill soldier/ambient-loop clear, and 18-tick cadence.
    pub fn tick_active_spawns(&mut self, pool: &mut ObjectPool, db: &AssetDb, rng: &mut Lf2Prng) {
        if self.cleared || self.failed {
            return;
        }
        self.phase_ticks += 1;

        // Invariant #5: boss-kill clears soldier & ambient-loop remaining_times
        if self.phase_has_boss {
            let any_boss_left = self.active_queue.iter().any(|q| {
                q.is_boss
                    && (q.remaining_times > 0 || Self::is_slot_alive(pool, db, q.active_obj_slot))
            });
            if !any_boss_left {
                for q in &mut self.active_queue {
                    if q.is_soldier || q.is_ambient_loop {
                        q.remaining_times = 0;
                    }
                }
            }
        }

        let env = StageSpawnEnv {
            difficulty: self.difficulty,
            bound: self.bound,
            bg_zmin: self.bg_zmin,
            bg_zmax: self.bg_zmax,
            slot_reserved: None,
        };

        for q_idx in 0..self.active_queue.len() {
            let active_slot = self.active_queue[q_idx].active_obj_slot;
            if active_slot >= 0 && !Self::is_slot_alive(pool, db, active_slot) {
                self.active_queue[q_idx].active_obj_slot = -1;
                self.active_queue[q_idx].cooldown = 18;
            }
            if self.active_queue[q_idx].active_obj_slot < 0
                && self.active_queue[q_idx].remaining_times > 0
            {
                if self.active_queue[q_idx].cooldown > 0 {
                    self.active_queue[q_idx].cooldown -= 1;
                } else {
                    let inst_idx = self.active_queue[q_idx].unit_state.spawned_count % 40;
                    let spawned = self.spawn_queued_unit(pool, db, rng, q_idx, inst_idx, env);
                    let q = &mut self.active_queue[q_idx];
                    q.active_obj_slot = spawned;
                    if spawned >= 0 {
                        q.remaining_times -= 1;
                    } else {
                        q.cooldown = 10;
                    }
                }
            }
        }
    }

    /// Invariant #6: 15-tick minimum dwell for `type: 5` spawners + pending required enemy check.
    pub fn has_pending_required_enemies(&self, db: &AssetDb) -> bool {
        if self.phase_ticks < 15 {
            return true;
        }
        self.active_queue.iter().any(|q| {
            q.remaining_times > 0
                && !q.is_soldier
                && !q.is_ambient_loop
                && Self::is_character_spawn_id(db, q.unit_state.id)
        })
    }

    /// Standalone stage update (`0x0041b5d0`) for direct StageRuntime tests outside `WorldState`.
    /// Returns optional BGM path if phase advanced.
    pub fn update_stage(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
    ) -> Option<String> {
        if self.cleared || self.failed {
            return None;
        }
        let stage_phases_len = db.stages.get(self.current_stage_id)?.phases.len();
        if (self.current_phase as usize) >= stage_phases_len {
            return None;
        }

        self.tick_active_spawns(pool, db, rng);

        let players_alive =
            (0..10usize).any(|i| pool.exists[i] && pool.slots[i].team != 5 && pool.slots[i].hp > 0);
        if !players_alive {
            self.failed = true;
            return None;
        }

        let mut enemies_alive = self.has_pending_required_enemies(db);
        if !enemies_alive {
            for i in 10..MAX_OBJECTS {
                if !pool.exists[i] {
                    continue;
                }
                let o = &pool.slots[i];
                let is_char_or_none = db
                    .file(o.file_idx)
                    .map(|f| f.obj_type == TYPE_CHARACTER)
                    .unwrap_or(true);
                if is_char_or_none
                    && o.clone < 0
                    && o.team == 5
                    && (o.hp > 0 || o.reserve >= 2 || o.join_hp > 0)
                {
                    enemies_alive = true;
                    break;
                }
            }
        }

        if !enemies_alive {
            let (_, music) = self.advance_phase_and_spawn(pool, db, rng);
            return music;
        }
        None
    }

    /// Helper: returns true if any required enemy character (`team == 5`, `clone < 0`, living or
    /// having `reserve >= 2` or `join_hp > 0`) still exists in slots `10..400`.
    pub fn any_live_stage_enemies(pool: &ObjectPool, db: &AssetDb) -> bool {
        for i in 10..MAX_OBJECTS {
            if !pool.exists[i] {
                continue;
            }
            let o = &pool.slots[i];
            if let Some(f) = db.file(o.file_idx) {
                if f.obj_type == TYPE_CHARACTER
                    && o.clone < 0
                    && o.team == 5
                    && (o.hp > 0 || o.reserve >= 2 || o.join_hp > 0)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Returns the slot of any active queue entry if present (convenience for diagnostics).
    pub fn active_enemy_slots(&self) -> Vec<ObjSlot> {
        self.active_queue
            .iter()
            .filter_map(|q| {
                (q.active_obj_slot >= 0 && (q.active_obj_slot as usize) < MAX_OBJECTS)
                    .then_some(ObjSlot(q.active_obj_slot as u16))
            })
            .collect()
    }
}
