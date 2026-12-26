//! 1:1 Pure-Rust Headless Battle / Stage / Visual QA Harness
//! (ports `tests/qa_skills.inc`, `tests/qa_stage.inc`, `tests/qa_visual.inc`,
//! `tools/qa_visual_build.py`, and QA-used `main_web.cpp` endpoints).
//!
//! Zero `unsafe`, zero OS/SDL/DOM dependencies. All BMP captures are written directly
//! into `self.vfs` as `/frame-N.bmp` via `Software794x550Renderer::encode_bmp_24bpp()`.

#[cfg(any(test, feature = "qa"))]
use crate::qa_audit::QaAudit;
use lf2_app::{Lf2App, KEY_DOWN, KEY_UP};
use lf2_core::{
    CtrlAction, Edition, ObjSlot, ReplayFrame10, VirtualKey, FACING_RIGHT, MAX_FRAMES, MAX_OBJECTS,
    STATE_FALLING, STATE_LYING, STATE_PICKED_CAUGHT, TYPE_CHARACTER, TYPE_CRIMINAL,
};
use lf2_gameplay::{
    initiate_grapple, starting_slot, world_process_firzen_fusion, ComputerTeam, Object, SimObserver,
};
use lf2_render::Camera;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::ops::{Deref, DerefMut};

/// Re-export of `lf2_app::json_escape` for compatibility.
pub use lf2_app::json_escape;

/// Zero-overhead `SimObserver` used during `qa_skill` to trace frame entries & opoint spawns.
#[derive(Default)]
struct QaSkillObserver {
    entries: Vec<u32>,
    spawned: BTreeSet<u32>,
}

impl SimObserver for QaSkillObserver {
    #[inline]
    fn on_frame_enter(&mut self, slot: ObjSlot, frame: u32) {
        if slot.0 == 0 {
            self.entries.push(frame);
        }
    }

    #[inline]
    fn on_opoint_spawn(&mut self, owner: i32, file_id: u32) {
        if owner == 0 {
            self.spawned.insert(file_id);
        }
    }
}

/// Input parameters for `QaHost::qa_skill` (exact 22-parameter ABI of `tests/qa_skills.inc`).
#[derive(Clone, Debug)]
pub struct QaSkillArgs<'a> {
    pub id: i32,
    pub kind: i32,
    pub from: i32,
    pub trigger: i32,
    pub partner: i32,
    pub source: i32,
    pub facing: i32,
    pub y: i32,
    pub grip: i32,
    pub target_y: i32,
    pub target_z: i32,
    pub can_hit: i32,
    pub moving: i32,
    pub friendly: i32,
    pub sequence: &'a str,
    pub held: i32,
    pub distance: i32,
    pub seed: i32,
    pub limit: i32,
    pub edge_x: i32,
    pub target_id: i32,
    pub target_frame: i32,
}

/// How long the keyboard keeps a stalled fight after the last time it hurt someone.
const TAKEOVER_TICKS: i32 = 600;
/// Ticks without any damage after which the keyboard tries other moves and distances.
const STANDOFF_TICKS: i32 = 150;

/// A player on the way out who gains less than this within a second is stuck.
const CROSSING_STEP: i32 = 30;
/// Being thrown back further than this starts the way out anew.
const CROSSING_SETBACK: i32 = 200;

/// Stateful Stage QA runner matching `tests/qa_stage.inc::qa_stage_run_t`.
#[derive(Clone, Debug, Default)]
pub struct QaStageRun {
    pub ticks: i32,
    pub round_ticks: i32,
    pub snapshot_round: i32,
    pub completed_sections: i32,
    /// Where the player on the way out last made headway, and the ticks since then.
    pub last_x: i32,
    pub stuck_ticks: i32,
    pub dead_ticks: i32,
    /// Ticks left in which the keyboard replaces the AI because their fight had stalled.
    pub takeover: i32,
    pub last_enemy_hp: i32,
    pub last_enemy_count: i32,
    pub idle_combat_ticks: i32,
    pub assisted: bool,
    pub cpu: bool,
    pub wave_goal: u32,
    /// Computers who started on the side of the player. Only with them does a run report on the
    /// team, and a lost match goes on until the score board is up.
    pub allies: usize,
    /// Ticks since the way out opened.
    pub exit_ticks: i32,
    /// The longest that the computers were late at an exit, and that they went on without the player
    /// and without a fight.
    pub longest_wait: ComputerTeam,
    /// Ticks in which the count to the end of the match stood still, because somebody joined after
    /// everybody had fallen: before the score board is up, and behind it.
    pub held_count: i32,
    pub held_board: i32,
    pub last_hp: i32,
    pub last_stage: u32,
    pub last_phase: u32,
    pub last_wave: u32,
    pub status: String,
}

impl QaStageRun {
    /// Follows the player on the way out. Going to and fro on the spot is no headway.
    fn track_crossing(&mut self, crossing: bool, x: i32) {
        let headway = x >= self.last_x + CROSSING_STEP || x < self.last_x - CROSSING_SETBACK;
        if !crossing || headway {
            self.last_x = x;
            self.stuck_ticks = 0;
        } else {
            self.stuck_ticks += 1;
        }
    }
}

/// Keys that get a player out of whatever holds them up, besides the one to the right. The game
/// reads them in every other tick, so each is down for two. How often they repeat has no factor in
/// common with a short loop of frames, or a frame that listens could go by without them each time.
#[derive(Clone, Copy, Debug, Default)]
struct UnstickKeys {
    up: bool,
    down: bool,
    attack: bool,
    jump: bool,
    defend: bool,
}

impl UnstickKeys {
    fn at(attempt: i32) -> Self {
        let step = attempt % 360;
        Self {
            up: step < 90,
            down: (180..270).contains(&step),
            attack: attempt % 13 < 2,
            jump: attempt % 31 < 2,
            // With endless MP some moves only stop when the player defends.
            defend: (15..17).contains(&(attempt % 31)),
        }
    }
}

/// Ticks in which no key goes down after a special move. In the ninja edition a move starts up to 14
/// ticks after its first key, when the guard is over, and any key pressed until then cancels it.
const MOVE_REST_TICKS: i32 = 16;
/// First ticks of the special moves in a round of a standoff. Each takes three keys, one a tick.
const STANDOFF_MOVES: [i32; 3] = [0, 64, 104];

/// Keys for a round of a standoff in which the player makes special moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct StandoffKeys {
    toward: bool,
    up: bool,
    down: bool,
    attack: bool,
    defend: bool,
}

impl StandoffKeys {
    /// Returns `None` while the player walks and punches as usual. The pause before a move lets the
    /// last one end, and after the third there is a short run-up to the jump.
    fn at(step: i32, close: bool) -> Option<Self> {
        let [first, second, third] = STANDOFF_MOVES;
        if (first + 3 + MOVE_REST_TICKS..second - 16).contains(&step) {
            return None;
        }
        Some(Self {
            toward: step == first + 1 || !close && (124..=143).contains(&step),
            up: step == second + 1,
            down: step == third + 1,
            attack: STANDOFF_MOVES.contains(&(step - 2)),
            defend: STANDOFF_MOVES.contains(&step),
        })
    }
}

/// The score board is drawn from this tick of `round_counter` on.
const SCORE_BOARD: i32 = 101;
/// Where `round_counter` stops until a player presses a key.
const SCORE_BOARD_WAITS: i32 = 144;

/// Unified pure-Rust Wasm + QA host wrapping [`Lf2App`] (zero `unsafe`).
pub struct QaHost {
    pub app: Lf2App,

    // Visual QA capture state (tests/qa_visual.inc)
    pub visual_enabled: bool,
    pub visual_entered: bool,
    pub visual_requested: BTreeSet<u32>,
    pub visual_records: Vec<String>,

    // Stage QA state (tests/qa_stage.inc)
    pub stage_run: QaStageRun,
    /// Computers who start the next stage match with the player.
    stage_allies: Vec<i32>,

    /// Per-tick anomaly report, idle until `qa_audit_begin`.
    #[cfg(any(test, feature = "qa"))]
    pub audit: QaAudit,
}

impl Default for QaHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for QaHost {
    type Target = Lf2App;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

impl DerefMut for QaHost {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.app
    }
}

impl QaHost {
    pub fn new() -> Self {
        Self {
            app: Lf2App::new(Edition::Vanilla, true),
            visual_enabled: false,
            visual_entered: false,
            visual_requested: BTreeSet::new(),
            visual_records: Vec::new(),
            stage_run: QaStageRun::default(),
            stage_allies: Vec::new(),
            #[cfg(any(test, feature = "qa"))]
            audit: QaAudit::default(),
        }
    }

    pub fn set_key_state(&mut self, vk: u8, down: bool) {
        let idx = vk as usize;
        self.app.router.input.key_states[idx] = if down { KEY_DOWN } else { KEY_UP };
        self.app.router.input.key_pressed_since_update[idx] = false;
        self.app.router.input.key_pending_up[idx] = false;
    }

    /// Advances one battle tick with a custom `SimObserver`, delegating to `Lf2App`.
    pub fn step_one_tick<O: SimObserver>(&mut self, observer: &mut O) -> Option<ReplayFrame10> {
        let recorded = self.app.step_one_tick_observed(observer);
        #[cfg(any(test, feature = "qa"))]
        self.audit_tick();
        recorded
    }

    pub fn step_one_tick_noop(&mut self) {
        self.app.step_one_tick();
        #[cfg(any(test, feature = "qa"))]
        self.audit_tick();
    }

    #[cfg(any(test, feature = "qa"))]
    fn audit_tick(&mut self) {
        if let Some(db) = self.app.db.as_ref() {
            self.audit.observe(&self.app.world, db);
        }
    }

    /// Starts recording anomalies with the next tick.
    #[cfg(any(test, feature = "qa"))]
    pub fn qa_audit_begin(&mut self) {
        self.audit = QaAudit::begin();
    }

    /// Returns the anomalies seen since `qa_audit_begin` and what is still in the pool.
    #[cfg(any(test, feature = "qa"))]
    pub fn qa_audit_report(&self) -> String {
        match self.app.db.as_ref() {
            Some(db) => self.audit.report(&self.app.world, db),
            None => r#"{"error":"no-db"}"#.to_string(),
        }
    }

    /// Renders the current battle frame.
    pub fn render_battle(&mut self) {
        self.app.render();
    }

    // =========================================================================
    // QA #1: qa_init(edition) -> loaded_file_count (0 on failure)
    // =========================================================================

    pub fn qa_init(&mut self, edition_idx: i32) -> i32 {
        self.app
            .load_edition_internal(Edition::from_index(edition_idx), false)
    }

    // =========================================================================
    // QA #2: qa_ticks(count)
    // =========================================================================

    pub fn qa_ticks(&mut self, count: i32) {
        for _ in 0..count.max(0) {
            self.step_one_tick_noop();
        }
    }

    // =========================================================================
    // QA Combat Helpers (1:1 port of tests/qa_combat.inc)
    // =========================================================================

    /// Starts a match of two human seats, the first against `seat`. Without key presses both stand
    /// still, unlike a computer. Random fighters and a random arena if `player` is negative.
    fn start_duel(&mut self, player: i32, target: i32, seat: usize) {
        let random = player < 0;
        self.app.ensure_ui_sounds_loaded();
        self.app.unlock_lf2net();

        for slot in &mut self.app.router.char_select.slots {
            *slot = lf2_app::CharSlotUi::default();
        }
        let r0 = if random {
            0
        } else {
            self.app.roster_index_for_id(player).unwrap_or(1)
        };
        let r1 = if random {
            0
        } else {
            self.app.roster_index_for_id(target).unwrap_or(1)
        };
        self.app.router.char_select.slots[0] = lf2_app::CharSlotUi {
            joined: true,
            is_human: true,
            is_ready: true,
            roster_idx: r0,
            team: 1,
        };
        self.app.router.char_select.slots[seat] = lf2_app::CharSlotUi {
            joined: true,
            is_human: true,
            is_ready: true,
            roster_idx: r1,
            team: 2,
        };
        self.app.router.char_select.selected_mode = lf2_core::GameMode::Vs;
        self.app.router.char_select.selected_bg_id = if random { -1 } else { 2 };
        self.app.enter_battle_from_loading(false);
    }

    pub fn qa_duel(&mut self, player: i32, target: i32, seat: i32, depth: i32) {
        let seat = seat.clamp(0, 7) as usize;
        self.start_duel(player, target, seat);
        // The two always stand in the same places, whatever the rules for the start of a match say.
        let middle = (self.app.world.bg_zmin + self.app.world.bg_zmax) / 2;
        for (slot, x, z, facing) in [
            (0, 250, middle - 20, 0),
            (seat, 450, middle - 20 + depth, 1),
        ] {
            if self.app.world.pool.exists[slot] {
                let fighter = &mut self.app.world.pool.slots[slot];
                Self::place_obj(fighter, x, 0, z, facing);
                fighter.mp = 500;
            }
        }
    }

    pub fn qa_set_hp(&mut self, idx: i32, hp: i32) {
        if idx >= 0 && (idx as usize) < MAX_OBJECTS && self.app.world.pool.exists[idx as usize] {
            let o = &mut self.app.world.pool.slots[idx as usize];
            o.hp = hp;
            o.dark_hp = hp;
            o.mp = 0;
        }
    }

    pub fn qa_master(&self, idx: i32) -> i32 {
        if idx < 0 || (idx as usize) >= MAX_OBJECTS || !self.app.world.pool.exists[idx as usize] {
            return -1;
        }
        self.app.world.pool.slots[idx as usize].clone
    }

    pub fn qa_p2_multi_clone(&mut self) {
        let second = self.app.world.starters().nth(1);
        if let Some(slot) = second {
            let fighter = &mut self.app.world.pool.slots[slot];
            fighter.frame_id1 = 271;
            fighter.wait_counter = 0;
        }
    }

    pub fn qa_sheet_start(&self, id: i32, index: i32) -> i32 {
        if id < 0 || index < 0 {
            return -1;
        }
        self.app
            .db
            .as_ref()
            .and_then(|db| db.file_by_id(id as u32))
            .and_then(|(_, file)| file.sheets.get(index as usize))
            .map(|sh| sh.start_idx)
            .unwrap_or(-1)
    }

    // =========================================================================
    // QA #7 & #8: qa_visual_select / qa_visual_result / qa_visual_capture / step
    // =========================================================================

    pub fn qa_visual_select(&mut self, frames_csv: &str) {
        self.visual_enabled = true;
        self.visual_entered = false;
        self.visual_requested.clear();
        for tok in frames_csv.split(',') {
            let trimmed = tok.trim();
            if let Ok(frame) = trimmed.parse::<u32>() {
                self.visual_requested.insert(frame);
            }
        }
        for i in 0..self.visual_records.len() {
            let _ = self.vfs.unlink(&format!("/frame-{i}.bmp"));
        }
        self.visual_records.clear();
    }

    pub fn qa_visual_result(&self) -> String {
        let mut out = String::from("[");
        for (i, rec) in self.visual_records.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(rec);
        }
        out.push(']');
        out
    }

    fn qa_visual_capture(&mut self, phase: &str, tick: i32) {
        if !self.visual_enabled || self.visual_records.len() >= 16 {
            return;
        }
        if self.db.is_none() || !self.world.pool.exists[0] {
            return;
        }
        // qa_visual_focus: center the real battle camera on the fixture's attacker
        let p_x = self.world.pool.slots[0].x;
        let mut cam = Camera::default();
        cam.set_stage_width(self.world.bg_width);
        cam.update_target(p_x, 0);
        self.world.camera_x = cam.x;

        self.render_battle();

        let Ok(bmp) = self.app.software_picture().encode_bmp_24bpp() else {
            return;
        };
        let name = format!("/frame-{}.bmp", self.visual_records.len());
        self.vfs.write_file(&name, bmp);

        let Some(db) = self.db.as_ref() else {
            return;
        };
        let p = &self.world.pool.slots[0];
        let Some(pf) = db.file(p.file_idx) else {
            return;
        };
        let pic = pf
            .frames
            .get(p.frame_id1 as usize)
            .map(|f| f.pic as i32)
            .unwrap_or(-1);
        let record = format!(
            "{{\"path\":\"{}\",\"phase\":\"{}\",\"tick\":{},\"fighter\":{},\"frame\":{},\"facing\":{},\"x\":{},\"y\":{},\"palette\":{},\"pic\":{},\"blink\":{}}}",
            name,
            phase,
            tick,
            pf.id,
            p.frame_id1,
            p.facing,
            p.x - self.world.camera_x,
            p.z + p.y,
            p.pic_no_gain,
            pic,
            p.blink_time
        );
        self.visual_records.push(record);
    }

    fn qa_visual_step(&mut self, tick: i32, held: i32, injured: bool, first_hit: bool) {
        if !self.visual_enabled {
            return;
        }
        let fid1 = self.world.pool.slots[0].frame_id1;
        if self.visual_requested.remove(&fid1) {
            self.qa_visual_capture("action", tick);
            self.visual_entered = true;
        }
        if held > 1 && tick == held - 1 {
            self.qa_visual_capture("held", tick);
        }
        if held > 1 && tick == held + 3 {
            self.qa_visual_capture("released", tick);
        }
        if injured && first_hit {
            self.qa_visual_capture("impact", tick);
        }
        if !self.visual_entered && tick == 0 {
            self.qa_visual_capture("first-tick", tick);
        }
    }

    // =========================================================================
    // QA #3: qa_skill(...) — exact 1:1 port of tests/qa_skills.inc
    // =========================================================================

    fn pose_obj(o: &mut Object, frame: u32) {
        o.frame_id1 = frame;
        o.frame_id2 = frame;
        o.frame_id3 = frame;
        o.frame_id4 = frame;
        o.wait_counter = 0;
    }

    fn place_obj(o: &mut Object, x: i32, y: i32, z: i32, facing: u8) {
        o.x = x;
        o.y = y;
        o.z = z;
        o.x_position = f64::from(x);
        o.y_position = f64::from(y);
        o.z_position = f64::from(z);
        o.facing = facing;
        o.x_velocity = 0.0;
        o.y_velocity = 0.0;
        o.z_velocity = 0.0;
        o.blink_time = 0;
    }

    fn set_sequence_keys(&mut self, seq: &str, down: bool) {
        for b in seq.bytes() {
            if down {
                self.send_vk_down(b);
            } else {
                self.send_vk_up(b);
            }
        }
    }

    fn setup_form(&mut self, kind: i32, from: i32, id: i32, trigger: i32, partner: i32) -> bool {
        let Some(db_ref) = self.db.as_ref() else {
            return false;
        };
        if !self.world.pool.exists[0] || !self.world.pool.exists[1] {
            return false;
        }
        let p_id = db_ref
            .file(self.world.pool.slots[0].file_idx)
            .map(|f| f.id as i32);
        if p_id.is_none() || db_ref.file(self.world.pool.slots[1].file_idx).is_none() {
            return false;
        }
        if kind == 0 {
            return p_id == Some(id);
        }

        // Unlisted base forms can only be exercised as fixtures via direct file lookup
        if self.roster_index_for_id(from).is_none() {
            let from_idx = (from >= 0)
                .then(|| self.db.as_ref().unwrap().file_idx_by_id(from as u32))
                .flatten();
            if let Some(fidx) = from_idx {
                self.world.pool.slots[0].file_idx = fidx;
            } else {
                return false;
            }
        }
        let cur_p_id = self
            .db
            .as_ref()
            .unwrap()
            .file(self.world.pool.slots[0].file_idx)
            .map(|f| f.id as i32);
        if cur_p_id != Some(from) {
            return false;
        }
        self.world.pool.slots[0].blink_time = 0;
        self.world.pool.slots[1].blink_time = 0;

        if kind == 5 {
            return cur_p_id == Some(id);
        }

        match kind {
            1 => {
                if trigger < 0 || (trigger as usize) >= MAX_FRAMES {
                    return false;
                }
                let present = self
                    .db
                    .as_ref()
                    .unwrap()
                    .file(self.world.pool.slots[0].file_idx)
                    .is_some_and(|f| f.frames.is_present(trigger));
                if !present {
                    return false;
                }
                // A battle puts the two anywhere, and a frame to change in may grab whoever is near.
                let (player, width) = (self.world.pool.slots[0], self.world.bg_width);
                let away = if player.x < width / 2 { width - 50 } else { 50 };
                let facing = 1 - player.facing;
                Self::place_obj(&mut self.world.pool.slots[1], away, 0, player.z, facing);
                Self::pose_obj(&mut self.world.pool.slots[0], trigger as u32);
                self.step_one_tick_noop();
            }
            2 => {
                let partner_fidx = (partner >= 0)
                    .then(|| self.db.as_ref().unwrap().file_idx_by_id(partner as u32))
                    .flatten();
                let Some(pfidx) = partner_fidx else {
                    return false;
                };
                let (px, pz, pteam) = {
                    let p = &self.world.pool.slots[0];
                    (p.x, p.z, p.team)
                };
                {
                    let ally = &mut self.app.world.pool.slots[2];
                    ally.reset();
                    ally.file_idx = pfidx;
                    ally.team = pteam;
                    Self::place_obj(ally, px - 25, 0, pz, 0);
                    ally.hp = 176;
                    Self::pose_obj(ally, 9);
                }
                self.app.world.pool.exists[2] = true;
                self.app.world.pool.slots[0].hp = 176;
                Self::pose_obj(&mut self.app.world.pool.slots[0], 9);
                let db = self.app.db.as_ref().unwrap();
                world_process_firzen_fusion(&mut self.app.world.pool, db, 0);
                if self.world.pool.slots[0].fusion_partner != Some(ObjSlot(2))
                    || self.world.pool.exists[2]
                {
                    return false;
                }
            }
            3 | 4 => {
                if self.roster_index_for_id(id).is_none() {
                    let id_fidx = (id >= 0)
                        .then(|| self.db.as_ref().unwrap().file_idx_by_id(id as u32))
                        .flatten();
                    if let Some(fidx) = id_fidx {
                        self.world.pool.slots[1].file_idx = fidx;
                    } else {
                        return false;
                    }
                }
                let dummy_id = self
                    .db
                    .as_ref()
                    .unwrap()
                    .file(self.world.pool.slots[1].file_idx)
                    .map(|f| f.id as i32);
                if dummy_id != Some(id) {
                    return false;
                }
                Self::pose_obj(&mut self.world.pool.slots[0], 121);
                let grappled = {
                    let db = self.app.db.as_ref().unwrap();
                    initiate_grapple(&mut self.app.world.pool, db, ObjSlot(0), ObjSlot(1))
                };
                if !grappled {
                    return false;
                }
                self.set_sequence_keys("LKJ", true);
                self.step_one_tick_noop();
                self.set_sequence_keys("LKJ", false);
                for _ in 0..65 {
                    if self.world.pool.slots[0].uid >= 0 {
                        break;
                    }
                    self.step_one_tick_noop();
                }
                if self.world.pool.slots[0].uid != from
                    || self.world.pool.slots[0].transformed_to_id != id
                {
                    return false;
                }
                if kind == 4 {
                    self.step_one_tick_noop();
                    for vk in b"LKJ" {
                        self.send_vk_down(*vk);
                        self.step_one_tick_noop();
                        self.send_vk_up(*vk);
                    }
                    for _ in 0..90 {
                        if self.world.pool.slots[0].uid == -1 {
                            break;
                        }
                        self.step_one_tick_noop();
                    }
                    let back_id = self
                        .db
                        .as_ref()
                        .unwrap()
                        .file(self.world.pool.slots[0].file_idx)
                        .map(|f| f.id as i32);
                    if self.world.pool.slots[0].uid != -1 || back_id != Some(from) {
                        return false;
                    }
                    if trigger < 0 || (trigger as usize) >= MAX_FRAMES {
                        return false;
                    }
                    Self::pose_obj(&mut self.world.pool.slots[0], trigger as u32);
                    self.step_one_tick_noop();
                }
            }
            _ => return false,
        }

        self.world.pool.exists[0]
            && self
                .db
                .as_ref()
                .unwrap()
                .file(self.world.pool.slots[0].file_idx)
                .is_some_and(|f| f.id as i32 == id)
    }

    pub fn qa_skill(&mut self, args: &QaSkillArgs<'_>) -> String {
        if self.db.is_none() {
            return r#"{"error":"no-db"}"#.to_string();
        }
        self.world.rng.reset();
        for _ in 0..(args.seed.rem_euclid(127)) {
            self.world.rng.next(0, 32);
        }
        self.reset_input();

        let other = if args.kind == 3 || args.kind == 4 {
            args.id
        } else {
            1
        };
        let second = self
            .roster_index_for_id(other)
            .or_else(|| self.roster_index_for_id(1));
        if second.is_none() {
            return r#"{"error":"dummy-roster"}"#.to_string();
        }
        self.start_duel(args.from, other, 1);

        if !self.setup_form(args.kind, args.from, args.id, args.trigger, args.partner) {
            return r#"{"error":"form"}"#.to_string();
        }
        if args.kind != 0 {
            self.qa_visual_capture("form", -2);
        }

        // Validate source frame on active form
        let source_ok = args.source >= 0
            && (args.source as usize) < MAX_FRAMES
            && self
                .db
                .as_ref()
                .unwrap()
                .file(self.world.pool.slots[0].file_idx)
                .is_some_and(|f| f.frames.is_present(args.source));
        if !source_ok {
            return r#"{"error":"source"}"#.to_string();
        }

        // Restore P1 & P2 cleanly while retaining identity, palette, copy, and fusion metadata
        let saved = self.world.pool.slots[0];
        {
            let p = &mut self.world.pool.slots[0];
            p.reset();
            p.file_idx = saved.file_idx;
            p.pic_no_gain = saved.pic_no_gain;
            p.uid = saved.uid;
            p.transformed_to_id = saved.transformed_to_id;
            p.fusion_partner = saved.fusion_partner;
            p.fusion_state = saved.fusion_state;
            p.fusion_self_id = saved.fusion_self_id;
            p.fusion_partner_id = saved.fusion_partner_id;
            p.firen_counter = saved.firen_counter;
            p.owner = 0;
            p.team = 1;
        }

        let target_fidx = (args.target_id >= 0)
            .then(|| {
                self.db
                    .as_ref()
                    .unwrap()
                    .file_idx_by_id(args.target_id as u32)
            })
            .flatten();
        let Some(target_fidx) = target_fidx else {
            return r#"{"error":"dummy-file"}"#.to_string();
        };

        let target_frame_ok = args.target_frame >= 0
            && (args.target_frame as usize) < MAX_FRAMES
            && self
                .db
                .as_ref()
                .unwrap()
                .file(target_fidx)
                .is_some_and(|f| f.frames.is_present(args.target_frame));
        if !target_frame_ok {
            return r#"{"error":"dummy-frame"}"#.to_string();
        }

        let friendly = args.friendly != 0;
        let facing_u8 = if args.facing != 0 { 1u8 } else { 0u8 };
        {
            let d = &mut self.world.pool.slots[1];
            d.reset();
            d.file_idx = target_fidx;
            d.owner = 1;
            d.team = if friendly { 1 } else { 2 };
        }
        self.world.pool.exists[1] = true;
        for i in 2..MAX_OBJECTS {
            self.world.pool.exists[i] = false;
        }

        let bg_w = self.world.bg_width;
        let bg_zmin = self.world.bg_zmin;
        let bg_zmax = self.world.bg_zmax;
        let x = if args.edge_x > 0 {
            if facing_u8 != 0 {
                bg_w - args.edge_x
            } else {
                args.edge_x
            }
        } else if bg_w >= 1600 {
            if facing_u8 != 0 {
                bg_w - 360
            } else {
                360
            }
        } else {
            bg_w / 2
        };
        let z = (bg_zmin + bg_zmax) / 2;

        {
            let p = &mut self.world.pool.slots[0];
            Self::place_obj(p, x, args.y, z, facing_u8);
            p.can_hit_flag = args.can_hit as i8;
            if args.moving != 0 {
                p.x_velocity = if facing_u8 != 0 { -8.0 } else { 8.0 };
            }
            Self::pose_obj(p, args.source as u32);
            if args.sequence.is_empty() {
                p.frame_id2 = 0xFFFF;
            }
        }
        {
            let d = &mut self.world.pool.slots[1];
            let dx_pos = x + if facing_u8 != 0 {
                -args.distance
            } else {
                args.distance
            };
            Self::place_obj(d, dx_pos, args.target_y, z + args.target_z, 1 - facing_u8);
        }

        // Auxiliary non-character target (projectile/puppet) placed at slot 2
        let has_extra = self
            .db
            .as_ref()
            .unwrap()
            .file(target_fidx)
            .is_some_and(|f| f.obj_type != TYPE_CHARACTER);
        if has_extra {
            let (dx_p, dy_p, dz_p) = {
                let d = &self.world.pool.slots[1];
                (d.x, d.y, d.z)
            };
            {
                let extra = &mut self.app.world.pool.slots[2];
                extra.reset();
                extra.file_idx = target_fidx;
                extra.owner = 1;
                extra.team = 2;
                Self::place_obj(extra, dx_p, dy_p, dz_p, facing_u8);
                Self::pose_obj(extra, args.target_frame as u32);
                extra.hp = 1000;
            }
            self.app.world.pool.exists[2] = true;
            if let Some(f1) = self.app.db.as_ref().unwrap().file_idx_by_id(1) {
                self.app.world.pool.slots[1].file_idx = f1;
            }
        }

        Self::pose_obj(&mut self.app.world.pool.slots[1], 0);
        if args.grip == 1 {
            let ok = {
                let db = self.app.db.as_ref().unwrap();
                initiate_grapple(&mut self.app.world.pool, db, ObjSlot(0), ObjSlot(1))
            };
            if !ok {
                return r#"{"error":"grapple"}"#.to_string();
            }
        }
        if !has_extra && args.target_frame != 0 {
            Self::pose_obj(&mut self.world.pool.slots[1], args.target_frame as u32);
        }

        self.reset_input();
        let hp_sentinel = 1_000_000i32;
        if friendly {
            let d = &mut self.world.pool.slots[1];
            d.max_hp = 500;
            d.dark_hp = 500;
            d.hp = 250;
            self.world.pool.slots[0].hp = 250;
        } else {
            let d = &mut self.world.pool.slots[1];
            d.max_hp = hp_sentinel;
            d.dark_hp = hp_sentinel;
            d.hp = hp_sentinel;
        }

        self.qa_visual_capture("ready", -1);

        let mut obs = QaSkillObserver::default();
        let mut frames: Vec<u32> = Vec::new();
        let mut hurt = 0i32;
        let mut max_dx = 0i32;
        let mut max_dy = 0i32;
        let mut max_dz = 0i32;
        let mut ticks = 0i32;
        let mut invalid = -1i32;
        let mut auxiliary_damage = 0i32;
        let mut caught = false;
        let mut healing = false;
        let mut invisible = false;

        let mut seq_owned = args.sequence.to_string();
        if (args.kind == 3 || args.kind == 4) && seq_owned == "LKJ" {
            for vk in b"LK" {
                self.send_vk_down(*vk);
                self.step_one_tick_noop();
                self.send_vk_up(*vk);
            }
            seq_owned = "J".to_string();
        }

        self.set_sequence_keys(&seq_owned, true);
        while ticks < args.limit {
            if ticks == args.held {
                self.set_sequence_keys(&seq_owned, false);
            }
            self.step_one_tick(&mut obs);

            let p_alive = self.world.pool.exists[0]
                && self
                    .db
                    .as_ref()
                    .unwrap()
                    .file(self.world.pool.slots[0].file_idx)
                    .is_some();
            let d_alive = self.world.pool.exists[1]
                && self
                    .db
                    .as_ref()
                    .unwrap()
                    .file(self.world.pool.slots[1].file_idx)
                    .is_some();
            if !p_alive || !d_alive {
                break;
            }

            let d_hp_now = self.world.pool.slots[1].hp;
            self.qa_visual_step(ticks, args.held, d_hp_now < hp_sentinel, hurt == 0);

            if !friendly {
                if d_hp_now < hp_sentinel {
                    hurt += hp_sentinel - d_hp_now;
                }
                let d = &mut self.world.pool.slots[1];
                d.hp = hp_sentinel;
                d.dark_hp = hp_sentinel;
            }
            if has_extra && self.world.pool.exists[2] {
                let extra = &self.world.pool.slots[2];
                if self
                    .db
                    .as_ref()
                    .unwrap()
                    .file(extra.file_idx)
                    .is_some_and(|f| f.id as i32 == args.target_id)
                {
                    auxiliary_damage = auxiliary_damage.max(1000 - extra.hp);
                }
            }

            let p = &self.world.pool.slots[0];
            let d = &self.world.pool.slots[1];
            healing |= d.heal_timer > 0 || p.heal_timer > 0;
            invisible |= p.blink_time < -25;
            if d.cpoint_caught == 0 && p.cpoint_catcher == 1 {
                caught = true;
            }

            let p_fid1 = p.frame_id1;
            let frame_valid = (p_fid1 as usize) < MAX_FRAMES
                && self
                    .db
                    .as_ref()
                    .unwrap()
                    .file(p.file_idx)
                    .is_some_and(|f| f.frames.is_present(p_fid1 as i32));
            if !frame_valid {
                invalid = p_fid1 as i32;
                break;
            }

            max_dx = max_dx.max((p.x - x).abs());
            max_dy = max_dy.max((p.y - args.y).abs());
            max_dz = max_dz.max((p.z - z).abs());
            if frames.last().copied() != Some(p_fid1) {
                frames.push(p_fid1);
            }

            let db = self.db.as_ref().unwrap();
            for i in 2..MAX_OBJECTS {
                if !self.world.pool.exists[i] {
                    continue;
                }
                let o = &self.world.pool.slots[i];
                if o.owner == 0 {
                    if let Some(of) = db.file(o.file_idx) {
                        obs.spawned.insert(of.id);
                    }
                }
            }

            if !friendly
                && ticks > args.held.max(36)
                && p_fid1 < 4
                && (hurt > 0 || obs.spawned.is_empty())
            {
                ticks += 1;
                break;
            }
            ticks += 1;
        }

        self.qa_visual_capture("recovery", ticks);
        self.set_sequence_keys(&seq_owned, false);

        let p = &self.world.pool.slots[0];
        let d = &self.world.pool.slots[1];
        let final_id = self
            .db
            .as_ref()
            .and_then(|db| db.file(p.file_idx))
            .map(|f| f.id as i32)
            .unwrap_or(-1);
        let lost = !(self.world.pool.exists[0] && self.world.pool.exists[1]);

        let mut out = String::with_capacity(256);
        out.push_str("{\"entries\":");
        write_u32_array(&mut out, &obs.entries);
        out.push_str(",\"frames\":");
        write_u32_array(&mut out, &frames);
        out.push_str(",\"spawned\":");
        write_u32_iter(&mut out, obs.spawned.iter().copied());
        if has_extra {
            let _ = write!(out, ",\"auxiliaryDamage\":{auxiliary_damage}");
        }
        if friendly {
            let _ = write!(
                out,
                ",\"allyHp\":{},\"healing\":{}",
                d.hp,
                i32::from(healing)
            );
        }
        if invisible {
            out.push_str(",\"invisible\":1");
        }
        let _ = write!(
            out,
            ",\"dx\":{max_dx},\"dy\":{max_dy},\"dz\":{max_dz},\"damage\":{hurt},\"caught\":{},\"mp\":{},\"hp\":{},\"final\":{final_id},\"invalid\":{invalid},\"ticks\":{ticks},\"lost\":{}}}",
            i32::from(caught),
            p.mp_used,
            p.hp,
            i32::from(lost)
        );
        out
    }

    // =========================================================================
    // QA #4, #5, #6: Stage QA exports (exact 1:1 port of tests/qa_stage.inc)
    // =========================================================================

    pub fn qa_stage_phase_count(&self, stage: i32) -> i32 {
        if stage < 0 {
            return 0;
        }
        self.db
            .as_ref()
            .and_then(|db| db.stages.get(stage as u32))
            .map(|st| st.phases.len() as i32)
            .unwrap_or(0)
    }

    /// Computers who take the seats after the player in the next [`Self::qa_stage_start`], as if they
    /// had been chosen in the menu. Later matches start without them.
    pub fn qa_stage_allies(&mut self, characters: &[i32]) {
        self.stage_allies = characters.to_vec();
    }

    /// Starts a stage like [`Lf2App::quick_stage`], with `allies` on the side of the player.
    fn start_stage_with(&mut self, character: i32, allies: &[i32], stage_choice: i32) {
        if allies.is_empty() {
            self.quick_stage(character, stage_choice);
            return;
        }
        self.ensure_ui_sounds_loaded();
        self.unlock_lf2net();
        let team = std::iter::once(character).chain(allies.iter().copied());
        let mut seats = [lf2_app::CharSlotUi::default(); 8];
        for (seat, (slot, id)) in seats.iter_mut().zip(team).enumerate() {
            *slot = lf2_app::CharSlotUi {
                joined: true,
                is_human: seat == 0,
                is_ready: true,
                roster_idx: self.roster_index_for_id(id).unwrap_or(1),
                team: 1,
            };
        }
        self.router.char_select.slots = seats;
        self.router.char_select.selected_mode = lf2_core::GameMode::Stage;
        self.router.char_select.selected_stage_choice = stage_choice;
        self.enter_battle_from_loading(false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn qa_stage_start(
        &mut self,
        character: i32,
        stage: i32,
        difficulty: i32,
        seed: u32,
        assisted: i32,
        cpu: i32,
        wave_goal: u32,
    ) -> i32 {
        let allies = std::mem::take(&mut self.stage_allies);
        if self.db.is_none() || stage < 0 || character < 0 {
            return 0;
        }
        // Summons and templates never appear in the character menu, so nobody can play them.
        let mut team = std::iter::once(&character).chain(&allies);
        if team.any(|&id| self.roster_index_for_id(id).is_none()) {
            return -1;
        }
        self.stage_run = QaStageRun {
            assisted: assisted != 0,
            cpu: cpu != 0,
            wave_goal,
            allies: allies.len(),
            ..Default::default()
        };
        self.reset_input();
        self.world.rng.reset();
        self.world.stage_runtime.reset_hero_bag();
        let table = *self.world.rng.table();
        self.world
            .rng
            .load_table(&table, seed.wrapping_mul(83), seed.wrapping_mul(211));
        self.router.char_select.difficulty = difficulty;
        self.world.difficulty = difficulty;
        self.start_stage_with(character, &allies, stage + 100);

        let Some(db) = self.app.db.as_ref() else {
            return 0;
        };
        if !self.app.in_battle() || !self.app.world.pool.exists[0] {
            return 0;
        }
        let player = &self.app.world.pool.slots[0];
        let pid_matches = db
            .file(player.file_idx)
            .is_some_and(|f| f.id == character as u32);
        if !pid_matches
            || self.app.world.stage_runtime.current_stage_id != stage as u32
            || (self
                .app
                .world
                .stage_runtime
                .current_phase(&db.stages)
                .is_none()
                && !self.app.world.is_survival_stage)
        {
            return 0;
        }

        let (p_hp, p_x) = (player.hp, player.x);
        self.stage_run.last_hp = p_hp;
        self.stage_run.last_x = p_x;
        self.stage_run.last_stage = self.app.world.stage_runtime.current_stage_id;
        self.stage_run.last_phase = self.app.world.stage_runtime.current_phase;
        self.stage_run.last_wave = self.app.world.survival_runtime.current_wave;
        1
    }

    /// Position of the nearest hostage or enemy, and whether it is up in the air. A
    /// character that stands with 0 HP counts as well: it came on like that, or blocked its last
    /// hit. Kate's third edition hides one in the air, and knocking it down ends a break. In a
    /// stalled fight enemies go first, because some hostages only talk however often they are hit.
    fn qa_stage_target(&self, rescue_only: bool) -> Option<(i32, i32, bool)> {
        let db = self.db.as_ref()?;
        if !self.world.pool.exists[0] {
            return None;
        }
        let player = &self.world.pool.slots[0];
        let mut nearest = None;
        let mut closest = 100_000i32;

        for i in 8..MAX_OBJECTS {
            if !self.world.pool.exists[i] {
                continue;
            }
            let obj = &self.world.pool.slots[i];
            if obj.team != 5 || obj.y < -100 {
                continue;
            }
            let Some(file) = db.file(obj.file_idx) else {
                continue;
            };
            let Some(frame) = file.frames.get(obj.frame_id1 as usize) else {
                continue;
            };
            let bdys = frame.bdys(&file.frames);
            let hostage =
                file.obj_type == TYPE_CRIMINAL && !bdys.is_empty() && bdys[0].kind >= 1001;
            let down = matches!(
                frame.state,
                STATE_FALLING | STATE_LYING | STATE_PICKED_CAUGHT
            );
            let fighter = file.obj_type == TYPE_CHARACTER
                && obj.clone < 0
                && (obj.hp > 0 || !down)
                && !bdys.is_empty();
            if !hostage && (rescue_only || !fighter) {
                continue;
            }
            let mut dist = (player.x - obj.x).abs() + (player.z - obj.z).abs() * 2;
            if hostage && self.stage_run.takeover > 0 {
                dist += 50_000;
            }
            if dist < closest {
                closest = dist;
                let above = bdys.iter().all(|b| b.y + b.h < frame.centery - 90);
                nearest = Some((obj.x, obj.z, !hostage && above));
            }
        }
        nearest
    }

    /// Three stages of Kate's third edition are games of their own. In their last phase a character
    /// with 0 HP congratulates the players and strikes them all down, which brings up the scores.
    fn qa_stage_finale(&self) -> bool {
        const FINAL_SCORE: i32 = 342;
        let runtime = &self.world.stage_runtime;
        self.edition() == Edition::Kate3
            && (self.db.as_ref())
                .and_then(|db| runtime.current_phase(&db.stages))
                .is_some_and(|phase| phase.enemies.iter().any(|enemy| enemy.act == FINAL_SCORE))
    }

    fn qa_stage_keyboard(&mut self, target: Option<(i32, i32, bool)>, crossing: bool) {
        let mut right = crossing;
        let mut left = false;
        let mut up = false;
        let mut down = false;
        let mut attack = false;
        let mut jump = false;
        let mut defend = false;

        if crossing && self.stage_run.stuck_ticks > 60 {
            let keys = UnstickKeys::at(self.stage_run.stuck_ticks - 60);
            (up, down) = (keys.up, keys.down);
            (attack, jump, defend) = (keys.attack, keys.jump, keys.defend);
        } else if self.world.stage_runtime.cleared {
            // The next chapter waits for a key.
            attack = self.stage_run.ticks % 4 < 2;
        } else if !crossing && self.world.pool.exists[0] {
            if let Some((tx, tz, above)) = target {
                let p = &self.world.pool.slots[0];
                let dx = tx - p.x;
                let dz = tz - p.z;
                let faces_target = (dx >= 0) == (p.facing == FACING_RIGHT);
                let close_x = dx.abs() <= 30;
                let close_z = dz.abs() <= 5;
                if close_z && dx.abs() <= 8 {
                    // Turning around on top of a target would never end, so walk through it.
                    left = p.facing != FACING_RIGHT;
                    right = !left;
                } else if !close_x || !faces_target {
                    left = dx < 0;
                    right = dx >= 0;
                }
                up = dz < -5;
                down = dz > 5;
                attack = close_x && close_z && faces_target && (self.stage_run.ticks % 4) < 2;
                if above {
                    // Get past it, turn around and jump straight up in front of it.
                    let there = (12..=45).contains(&dx.abs()) && faces_target;
                    let takes_off = matches!(p.frame_id1, 210 | 211);
                    let walk = p.y == 0 && !there && !takes_off;
                    let wall = p.x <= 5 || p.x + 5 >= self.world.stage_player_x_bound;
                    // Far enough to be in front of it after a step of the fastest fighters.
                    let turn = !faces_target && (dx.abs() > 35 || wall);
                    right = walk && (turn != (p.facing == FACING_RIGHT));
                    left = walk && !right;
                    let blocked = p.blocked_left || p.blocked_right;
                    // Stones also stand in the way of walking up and down. Jump over them, or pick
                    // them up and throw them away.
                    let detour = !close_z && self.stage_run.ticks % 240 < 2;
                    let clears = !close_z && (120..124).contains(&(self.stage_run.ticks % 240));
                    let strikes = ((there && close_z) || blocked) && self.stage_run.ticks % 4 < 2;
                    jump = p.y == 0 && (strikes || detour);
                    // Nobody jumps with a stone in their hands.
                    let carries = matches!(p.frame_id1, 12..=18);
                    attack = (p.y < -60 || carries || clears) && self.stage_run.ticks % 4 < 2;
                    // Not everybody jumps high enough. Every other time, try the moves that rise.
                    let rises = self.stage_run.ticks % 480 >= 240;
                    if rises && there && close_z && !carries {
                        jump = false;
                        match self.stage_run.ticks % 120 {
                            0 | 60 => defend = true,
                            1 | 61 => up = true,
                            2 => attack = true,
                            62 => jump = true,
                            _ => {}
                        }
                    }
                }
                let step = self.stage_run.ticks % 240;
                let runs_in = self.stage_run.ticks % 480 >= 240;
                // Fast fighters have to strike earlier, so every round tries another moment.
                let early = self.stage_run.ticks / 480 % 4;
                let standoff = !above
                    && self.stage_run.takeover > 0
                    && self.stage_run.idle_combat_ticks >= STANDOFF_TICKS;
                if standoff && step >= 170 {
                    // Archers neither turn nor shoot at this range. Stepping back wakes them up,
                    // and it gives a phase boundary or a wall the room for another approach.
                    left = dx >= 0;
                    right = !left;
                    attack = false;
                    defend = step == 200;
                } else if standoff && close_z && step < 170 {
                    // Punches do not reach everybody. Take turns with a running attack, three
                    // special moves and an attack at the end of a jump.
                    if runs_in {
                        let runs = matches!(step, 0..=3 | 8..=60) && dx.abs() > 8;
                        (left, right) = (runs && dx < 0, runs && dx >= 0);
                        (up, down) = (false, false);
                        attack =
                            matches!(step, 8..=60) && dx.abs() <= 60 + 40 * early && step % 4 < 2;
                    } else if let Some(keys) = StandoffKeys::at(step, close_x) {
                        (left, right) = (keys.toward && dx < 0, keys.toward && dx >= 0);
                        (up, down) = (keys.up, keys.down);
                        (attack, defend) = (keys.attack, keys.defend);
                    }
                    jump = step == 140;
                    if p.y < 0 && p.y_velocity > 0.0 {
                        attack = p.y > -50 - 15 * early;
                    }
                }
            }
        }

        let keys = self.router.control_cfg.players[0].keys;
        self.set_key_state(keys[CtrlAction::Right as usize] as u8, right);
        self.set_key_state(keys[CtrlAction::Left as usize] as u8, left);
        self.set_key_state(keys[CtrlAction::Up as usize] as u8, up);
        self.set_key_state(keys[CtrlAction::Down as usize] as u8, down);
        self.set_key_state(keys[CtrlAction::Attack as usize] as u8, attack);
        self.set_key_state(keys[CtrlAction::Jump as usize] as u8, jump);
        self.set_key_state(keys[CtrlAction::Defend as usize] as u8, defend);
    }

    /// Number and HP of the living enemies. `details` lists everybody who keeps the phase from
    /// ending, which includes the dead until they are gone.
    fn qa_stage_enemies(&self, mut details: Option<&mut String>) -> (i32, i32) {
        let Some(db) = self.db.as_ref() else {
            return (0, 0);
        };
        let (mut living, mut hp, mut shown) = (0i32, 0i32, 0i32);
        for i in 8..MAX_OBJECTS {
            if !self.world.pool.exists[i] {
                continue;
            }
            let e = &self.world.pool.slots[i];
            let Some(f) = db.file(e.file_idx) else {
                continue;
            };
            if f.obj_type != TYPE_CHARACTER || e.team != 5 {
                continue;
            }
            if e.clone < 0 && e.hp > 0 {
                living += 1;
                hp += e.hp;
            }
            if let Some(ref mut out) = details {
                if shown < 12 {
                    if shown > 0 {
                        out.push(',');
                    }
                    shown += 1;
                    let _ = write!(
                        out,
                        "{{\"id\":{},\"hp\":{},\"maxHp\":{},\"clone\":{},\"x\":{},\"y\":{},\"z\":{},\"frame\":{}}}",
                        f.id, e.hp, e.max_hp, e.clone, e.x, e.y, e.z, e.frame_id1
                    );
                }
            }
        }
        (living, hp)
    }

    /// The seats of the team and the object slots they started in.
    fn qa_team_slots(&self) -> impl Iterator<Item = (usize, usize)> {
        (0..=self.stage_run.allies).map(|seat| (seat, starting_slot(seat, seat == 0)))
    }

    /// Computers of the team who are still on their feet.
    fn qa_allies_standing(&self) -> usize {
        let pool = &self.world.pool;
        self.qa_team_slots()
            .skip(1)
            .filter(|&(_, slot)| pool.exists[slot] && pool.slots[slot].hp > 0)
            .count()
    }

    /// Everybody of the team with what the score board says about them. Somebody who is not there has
    /// no `id`; `fused` tells whether they are part of another fighter at the moment.
    fn qa_team(&self) -> String {
        let pool = &self.world.pool;
        let mut out = String::from("[");
        for (seat, slot) in self.qa_team_slots() {
            if seat > 0 {
                out.push(',');
            }
            let _ = write!(out, "{{\"seat\":{seat},\"slot\":{slot}");
            let object = &pool.slots[slot];
            let file = self.db.as_ref().and_then(|db| db.file(object.file_idx));
            if let Some(file) = file.filter(|_| pool.exists[slot]) {
                let _ = write!(
                    out,
                    ",\"id\":{},\"hp\":{},\"x\":{},\"y\":{},\"z\":{},\"frame\":{},\"kills\":{},\"attack\":{},\"lost\":{},\"mp\":{},\"picked\":{}}}",
                    file.id,
                    object.hp,
                    object.x,
                    object.y,
                    object.z,
                    object.frame_id1,
                    object.kills as i32,
                    object.total_attack as i32,
                    object.hp_lost as i32,
                    object.mp_used as i32,
                    object.get_weapon_counter as i32
                );
            } else {
                let fused = (0..MAX_OBJECTS).any(|other| {
                    pool.exists[other]
                        && pool.slots[other].fusion_state == 1
                        && pool.slots[other].fusion_partner == Some(ObjSlot(slot as u16))
                });
                let _ = write!(out, ",\"id\":null,\"fused\":{fused}}}");
            }
        }
        out.push(']');
        out
    }

    fn tap_vk(&mut self, vk: u8) {
        self.send_vk_down(vk);
        self.send_vk_up(vk);
    }

    pub fn qa_stage_advance(&mut self, budget: i32, stop_after: i32) -> String {
        let mut events = String::new();
        let mut has_event = false;
        let mut boards = Vec::new();
        let team = self.stage_run.allies > 0;

        for _ in 0..budget.max(0) {
            if !self.stage_run.status.is_empty() {
                break;
            }
            let crossing = self.world.stage_exit_open;
            if self.world.pool.exists[0] {
                let px = self.world.pool.slots[0].x;
                self.stage_run.track_crossing(crossing, px);
            } else {
                self.stage_run.stuck_ticks = 0;
            }

            if self.stage_run.ticks % 30 == 0 {
                let (living, ehp) = self.qa_stage_enemies(None);
                if ehp == self.stage_run.last_enemy_hp && living == self.stage_run.last_enemy_count
                {
                    self.stage_run.idle_combat_ticks += 30;
                } else {
                    self.stage_run.idle_combat_ticks = 0;
                    if self.stage_run.takeover > 0 {
                        self.stage_run.takeover = TAKEOVER_TICKS;
                    }
                }
                self.stage_run.last_enemy_hp = ehp;
                self.stage_run.last_enemy_count = living;
            }

            let rescue = self.world.stage_runtime.phase_ticks > 800;
            // The AI ignores targets that lie still. Once a fight has stalled, the keyboard keeps
            // it until nothing was hurt for a while.
            if self.stage_run.idle_combat_ticks >= 1000 {
                self.stage_run.takeover = TAKEOVER_TICKS;
            } else {
                self.stage_run.takeover = (self.stage_run.takeover - 1).max(0);
            }
            let stalled = self.stage_run.takeover > 0;
            let target = if self.world.pool.exists[0] && (rescue || !self.stage_run.cpu) {
                self.qa_stage_target(self.stage_run.cpu && !stalled)
            } else {
                None
            };
            let mut human =
                crossing || target.is_some() || !self.stage_run.cpu || self.world.curtain_active;
            // It takes a key of the player to go on to the next chapter.
            human |= team && self.world.stage_runtime.cleared;
            self.world.slots[0].is_human = human;

            self.qa_stage_keyboard(target, crossing);
            if self.stage_run.ticks == 0 {
                self.tap_vk(VirtualKey::F5 as u8);
            }
            if self.stage_run.assisted {
                // Without F6: some enemies only stop their beam when they run out of MP.
                let hurt = self.world.pool.exists[0]
                    && self.world.pool.slots[0].hp < 500
                    && self.world.round_counter == 0
                    && !self.qa_stage_finale();
                if hurt && self.world.input_phase == 1 {
                    self.tap_vk(VirtualKey::F7 as u8);
                } else if hurt && self.world.pool.slots[0].hp <= 0 {
                    // Function keys are read in every other tick. By the next one the match would
                    // be lost, and F7 starts a lost match all over.
                    self.world.pool.slots[0].hp = 1;
                }
            }

            self.stage_run.exit_ticks = if crossing {
                self.stage_run.exit_ticks + 1
            } else {
                0
            };
            // Everybody gets up again in the next section, so look who had fallen before it starts.
            let fallen = self.stage_run.dead_ticks;
            let standing = self.qa_allies_standing();
            let last_round = self.world.round_counter;
            let was_cleared = self.world.stage_runtime.cleared;
            self.step_one_tick_noop();
            self.stage_run.ticks += 1;

            let now = self.world.computer_team;
            let longest = &mut self.stage_run.longest_wait;
            longest.late = longest.late.max(now.late);
            longest.idle = longest.idle.max(now.idle);

            let stage = self.world.stage_runtime.current_stage_id;
            let phase = self.world.stage_runtime.current_phase;
            let wave = self.world.survival_runtime.current_wave;
            let round = self.world.round_counter;
            self.stage_run.last_hp = if self.world.pool.exists[0] {
                self.world.pool.slots[0].hp
            } else {
                0
            };
            self.stage_run.dead_ticks = if self.stage_run.last_hp <= 0 {
                self.stage_run.dead_ticks + 1
            } else {
                0
            };

            if stage != self.stage_run.last_stage
                || phase != self.stage_run.last_phase
                || wave != self.stage_run.last_wave
            {
                if has_event {
                    events.push(',');
                }
                has_event = true;
                let _ = write!(
                    events,
                    "{{\"tick\":{},\"fromStage\":{},\"fromPhase\":{},\"stage\":{},\"phase\":{},\"wave\":{},\"hp\":{}",
                    self.stage_run.ticks,
                    self.stage_run.last_stage,
                    self.stage_run.last_phase,
                    stage,
                    phase,
                    wave,
                    self.stage_run.last_hp
                );
                if team {
                    let exit = self.stage_run.exit_ticks;
                    let _ = write!(
                        events,
                        ",\"down\":{fallen},\"standing\":{standing},\"exit\":{exit}"
                    );
                }
                events.push('}');
                if stage != self.stage_run.last_stage {
                    self.stage_run.completed_sections += 1;
                }
                self.stage_run.idle_combat_ticks = 0;
                self.stage_run.takeover = 0;
                self.stage_run.last_stage = stage;
                self.stage_run.last_phase = phase;
                self.stage_run.last_wave = wave;
            }

            if round == self.stage_run.snapshot_round && round > 0 {
                self.stage_run.round_ticks += 1;
            } else {
                self.stage_run.snapshot_round = round;
                self.stage_run.round_ticks = 0;
            }

            if round == last_round && (1..SCORE_BOARD).contains(&round) {
                self.stage_run.held_count += 1;
            } else if round == last_round && (SCORE_BOARD..SCORE_BOARD_WAITS).contains(&round) {
                self.stage_run.held_board += 1;
            }
            // A board that went up when everybody had fallen may still be there at the end of the chapter.
            let cleared = self.world.stage_runtime.cleared;
            if team && round >= SCORE_BOARD && (last_round < SCORE_BOARD || cleared && !was_cleared)
            {
                boards.push(format!(
                    "{{\"tick\":{},\"stage\":{stage},\"cleared\":{cleared},\"rows\":{}}}",
                    self.stage_run.ticks,
                    self.qa_team()
                ));
            }

            let over = if team { SCORE_BOARD_WAITS } else { 80 };
            if self.world.curtain_active && self.world.stage_runtime.cleared {
                self.stage_run.status = "cleared".to_string();
            } else if self.world.is_survival_stage
                && self.stage_run.wave_goal > 0
                && wave > self.stage_run.wave_goal
            {
                self.stage_run.status = "wave-goal".to_string();
            } else if stop_after > 0 && self.stage_run.completed_sections >= stop_after {
                self.stage_run.status = "section-goal".to_string();
            } else if round >= over
                && self.stage_run.last_hp <= 0
                && !self.world.stage_runtime.cleared
            {
                let finale = self.qa_stage_finale();
                self.stage_run.status = if finale { "finale" } else { "defeat" }.to_string();
            } else if self.stage_run.dead_ticks >= 1800 && crossing && !team {
                self.stage_run.status = "defeat-at-go".to_string();
            } else if self.stage_run.round_ticks >= 180 && round >= SCORE_BOARD_WAITS {
                // Earlier the count only stands still because somebody is on their feet again.
                self.stage_run.status = "ending-stalled".to_string();
            } else if !self.in_battle() {
                self.stage_run.status = "left-battle".to_string();
            }
        }

        let mut details = String::new();
        let (living, ehp) = self.qa_stage_enemies(Some(&mut details));
        let status = if self.stage_run.status.is_empty() {
            "running"
        } else {
            &self.stage_run.status
        };

        let mut out = String::with_capacity(512);
        let _ = write!(
            out,
            "{{\"status\":\"{status}\",\"ticks\":{},\"stage\":{},\"phase\":{},\"wave\":{},\"phaseTicks\":{},\"goStuckTicks\":{},\"fastForward\":{},\"arenaWidth\":{},\"playerBound\":{},\"hp\":{},\"round\":{},\"go\":{},\"f6\":{},\"f7\":{},\"enemies\":{living},\"enemyHp\":{ehp}",
            self.stage_run.ticks,
            self.stage_run.last_stage,
            self.stage_run.last_phase,
            self.stage_run.last_wave,
            self.world.stage_runtime.phase_ticks,
            self.stage_run.stuck_ticks,
            self.world.fast_forward,
            self.world.bg_width,
            self.world.stage_player_x_bound,
            self.stage_run.last_hp,
            self.world.round_counter,
            self.world.stage_exit_open,
            self.world.f6_uses,
            self.world.f7_uses
        );
        if self.world.pool.exists[0] {
            let p = &self.world.pool.slots[0];
            if let Some(pf) = self.db.as_ref().and_then(|db| db.file(p.file_idx)) {
                let _ = write!(
                    out,
                    ",\"player\":{{\"id\":{},\"mp\":{},\"x\":{},\"y\":{},\"z\":{},\"blockedRight\":{},\"frame\":{}}}",
                    pf.id,
                    p.mp,
                    p.x,
                    p.y,
                    p.z,
                    i32::from(p.blocked_right),
                    p.frame_id1
                );
            }
        }
        if team {
            let run = &self.stage_run;
            let exit_at = self.world.stage_runtime.bound.min(self.world.bg_width);
            let _ = write!(
                out,
                ",\"down\":{},\"exit\":{},\"exitAt\":{exit_at},\"heldCount\":{},\"heldBoard\":{},\"late\":{},\"idle\":{},\"team\":{},\"boards\":[{}]",
                run.dead_ticks,
                run.exit_ticks,
                run.held_count,
                run.held_board,
                run.longest_wait.late,
                run.longest_wait.idle,
                self.qa_team(),
                boards.join(",")
            );
        }
        let _ = write!(out, ",\"enemySample\":[{details}],\"events\":[{events}]}}");
        out
    }
}

fn write_u32_array(out: &mut String, values: &[u32]) {
    write_u32_iter(out, values.iter().copied());
}

fn write_u32_iter(out: &mut String, iter: impl IntoIterator<Item = u32>) {
    out.push('[');
    for (idx, v) in iter.into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(out, "{v}");
    }
    out.push(']');
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game reads the keys in every other tick, and a run may get stuck in either of the two.
    #[test]
    fn a_stuck_player_presses_every_key_whichever_tick_is_read() {
        for first in 0..2 {
            let read = |key: fn(UnstickKeys) -> bool| {
                (first..360)
                    .step_by(2)
                    .any(|tick| key(UnstickKeys::at(tick)))
            };
            assert!(read(|keys| keys.up) && read(|keys| keys.down));
            assert!(read(|keys| keys.attack), "attack from tick {first}");
            assert!(read(|keys| keys.jump), "jump from tick {first}");
            assert!(read(|keys| keys.defend), "defend from tick {first}");
        }
    }

    /// Some moves listen in a single frame of their loop, as the running dog of the ninja edition does.
    #[test]
    fn a_key_meets_the_one_frame_of_a_loop_that_listens() {
        for length in 1..=30 {
            // In a loop of even length only the frames in step with the reading of keys ever listen.
            let ticks = (0..length).step_by(if length % 2 == 0 { 2 } else { 1 });
            for listening in ticks {
                let met = |key: fn(UnstickKeys) -> bool| {
                    (0..3000)
                        .step_by(2)
                        .any(|tick| tick % length == listening && key(UnstickKeys::at(tick)))
                };
                assert!(met(|keys| keys.jump), "jump, {listening} of {length}");
                assert!(met(|keys| keys.defend), "defend, {listening} of {length}");
                assert!(
                    length % 13 == 0 || met(|keys| keys.attack),
                    "attack, {listening} of {length}"
                );
            }
        }
    }

    #[test]
    fn no_key_goes_down_while_a_special_move_waits_to_start() {
        for close in [false, true] {
            let at = |step| StandoffKeys::at(step, close).expect("not left to the usual keys");
            for first in STANDOFF_MOVES {
                assert!(at(first).defend && at(first + 2).attack);
                let middle = at(first + 1);
                assert!(middle.toward || middle.up || middle.down);
                for step in first + 3..first + 3 + MOVE_REST_TICKS {
                    assert_eq!(at(step), StandoffKeys::default(), "tick {step}");
                }
            }
            assert_eq!(at(130).toward, !close, "the run-up to the jump");
            assert_eq!(StandoffKeys::at(30, close), None, "walking and punching");
        }
    }

    #[test]
    fn only_headway_to_the_right_counts_on_the_way_out() {
        let mut run = QaStageRun::default();
        for x in [100, 400, 90] {
            run.track_crossing(false, x);
            assert_eq!((run.last_x, run.stuck_ticks), (x, 0), "still fighting");
        }
        for step in 1..=40 {
            run.track_crossing(true, 90 + step * 4);
            assert!(run.stuck_ticks < 8, "walking");
        }
        let stuck = run.stuck_ticks;
        for tick in 1..=100 {
            run.track_crossing(true, 250 + tick % 10);
        }
        assert_eq!(run.stuck_ticks, stuck + 100, "to and fro on the spot");
        run.track_crossing(true, 20);
        assert_eq!(run.stuck_ticks, 0, "thrown back to the start");
    }
}
