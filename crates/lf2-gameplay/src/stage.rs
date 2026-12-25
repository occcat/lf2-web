//! Stage Mode spawner & director (`0x00437400`, `0x0041b5d0`, `qa_stage_patches.py`).
//!
//! All 9 Stage Mode parity invariants are preserved without any global mutable statics:
//! `hero_bag` (`[1, 2, 4, 5, 6, 11, 9, 10, 8, 7]`) and `hero_bag_cursor` live inside
//! `StageRuntime` so snapshot/rollback is 100% deterministic.

use crate::object::ObjectPool;
use lf2_core::{
    Lf2Prng, CRIMINAL_DAT, FACING_LEFT, FACING_RIGHT, MAX_FRAMES, MAX_OBJECTS, MILK_DAT,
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
            spawned_slots: [-1; 40],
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

/// Units and everything else that comes on during a match use the slots from here on.
pub(crate) const FIRST_DYNAMIC_SLOT: usize = 20;

/// How many units of one `stage.dat` entry can be on the field at once.
const MAX_INSTANCES: usize = 40;

/// One `stage.dat` entry of the phase being played (`0x00437860`). Up to `instances` of its units are
/// on the field at the same time, and each is replaced as soon as it is gone, until `total` came on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StageActiveQueueSlot {
    pub unit_state: StageUnitSpawnState,
    pub total: i32,
    pub instances: usize,
    pub is_boss: bool,
    pub is_soldier: bool,
}

impl StageActiveQueueSlot {
    /// Slots of the units on the field. The slot of a unit that has just gone stays in the list
    /// until the entry decides whether to replace it.
    pub fn slots(&self) -> impl Iterator<Item = usize> + '_ {
        let slots = &self.unit_state.spawned_slots[..self.instances];
        slots.iter().filter_map(|&slot| usize::try_from(slot).ok())
    }
}

/// Complete, rollback-safe Stage Mode director (replaces `stage_manager_t` + file-static `s_hero_bag`).
#[derive(Clone, Debug)]
pub struct StageRuntime {
    pub active_queue: Vec<StageActiveQueueSlot>,
    pub current_stage_id: u32,
    pub current_phase: u32,
    pub phase_ticks: u32,
    /// The chapter is over: its last stage was cleared.
    pub cleared: bool,
    /// `DAT_00451b30`: a boss is on the field, so soldiers keep coming.
    pub boss_alive: bool,
    /// Whether [`Self::current_phase`] has begun. `false` until a stage's first units come on.
    pub phase_spawned: bool,
    /// `DAT_00451b34`: nothing is left to fight in this phase. The next one begins a tick later.
    pub phase_clear: bool,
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
            boss_alive: false,
            phase_spawned: false,
            phase_clear: false,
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

    /// Spawns a unit of the entry `queue_idx`. If the 380 dynamic slots (`20..400`) are full and the
    /// unit is a character other than a soldier, it takes the slot of an expiring actor, else of the
    /// weakest clone, else of the weakest ordinary team-1 recruit (`id in 30..=37`, `max_hp <= 200`,
    /// ungrabbed).
    ///
    /// The original evicts nobody: a unit that finds no free slot never comes on, and the stage goes
    /// on without it. With unlimited MP, fighters who summon clones fill the slots faster than those
    /// run out, and whole phases would be skipped, bosses included.
    pub fn spawn_queued_unit(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
        queue_idx: usize,
        instance_idx: i32,
        env: StageSpawnEnv<'_>,
    ) -> i32 {
        let (is_soldier, unit_id) = {
            let q = &self.active_queue[queue_idx];
            (q.is_soldier, q.unit_state.id)
        };
        let mut unit_state = self.active_queue[queue_idx].unit_state.clone();
        let spawned = self.spawn_unit(pool, db, rng, &mut unit_state, instance_idx, env);
        self.active_queue[queue_idx].unit_state = unit_state;
        if let Ok(slot) = usize::try_from(spawned) {
            Self::keep_within_reach(pool, db, slot, env.bound);
        }

        if spawned >= 0 || is_soldier || !Self::is_character_spawn_id(db, unit_id) {
            return spawned;
        }

        for slot in FIRST_DYNAMIC_SLOT..MAX_OBJECTS {
            if !pool.exists[slot] {
                return -1;
            }
        }

        let mut queued_slots = [false; MAX_OBJECTS];
        for slot in self
            .active_queue
            .iter()
            .flat_map(StageActiveQueueSlot::slots)
        {
            queued_slots[slot] = true;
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

    /// Kate's Bandits hide in the air, in a frame without an end, until somebody knocks them down.
    /// One of them, in the secret room of the second edition, comes on beyond the bound of the
    /// players every third time. Nobody could reach it there, so it waits at the bound instead.
    fn keep_within_reach(pool: &mut ObjectPool, db: &AssetDb, slot: usize, bound: i32) {
        let obj = &mut pool.slots[slot];
        let hides = db.file(obj.file_idx).is_some_and(|file| {
            (file.frames.get(obj.frame_id1 as usize)).is_some_and(|frame| {
                frame.next == obj.frame_id1 as i32 && !frame.bdys(&file.frames).is_empty()
            })
        });
        if obj.max_hp == 0 && hides && obj.x > bound {
            obj.x = bound;
            obj.x_position = f64::from(bound);
        }
    }

    /// Goes to `stage_id`. Its first phase begins with the next [`Self::enter_next_phase`].
    pub fn enter_stage(&mut self, stage_id: u32) {
        self.current_stage_id = stage_id;
        self.current_phase = 0;
        self.phase_ticks = 0;
        self.cleared = false;
        self.boss_alive = false;
        self.phase_spawned = false;
        self.phase_clear = false;
        self.active_queue.clear();
        self.vars.clear();
        self.input_locked = false;
        if stage_id.is_multiple_of(10) {
            // `0x00437860` has the heroes shuffled again at the start of every chapter.
            self.hero_bag_cursor = -1;
        }
    }

    /// Starts `stage_id` with its first phase and returns the path of the phase's music, if any.
    pub fn start_stage(
        &mut self,
        stage_id: u32,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
    ) -> Option<String> {
        self.enter_stage(stage_id);
        self.enter_next_phase(pool, db, rng).1
    }

    /// The phase after the current one: `when_clear_goto_phase`, or else the next in the file.
    /// `None` in the last phase of a stage.
    pub fn next_phase(&self, catalog: &StageCatalog) -> Option<u32> {
        let phases = &catalog.get(self.current_stage_id)?.phases;
        let next = if self.phase_spawned {
            let goto = phases
                .get(self.current_phase as usize)
                .map_or(-1, |phase| phase.when_clear_goto_phase);
            match u32::try_from(goto) {
                Ok(goto) if (goto as usize) < phases.len() => goto,
                _ => self.current_phase + 1,
            }
        } else {
            0
        };
        ((next as usize) < phases.len()).then_some(next)
    }

    /// Begins [`Self::next_phase`] with everything that comes on at once. Returns whether there was
    /// one, and the path of its music, if any.
    pub fn enter_next_phase(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
    ) -> (bool, Option<String>) {
        let Some(number) = self.next_phase(&db.stages) else {
            return (false, None);
        };
        let phase = db.stages.stages[&self.current_stage_id].phases[number as usize].clone();
        self.current_phase = number;
        self.vars.reset_sequence();
        self.input_locked = false;
        self.spawn_phase_enemies(pool, db, rng, &phase);
        let music = (!phase.music.is_empty()).then_some(phase.music);
        (true, music)
    }

    /// Begins a phase that is not in `stage.dat` (a generated Survival wave), within the current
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

    /// How many units an entry sends in all, and how many of them at a time. `ratio:` is counted per
    /// player and cut to a whole number, so an entry below 1 only appears for several of them.
    fn crowd(&self, enemy: &EnemySpawnIr) -> (i32, usize) {
        let times = enemy.times.max(1);
        if enemy.ratio <= 0.0 {
            return (times as i32, 1);
        }
        let at_once = enemy.ratio * f64::from(self.human_players.max(1));
        let total = f64::from(times) * at_once;
        (total as i32, (at_once as usize).min(MAX_INSTANCES))
    }

    /// Brings on the first units of every entry of `phase` (`0x00437860` + `0x00437400`).
    pub fn spawn_phase_enemies(
        &mut self,
        pool: &mut ObjectPool,
        db: &AssetDb,
        rng: &mut Lf2Prng,
        phase: &PhaseIr,
    ) {
        self.active_queue.clear();
        self.phase_ticks = 0;
        self.phase_spawned = true;
        self.phase_clear = false;
        if phase.bound > 0 {
            self.bound = phase.bound;
        }

        for enemy in &phase.enemies {
            let (total, instances) = self.crowd(enemy);
            self.active_queue.push(StageActiveQueueSlot {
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
                total,
                instances,
                is_boss: enemy.is_boss,
                is_soldier: enemy.is_soldier,
            });
            let queue_idx = self.active_queue.len() - 1;
            for instance in 0..instances {
                let env = self.spawn_env(None);
                self.spawn_queued_unit(pool, db, rng, queue_idx, instance as i32, env);
            }
        }
    }

    fn spawn_env<'a>(&self, slot_reserved: Option<&'a [bool; MAX_OBJECTS]>) -> StageSpawnEnv<'a> {
        StageSpawnEnv {
            difficulty: self.difficulty,
            bound: self.bound,
            bg_zmin: self.bg_zmin,
            bg_zmax: self.bg_zmax,
            slot_reserved,
        }
    }

    /// Replaces the units that are gone and finds out whether the phase is over
    /// ([`Self::phase_clear`]).
    ///
    /// Only whether a unit still exists counts, not its HP: Kate's editions time their scenes with
    /// characters that come on with 0 HP and remove themselves later. An enemy that was beaten is
    /// gone once its body has faded.
    pub fn tick_active_spawns(&mut self, pool: &mut ObjectPool, db: &AssetDb, rng: &mut Lf2Prng) {
        self.phase_ticks += 1;

        // The slot of a boss is kept free for its next life.
        let mut reserved = [false; MAX_OBJECTS];
        self.boss_alive = false;
        for slot in self
            .active_queue
            .iter()
            .filter(|q| q.is_boss)
            .flat_map(|q| q.slots())
        {
            reserved[slot] = true;
            self.boss_alive |= Self::is_enemy(pool, db, slot);
        }

        for q in &mut self.active_queue {
            for instance in 0..q.instances {
                let Ok(slot) = usize::try_from(q.unit_state.spawned_slots[instance]) else {
                    continue;
                };
                // Soldiers stop coming when there is no boss to support.
                let done =
                    q.total <= q.unit_state.spawned_count || (q.is_soldier && !self.boss_alive);
                if !pool.exists[slot] && done {
                    q.unit_state.spawned_slots[instance] = -1;
                    q.unit_state.spawned_count = q.total;
                }
            }
        }

        self.phase_clear = true;
        for queue_idx in 0..self.active_queue.len() {
            for instance in 0..self.active_queue[queue_idx].instances {
                let q = &self.active_queue[queue_idx];
                let Ok(slot) = usize::try_from(q.unit_state.spawned_slots[instance]) else {
                    continue;
                };
                if !pool.exists[slot] && q.unit_state.spawned_count < q.total {
                    let env = self.spawn_env(Some(&reserved));
                    self.spawn_queued_unit(pool, db, rng, queue_idx, instance as i32, env);
                    self.phase_clear = false;
                }
            }
        }
        if (FIRST_DYNAMIC_SLOT..MAX_OBJECTS).any(|slot| Self::is_enemy(pool, db, slot)) {
            self.phase_clear = false;
        }
    }

    pub(crate) fn is_enemy(pool: &ObjectPool, db: &AssetDb, slot: usize) -> bool {
        let object = &pool.slots[slot];
        pool.exists[slot]
            && object.team == 5
            && db
                .file(object.file_idx)
                .is_some_and(|file| file.obj_type == TYPE_CHARACTER)
    }
}
