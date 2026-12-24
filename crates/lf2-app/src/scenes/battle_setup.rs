//! Battle Mode 2-team 11-unit army configurator (`SceneId::BattleSetup`).
//!
//! Parity: `lf2.exe` `0x00438B40`, `0x0043A860`, `format_battle_formation`,
//! `format_battle_multiplier`, and NTSD edition filtering for slots `{3, 8, 9, 10}`
//! (IDs `{33, 39, 122, 123}`).

use crate::input::InputState;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, Edition, UiSoundId, VirtualKey};

/// Canonical 11 Battle Mode troop/item file IDs (`0x00438B40` / `0x0043A860`).
pub const BATTLE_UNIT_IDS: [i32; 11] = [30, 31, 32, 33, 34, 35, 36, 37, 39, 122, 123];

pub const BATTLE_MULTIPLIER_MIN: i32 = 100;
pub const BATTLE_MULTIPLIER_MAX: i32 = 300;
pub const BATTLE_MULTIPLIER_STEP: i32 = 50;

pub const RATIO_NAMES: [&str; 3] = ["S", "M", "L"];

/// Returns `true` for slots forbidden as army troops in NTSD (`3 -> id 33`, `8..=10 -> ids 39, 122, 123`).
#[inline]
pub const fn is_ntsd_forbidden_slot(slot_idx: usize) -> bool {
    slot_idx == 3 || slot_idx >= 8
}

/// Returns `true` for unit IDs forbidden as army troops in NTSD (`{33, 39, 122, 123}`).
#[inline]
pub const fn is_ntsd_forbidden_unit_id(unit_id: i32) -> bool {
    matches!(unit_id, 33 | 39 | 122 | 123)
}

/// Formats defense multiplier (`100..=300` -> `"x 1.0"`..`"x 3.0"`).
pub fn format_battle_multiplier(multiplier: i32) -> String {
    format!("x {}.{}", multiplier / 100, (multiplier % 100) / 10)
}

#[inline]
pub const fn cycle_battle_multiplier_next(current: i32) -> i32 {
    let next = current + BATTLE_MULTIPLIER_STEP;
    if next > BATTLE_MULTIPLIER_MAX {
        BATTLE_MULTIPLIER_MIN
    } else {
        next
    }
}

#[inline]
pub const fn cycle_battle_multiplier_prev(current: i32) -> i32 {
    let prev = current - BATTLE_MULTIPLIER_STEP;
    if prev < BATTLE_MULTIPLIER_MIN {
        BATTLE_MULTIPLIER_MAX
    } else {
        prev
    }
}

/// Formats Battle Mode formation HUD string (exact parity with `hud_overlays.cpp:62-85`).
pub fn format_battle_formation(formation: i32, ratio_mode: i32, defense: i32) -> String {
    let mut out = match formation {
        0 => String::from("Zero"),
        1 => String::from("Balanced"),
        2 => String::from("Inferior"),
        3 => String::from("Ranged attack"),
        4 => String::from("Melee attack"),
        5 => String::from("Giant"),
        6 => String::from("Full"),
        _ => String::new(),
    };

    if (1..=5).contains(&formation) {
        match ratio_mode {
            0 => out.push_str("(S)"),
            1 => out.push_str("(M)"),
            2 => out.push_str("(L)"),
            _ => {}
        }
    }

    if defense != 100 {
        if formation != -1 {
            out.push_str("    ");
        }
        out.push_str(&format!(
            "Defense: {}.{}",
            defense / 100,
            (defense % 100) / 10
        ));
    }

    out
}

/// Authentic `0x00438B40` squad quota ratio distribution `(active, reserve)`.
pub fn calculate_squad_quota(base_active: i32, base_total: i32, scale_or_mult: i32) -> (i32, i32) {
    let scaled_total = (base_total * scale_or_mult) / 3;
    let mut scaled_active = (base_active * scale_or_mult) / 3;
    if scaled_active < 1 && scaled_total > 0 {
        scaled_active = 1;
    }
    let reserve = (scaled_total - scaled_active).max(0);
    (scaled_active, reserve)
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct BattleUnitSlot {
    pub unit_id: i32,
    pub reserve_count: i32,
    pub active_cap: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BattleTeamSetup {
    /// `-1` = Custom, `0..=6` = Zero..Full presets.
    pub formation: i32,
    /// `0 = S`, `1 = M`, `2 = L` (`scale = ratio_mode + 1`).
    pub ratio_mode: i32,
    /// `100..=300` step `50`.
    pub defense: i32,
    pub units: [BattleUnitSlot; 11],
}

impl Default for BattleTeamSetup {
    fn default() -> Self {
        let mut units = [BattleUnitSlot::default(); 11];
        for (i, &id) in BATTLE_UNIT_IDS.iter().enumerate() {
            units[i].unit_id = id;
        }
        Self {
            formation: 1,
            ratio_mode: 1,
            defense: 100,
            units,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BattleSetupScene {
    pub teams: [BattleTeamSetup; 2],
    pub initialized: bool,
    /// Row cursor `0..=5`: Team, Formation, Ratio, Defense, Arena, Fight!
    pub cursor: i32,
    /// Currently edited team (`0` or `1`).
    pub editing_team: usize,
    /// Focused unit slot `0..11`.
    pub unit_cursor: usize,
    last_mouse: (i16, i16),
}

impl Default for BattleSetupScene {
    fn default() -> Self {
        Self::new()
    }
}

impl BattleSetupScene {
    pub fn new() -> Self {
        Self {
            teams: [BattleTeamSetup::default(), BattleTeamSetup::default()],
            initialized: false,
            cursor: 0,
            editing_team: 0,
            unit_cursor: 0,
            last_mouse: (-1, -1),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Enters Battle Setup, initializing both teams to Balanced / M / 100% if not yet configured.
    pub fn enter(&mut self, edition: Edition) {
        if !self.initialized {
            self.apply_preset(0, 1, 1, 100, edition);
            self.apply_preset(1, 1, 1, 100, edition);
        }
        self.cursor = 0;
        self.editing_team = 0;
        self.unit_cursor = 0;
        self.last_mouse = (-1, -1);
    }

    /// Applies one of the 7 formations (`0..=6`) with ratio (`0..=2`, `scale = r + 1`) and
    /// defense (`100..=300`) for team `0` or `1`, zeroing slots `3` & `8..=10` in NTSD.
    pub fn apply_preset(
        &mut self,
        team_idx: usize,
        formation: i32,
        ratio_mode: i32,
        defense: i32,
        edition: Edition,
    ) {
        let t = team_idx.min(1);
        let f = formation.clamp(0, 6);
        let r = ratio_mode.clamp(0, 2);
        let d = defense.clamp(BATTLE_MULTIPLIER_MIN, BATTLE_MULTIPLIER_MAX);
        let scale = r + 1;

        self.initialized = true;
        let team = &mut self.teams[t];
        team.formation = f;
        team.ratio_mode = r;
        team.defense = d;

        for (i, slot) in team.units.iter_mut().enumerate() {
            slot.unit_id = BATTLE_UNIT_IDS[i];
            let (mut res, mut cap) = match f {
                0 => (0, 0), // Zero
                1 => {
                    // Balanced
                    if i < 9 {
                        (2 * scale, 2)
                    } else {
                        (scale, 1)
                    }
                }
                2 => {
                    // Inferior
                    if i < 2 {
                        (5 * scale, 3)
                    } else {
                        (0, 0)
                    }
                }
                3 => {
                    // Ranged attack (Hunter/Sorcerer/Jan)
                    if matches!(i, 1 | 4 | 6) {
                        (4 * scale, 3)
                    } else {
                        (0, 0)
                    }
                }
                4 => {
                    // Melee attack (Bandit/Mark/Jack/Monk/Knight)
                    if matches!(i, 0 | 2 | 3 | 5 | 7) {
                        (3 * scale, 2)
                    } else {
                        (0, 0)
                    }
                }
                5 => {
                    // Giant (Mark/Knight)
                    if matches!(i, 2 | 7) {
                        (3 * scale, 2)
                    } else {
                        (0, 0)
                    }
                }
                6 => (4 * scale, 3), // Full
                _ => (0, 0),
            };

            // NTSD guard: never spawn 33(Clone), 39(Sand_Creature), or 122/123 tokens as army troops
            if edition.is_ntsd() && is_ntsd_forbidden_slot(i) {
                res = 0;
                cap = 0;
            }

            slot.reserve_count = res;
            slot.active_cap = cap;
        }
    }

    /// Adjusts an individual unit slot's reserve count (`0..=99`), switching that team's formation
    /// to Custom (`-1`). Blocked for NTSD forbidden slots `{3, 8, 9, 10}`.
    pub fn adjust_unit_count(
        &mut self,
        team_idx: usize,
        unit_slot: usize,
        delta: i32,
        edition: Edition,
    ) {
        if team_idx > 1 || unit_slot >= 11 {
            return;
        }
        if edition.is_ntsd() && is_ntsd_forbidden_slot(unit_slot) {
            return;
        }
        if !self.initialized {
            self.apply_preset(0, 0, 1, 100, edition);
            self.apply_preset(1, 0, 1, 100, edition);
        }
        let team = &mut self.teams[team_idx];
        let slot = &mut team.units[unit_slot];
        slot.reserve_count = (slot.reserve_count + delta).clamp(0, 99);
        if slot.reserve_count > 0 && slot.active_cap == 0 {
            slot.active_cap = 2;
        }
        team.formation = -1;
    }

    /// Exports flattened 22-cell `[team0(11), team1(11)]` reserve counts for HUD & replay packing.
    pub fn reserve_counts_flat(&self) -> [i32; 22] {
        let mut out = [0i32; 22];
        for t in 0..2 {
            for i in 0..11 {
                out[t * 11 + i] = self.teams[t].units[i].reserve_count;
            }
        }
        out
    }

    /// Exports flattened 22-cell `[team0(11), team1(11)]` active caps for HUD & replay packing.
    pub fn active_caps_flat(&self) -> [i32; 22] {
        let mut out = [0i32; 22];
        for t in 0..2 {
            for i in 0..11 {
                out[t * 11 + i] = self.teams[t].units[i].active_cap;
            }
        }
        out
    }

    /// Returns the 6 displayed rows for the currently edited team.
    pub fn row_labels(&self, arena_label: &str) -> [String; 6] {
        let team = &self.teams[self.editing_team.min(1)];
        let ratio_str = RATIO_NAMES[team.ratio_mode.clamp(0, 2) as usize];
        [
            format!("Editing Team: {}", self.editing_team + 1),
            format!(
                "Formation: {}",
                format_battle_formation(team.formation, team.ratio_mode, 100)
            ),
            format!("Ratio: {ratio_str}"),
            format!("Defense: {}", format_battle_multiplier(team.defense)),
            format!("Arena: {arena_label}"),
            "Fight!".into(),
        ]
    }

    /// Steps the Battle Mode Setup scene by one tick.
    pub fn update<F>(
        &mut self,
        edition: Edition,
        input: &mut InputState,
        ctrl: &ControlConfig,
        slots: &[CharSlotUi; 8],
        mut on_cycle_arena: F,
    ) -> Vec<HostAction>
    where
        F: FnMut(i32),
    {
        let mut actions = Vec::new();
        let trig = input.poll_menu_input_for_slots(ctrl, slots);
        let k_up = trig.up || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Up);
        let k_down = trig.down || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Down);
        let k_left = trig.left || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Left);
        let k_right = trig.right || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Right);
        let k_attack =
            trig.attack || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack);
        let k_defend = trig.defend
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
            || input.is_vk_just_pressed(VirtualKey::Escape);

        let mouse_moved = (input.mouse_x, input.mouse_y) != self.last_mouse;
        self.last_mouse = (input.mouse_x, input.mouse_y);

        let mx = input.mouse_x as i32;
        let my = input.mouse_y as i32;
        let lclick = input.is_mouse_lbutton_just_pressed();
        let mut hovered_row: Option<i32> = None;
        if (210..=584).contains(&mx) {
            for i in 0..6 {
                let ry = 128 + i * 44;
                if my >= ry && my <= ry + 32 {
                    hovered_row = Some(i);
                    if mouse_moved || lclick {
                        self.cursor = i;
                    }
                    break;
                }
            }
        }

        if k_up {
            self.cursor = (self.cursor + 5) % 6;
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        } else if k_down {
            self.cursor = (self.cursor + 1) % 6;
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        }

        let team_idx = self.editing_team.min(1);
        let cur_form = self.teams[team_idx].formation;
        let cur_ratio = self.teams[team_idx].ratio_mode;
        let cur_def = self.teams[team_idx].defense;

        let clicked_option_row = matches!(hovered_row, Some(r) if r < 5) && lclick;
        if k_left || k_right || clicked_option_row {
            let dir = if (k_left && !k_right && !clicked_option_row)
                || (clicked_option_row && mx < 320)
            {
                -1
            } else {
                1
            };
            match self.cursor {
                0 => self.editing_team = 1 - team_idx,
                1 => {
                    let next_form = (cur_form.max(0) + dir).rem_euclid(7);
                    self.apply_preset(team_idx, next_form, cur_ratio, cur_def, edition);
                }
                2 => {
                    let next_ratio = (cur_ratio + dir).rem_euclid(3);
                    self.apply_preset(team_idx, cur_form.max(0), next_ratio, cur_def, edition);
                }
                3 => {
                    self.teams[team_idx].defense = if dir > 0 {
                        cycle_battle_multiplier_next(cur_def)
                    } else {
                        cycle_battle_multiplier_prev(cur_def)
                    };
                }
                4 => on_cycle_arena(dir),
                _ => {}
            }
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        }

        let clicked_fight = hovered_row == Some(5) && lclick;
        if (k_attack && self.cursor == 5) || clicked_fight {
            actions.push(HostAction::PlayUiSound(UiSoundId::Pass));
            actions.push(HostAction::ChangeScene(SceneId::Loading));
            return actions;
        }
        if k_defend {
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formation_strings_and_multiplier_cycling() {
        assert_eq!(format_battle_multiplier(100), "x 1.0");
        assert_eq!(format_battle_multiplier(250), "x 2.5");
        assert_eq!(cycle_battle_multiplier_next(300), 100);
        assert_eq!(cycle_battle_multiplier_prev(100), 300);

        assert_eq!(format_battle_formation(1, 1, 100), "Balanced(M)");
        assert_eq!(
            format_battle_formation(3, 2, 150),
            "Ranged attack(L)    Defense: 1.5"
        );
        assert_eq!(format_battle_formation(6, 0, 200), "Full    Defense: 2.0");
        assert_eq!(format_battle_formation(-1, 0, 250), "Defense: 2.5");
    }

    #[test]
    fn ntsd_edition_zeroes_and_guards_slots_3_8_9_10() {
        let mut bs = BattleSetupScene::new();
        bs.apply_preset(0, 6, 2, 150, Edition::Vanilla); // Full / L
        assert_eq!(bs.teams[0].units[3].unit_id, 33);
        assert_eq!(bs.teams[0].units[3].reserve_count, 12);
        assert_eq!(bs.teams[0].units[8].unit_id, 39);
        assert_eq!(bs.teams[0].units[8].reserve_count, 12);

        bs.apply_preset(1, 6, 2, 150, Edition::Ntsd);
        for (i, u) in bs.teams[1].units.iter().enumerate() {
            if i == 3 || i >= 8 {
                assert_eq!(
                    u.reserve_count, 0,
                    "NTSD slot {i} (id {}) must be 0",
                    u.unit_id
                );
                assert_eq!(u.active_cap, 0);
            } else {
                assert_eq!(u.reserve_count, 12);
                assert_eq!(u.active_cap, 3);
            }
        }

        // Manual adjust on NTSD forbidden slots must be ignored
        bs.adjust_unit_count(1, 3, 5, Edition::Ntsd);
        bs.adjust_unit_count(1, 8, 5, Edition::Ntsd);
        bs.adjust_unit_count(1, 10, 5, Edition::Ntsd);
        assert_eq!(bs.teams[1].units[3].reserve_count, 0);
        assert_eq!(bs.teams[1].units[8].reserve_count, 0);
        assert_eq!(bs.teams[1].units[10].reserve_count, 0);
        assert_eq!(bs.teams[1].formation, 6);

        // Adjusting allowed slot 0 works and switches formation to Custom (-1)
        bs.adjust_unit_count(1, 0, 3, Edition::Ntsd);
        assert_eq!(bs.teams[1].units[0].reserve_count, 15);
        assert_eq!(bs.teams[1].formation, -1);
    }
}
