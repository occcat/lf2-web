//! Character Select scene (`SceneId::CharSelect`): 3 sub-phases (`Players`, `CpuCount`,
//! `MatchOptions`), 4×2 card grid, `5..1`×30t countdown, Jump skip, `lf2.net` gating,
//! `0..=8-H` CPU modal, Arena/Stage (`0..=5` & `100..=199`), and Difficulty (`Easy..CRAZY!`).
//!
//! Parity: `lf2.exe` `0x00429730`.

use crate::input::InputState;
use crate::scenes::{
    cycle_difficulty_value, difficulty_name, step_roster_index, CharSlotUi, HostAction, SceneId,
};
use lf2_core::{ControlConfig, CtrlAction, GameMode, Lf2Prng, UiSoundId, VirtualKey};
use lf2_data::{BackgroundDef, RosterEntry};

/// Sub-phase of `SceneId::CharSelect` (serialized as `charPhase` in `state_json`).
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum CharSelectPhase {
    #[default]
    Players = 0,
    CpuCount = 1,
    MatchOptions = 2,
}

impl CharSelectPhase {
    #[inline]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}

#[derive(Clone, Debug)]
pub struct CharSelectScene {
    pub phase: CharSelectPhase,
    pub modal_cpu_open: bool,
    pub cpu_count: i32,
    pub match_opt_cursor: i32,
    pub selected_mode: GameMode,
    /// `-1` = Random, `99` = built-in Lee On Road arena, or manifest background ID.
    pub selected_bg_id: i32,
    pub arena_choice_idx: i32,
    /// `0..=5` for Stage 1..5 & Survival, or `100..=199` for direct substage (`choice - 100`).
    pub selected_stage_choice: i32,
    /// `2 = Easy`, `1 = Normal`, `0 = Difficult`, `-1 = CRAZY!` (when `lf2.net` unlocked).
    pub difficulty: i32,
    pub slots: [CharSlotUi; 8],
    last_cpu_mouse: (i16, i16),
}

impl Default for CharSelectScene {
    fn default() -> Self {
        Self::new()
    }
}

impl CharSelectScene {
    pub fn new() -> Self {
        let mut slots = [CharSlotUi::default(); 8];
        slots[0].is_human = true;
        slots[0].roster_idx = 1;
        slots[0].team = 1;
        for (i, slot) in slots.iter_mut().enumerate().skip(1) {
            slot.team = 2;
            slot.roster_idx = 0;
            slot.is_human = false;
            let _ = i;
        }
        Self {
            phase: CharSelectPhase::Players,
            modal_cpu_open: false,
            cpu_count: 1,
            match_opt_cursor: 0,
            selected_mode: GameMode::Vs,
            selected_bg_id: -1,
            arena_choice_idx: 0,
            selected_stage_choice: 0,
            difficulty: 1,
            slots,
            last_cpu_mouse: (-1, -1),
        }
    }

    /// Authentic 4×2 portrait card anchor (`0x00429730`):
    /// `card_x = 147 + col * 153`, `card_y = 94 + row * 212`.
    #[inline]
    pub const fn card_pos(slot_idx: usize) -> (i32, i32) {
        let col = (slot_idx % 4) as i32;
        let row = (slot_idx / 4) as i32;
        (147 + col * 153, 94 + row * 212)
    }

    /// How many computer players there is room for.
    pub fn max_cpu_count(&self) -> i32 {
        let humans = self.slots[..4].iter().filter(|s| s.joined && s.is_human);
        (8 - humans.count() as i32).clamp(0, 7)
    }

    /// Seconds until nobody can join any more. They run once everyone who joined is ready.
    pub fn seconds_left(&self) -> Option<i32> {
        let joined = || self.slots.iter().filter(|s| s.joined);
        let counting = self.phase == CharSelectPhase::Players && joined().all(|s| s.is_ready);
        let seconds = joined().map(|s| s.countdown).max()?;
        (counting && (1..=5).contains(&seconds)).then_some(seconds)
    }

    /// Resets slots and sub-phase upon entering Character Select for `mode`.
    pub fn enter(&mut self, mode: GameMode) {
        self.selected_mode = mode;
        self.slots = CharSlotUi::default_char_select_slots();
        self.phase = CharSelectPhase::Players;
        self.modal_cpu_open = false;
        self.cpu_count = 1;
        self.match_opt_cursor = 0;
        self.last_cpu_mouse = (-1, -1);
    }

    /// Resets arena/stage selection defaults (used during edition hot-reload).
    pub fn reset_edition_choices(&mut self) {
        self.selected_bg_id = -1;
        self.arena_choice_idx = 0;
        self.selected_stage_choice = 0;
        self.phase = CharSelectPhase::Players;
        self.modal_cpu_open = false;
        self.slots = [CharSlotUi::default(); 8];
    }

    /// Configures 4 distinct AI standard heroes (`1..=29`) on alternating teams for Demo mode.
    pub fn setup_demo_slots(&mut self, roster: &[RosterEntry], prng: &mut Lf2Prng) {
        self.selected_mode = GameMode::Demo;
        self.selected_bg_id = -1;

        let mut std_heroes: Vec<usize> = roster
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, e)| e.id > 0 && e.id < 30)
            .map(|(i, _)| i)
            .collect();
        if std_heroes.is_empty() && roster.len() > 1 {
            std_heroes.push(1);
        }

        for slot in &mut self.slots {
            slot.joined = false;
            slot.is_ready = false;
            slot.is_human = false;
            slot.countdown = 0;
            slot.countdown_timer = 0;
        }

        if std_heroes.is_empty() {
            return;
        }

        let mut used = vec![false; std_heroes.len()];
        for i in 0..4 {
            let mut pick = prng.next(0xe1 + i as u32, std_heroes.len() as i32) as usize;
            for _ in 0..std_heroes.len() {
                if !used[pick] {
                    break;
                }
                pick = (pick + 1) % std_heroes.len();
            }
            used[pick] = true;
            self.slots[i].joined = true;
            self.slots[i].is_ready = true;
            self.slots[i].is_human = false;
            self.slots[i].roster_idx = std_heroes[pick];
            self.slots[i].team = if i % 2 == 0 { 1 } else { 2 };
        }
    }

    /// Returns selectable background IDs: `[-1 (Random), manifest IDs != 99..., 99 (Lee On Road)]`.
    pub fn selectable_bg_ids(backgrounds: &[BackgroundDef]) -> Vec<i32> {
        let mut ids = Vec::with_capacity(backgrounds.len() + 2);
        ids.push(-1);
        for bg in backgrounds {
            if bg.id != 99 {
                ids.push(bg.id);
            }
        }
        ids.push(99);
        ids
    }

    /// Cycles match difficulty (`Easy -> Normal -> Difficult [-> CRAZY! if lf2.net]`).
    pub fn cycle_difficulty(&mut self, delta: i32, lf2net_unlocked: bool) {
        self.difficulty = cycle_difficulty_value(self.difficulty, delta, lf2net_unlocked);
    }

    /// Cycles stage choice (`0..=5`, normalizing direct `100..=199` choices first) or VS arena ID.
    pub fn cycle_arena_or_stage(&mut self, delta: i32, backgrounds: &[BackgroundDef]) {
        let dir = if delta >= 0 { 1 } else { -1 };
        if self.selected_mode == GameMode::Stage {
            let base_c = if self.selected_stage_choice >= 100 {
                ((self.selected_stage_choice - 100) / 10).clamp(0, 5)
            } else {
                self.selected_stage_choice
            };
            self.selected_stage_choice = (base_c + dir).rem_euclid(6);
            return;
        }
        let ids = Self::selectable_bg_ids(backgrounds);
        if ids.is_empty() {
            return;
        }
        let count = ids.len() as i32;
        self.arena_choice_idx = (self.arena_choice_idx + dir).rem_euclid(count);
        self.selected_bg_id = ids[self.arena_choice_idx as usize];
    }

    /// Resolves `selected_stage_choice` (`0..=5` or `100..=199`) to a `stage.dat` stage ID.
    #[inline]
    pub const fn resolved_stage_id(&self) -> u32 {
        if self.selected_stage_choice >= 100 {
            (self.selected_stage_choice - 100) as u32
        } else {
            let clamped = if self.selected_stage_choice < 0 {
                0
            } else if self.selected_stage_choice > 5 {
                5
            } else {
                self.selected_stage_choice
            };
            (clamped * 10) as u32
        }
    }

    /// Human-readable label for Match Options row 1 (Stage or Background).
    pub fn arena_or_stage_label(&self, backgrounds: &[BackgroundDef]) -> String {
        if self.selected_mode == GameMode::Stage {
            if self.selected_stage_choice >= 100 {
                let sid = self.selected_stage_choice - 100;
                format!("Stage: Stage {}-{}", sid / 10 + 1, sid % 10 + 1)
            } else if self.selected_stage_choice < 5 {
                format!("Stage: Stage {}", self.selected_stage_choice + 1)
            } else {
                "Stage: Survival Stage".into()
            }
        } else if self.selected_bg_id == -1 {
            "Background: Random".into()
        } else if let Some(bg) = backgrounds.iter().find(|b| b.id == self.selected_bg_id) {
            format!("Background: {}", bg.name)
        } else {
            "Background: Lee On Road".into()
        }
    }

    /// Returns the 4 Match Options overlay labels (`Fight!`, Arena/Stage, Difficulty, `Back`).
    pub fn match_option_labels(&self, backgrounds: &[BackgroundDef]) -> [String; 4] {
        [
            "Fight!".into(),
            self.arena_or_stage_label(backgrounds),
            format!("Difficulty: {}", difficulty_name(self.difficulty)),
            "Back".into(),
        ]
    }

    /// Steps the Character Select scene (all 3 sub-phases) by one tick.
    pub fn update(
        &mut self,
        input: &mut InputState,
        ctrl: &ControlConfig,
        roster: &[RosterEntry],
        backgrounds: &[BackgroundDef],
    ) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let trig = input.poll_menu_input_for_slots(ctrl, &self.slots);
        let lf2net = input.cheat_lf2net;

        let max_cpus_allowed = self.max_cpu_count();

        let is_joined_human_pressed = |act: CtrlAction, inp: &InputState| -> bool {
            let mut any_h = false;
            for p in 0..4 {
                if self.slots[p].joined && self.slots[p].is_human {
                    any_h = true;
                    if inp.is_player_key_just_pressed(ctrl, p, act) {
                        return true;
                    }
                }
            }
            !any_h && inp.is_player_key_just_pressed(ctrl, 0, act)
        };

        // 1. CPU Modal Dialog
        if self.phase == CharSelectPhase::CpuCount || self.modal_cpu_open {
            self.phase = CharSelectPhase::CpuCount;
            self.modal_cpu_open = true;
            self.cpu_count = self.cpu_count.clamp(0, max_cpus_allowed);

            let mouse_moved = (input.mouse_x, input.mouse_y) != self.last_cpu_mouse;
            self.last_cpu_mouse = (input.mouse_x, input.mouse_y);

            let mx = input.mouse_x as i32;
            let my = input.mouse_y as i32;
            let mut clicked_cpu: Option<i32> = None;
            for n in 0..=max_cpus_allowed {
                let nx = 280 + n * 30;
                if mx >= nx && mx <= nx + 21 && (283..=304).contains(&my) {
                    if mouse_moved || input.is_mouse_lbutton_just_pressed() {
                        self.cpu_count = n;
                    }
                    if input.is_mouse_lbutton_just_pressed() {
                        clicked_cpu = Some(n);
                    }
                    break;
                }
            }

            if input.is_vk_just_pressed(VirtualKey::Left)
                || is_joined_human_pressed(CtrlAction::Left, input)
            {
                self.cpu_count = (self.cpu_count - 1).max(0);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            } else if input.is_vk_just_pressed(VirtualKey::Right)
                || is_joined_human_pressed(CtrlAction::Right, input)
            {
                self.cpu_count = (self.cpu_count + 1).min(max_cpus_allowed);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            }

            if clicked_cpu.is_some()
                || input.is_vk_just_pressed(VirtualKey::Return)
                || is_joined_human_pressed(CtrlAction::Attack, input)
            {
                for slot in &mut self.slots {
                    if !slot.is_human {
                        slot.joined = false;
                        slot.is_ready = false;
                    }
                }
                let mut cpus_needed = self.cpu_count.clamp(0, max_cpus_allowed);
                let roster_len = roster.len().max(1);
                for (i, slot) in self.slots.iter_mut().enumerate() {
                    if cpus_needed <= 0 {
                        break;
                    }
                    if !slot.joined {
                        slot.joined = true;
                        slot.is_human = false;
                        slot.is_ready = true;
                        let mut ridx = step_roster_index(roster, i % roster_len, 1, lf2net);
                        if ridx == 0 && roster.len() > 1 {
                            ridx = 1;
                        }
                        slot.roster_idx = ridx;
                        slot.team = if i % 2 == 1 { 2 } else { 1 };
                        cpus_needed -= 1;
                    }
                }
                self.modal_cpu_open = false;
                actions.push(HostAction::PlayUiSound(UiSoundId::Pass));
                if self.selected_mode == GameMode::Battle {
                    actions.push(HostAction::EnterBattleSetup);
                } else {
                    self.phase = CharSelectPhase::MatchOptions;
                    self.match_opt_cursor = 0;
                }
                return actions;
            }

            if trig.defend
                || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
                || input.is_vk_just_pressed(VirtualKey::Escape)
            {
                self.modal_cpu_open = false;
                self.phase = CharSelectPhase::Players;
                for p in 0..4 {
                    if self.slots[p].joined && self.slots[p].is_human {
                        self.slots[p].is_ready = false;
                        self.slots[p].countdown = 5;
                        self.slots[p].countdown_timer = 0;
                    }
                }
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            }
            return actions;
        }

        // 2. Match Options sub-phase (Arena/Stage + Difficulty selector)
        if self.phase == CharSelectPhase::MatchOptions {
            let mx = input.mouse_x as i32;
            let my = input.mouse_y as i32;
            let mut hovered: Option<i32> = None;
            if (240..=554).contains(&mx) {
                for r in 0..4 {
                    let ry = 210 + r * 38;
                    if my >= ry && my <= ry + 30 {
                        hovered = Some(r);
                        self.match_opt_cursor = r;
                        break;
                    }
                }
            }

            if trig.up || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Up) {
                self.match_opt_cursor = (self.match_opt_cursor + 3) % 4;
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            } else if trig.down || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Down) {
                self.match_opt_cursor = (self.match_opt_cursor + 1) % 4;
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            }

            if trig.left || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Left) {
                if self.match_opt_cursor == 1 {
                    self.cycle_arena_or_stage(-1, backgrounds);
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                } else if self.match_opt_cursor == 2 {
                    self.cycle_difficulty(-1, lf2net);
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                }
            } else if trig.right || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Right) {
                if self.match_opt_cursor == 1 {
                    self.cycle_arena_or_stage(1, backgrounds);
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                } else if self.match_opt_cursor == 2 {
                    self.cycle_difficulty(1, lf2net);
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                }
            }

            let clicked = hovered.is_some() && input.is_mouse_lbutton_just_pressed();
            if clicked
                || trig.attack
                || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack)
            {
                match self.match_opt_cursor {
                    0 => {
                        actions.push(HostAction::PlayUiSound(UiSoundId::Pass));
                        actions.push(HostAction::ChangeScene(SceneId::Loading));
                    }
                    1 => {
                        self.cycle_arena_or_stage(1, backgrounds);
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    }
                    2 => {
                        self.cycle_difficulty(1, lf2net);
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    }
                    3 => {
                        self.return_to_players_from_match_options();
                        actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                    }
                    _ => {}
                }
                return actions;
            }

            if trig.defend
                || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
                || input.is_vk_just_pressed(VirtualKey::Escape)
            {
                self.return_to_players_from_match_options();
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            }
            return actions;
        }

        // 3. Players sub-phase: poll P0..P3 keyboard & mouse card clicks
        if input.is_mouse_lbutton_just_pressed() {
            let mx = input.mouse_x as i32;
            let my = input.mouse_y as i32;
            for p in 0..4 {
                let (cx, cy) = Self::card_pos(p);
                if mx >= cx && mx <= cx + 120 && my >= cy && my <= cy + 160 {
                    if !self.slots[p].joined {
                        self.slots[p].joined = true;
                        self.slots[p].is_human = true;
                        self.slots[p].is_ready = false;
                        self.slots[p].countdown = 5;
                        self.slots[p].countdown_timer = 0;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Join));
                    } else if !self.slots[p].is_ready {
                        self.slots[p].is_ready = true;
                        self.slots[p].countdown = 5;
                        self.slots[p].countdown_timer = 0;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    } else {
                        self.slots[p].countdown = 0;
                    }
                    break;
                }
            }
        }

        let mut num_joined = 0;
        let mut num_ready_done = 0;
        for p in 0..4 {
            if !self.slots[p].joined {
                if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Attack) {
                    self.slots[p].joined = true;
                    self.slots[p].is_human = true;
                    self.slots[p].is_ready = false;
                    self.slots[p].countdown = 5;
                    self.slots[p].countdown_timer = 0;
                    actions.push(HostAction::PlayUiSound(UiSoundId::Join));
                }
            } else {
                num_joined += 1;
                if !self.slots[p].is_ready {
                    if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Left) {
                        self.slots[p].roster_idx =
                            step_roster_index(roster, self.slots[p].roster_idx, -1, lf2net);
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    } else if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Right) {
                        self.slots[p].roster_idx =
                            step_roster_index(roster, self.slots[p].roster_idx, 1, lf2net);
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    }

                    if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Up) {
                        self.slots[p].team = (self.slots[p].team % 4) + 1;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    } else if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Down) {
                        self.slots[p].team = if self.slots[p].team == 1 {
                            4
                        } else {
                            self.slots[p].team - 1
                        };
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    }

                    if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Attack) {
                        self.slots[p].is_ready = true;
                        self.slots[p].countdown = 5;
                        self.slots[p].countdown_timer = 0;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    } else if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Defend) {
                        self.slots[p].joined = false;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                    }
                } else {
                    // Locked in: Jump skips countdown immediately; Defend unlocks
                    if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Jump) {
                        self.slots[p].countdown = 0;
                    }

                    if input.is_player_key_just_pressed(ctrl, p, CtrlAction::Defend) {
                        self.slots[p].is_ready = false;
                        self.slots[p].countdown = 5;
                        self.slots[p].countdown_timer = 0;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                    } else if self.slots[p].countdown > 0 {
                        self.slots[p].countdown_timer += 1;
                        if self.slots[p].countdown_timer >= 30 {
                            self.slots[p].countdown_timer = 0;
                            self.slots[p].countdown -= 1;
                        }
                    } else {
                        num_ready_done += 1;
                    }
                }
            }
        }

        if num_joined == 0
            && (trig.defend
                || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
                || input.is_vk_just_pressed(VirtualKey::Escape))
        {
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
            return actions;
        }

        if num_joined > 0 && num_ready_done == num_joined {
            actions.push(HostAction::PlayUiSound(UiSoundId::Pass));
            if self.selected_mode == GameMode::Stage {
                self.modal_cpu_open = false;
                self.phase = CharSelectPhase::MatchOptions;
                self.match_opt_cursor = 0;
            } else {
                self.modal_cpu_open = true;
                self.phase = CharSelectPhase::CpuCount;
                self.cpu_count = if self.selected_mode == GameMode::Vs {
                    1
                } else {
                    0
                };
            }
        }

        actions
    }

    fn return_to_players_from_match_options(&mut self) {
        self.phase = CharSelectPhase::Players;
        for slot in &mut self.slots {
            if !slot.is_human {
                slot.joined = false;
                slot.is_ready = false;
            } else if slot.joined {
                slot.is_ready = false;
                slot.countdown = 5;
                slot.countdown_timer = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::default_fallback_roster;

    #[test]
    fn card_grid_geometry_and_lf2net_roster_gating() {
        assert_eq!(CharSelectScene::card_pos(0), (147, 94));
        assert_eq!(CharSelectScene::card_pos(3), (147 + 3 * 153, 94));
        assert_eq!(CharSelectScene::card_pos(4), (147, 94 + 212));

        let roster = default_fallback_roster();
        // Stepping forward from Deep (index 10, id 1) without lf2.net skips Bandit..Julian and wraps to Random (0)
        assert_eq!(roster[10].id, 1);
        assert_eq!(step_roster_index(&roster, 10, 1, false), 0);
        // With lf2.net unlocked, index 10 steps to Bandit (index 11, id 30)
        assert_eq!(step_roster_index(&roster, 10, 1, true), 11);
    }

    #[test]
    fn char_select_full_3_phase_flow_countdown_jump_skip_and_crazy_diff() {
        let mut ctrl = ControlConfig::authentic_defaults();
        ctrl.apply_web_preset(0, None); // P1: WASD + JKL
        let roster = default_fallback_roster();
        let bgs = vec![BackgroundDef {
            id: 4,
            name: "HK Coliseum".into(),
            width: 1200,
            ..BackgroundDef::default()
        }];

        let mut cs = CharSelectScene::new();
        cs.enter(GameMode::Vs);
        let mut inp = InputState::new();

        // P1 joins with 'J'
        inp.on_key_down(b'J', false);
        let a1 = cs.update(&mut inp, &ctrl, &roster, &bgs);
        assert!(a1.contains(&HostAction::PlayUiSound(UiSoundId::Join)));
        assert!(cs.slots[0].joined && !cs.slots[0].is_ready);
        inp.end_tick();

        // P1 locks in with 'J' (countdown 5)
        inp.on_key_up(b'J');
        inp.end_tick();
        inp.on_key_down(b'J', false);
        cs.update(&mut inp, &ctrl, &roster, &bgs);
        assert!(cs.slots[0].is_ready);
        assert_eq!(cs.slots[0].countdown, 5);
        inp.end_tick();

        // 30 ticks decrement countdown from 5 -> 4
        inp.on_key_up(b'J');
        for _ in 0..30 {
            cs.update(&mut inp, &ctrl, &roster, &bgs);
            inp.end_tick();
        }
        assert_eq!(cs.slots[0].countdown, 4);

        // Jump ('K') skips countdown immediately -> transitions to CpuCount next tick
        inp.on_key_down(b'K', false);
        cs.update(&mut inp, &ctrl, &roster, &bgs);
        assert_eq!(cs.slots[0].countdown, 0);
        inp.end_tick();
        inp.on_key_up(b'K');
        cs.update(&mut inp, &ctrl, &roster, &bgs);
        assert_eq!(cs.phase, CharSelectPhase::CpuCount);
        assert!(cs.modal_cpu_open);
        inp.end_tick();

        // Confirm CPU count (1) -> MatchOptions with CPU in slot 1
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        cs.update(&mut inp, &ctrl, &roster, &bgs);
        assert_eq!(cs.phase, CharSelectPhase::MatchOptions);
        assert!(cs.slots[1].joined && !cs.slots[1].is_human);
        inp.end_tick();

        // Unlock lf2.net -> cycle difficulty to CRAZY! (-1)
        inp.set_cheat_flags(true, false);
        cs.cycle_difficulty(1, true); // Normal(1) -> Difficult(0)
        cs.cycle_difficulty(1, true); // Difficult(0) -> CRAZY!(-1)
        assert_eq!(cs.difficulty, -1);
        assert_eq!(difficulty_name(cs.difficulty), "CRAZY!");

        // Fight! (row 0) -> Loading
        inp.reset();
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        let fight_acts = cs.update(&mut inp, &ctrl, &roster, &bgs);
        assert!(fight_acts.contains(&HostAction::ChangeScene(SceneId::Loading)));
    }

    #[test]
    fn the_countdown_waits_for_everyone_who_joined() {
        let mut cs = CharSelectScene::new();
        cs.enter(GameMode::Vs);
        assert_eq!(cs.seconds_left(), None);
        for (slot, countdown) in [(0, 2), (1, 4)] {
            cs.slots[slot].joined = true;
            cs.slots[slot].is_human = true;
            cs.slots[slot].countdown = countdown;
        }
        cs.slots[0].is_ready = true;
        assert_eq!(cs.seconds_left(), None);
        cs.slots[1].is_ready = true;
        assert_eq!(cs.seconds_left(), Some(4));
        assert_eq!(cs.max_cpu_count(), 6);
        cs.phase = CharSelectPhase::CpuCount;
        assert_eq!(cs.seconds_left(), None);
    }

    #[test]
    fn stage_mode_skips_cpu_modal_and_supports_direct_100_to_199_choices() {
        let mut cs = CharSelectScene::new();
        cs.enter(GameMode::Stage);
        cs.selected_stage_choice = 132; // Stage 4-3 (id 32)
        assert_eq!(cs.resolved_stage_id(), 32);
        assert_eq!(cs.arena_or_stage_label(&[]), "Stage: Stage 4-3");
        cs.cycle_arena_or_stage(1, &[]);
        assert_eq!(cs.selected_stage_choice, 4); // normalized (32/10 = 3) + 1 = 4 (Stage 5)
        assert_eq!(cs.resolved_stage_id(), 40);
    }
}
