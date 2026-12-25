//! Battle Mode 2-team 11-unit army configurator (`SceneId::BattleSetup`).
//!
//! Parity: `lf2.exe` `0x00438B40`, `0x0043A860`, `format_battle_formation`,
//! `format_battle_multiplier`, and NTSD edition filtering for the IDs `{33, 39, 122, 123}`.

use crate::input::InputState;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, Edition, UiSoundId, VirtualKey};
use lf2_gameplay::{calculate_squad_quota, BattleHudContext};
use lf2_render::Rect;

/// The units of an army, in the order of the page (`0x00438B40` / `0x0043A860`): Bandit, Hunter,
/// Jack, Sorcerer, Justin, Mark, Monk, Jan, Knight, then milk and beer.
pub const BATTLE_UNIT_IDS: [i32; 11] = [30, 31, 33, 34, 39, 32, 35, 36, 37, 122, 123];

/// The armies of size L from Balanced to Giant, a line for each of [`BATTLE_UNIT_IDS`]: how many
/// there are in total, and how many of them fight at the same time.
///
/// Balanced is what the replays of original matches contain, Inferior what the original's own page
/// shows. The other three were worked out from recordings of original matches, by the men and HP
/// counted on screen and by who fell before each refill. The least certain number is how the 15 men
/// that Jack and Justin have together in Melee are divided.
const ARMIES: [[(i32, i32); 5]; 11] = [
    [(20, 7), (42, 20), (0, 0), (20, 10), (0, 0)],
    [(20, 7), (42, 20), (20, 10), (0, 0), (0, 0)],
    [(8, 4), (2, 1), (12, 6), (3, 2), (0, 0)],
    [(8, 4), (8, 4), (12, 6), (0, 0), (0, 0)],
    [(8, 4), (0, 0), (0, 0), (12, 5), (0, 0)],
    [(2, 1), (0, 0), (0, 0), (7, 4), (9, 6)],
    [(2, 1), (0, 0), (8, 4), (0, 0), (8, 4)],
    [(3, 1), (3, 1), (3, 1), (3, 1), (3, 1)],
    [(2, 1), (0, 0), (1, 1), (6, 3), (8, 4)],
    [(10, 3); 5],
    [(10, 3); 5],
];

pub const BATTLE_MULTIPLIER_MIN: i32 = 100;
pub const BATTLE_MULTIPLIER_MAX: i32 = 300;
pub const BATTLE_MULTIPLIER_STEP: i32 = 50;

pub const RATIO_NAMES: [&str; 3] = ["S", "M", "L"];

/// The rows of [`BattleSetupScene::cursor`].
pub const ROW_TEAM: i32 = 0;
pub const ROW_FORMATION: i32 = 1;
pub const ROW_RATIO: i32 = 2;
pub const ROW_DEFENSE: i32 = 3;
pub const ROW_ARENA: i32 = 4;
pub const ROW_FIGHT: i32 = 5;

/// Where everything on the page is, in window coordinates. The numbers are the original's
/// (`0x00438B40`), which has no row for the arena on this page.
pub mod layout {
    use lf2_render::Rect;

    /// `BATTLEMODE.bmp`, in the middle of the window.
    pub const PAGE: (i32, i32) = (44, 33);
    /// From something of the first team to the same thing of the second one.
    pub const TEAM_PITCH: i32 = 0x15b;

    const TEAM: Rect = Rect::new(7, 21, 343, 34);
    const DEFENSE: Rect = Rect::new(0x50, 0x96, 0xd0, 0x19);
    const DEFAULT_SETTING: Rect = Rect::new(0x2b, 0x18c, 0x110, 0x19);
    const ARENA: Rect = Rect::new(0x0c, 0x1b7, 0xb8, 0x1c);
    const FIGHT: Rect = Rect::new(0x12d, 0x1b9, 0x6a, 0x18);

    const fn on_page(r: Rect, team: usize) -> Rect {
        let x = PAGE.0 + r.x + team as i32 * TEAM_PITCH;
        Rect::new(x, PAGE.1 + r.y, r.w, r.h)
    }

    pub const fn team(team: usize) -> Rect {
        on_page(TEAM, team)
    }

    pub const fn defense(team: usize) -> Rect {
        on_page(DEFENSE, team)
    }

    /// Opens the panel with the formations.
    pub const fn default_setting(team: usize) -> Rect {
        on_page(DEFAULT_SETTING, team)
    }

    pub const fn arena() -> Rect {
        on_page(ARENA, 0)
    }

    pub const fn fight() -> Rect {
        on_page(FIGHT, 0)
    }

    /// Top left corner of a unit's picture: six in the first line, five in the second.
    pub const fn unit(team: usize, unit: usize) -> (i32, i32) {
        let (column, x, y) = if unit < 6 {
            (unit, 0x27, 0xd7)
        } else {
            (unit - 6, 0x27 + 0x18, 0x132)
        };
        let x = x + column as i32 * 0x30 + team as i32 * TEAM_PITCH;
        (PAGE.0 + x, PAGE.1 + y)
    }

    /// Parts of `BATTLETROOPS.bmp` to put below each other. Left out is the line with OK and
    /// Cancel: choosing takes effect at once.
    pub const PANEL_CELLS: [Rect; 2] = [Rect::new(0, 0, 251, 362), Rect::new(0, 400, 251, 12)];

    /// The panel, over the half of the other team. The original moves the page down by 27 pixels
    /// while it is open. Here both stay where they are.
    pub const fn panel(team: usize) -> Rect {
        let h = PANEL_CELLS[0].h + PANEL_CELLS[1].h;
        Rect::new(0x19a - team as i32 * 0x113, 0x41 - 27, 251, h)
    }

    /// Lines of the panel: no army, small, middle, large, full, then the five kinds of army.
    pub const PANEL_LINES: usize = 10;
    pub const PANEL_ZERO: usize = 0;
    pub const PANEL_FULL: usize = 4;

    pub const fn panel_line(team: usize, line: usize) -> Rect {
        let panel = panel(team);
        let y = line as i32 * 0x16 + if line < 5 { 0x4f } else { 0x7f };
        Rect::new(panel.x + 0x2c, panel.y + y, 0xa5, 0x17)
    }

    /// Line of an army size, `0..=2`.
    pub const fn size_line(ratio_mode: i32) -> usize {
        ratio_mode as usize + 1
    }

    /// Line of a formation, `0..=6`.
    pub const fn formation_line(formation: i32) -> usize {
        match formation {
            0 => PANEL_ZERO,
            6 => PANEL_FULL,
            _ => formation as usize + 4,
        }
    }
}

const fn contains(r: Rect, x: i32, y: i32) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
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

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct BattleUnitSlot {
    pub unit_id: i32,
    /// How many wait outside for others to fall.
    pub reserve_count: i32,
    /// How many are on the field at the same time. With 0, the reserve stays out as well.
    pub active_cap: i32,
}

impl BattleUnitSlot {
    /// Everyone who will fight.
    pub const fn total(&self) -> i32 {
        if self.active_cap < 1 {
            0
        } else {
            self.active_cap + self.reserve_count
        }
    }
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
            ratio_mode: 0,
            defense: 100,
            units,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BattleSetupScene {
    pub teams: [BattleTeamSetup; 2],
    /// Row cursor `0..=5`: Team, Formation, Ratio, Defense, Arena, Fight!
    pub cursor: i32,
    /// Currently edited team (`0` or `1`).
    pub editing_team: usize,
    /// Focused unit slot `0..11`.
    pub unit_cursor: usize,
    /// Ticks shown, for the blinking frame around the chosen row.
    pub ticks: u32,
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
            cursor: 0,
            editing_team: 0,
            unit_cursor: 0,
            ticks: 0,
            last_mouse: (-1, -1),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Fills the chosen formations with the units of `edition`. The original's first choice is
    /// Balanced (S) without extra defense. A custom army stays as it is.
    pub fn prepare(&mut self, edition: Edition) {
        for team in 0..2 {
            let chosen = &self.teams[team];
            let (formation, ratio, defense) = (chosen.formation, chosen.ratio_mode, chosen.defense);
            if formation >= 0 {
                self.apply_preset(team, formation, ratio, defense, edition);
            }
        }
    }

    pub fn enter(&mut self, edition: Edition) {
        self.prepare(edition);
        self.cursor = 0;
        self.editing_team = 0;
        self.unit_cursor = 0;
        self.last_mouse = (-1, -1);
    }

    /// Shows the page again after a match, as it was left (`0x00438B40`, state 202): "Fight!" starts
    /// the next one. A mouse that has not moved since does not choose another row.
    pub fn resume(&mut self, mouse: (i16, i16)) {
        self.cursor = ROW_FIGHT;
        self.last_mouse = mouse;
    }

    /// Applies one of the 7 formations (`0..=6`) with ratio (`0..=2`, `scale = r + 1`) and
    /// defense (`100..=300`) for team `0` or `1`, without the units that NTSD does not have.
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

        let team = &mut self.teams[t];
        team.formation = f;
        team.ratio_mode = r;
        team.defense = d;

        for (i, slot) in team.units.iter_mut().enumerate() {
            let unit_id = BATTLE_UNIT_IDS[i];
            let (reserve, on_field) = match f {
                _ if edition.is_ntsd() && is_ntsd_forbidden_unit_id(unit_id) => (0, 0),
                1..=5 => {
                    let (total, on_field) = ARMIES[i][f as usize - 1];
                    let (on_field, reserve) = calculate_squad_quota(on_field, total, scale);
                    (reserve, on_field)
                }
                6 => match unit_id {
                    36 => (15, 1),
                    122 | 123 => (30, 3),
                    _ => (30, 2),
                },
                _ => (0, 0),
            };
            *slot = BattleUnitSlot {
                unit_id,
                reserve_count: reserve,
                active_cap: on_field,
            };
        }
    }

    /// Adjusts an individual unit slot's reserve count (`0..=99`), switching that team's formation
    /// to Custom (`-1`). Blocked for the units that NTSD does not have.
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
        if edition.is_ntsd() && is_ntsd_forbidden_unit_id(BATTLE_UNIT_IDS[unit_slot]) {
            return;
        }
        let team = &mut self.teams[team_idx];
        let slot = &mut team.units[unit_slot];
        slot.reserve_count = (slot.reserve_count + delta).clamp(0, 99);
        if slot.reserve_count > 0 && slot.active_cap == 0 {
            slot.active_cap = 2;
        }
        team.formation = -1;
    }

    /// What a match needs to bring in both armies.
    pub fn deployment(&self) -> BattleHudContext {
        let [first, second] = &self.teams;
        let units = || first.units.iter().chain(&second.units);
        let cells = |count: fn(&BattleUnitSlot) -> i32| {
            let mut cells = [0; 22];
            for (cell, unit) in cells.iter_mut().zip(units()) {
                *cell = count(unit);
            }
            cells
        };
        BattleHudContext {
            slot_count: BATTLE_UNIT_IDS.len() as i32,
            unit_ids: BATTLE_UNIT_IDS,
            reserve_counts: cells(BattleUnitSlot::total),
            active_caps: cells(|unit| unit.active_cap),
            team1_formation: first.formation,
            team2_formation: second.formation,
            team1_ratio_mode: first.ratio_mode,
            team2_ratio_mode: second.ratio_mode,
            team1_defense: first.defense,
            team2_defense: second.defense,
            ..BattleHudContext::default()
        }
    }

    /// Whether the panel with the formations covers the half of the other team.
    pub const fn panel_open(&self) -> bool {
        matches!(self.cursor, ROW_FORMATION | ROW_RATIO)
    }

    /// The row at a point of the page, with the team it belongs to.
    fn row_at(x: i32, y: i32) -> Option<(i32, Option<usize>)> {
        for team in 0..2 {
            for (row, area) in [
                (ROW_TEAM, layout::team(team)),
                (ROW_FORMATION, layout::default_setting(team)),
                (ROW_DEFENSE, layout::defense(team)),
            ] {
                if contains(area, x, y) {
                    return Some((row, Some(team)));
                }
            }
        }
        if contains(layout::arena(), x, y) {
            return Some((ROW_ARENA, None));
        }
        contains(layout::fight(), x, y).then_some((ROW_FIGHT, None))
    }

    /// Handles a click and returns the row that it was for.
    fn click(
        &mut self,
        x: i32,
        y: i32,
        edition: Edition,
        on_cycle_arena: &mut impl FnMut(i32),
    ) -> Option<i32> {
        let team = self.editing_team.min(1);
        if self.panel_open() && contains(layout::panel(team), x, y) {
            let line = (0..layout::PANEL_LINES)
                .find(|&line| contains(layout::panel_line(team, line), x, y))?;
            let ratio = self.teams[team].ratio_mode;
            let formation = self.teams[team].formation.max(0);
            let (row, formation, ratio) = match line {
                layout::PANEL_ZERO => (ROW_FORMATION, 0, ratio),
                layout::PANEL_FULL => (ROW_FORMATION, 6, ratio),
                1..=3 => (ROW_RATIO, formation, line as i32 - 1),
                _ => (ROW_FORMATION, line as i32 - 4, ratio),
            };
            self.cursor = row;
            self.apply_preset(team, formation, ratio, self.teams[team].defense, edition);
            return Some(row);
        }
        let (row, team) = Self::row_at(x, y)?;
        self.cursor = row;
        self.editing_team = team.unwrap_or(self.editing_team);
        match row {
            ROW_DEFENSE => {
                let defense = &mut self.teams[self.editing_team].defense;
                *defense = cycle_battle_multiplier_next(*defense);
            }
            ROW_ARENA => on_cycle_arena(1),
            _ => {}
        }
        Some(row)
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
        self.ticks = self.ticks.wrapping_add(1);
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
        let clicked = lclick
            .then(|| self.click(mx, my, edition, &mut on_cycle_arena))
            .flatten();
        if mouse_moved && !lclick && !self.panel_open() {
            if let Some((row, team)) = Self::row_at(mx, my) {
                // Its panel would cover what the mouse is moving to.
                if row != ROW_FORMATION {
                    self.cursor = row;
                    self.editing_team = team.unwrap_or(self.editing_team);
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

        if k_left || k_right {
            let dir = if k_left && !k_right { -1 } else { 1 };
            match self.cursor {
                ROW_TEAM => self.editing_team = 1 - team_idx,
                ROW_FORMATION => {
                    let next_form = (cur_form.max(0) + dir).rem_euclid(7);
                    self.apply_preset(team_idx, next_form, cur_ratio, cur_def, edition);
                }
                ROW_RATIO => {
                    let next_ratio = (cur_ratio + dir).rem_euclid(3);
                    self.apply_preset(team_idx, cur_form.max(0), next_ratio, cur_def, edition);
                }
                ROW_DEFENSE => {
                    self.teams[team_idx].defense = if dir > 0 {
                        cycle_battle_multiplier_next(cur_def)
                    } else {
                        cycle_battle_multiplier_prev(cur_def)
                    };
                }
                ROW_ARENA => on_cycle_arena(dir),
                _ => {}
            }
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        }

        if clicked.is_some_and(|row| row != ROW_FIGHT) {
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        }
        if (k_attack && self.cursor == ROW_FIGHT) || clicked == Some(ROW_FIGHT) {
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

    /// Clicks in the middle of `area` and returns what the scene asks for.
    fn click(scene: &mut BattleSetupScene, area: Rect, arenas: &mut Vec<i32>) -> Vec<HostAction> {
        let mut input = InputState::new();
        input.mouse_x = (area.x + area.w / 2) as i16;
        input.mouse_y = (area.y + area.h / 2) as i16;
        input.mouse_lbutton = true;
        input.mouse_lbutton_pressed_since_update = true;
        scene.update(
            Edition::Vanilla,
            &mut input,
            &ControlConfig::default(),
            &[CharSlotUi::default(); 8],
            |dir| arenas.push(dir),
        )
    }

    #[test]
    fn everything_on_the_page_can_be_clicked() {
        let mut scene = BattleSetupScene::new();
        scene.enter(Edition::Vanilla);
        let mut arenas = Vec::new();
        let mut click = |scene: &mut _, area| click(scene, area, &mut arenas);

        click(&mut scene, layout::team(1));
        assert_eq!((scene.cursor, scene.editing_team), (ROW_TEAM, 1));
        click(&mut scene, layout::defense(0));
        assert_eq!((scene.cursor, scene.editing_team), (ROW_DEFENSE, 0));
        assert_eq!([scene.teams[0].defense, scene.teams[1].defense], [150, 100]);

        // The panel lies over the first team and takes the clicks there.
        click(&mut scene, layout::default_setting(1));
        assert!(scene.panel_open());
        click(&mut scene, layout::panel_line(1, layout::size_line(2)));
        click(&mut scene, layout::panel_line(1, layout::formation_line(5)));
        assert_eq!(
            (scene.teams[1].formation, scene.teams[1].ratio_mode),
            (5, 2)
        );
        click(&mut scene, layout::panel_line(1, layout::PANEL_FULL));
        assert_eq!(
            (scene.teams[1].formation, scene.teams[1].ratio_mode),
            (6, 2)
        );
        click(&mut scene, layout::panel_line(1, layout::PANEL_ZERO));
        assert_eq!((scene.teams[1].formation, scene.editing_team), (0, 1));
        assert_eq!(scene.teams[0].defense, 150);

        click(&mut scene, layout::arena());
        assert!(!scene.panel_open());
        let actions = click(&mut scene, layout::fight());
        assert!(actions.contains(&HostAction::ChangeScene(SceneId::Loading)));
        assert_eq!(arenas, [1]);
    }

    #[test]
    fn nothing_on_the_page_overlaps() {
        let mut areas = vec![layout::arena(), layout::fight()];
        for team in 0..2 {
            areas.extend([layout::team(team), layout::defense(team)]);
            areas.push(layout::default_setting(team));
            for unit in 0..BATTLE_UNIT_IDS.len() {
                let (x, y) = layout::unit(team, unit);
                // The picture and the two counts below it.
                areas.push(Rect::new(x, y, 40, 0x50));
            }
        }
        for (i, a) in areas.iter().enumerate() {
            assert!(a.x >= 0 && a.x + a.w <= 794 && a.y >= 0 && a.y + a.h <= 550);
            for b in &areas[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{a:?} {b:?}");
            }
        }
    }

    /// How many of each unit the page shows on the field, and how many in reserve.
    fn shown(scene: &BattleSetupScene, team: usize) -> [[i32; 11]; 2] {
        let units = scene.teams[team].units;
        [units.map(|u| u.active_cap), units.map(|u| u.reserve_count)]
    }

    /// What the replays of original matches contain.
    #[test]
    fn a_balanced_army_has_the_numbers_of_the_original() {
        let original = [
            [
                [2, 2, 1, 1, 1, 0, 0, 1, 0, 1, 1],
                [4, 4, 1, 1, 1, 0, 0, 0, 0, 2, 2],
            ],
            [
                [4, 4, 2, 2, 2, 1, 1, 1, 1, 2, 2],
                [9, 9, 3, 3, 3, 0, 0, 1, 0, 4, 4],
            ],
            [
                [7, 7, 4, 4, 4, 1, 1, 1, 1, 3, 3],
                [13, 13, 4, 4, 4, 1, 1, 2, 1, 7, 7],
            ],
        ];
        let mut scene = BattleSetupScene::new();
        for (size, numbers) in original.into_iter().enumerate() {
            scene.apply_preset(0, 1, size as i32, 100, Edition::Vanilla);
            assert_eq!(shown(&scene, 0), numbers);
        }

        // This is also what the page starts with, at size S.
        let mut scene = BattleSetupScene::new();
        scene.enter(Edition::Vanilla);
        assert_eq!([shown(&scene, 0), shown(&scene, 1)], [original[0]; 2]);
        assert_eq!([scene.teams[0].defense, scene.teams[1].defense], [100; 2]);
    }

    /// Men on the field and in reserve at size L, without milk and beer, as the original counts them
    /// above a match.
    #[test]
    fn every_formation_has_as_many_men_as_in_the_original() {
        let mut scene = BattleSetupScene::new();
        let counts: [[i32; 2]; 7] = [0, 1, 2, 3, 4, 5, 6].map(|formation| {
            scene.apply_preset(0, formation, 2, 100, Edition::Vanilla);
            shown(&scene, 0).map(|units| units[..9].iter().sum())
        });
        let original = [
            [0, 0],
            [30, 43],
            [46, 51],
            [28, 28],
            [25, 26],
            [15, 13],
            [17, 255],
        ];
        assert_eq!(counts, original);
    }

    #[test]
    fn units_that_are_not_on_the_field_leave_their_reserve_out() {
        let mut scene = BattleSetupScene::new();
        scene.apply_preset(0, 1, 2, 150, Edition::Vanilla);
        scene.apply_preset(1, 5, 1, 300, Edition::Vanilla);
        scene.teams[0].units[1].active_cap = 0;
        let armies = scene.deployment();
        assert_eq!(
            armies.unit_ids[..armies.slot_count as usize],
            BATTLE_UNIT_IDS
        );
        assert_eq!(armies.active_caps[..3], [7, 0, 4]);
        assert_eq!(armies.reserve_counts[..3], [20, 0, 8]);
        assert_eq!(armies.active_caps[11..][5..9], [4, 2, 1, 2]);
        assert_eq!(armies.reserve_counts[11..][5..9], [6, 5, 2, 5]);
        assert_eq!((armies.team1_formation, armies.team2_formation), (1, 5));
        assert_eq!((armies.team1_ratio_mode, armies.team2_ratio_mode), (2, 1));
        assert_eq!((armies.team1_defense, armies.team2_defense), (150, 300));
    }

    #[test]
    fn ntsd_has_no_clones_sand_creatures_and_drinks() {
        let mut bs = BattleSetupScene::new();
        for formation in 1..=6 {
            bs.apply_preset(0, formation, 2, 150, Edition::Vanilla);
            bs.apply_preset(1, formation, 2, 150, Edition::Ntsd);
            let [vanilla, ntsd] = &bs.teams;
            for (vanilla, ntsd) in vanilla.units.iter().zip(&ntsd.units) {
                assert_eq!(vanilla.unit_id, ntsd.unit_id);
                let expected = if matches!(ntsd.unit_id, 33 | 39 | 122 | 123) {
                    0
                } else {
                    vanilla.total()
                };
                assert_eq!(ntsd.total(), expected, "{formation}: {}", ntsd.unit_id);
            }
        }

        // They do not come along from another edition.
        let army = bs.teams[1].clone();
        bs.apply_preset(1, 6, 2, 150, Edition::Vanilla);
        assert_ne!(bs.teams[1], army);
        bs.enter(Edition::Ntsd);
        assert_eq!(bs.teams[1], army);

        // Nor can they be added one by one.
        for unit in [2, 4, 9, 10] {
            bs.adjust_unit_count(1, unit, 5, Edition::Ntsd);
            assert_eq!(bs.teams[1].units[unit].total(), 0);
        }
        assert_eq!(bs.teams[1].formation, 6);

        // Other units can, which turns the formation into a custom one (-1).
        bs.adjust_unit_count(1, 0, 3, Edition::Ntsd);
        assert_eq!(bs.teams[1].units[0].reserve_count, 33);
        assert_eq!(bs.teams[1].formation, -1);
    }
}
