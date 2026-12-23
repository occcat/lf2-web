//! 1:1 Pure-Rust Headless Battle / Stage / Visual QA Harness
//! (ports `tests/qa_skills.inc`, `tests/qa_stage.inc`, `tests/qa_visual.inc`,
//! `tools/qa_visual_build.py`, and QA-used `main_web.cpp` endpoints).
//!
//! Zero `unsafe`, zero OS/SDL/DOM dependencies. All BMP captures are written directly
//! into `self.vfs` as `/frame-N.bmp` via `Software794x550Renderer::encode_bmp_24bpp()`.

use crate::battle_render::{
    compute_world_visible_opponents, render_battle_world, BattleRenderConfig,
};
use lf2_core::{
    ControlConfig, CtrlAction, Edition, GameMode, MemoryVfs, ObjSlot, ReplayFrame10, VirtualKey,
    FACING_RIGHT, MAX_FRAMES, MAX_OBJECTS, RANDOM_ROSTER_ID, TYPE_CHARACTER, TYPE_CRIMINAL,
};
use lf2_data::{AssetDb, BackgroundDef};
use lf2_gameplay::{
    initiate_grapple, world_process_firzen_fusion, FrameInput, InputState, Object, SimObserver,
    WorldEvent, WorldState,
};
use lf2_render::{Camera, Lf2Renderer, Software794x550Renderer};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Minimal RFC-8259 JSON string escaper matching `main_web.cpp::json_escape`.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 32 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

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

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum QaStageDodge {
    None,
    Retreat,
    QuickAttack,
    Shelter,
}

/// Stateful Stage QA runner matching `tests/qa_stage.inc::qa_stage_run_t`.
#[derive(Clone, Debug, Default)]
pub struct QaStageRun {
    pub ticks: i32,
    pub round_ticks: i32,
    pub snapshot_round: i32,
    pub completed_sections: i32,
    pub last_x: i32,
    pub stuck_ticks: i32,
    pub dead_ticks: i32,
    pub dodge_step: i32,
    pub dodge_attempts: i32,
    pub last_enemy_hp: i32,
    pub last_enemy_count: i32,
    pub idle_combat_ticks: i32,
    pub assisted: bool,
    pub cpu: bool,
    pub wave_goal: u32,
    pub last_hp: i32,
    pub last_stage: u32,
    pub last_phase: u32,
    pub last_wave: u32,
    pub status: String,
}

/// Self-contained pure-Rust QA & Battle-render host (zero `unsafe`).
pub struct QaHost {
    pub vfs: MemoryVfs,
    pub edition: Edition,
    pub db: Option<AssetDb>,
    pub world: WorldState,
    pub renderer: Lf2Renderer,
    pub sw: Software794x550Renderer,
    pub control_cfg: ControlConfig,
    pub p1_preset: i32,

    // Sub-tick key latch state matching app.cpp (256-entry VK table)
    pub key_states: [bool; 256],
    pub key_pressed_since_update: [bool; 256],
    pub key_pending_up: [bool; 256],
    pub fkey_latched: [bool; 12],

    pub in_battle: bool,
    pub active_bg_id: i32,
    pub hitbox_debug: bool,

    // Visual QA capture state (tests/qa_visual.inc)
    pub visual_enabled: bool,
    pub visual_entered: bool,
    pub visual_requested: BTreeSet<u32>,
    pub visual_records: Vec<String>,

    // Stage QA state (tests/qa_stage.inc)
    pub stage_run: QaStageRun,

    // Scratch buffers for C-ABI pointer returns
    pub vfs_read_scratch: Vec<u8>,
    pub json_cstr_buf: Vec<u8>,
}

impl Default for QaHost {
    fn default() -> Self {
        Self::new()
    }
}

impl QaHost {
    pub fn new() -> Self {
        let mut control_cfg = ControlConfig::authentic_defaults();
        control_cfg.apply_web_preset(0, None);
        Self {
            vfs: MemoryVfs::new(),
            edition: Edition::Vanilla,
            db: None,
            world: WorldState::new(Edition::Vanilla),
            renderer: Lf2Renderer::new(),
            sw: Software794x550Renderer::new(),
            control_cfg,
            p1_preset: 0,
            key_states: [false; 256],
            key_pressed_since_update: [false; 256],
            key_pending_up: [false; 256],
            fkey_latched: [false; 12],
            in_battle: false,
            active_bg_id: 99,
            hitbox_debug: false,
            visual_enabled: false,
            visual_entered: false,
            visual_requested: BTreeSet::new(),
            visual_records: Vec::new(),
            stage_run: QaStageRun::default(),
            vfs_read_scratch: Vec::new(),
            json_cstr_buf: b"{}\0".to_vec(),
        }
    }

    /// Stores a UTF-8 JSON string as NUL-terminated bytes in `self.json_cstr_buf`.
    pub fn store_cstr(&mut self, s: &str) -> &[u8] {
        self.json_cstr_buf.clear();
        self.json_cstr_buf.extend_from_slice(s.as_bytes());
        self.json_cstr_buf.push(0);
        &self.json_cstr_buf
    }

    pub fn set_edition_index(&mut self, idx: i32) {
        self.edition = Edition::from_index(idx);
    }

    pub fn apply_p1_preset(&mut self, preset_id: i32) {
        self.p1_preset = preset_id;
        self.control_cfg.apply_web_preset(preset_id, Some(&self.vfs));
    }

    pub fn set_sprite_smoothing(&mut self, enabled: bool) {
        self.renderer.set_sprite_smoothing(enabled);
    }

    pub fn toggle_hitbox_debug(&mut self) -> bool {
        self.hitbox_debug = !self.hitbox_debug;
        self.renderer.set_hitbox_debug(self.hitbox_debug);
        self.hitbox_debug
    }

    pub fn unlock_lf2net(&mut self) {
        self.world.cheat_lf2net = true;
        self.world.cheat_herofighter = true;
    }

    pub fn refill_mp(&mut self) {
        for i in 0..8usize {
            if self.world.pool.exists[i] {
                let o = &mut self.world.pool.slots[i];
                if o.hp > 0 && o.hp < 500 {
                    o.hp = 500;
                    o.dark_hp = 500;
                }
                o.mp = 500;
            }
        }
    }

    pub fn reset_input(&mut self) {
        self.key_states = [false; 256];
        self.key_pressed_since_update = [false; 256];
        self.key_pending_up = [false; 256];
        self.fkey_latched = [false; 12];
    }

    pub fn send_vk_down(&mut self, vk: u8) {
        let idx = vk as usize;
        self.key_states[idx] = true;
        self.key_pressed_since_update[idx] = true;
        self.key_pending_up[idx] = false;
        let f1 = VirtualKey::F1 as u8;
        let f12 = VirtualKey::F12 as u8;
        if vk >= f1 && vk <= f12 {
            self.fkey_latched[(vk - f1) as usize] = true;
        }
    }

    pub fn send_vk_up(&mut self, vk: u8) {
        let idx = vk as usize;
        if self.key_pressed_since_update[idx] {
            self.key_pending_up[idx] = true;
        } else {
            self.key_states[idx] = false;
        }
    }

    pub fn set_key_state(&mut self, vk: u8, down: bool) {
        let idx = vk as usize;
        self.key_states[idx] = down;
        self.key_pressed_since_update[idx] = false;
        self.key_pending_up[idx] = false;
    }

    fn flush_subtick_pending_ups(&mut self) {
        for k in 0..256usize {
            self.key_pressed_since_update[k] = false;
            if self.key_pending_up[k] {
                self.key_states[k] = false;
                self.key_pending_up[k] = false;
            }
        }
    }

    fn sample_player_input(&self, player_idx: usize) -> InputState {
        let ctrl = &self.control_cfg.players[player_idx];
        let down = |k: i32| -> bool {
            (0..256).contains(&k) && self.key_states[k as usize]
        };
        InputState {
            up: down(ctrl.keys[CtrlAction::Up as usize]),
            down: down(ctrl.keys[CtrlAction::Down as usize]),
            left: down(ctrl.keys[CtrlAction::Left as usize]),
            right: down(ctrl.keys[CtrlAction::Right as usize]),
            attack: down(ctrl.keys[CtrlAction::Attack as usize]),
            jump: down(ctrl.keys[CtrlAction::Jump as usize]),
            defend: down(ctrl.keys[CtrlAction::Defend as usize]),
        }
    }

    fn collect_phase0_fkeys(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        // Match app.cpp Phase-0 F-key order: F4, F1, F2, F3, F5, F6, F7, F8, F9
        let order = [
            VirtualKey::F4,
            VirtualKey::F1,
            VirtualKey::F2,
            VirtualKey::F3,
            VirtualKey::F5,
            VirtualKey::F6,
            VirtualKey::F7,
            VirtualKey::F8,
            VirtualKey::F9,
        ];
        for fk in order {
            let vk = fk as u8;
            let fidx = (vk - VirtualKey::F1 as u8) as usize;
            if self.key_states[vk as usize] || self.fkey_latched[fidx] {
                self.key_states[vk as usize] = false;
                self.key_pending_up[vk as usize] = false;
                self.fkey_latched[fidx] = false;
                out.push(vk);
            }
        }
        out
    }

    fn active_bg_def<'a>(&self, db: &'a AssetDb) -> &'a BackgroundDef {
        db.background_by_id(self.active_bg_id)
            .or_else(|| db.backgrounds.get(self.world.bg_index))
            .unwrap_or(&db.default_arena)
    }

    fn build_frame_input(&mut self) -> FrameInput {
        let next_phase = (self.world.input_phase + 1) & 1;
        let fkeys = if next_phase == 0 {
            self.collect_phase0_fkeys()
        } else {
            Vec::new()
        };
        let mut slot_inputs = [None; 8];
        for (p, slot) in slot_inputs.iter_mut().enumerate().take(4) {
            if self.world.slots[p].joined && self.world.slots[p].is_human {
                *slot = Some(self.sample_player_input(p));
            }
        }
        let curtain_action_pressed = self.key_states[VirtualKey::Space as usize]
            || self.key_states[VirtualKey::Return as usize]
            || (0..4).any(|p| {
                let inp = self.sample_player_input(p);
                inp.attack || inp.jump
            });
        FrameInput {
            slot_inputs,
            fkeys,
            curtain_action_pressed,
            ..Default::default()
        }
    }

    /// Advances one battle tick with a custom `SimObserver`, handling ReturnToMenu & bg changes.
    pub fn step_one_tick<O: SimObserver>(&mut self, observer: &mut O) -> Option<ReplayFrame10> {
        if !self.in_battle {
            self.flush_subtick_pending_ups();
            return None;
        }
        let frame_in = self.build_frame_input();
        let rec = {
            let db = self.db.as_ref()?;
            self.world.step_battle_frame(db, &frame_in, observer)
        };
        for ev in &self.world.world_events {
            match ev {
                WorldEvent::BackgroundChanged { bg_index } => {
                    if let Some(db) = self.db.as_ref() {
                        if let Some(bg) = db.backgrounds.get(*bg_index) {
                            self.active_bg_id = bg.id;
                        }
                    }
                }
                WorldEvent::ReturnToMenu => {
                    self.in_battle = false;
                }
                _ => {}
            }
        }
        self.flush_subtick_pending_ups();
        Some(rec)
    }

    pub fn step_one_tick_noop(&mut self) {
        let mut obs = lf2_gameplay::NoopObserver;
        let _ = self.step_one_tick(&mut obs);
    }

    /// Renders the current battle frame into `self.sw` (`794×550` RGBA8888).
    pub fn render_battle(&mut self) {
        let Some(db) = self.db.as_ref() else {
            return;
        };
        let bg = self.active_bg_def(db);
        let cfg = BattleRenderConfig {
            hitbox_debug: self.hitbox_debug,
            ..Default::default()
        };
        render_battle_world(
            &mut self.world,
            db,
            &self.vfs,
            Some(bg),
            &mut self.renderer,
            &mut self.sw,
            &cfg,
        );
    }

    // =========================================================================
    // QA #1: qa_init(edition) -> loaded_file_count (0 on failure)
    // =========================================================================

    pub fn qa_init(&mut self, edition_idx: i32) -> i32 {
        self.edition = Edition::from_index(edition_idx);
        self.renderer.clear_textures();
        self.renderer.set_edition(self.edition);
        self.apply_p1_preset(0);
        self.reset_input();

        match AssetDb::load_from_vfs(
            self.edition,
            &self.vfs,
            "data/data.txt",
            Some("data/stage.dat"),
        ) {
            Ok(db) => {
                let count = db.files.len() as i32;
                self.world = WorldState::new(self.edition);
                if let Some(bg) = db.backgrounds.first() {
                    self.active_bg_id = bg.id;
                    self.world.set_background(bg, 0);
                } else {
                    self.active_bg_id = 99;
                    self.world.set_background(&db.default_arena, 0);
                }
                self.in_battle = false;
                self.db = Some(db);
                count
            }
            Err(_) => {
                self.db = None;
                0
            }
        }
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
    // Web Quick-Start helpers used by QA scripts (qa_skills / qa_stage / qa_rudolf)
    // =========================================================================

    fn roster_index_for_id(&self, id: i32) -> Option<usize> {
        if id < 0 {
            return None;
        }
        let db = self.db.as_ref()?;
        let uid = id as u32;
        db.roster
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, r)| r.id == uid)
            .map(|(i, _)| i)
    }

    fn resolve_roster_char_id(&self, char_id: i32) -> u32 {
        let Some(db) = self.db.as_ref() else {
            return 1;
        };
        if let Some(ridx) = self.roster_index_for_id(char_id) {
            return db.roster[ridx].id;
        }
        db.roster
            .get(1)
            .filter(|r| r.id != RANDOM_ROSTER_ID)
            .map(|r| r.id)
            .or_else(|| db.files.first().map(|f| f.id))
            .unwrap_or(1)
    }

    pub fn quick_vs(&mut self, p1_char_id: i32, p2_char_id: i32, bg_id: i32) {
        let Some(db) = self.db.as_ref() else {
            return;
        };
        let p1 = self.resolve_roster_char_id(p1_char_id);
        let p2 = self.resolve_roster_char_id(p2_char_id);
        let bg = db
            .background_by_id(bg_id)
            .or_else(|| db.backgrounds.first())
            .unwrap_or(&db.default_arena);
        let bg_idx = db
            .backgrounds
            .iter()
            .position(|b| b.id == bg.id)
            .unwrap_or(0);
        let bg_id_resolved = bg.id;
        let bg_clone = bg.clone();

        self.world.reset_match();
        self.world.mode = GameMode::Vs;
        self.world.cheat_lf2net = true;
        self.world.cheat_herofighter = true;
        self.world.slots = Default::default();
        self.world.set_background(&bg_clone, bg_idx);
        self.active_bg_id = bg_id_resolved;

        let z_mid = (bg_clone.zboundary_min + bg_clone.zboundary_max) / 2;
        let db = self.db.as_ref().unwrap();
        self.world.spawn_fighter(db, 0, p1, 1, 250, z_mid, true);
        self.world.spawn_fighter(db, 1, p2, 2, 550, z_mid, false);
        self.in_battle = true;
    }

    pub fn quick_stage(&mut self, p1_char_id: i32, stage_choice: i32) {
        let Some(db) = self.db.as_ref() else {
            return;
        };
        let p1 = self.resolve_roster_char_id(p1_char_id);
        let stage_id = if stage_choice >= 100 {
            (stage_choice - 100) as u32
        } else if stage_choice == 5 {
            50u32
        } else {
            (stage_choice.clamp(0, 4) as u32) * 10
        };
        let bg_idx = if stage_id == 50 {
            0usize
        } else {
            (((stage_id / 10) as i32).clamp(0, 5) + 1) as usize
        };
        let bg_clone = db
            .backgrounds
            .get(bg_idx)
            .or_else(|| db.backgrounds.first())
            .unwrap_or(&db.default_arena)
            .clone();

        self.world.reset_match();
        self.world.mode = GameMode::Stage;
        self.world.cheat_lf2net = true;
        self.world.cheat_herofighter = true;
        self.world.slots = Default::default();
        self.world.set_background(&bg_clone, bg_idx);
        self.active_bg_id = bg_clone.id;
        self.world.survival_runtime.reset();
        self.world.survival_runtime.difficulty =
            lf2_gameplay::SurvivalDifficulty::from_i32(self.world.difficulty.clamp(0, 2));

        let z_mid = (bg_clone.zboundary_min + bg_clone.zboundary_max) / 2;
        let db = self.db.as_ref().unwrap();
        self.world.spawn_fighter(db, 0, p1, 1, 100, z_mid, true);
        self.world.start_stage(db, stage_id);
        self.in_battle = true;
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

        let Ok(bmp) = self.sw.encode_bmp_24bpp() else {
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
                let ally = &mut self.world.pool.slots[2];
                ally.reset();
                ally.file_idx = pfidx;
                ally.team = pteam;
                self.world.pool.exists[2] = true;
                Self::place_obj(ally, px - 25, 0, pz, 0);
                ally.hp = 176;
                Self::pose_obj(ally, 9);
                self.world.pool.slots[0].hp = 176;
                Self::pose_obj(&mut self.world.pool.slots[0], 9);
                let db = self.db.as_ref().unwrap();
                world_process_firzen_fusion(&mut self.world.pool, db, 0);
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
                    let db = self.db.as_ref().unwrap();
                    initiate_grapple(&mut self.world.pool, db, ObjSlot(0), ObjSlot(1))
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
        self.quick_vs(args.from, other, 2);
        // Set dummy slot 1 as human (stationary, no AI interference!)
        self.world.slots[1].joined = true;
        self.world.slots[1].is_human = true;
        self.world.slots[1].team = 2;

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
        let saved = self.world.pool.slots[0].clone();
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
            if facing_u8 != 0 { bg_w - 360 } else { 360 }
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
            let dx_pos = x + if facing_u8 != 0 { -args.distance } else { args.distance };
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
            let extra = &mut self.world.pool.slots[2];
            extra.reset();
            extra.file_idx = target_fidx;
            extra.owner = 1;
            extra.team = 2;
            self.world.pool.exists[2] = true;
            Self::place_obj(extra, dx_p, dy_p, dz_p, facing_u8);
            Self::pose_obj(extra, args.target_frame as u32);
            extra.hp = 1000;
            if let Some(f1) = self.db.as_ref().unwrap().file_idx_by_id(1) {
                self.world.pool.slots[1].file_idx = f1;
            }
        }

        Self::pose_obj(&mut self.world.pool.slots[1], 0);
        if args.grip == 1 {
            let ok = {
                let db = self.db.as_ref().unwrap();
                initiate_grapple(&mut self.world.pool, db, ObjSlot(0), ObjSlot(1))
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
            let _ = write!(out, ",\"allyHp\":{},\"healing\":{}", d.hp, i32::from(healing));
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
        if self.db.is_none() || stage < 0 || character < 0 {
            return 0;
        }
        self.stage_run = QaStageRun {
            assisted: assisted != 0,
            cpu: cpu != 0,
            wave_goal,
            ..Default::default()
        };
        self.reset_input();
        self.world.rng.reset();
        self.world.stage_runtime.reset_hero_bag();
        let table = *self.world.rng.table();
        self.world.rng.load_table(
            &table,
            seed.wrapping_mul(83),
            seed.wrapping_mul(211),
        );
        self.world.difficulty = difficulty;
        self.quick_stage(character, stage + 100);

        let Some(db) = self.db.as_ref() else {
            return 0;
        };
        if !self.in_battle || !self.world.pool.exists[0] {
            return 0;
        }
        let player = &self.world.pool.slots[0];
        let pid_matches = db
            .file(player.file_idx)
            .is_some_and(|f| f.id == character as u32);
        if !pid_matches
            || self.world.stage_runtime.current_stage_id != stage as u32
            || (self.world.stage_runtime.current_phase(&db.stages).is_none()
                && !self.world.is_survival_stage)
        {
            return 0;
        }

        self.stage_run.last_hp = player.hp;
        self.stage_run.last_x = player.x;
        self.stage_run.last_stage = self.world.stage_runtime.current_stage_id;
        self.stage_run.last_phase = self.world.stage_runtime.current_phase;
        self.stage_run.last_wave = self.world.survival_runtime.current_wave;
        1
    }

    fn qa_stage_target(&self, rescue_only: bool) -> Option<(i32, i32)> {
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
            let hostage = file.obj_type == TYPE_CRIMINAL
                && !bdys.is_empty()
                && bdys[0].kind >= 1001;
            let fighter = file.obj_type == TYPE_CHARACTER
                && obj.clone < 0
                && obj.hp > 0
                && !bdys.is_empty();
            if !hostage && (rescue_only || !fighter) {
                continue;
            }
            let dist = (player.x - obj.x).abs() + (player.z - obj.z).abs() * 2;
            if dist < closest {
                closest = dist;
                nearest = Some((obj.x, obj.z));
            }
        }
        nearest
    }

    fn qa_stage_dodge(&mut self, crossing: bool) -> QaStageDodge {
        let Some(db) = self.db.as_ref() else {
            return QaStageDodge::None;
        };
        if !self.world.pool.exists[0] {
            return QaStageDodge::None;
        }
        let p = &self.world.pool.slots[0];
        let is_katian = self.edition == Edition::Kate3
            && db.file(p.file_idx).is_some_and(|f| f.id == 52);
        if !is_katian || self.world.stage_runtime.current_stage_id != 20 {
            return QaStageDodge::None;
        }
        if self.stage_run.dodge_step > 0 {
            return QaStageDodge::QuickAttack;
        }
        let phase = self.world.stage_runtime.current_phase;
        if phase == 51 {
            return QaStageDodge::Shelter;
        }
        if phase != 50 {
            return QaStageDodge::None;
        }
        let bound = self
            .world
            .stage_runtime
            .current_phase(&db.stages)
            .map(|ph| ph.bound)
            .unwrap_or(0);
        let threshold = bound - 120;
        if !crossing && p.x > threshold - 15 {
            return QaStageDodge::Retreat;
        }
        if crossing && p.x >= threshold - 24 && p.facing == FACING_RIGHT && p.frame_id1 <= 11 {
            self.stage_run.dodge_step = 1;
            self.stage_run.dodge_attempts += 1;
            return QaStageDodge::QuickAttack;
        }
        QaStageDodge::None
    }

    fn qa_stage_keyboard(
        &mut self,
        target: Option<(i32, i32)>,
        crossing: bool,
        dodge: QaStageDodge,
    ) {
        let mut right = crossing;
        let mut left = false;
        let mut up = false;
        let mut down = false;
        let mut attack = false;
        let mut jump = false;
        let mut defend = false;

        if dodge != QaStageDodge::None {
            right = false;
            left = dodge == QaStageDodge::Retreat;
            if dodge == QaStageDodge::QuickAttack {
                defend = self.stage_run.dodge_step == 1;
                down = self.stage_run.dodge_step == 2;
                jump = self.stage_run.dodge_step == 3;
                self.stage_run.dodge_step += 1;
                if self.stage_run.dodge_step >= 25 {
                    self.stage_run.dodge_step = 0;
                }
            }
        } else if crossing && self.stage_run.stuck_ticks > 60 {
            let attempt = (self.stage_run.stuck_ticks - 60) % 360;
            up = attempt < 90;
            down = (180..270).contains(&attempt);
            jump = attempt % 30 == 0;
            attack = attempt % 12 == 0;
        } else if !crossing && self.world.pool.exists[0] {
            if let Some((tx, tz)) = target {
                let p = &self.world.pool.slots[0];
                let dx = tx - p.x;
                let dz = tz - p.z;
                let faces_target = (dx >= 0) == (p.facing == FACING_RIGHT);
                let close_x = dx.abs() <= 30;
                let close_z = dz.abs() <= 5;
                if !close_x || !faces_target {
                    left = dx < 0;
                    right = dx >= 0;
                }
                up = dz < -5;
                down = dz > 5;
                attack = close_x && close_z && faces_target && (self.stage_run.ticks % 4) < 2;
                if self.edition == Edition::Kate1
                    && self.stage_run.idle_combat_ticks >= 1000
                    && !close_x
                    && close_z
                    && faces_target
                {
                    let step = self.stage_run.ticks % 240;
                    defend = step == 0 || step == 80;
                    attack = step == 2 || step == 82 || step == 166;
                    up = step == 81;
                    jump = step == 160;
                    if step < 2 || (80..=82).contains(&step) {
                        left = false;
                        right = false;
                    }
                    if step == 1 {
                        left = dx < 0;
                        right = dx >= 0;
                    }
                }
            }
        }

        let keys = self.control_cfg.players[0].keys;
        self.set_key_state(keys[CtrlAction::Right as usize] as u8, right);
        self.set_key_state(keys[CtrlAction::Left as usize] as u8, left);
        self.set_key_state(keys[CtrlAction::Up as usize] as u8, up);
        self.set_key_state(keys[CtrlAction::Down as usize] as u8, down);
        self.set_key_state(keys[CtrlAction::Attack as usize] as u8, attack);
        self.set_key_state(keys[CtrlAction::Jump as usize] as u8, jump);
        self.set_key_state(keys[CtrlAction::Defend as usize] as u8, defend);
    }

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
            if f.obj_type != TYPE_CHARACTER || e.team != 5 || e.clone >= 0 || e.hp <= 0 {
                continue;
            }
            living += 1;
            hp += e.hp;
            if let Some(ref mut out) = details {
                if shown < 12 {
                    if shown > 0 {
                        out.push(',');
                    }
                    shown += 1;
                    let _ = write!(
                        out,
                        "{{\"id\":{},\"hp\":{},\"x\":{},\"y\":{},\"z\":{},\"frame\":{}}}",
                        f.id, e.hp, e.x, e.y, e.z, e.frame_id1
                    );
                }
            }
        }
        (living, hp)
    }

    fn tap_vk(&mut self, vk: u8) {
        self.send_vk_down(vk);
        self.send_vk_up(vk);
    }

    pub fn qa_stage_advance(&mut self, budget: i32, stop_after: i32) -> String {
        let mut events = String::new();
        let mut has_event = false;

        for _ in 0..budget.max(0) {
            if !self.stage_run.status.is_empty() {
                break;
            }
            let crossing = self.world.stage_go_indicator;
            if self.world.pool.exists[0] {
                let px = self.world.pool.slots[0].x;
                if px == self.stage_run.last_x && crossing {
                    self.stage_run.stuck_ticks += 1;
                } else {
                    self.stage_run.stuck_ticks = 0;
                }
                self.stage_run.last_x = px;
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
                }
                self.stage_run.last_enemy_hp = ehp;
                self.stage_run.last_enemy_count = living;
            }

            let rescue = self.world.stage_runtime.phase_ticks > 800;
            let stalled = self.stage_run.idle_combat_ticks >= 1000;
            let target = if self.world.pool.exists[0] && (rescue || !self.stage_run.cpu) {
                self.qa_stage_target(self.stage_run.cpu && !stalled)
            } else {
                None
            };
            let dodge = self.qa_stage_dodge(crossing);
            let human = crossing
                || target.is_some()
                || !self.stage_run.cpu
                || self.world.curtain_active
                || dodge != QaStageDodge::None;
            self.world.slots[0].is_human = human;

            self.qa_stage_keyboard(target, crossing, dodge);
            if self.stage_run.ticks == 0 {
                self.tap_vk(VirtualKey::F5 as u8);
            }
            if self.stage_run.assisted {
                if self.stage_run.ticks == 0 {
                    self.tap_vk(VirtualKey::F6 as u8);
                }
                if self.world.pool.exists[0]
                    && self.world.pool.slots[0].hp < 500
                    && self.world.round_counter == 0
                {
                    self.tap_vk(VirtualKey::F7 as u8);
                }
            }

            self.step_one_tick_noop();
            self.stage_run.ticks += 1;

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
                    "{{\"tick\":{},\"fromStage\":{},\"fromPhase\":{},\"stage\":{},\"phase\":{},\"wave\":{},\"hp\":{}}}",
                    self.stage_run.ticks,
                    self.stage_run.last_stage,
                    self.stage_run.last_phase,
                    stage,
                    phase,
                    wave,
                    self.stage_run.last_hp
                );
                if stage != self.stage_run.last_stage {
                    self.stage_run.completed_sections += 1;
                }
                self.stage_run.idle_combat_ticks = 0;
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

            if self.world.curtain_active && self.world.stage_runtime.cleared {
                self.stage_run.status = "cleared".to_string();
            } else if self.world.is_survival_stage
                && self.stage_run.wave_goal > 0
                && wave > self.stage_run.wave_goal
            {
                self.stage_run.status = "wave-goal".to_string();
            } else if stop_after > 0 && self.stage_run.completed_sections >= stop_after {
                self.stage_run.status = "section-goal".to_string();
            } else if round >= 80
                && self.stage_run.last_hp <= 0
                && !self.world.stage_runtime.cleared
            {
                self.stage_run.status = "defeat".to_string();
            } else if self.stage_run.dead_ticks >= 1800 && crossing {
                self.stage_run.status = "defeat-at-go".to_string();
            } else if self.stage_run.round_ticks >= 180 {
                self.stage_run.status = "ending-stalled".to_string();
            } else if !self.in_battle {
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
            "{{\"status\":\"{status}\",\"ticks\":{},\"stage\":{},\"phase\":{},\"wave\":{},\"phaseTicks\":{},\"goStuckTicks\":{},\"fastForward\":{},\"arenaWidth\":{},\"playerBound\":{},\"hp\":{},\"round\":{},\"go\":{},\"dodgeAttempts\":{},\"f6\":{},\"f7\":{},\"enemies\":{living},\"enemyHp\":{ehp}",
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
            self.world.stage_go_indicator,
            self.stage_run.dodge_attempts,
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
        let _ = write!(out, ",\"enemySample\":[{details}],\"events\":[{events}]}}");
        out
    }

    // =========================================================================
    // QA State JSON Snapshot (matches main_web.cpp::lf2_web_get_state_json)
    // =========================================================================

    pub fn build_state_json(&self) -> String {
        let Some(db) = self.db.as_ref() else {
            return "{}".to_string();
        };
        let abg = self.active_bg_def(db);
        let active_objs = self.world.pool.exists.iter().filter(|&&e| e).count();
        let opponents = compute_world_visible_opponents(&self.world, db, None);

        let mut out = String::with_capacity(1024);
        let _ = write!(
            out,
            "{{\"scene\":{},\"editionIdx\":{},\"p1Preset\":{},\"p1UpVk\":{},\"inBattle\":{},\"paused\":{},\"stageId\":{},\"stagePhase\":{},\"activeBgId\":{},\"activeBgName\":\"{}\",\"activeBgWidth\":{},\"loadedFiles\":{},\"rosterCount\":{},\"bgCount\":{},\"lf2net\":{},\"fastForward\":{},\"unlimitedMp\":{},\"functionLocked\":{},\"functionUnlocked\":{},\"stageMode\":{},\"roundEnding\":{},\"hudVisible\":{},\"functionUses\":[{},{},{},{}],\"hitboxDebug\":{},\"spriteSmoothing\":{},\"activeObjects\":{},\"cameraX\":{},\"battleElapsed\":{}",
            if self.in_battle { 4 } else { 0 },
            self.edition.as_index(),
            self.p1_preset,
            self.control_cfg.players[0].keys[1],
            self.in_battle,
            self.world.battle_paused,
            self.world.stage_runtime.current_stage_id,
            self.world.stage_runtime.current_phase,
            abg.id,
            json_escape(&abg.name),
            abg.width,
            db.files.len(),
            db.roster.len(),
            db.backgrounds.len(),
            self.world.cheat_lf2net,
            self.world.fast_forward,
            self.world.unlimited_mp,
            self.world.fkey_state == 2,
            self.world.can_use_battle_helpers(),
            self.world.mode == GameMode::Stage,
            self.world.round_counter != 0,
            self.world.hud_visible,
            self.world.f6_uses,
            self.world.f7_uses,
            self.world.f8_uses,
            self.world.f9_uses,
            self.hitbox_debug,
            self.renderer.is_sprite_smoothing_enabled(),
            active_objs,
            self.world.camera_x,
            self.world.battle_elapsed
        );

        out.push_str(",\"opponents\":[");
        for (idx, e) in opponents.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"slot\":{},\"hp\":{},\"maxHp\":{},\"x\":{},\"y\":{}}}",
                e.slot, e.hp, e.max_hp, e.x, e.y
            );
        }
        out.push_str("],\"fighters\":[");
        let mut first_f = true;
        for i in 0..8usize {
            if !self.world.pool.exists[i] {
                continue;
            }
            let o = &self.world.pool.slots[i];
            let Some(f) = db.file(o.file_idx) else {
                continue;
            };
            if !first_f {
                out.push(',');
            }
            first_f = false;
            let _ = write!(
                out,
                "{{\"slot\":{i},\"owner\":{},\"id\":{},\"name\":\"{}\",\"team\":{},\"hp\":{},\"mp\":{},\"x\":{},\"y\":{},\"z\":{},\"facing\":{},\"frame\":{},\"wtype\":{},\"follow\":{}}}",
                o.owner,
                f.id,
                json_escape(&f.name),
                o.team,
                o.hp,
                o.mp,
                o.x,
                o.y,
                o.z,
                o.facing,
                o.frame_id1,
                o.weapon_type,
                o.follow_order
            );
        }
        out.push_str("],\"spawnedSample\":[");
        let mut first_s = true;
        let mut shown = 0usize;
        for i in 8..MAX_OBJECTS {
            if shown >= 25 {
                break;
            }
            if !self.world.pool.exists[i] {
                continue;
            }
            let o = &self.world.pool.slots[i];
            let Some(f) = db.file(o.file_idx) else {
                continue;
            };
            if !first_s {
                out.push(',');
            }
            first_s = false;
            shown += 1;
            let _ = write!(
                out,
                "{{\"slot\":{i},\"id\":{},\"type\":{},\"name\":\"{}\",\"hp\":{},\"x\":{},\"y\":{},\"frame\":{}}}",
                f.id,
                f.obj_type,
                json_escape(&f.name),
                o.hp,
                o.x,
                o.y,
                o.frame_id1
            );
        }
        out.push_str("]}");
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
