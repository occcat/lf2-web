//! An engine playing one match, driven by key presses and able to go back to an earlier tick.

use crate::script::{Key, Scene, Script};
use lf2_app::{CharSlotUi, InputState, Lf2App, SceneId};
use lf2_core::{Edition, GameMode, MemoryVfs, ObjSlot, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::{AssetDb, BackgroundDef};
use lf2_gameplay::WorldState;
use std::sync::Arc;

/// Key codes no menu, cheat or function key listens to: seven per player.
const FIRST_KEY_CODE: u8 = 0xE0;
const PLAYERS: usize = 3;
/// Fighters blink for 75 ticks after the opening and dropped items need a moment to settle.
const OPENING_TICKS: u32 = 80;
/// Items drop from here, like the ones F8 brings but without the long fall.
const ITEM_HEIGHT: i32 = -60;
/// The band fighters can walk in has to leave room for moves that change depth.
const MIN_DEPTH: i32 = 60;
/// How long a part of a stage may take. Scenes have ended by then, and enemies that are still
/// alive have shown what they do.
const STAGE_PART_TICKS: u32 = 1500;
const DETOUR_TICKS: u64 = 40;
const JUMP_PRESS_TICKS: u64 = 3;
/// Added to the number of a stage where a menu entry is expected.
const STAGE_CHOICE: i32 = 100;
/// The slots stages put their enemies in.
const FIRST_ENEMY: usize = 10;
const ENEMY_TEAM: u32 = 5;

pub struct Session {
    pub app: Lf2App,
    pub db: Arc<AssetDb>,
    held: [[bool; 7]; PLAYERS],
    /// The stage being played.
    stage: Option<u32>,
}

/// Everything the next tick depends on.
#[derive(Clone)]
pub struct Snapshot {
    world: WorldState,
    input: InputState,
    held: [[bool; 7]; PLAYERS],
}

fn key_code(player: usize, key: Key) -> u8 {
    FIRST_KEY_CODE + (player * 7) as u8 + key as u8
}

/// Fighters a player can choose.
pub fn roster(db: &AssetDb) -> Vec<u32> {
    // The first entry stands for a random pick.
    db.roster.iter().skip(1).map(|entry| entry.id).collect()
}

/// The widest arena in which fighters can also move in depth.
pub fn arena(db: &AssetDb) -> &BackgroundDef {
    let deep = |bg: &&BackgroundDef| bg.zboundary_max - bg.zboundary_min >= MIN_DEPTH;
    let widest = db.backgrounds.iter().filter(deep).max_by_key(|bg| bg.width);
    widest.unwrap_or(&db.default_arena)
}

impl Session {
    pub fn new(edition: Edition, vfs: MemoryVfs) -> Self {
        let mut app = Lf2App::new(edition, false);
        app.vfs = vfs;
        let loaded = app.load_edition_internal(edition, false);
        assert!(loaded > 0, "[{}] edition failed to load", edition.as_str());
        let db = app.db.clone().expect("edition is loaded");
        let players = app.router.control_cfg.players.iter_mut();
        for (player, control) in players.enumerate().take(PLAYERS) {
            for (action, key) in Key::ALL.into_iter().enumerate() {
                control.keys[action + 1] = i32::from(key_code(player, key));
            }
        }
        Self {
            app,
            db,
            held: Default::default(),
            stage: None,
        }
    }

    /// Where the match takes place.
    pub fn background(&self) -> &BackgroundDef {
        let played = self.db.backgrounds.get(self.app.world.bg_index);
        let played = played.filter(|_| self.stage.is_some());
        played.unwrap_or_else(|| arena(&self.db))
    }

    /// Starts the match of `scene` and lets the opening pass.
    pub fn open(&mut self, scene: &Scene) -> Result<(), String> {
        let app = &mut self.app;
        app.reset_input();
        // Nothing an earlier match left behind may show up in this one.
        app.world = WorldState::new(scene.edition);
        app.unlock_lf2net();
        self.held = Default::default();
        self.stage = scene.stage;
        app.router.char_select.slots = [CharSlotUi::default(); 8];
        app.router.char_select.selected_bg_id = arena(&self.db).id;
        if let Some(stage) = scene.stage {
            app.quick_stage(scene.p1 as i32, stage as i32 + STAGE_CHOICE);
            app.world.unlimited_mp = true;
            return Ok(());
        }
        let mut fighters = vec![(scene.p1, 1), (scene.p2, 2)];
        fighters.extend(scene.ally.map(|id| (id, 1)));
        if let Some(seed) = scene.crowd {
            app.world.rng.reseed(seed);
            let roster = roster(&self.db);
            let mut pick = || roster[app.world.rng.next(0, roster.len() as i32) as usize];
            fighters = (0..8).map(|seat| (pick(), seat % 4 + 1)).collect();
        }
        for (seat, (id, team)) in fighters.into_iter().enumerate() {
            let roster_idx = app
                .roster_index_for_id(id as i32)
                .ok_or_else(|| format!("character {id} is not on the roster"))?;
            app.router.char_select.slots[seat] = CharSlotUi {
                joined: true,
                is_human: scene.crowd.is_none(),
                is_ready: true,
                roster_idx,
                team,
                ..Default::default()
            };
        }
        app.router.char_select.selected_mode = GameMode::Vs;
        app.enter_battle_from_loading(false);
        // Moves must not end early for lack of mana.
        app.world.unlimited_mp = true;
        if scene.crowd.is_some() {
            return Ok(());
        }

        let middle = app.world.bg_width / 2;
        let depth = (app.world.bg_zmin + app.world.bg_zmax) / 2;
        let places = [0, scene.gap, -scene.gap];
        for (slot, place) in places.into_iter().enumerate() {
            if !app.world.pool.exists[slot] {
                continue;
            }
            let fighter = &mut app.world.pool.slots[slot];
            fighter.x = middle + place;
            fighter.x_position = f64::from(fighter.x);
            fighter.z = depth;
            fighter.z_position = f64::from(depth);
            if slot != 1 {
                fighter.facing = scene.facing;
                fighter.hp = scene.hp;
            } else {
                fighter.facing = if scene.gap > 0 {
                    FACING_LEFT
                } else {
                    FACING_RIGHT
                };
            }
        }
        app.world.camera_x = (middle - 397).max(0);
        if let Some(item) = scene.item {
            self.drop_item(item, middle, depth)?;
        }
        for _ in 0..OPENING_TICKS {
            self.step();
        }
        Ok(())
    }

    fn drop_item(&mut self, id: u32, x: i32, z: i32) -> Result<(), String> {
        let (file_idx, file) = self
            .db
            .file_by_id(id)
            .ok_or_else(|| format!("there is no item {id}"))?;
        let pool = &mut self.app.world.pool;
        let slot: ObjSlot = pool.find_free_slot(50).ok_or("no free slot")?;
        let item = &mut pool.slots[slot.as_usize()];
        item.reset();
        item.file_idx = file_idx;
        item.weapon_hp = file.weapon_hp;
        (item.x, item.y, item.z) = (x, ITEM_HEIGHT, z);
        item.x_position = f64::from(x);
        item.y_position = f64::from(ITEM_HEIGHT);
        item.z_position = f64::from(z);
        if id == lf2_core::MILK_DAT {
            item.hp = 200;
        }
        pool.exists[slot.as_usize()] = true;
        pool.clear_vrest_for_slot(slot);
        Ok(())
    }

    pub fn set_key(&mut self, player: usize, key: Key, down: bool) {
        self.held[player][key as usize] = down;
        if down {
            self.app.send_vk_down(key_code(player, key));
        } else {
            self.app.send_vk_up(key_code(player, key));
        }
    }

    pub fn is_held(&self, player: usize, key: Key) -> bool {
        self.held[player][key as usize]
    }

    /// Applies the events of `script` due before tick `tick`.
    pub fn press(&mut self, script: &Script, tick: u32) {
        for event in script.0.iter().filter(|event| event.tick == tick) {
            self.set_key(usize::from(event.player), event.key, event.down);
        }
    }

    pub fn step(&mut self) {
        if self.stage.is_some() {
            self.move_on();
        }
        self.app.step_one_tick();
    }

    /// Keeps the fighter alive, walks it to the next part of the stage and ends parts that drag on.
    fn move_on(&mut self) {
        let crossing = self.app.world.stage_go_indicator;
        self.app.world.slots[0].is_human = crossing;
        // Turning up and down gets it around stones and boxes, a jump out from between them. The jump
        // also ends moves that go on for as long as there is mana.
        let ticks = self.app.world.tick_count;
        let turn = ticks / DETOUR_TICKS % 3;
        let leap = turn == 0 && ticks % DETOUR_TICKS < JUMP_PRESS_TICKS;
        let keys = [
            (Key::Right, crossing),
            (Key::Up, crossing && turn == 1),
            (Key::Down, crossing && turn == 2),
            (Key::Jump, crossing && leap),
        ];
        for (key, down) in keys {
            if self.is_held(0, key) != down {
                self.set_key(0, key, down);
            }
        }
        let world = &mut self.app.world;
        let fighter = &mut world.pool.slots[0];
        fighter.hp = fighter.max_hp;
        if world.stage_runtime.phase_ticks < STAGE_PART_TICKS {
            return;
        }
        for waiting in &mut world.stage_runtime.active_queue {
            waiting.remaining_times = 0;
        }
        for slot in FIRST_ENEMY..MAX_OBJECTS {
            if world.pool.slots[slot].team == ENEMY_TEAM {
                world.pool.exists[slot] = false;
            }
        }
    }

    pub fn in_battle(&self) -> bool {
        let stage = &self.app.world.stage_runtime;
        let left = |id| stage.current_stage_id != id || stage.cleared;
        self.app.in_battle() && !self.stage.is_some_and(left)
    }

    pub fn save(&self) -> Snapshot {
        Snapshot {
            world: self.app.world.clone(),
            input: self.app.router.input.clone(),
            held: self.held,
        }
    }

    pub fn load(&mut self, snapshot: &Snapshot) {
        self.app.world.clone_from(&snapshot.world);
        self.app.router.input.clone_from(&snapshot.input);
        self.app.router.scene = SceneId::Battle;
        self.held = snapshot.held;
    }
}
