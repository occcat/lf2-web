//! The ladder of a championship (`SceneId::Tournament`, `0x00432ab0`, `0x00434ab0`).
//!
//! The bracket itself is `WorldState::tournament_mgr`. This scene shows it, starts its matches, and
//! comes back when the simulation has entered the result of one.

use crate::input::InputState;
use crate::scenes::{cycle_difficulty_value, step_roster_index, CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, GameMode, UiSoundId, VirtualKey};
use lf2_data::RosterEntry;
use lf2_gameplay::{
    TournamentController, TournamentDifficulty, TournamentMatchType, TournamentState, WorldState,
};

/// The list of the contestants. A row holds a picture of 45 pixels and its frame.
pub const ROW_X: i32 = 84;
pub const ROW_W: i32 = 540;
pub const ROW_H: i32 = 47;

/// Top of a contestant's row, `0..8`.
#[inline]
pub const fn row_y(row: i32) -> i32 {
    54 + row * 49
}

#[derive(Clone, Debug, Default)]
pub struct TournamentScene {
    pub cursor: i32,
}

impl TournamentScene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enter(
        &mut self,
        mode: GameMode,
        roster: &[RosterEntry],
        p1_name: &str,
        world: &mut WorldState,
    ) {
        self.cursor = 0;
        world.tournament_active_match = None;
        let mgr = &mut world.tournament_mgr;
        let match_type = if mode == GameMode::TwoOnTwo {
            TournamentMatchType::TwoOnTwo
        } else {
            TournamentMatchType::OneOnOne
        };
        mgr.init(match_type, 8);

        let p1_label = if p1_name.is_empty() { "P1" } else { p1_name };
        mgr.contestants[0].controller = TournamentController::Human;
        mgr.contestants[0].set_character(1, p1_label);
        for (contestant, entry) in mgr.contestants.iter_mut().zip(roster).skip(1) {
            contestant.name = entry.name.clone();
        }
        mgr.state = TournamentState::Select;
    }

    /// Goes on to the next match. One between computers is decided at once. For any other one this
    /// puts the contestants on their seats and leaves for `SceneId::Loading`.
    fn step_next_match(
        roster: &[RosterEntry],
        slots: &mut [CharSlotUi; 8],
        world: &mut WorldState,
    ) -> Vec<HostAction> {
        let mgr = &mut world.tournament_mgr;
        let Some(m) = mgr.find_next_match() else {
            mgr.state = TournamentState::Victory;
            return Vec::new();
        };
        if m.is_cpu_vs_cpu {
            mgr.simulate_cpu_match(m, &mut world.rng);
            return Vec::new();
        }

        for (slot, seat) in slots.iter_mut().zip(&m.seats) {
            let contestant = seat.map(|seat| &mgr.contestants[seat.contestant as usize]);
            slot.joined = contestant.is_some();
            slot.is_ready = contestant.is_some();
            slot.is_human = contestant.is_some_and(|c| c.controller == TournamentController::Human);
            if let Some(c) = contestant {
                slot.roster_idx = roster
                    .iter()
                    .position(|entry| entry.id as i32 == c.char_id)
                    .unwrap_or(1.min(roster.len().saturating_sub(1)));
                slot.team = if m.team1_slots.contains(&c.slot_id) {
                    1
                } else {
                    2
                };
            }
        }
        world.tournament_active_match = Some(m);
        vec![HostAction::ChangeScene(SceneId::Loading)]
    }

    /// Steps the Tournament scene UI by one tick.
    pub fn update(
        &mut self,
        input: &mut InputState,
        ctrl: &ControlConfig,
        roster: &[RosterEntry],
        slots: &mut [CharSlotUi; 8],
        world: &mut WorldState,
    ) -> Vec<HostAction> {
        let mgr = &mut world.tournament_mgr;
        let mut actions = Vec::new();
        let trig = input.poll_menu_input_for_slots(ctrl, slots);
        let k_up = trig.up || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Up);
        let k_down = trig.down || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Down);
        let k_left = trig.left || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Left);
        let k_right = trig.right || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Right);
        let k_attack =
            trig.attack || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack);
        let k_jump = trig.jump
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Jump)
            || input.is_vk_just_pressed(VirtualKey::Tab);
        let k_defend = trig.defend
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
            || input.is_vk_just_pressed(VirtualKey::Escape);

        if mgr.state == TournamentState::Victory {
            if k_attack || k_defend || input.is_mouse_lbutton_just_pressed() {
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
            }
            return actions;
        }

        let c_count = (mgr.contestants.len() as i32).clamp(1, 16);
        let lf2net = input.cheat_lf2net;

        if mgr.state == TournamentState::Select {
            if k_up {
                self.cursor = (self.cursor + c_count) % (c_count + 1);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            } else if k_down {
                self.cursor = (self.cursor + 1) % (c_count + 1);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            }

            let mx = input.mouse_x as i32;
            let my = input.mouse_y as i32;
            let lclick = input.is_mouse_lbutton_just_pressed();
            let mut clicked_row: Option<i32> = None;
            if (ROW_X..ROW_X + ROW_W).contains(&mx) && c_count <= 8 {
                for i in 0..c_count {
                    let ry = row_y(i);
                    if (ry..ry + ROW_H).contains(&my) {
                        if lclick {
                            self.cursor = i;
                            clicked_row = Some(i);
                        }
                        break;
                    }
                }
            }
            let clicked_start = lclick && (260..=534).contains(&mx) && (460..=494).contains(&my);
            if clicked_start {
                self.cursor = c_count;
            }

            if self.cursor < c_count {
                let c = &mut mgr.contestants[self.cursor as usize];
                let click_toggle_ctrl = clicked_row.is_some() && mx < 245;
                let click_cycle_char = clicked_row.is_some() && mx >= 245;
                if k_jump || click_toggle_ctrl {
                    c.controller = if c.controller == TournamentController::Human {
                        TournamentController::Computer
                    } else {
                        TournamentController::Human
                    };
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                }
                if k_left || k_right || click_cycle_char {
                    let dir = if k_left && !k_right && !click_cycle_char {
                        -1
                    } else {
                        1
                    };
                    let cur_ridx = roster
                        .iter()
                        .enumerate()
                        .skip(1)
                        .find(|(_, e)| e.id as i32 == c.char_id)
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                    let next_ridx = step_roster_index(roster, cur_ridx, dir, lf2net);
                    if next_ridx == 0 {
                        c.set_character(-1, "Random");
                    } else if let Some(entry) = roster.get(next_ridx) {
                        c.set_character(entry.id as i32, &entry.name);
                    }
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                }
            }

            if (k_attack && self.cursor == c_count) || clicked_start {
                let candidates: Vec<&RosterEntry> =
                    roster.iter().filter(|e| (1..30).contains(&e.id)).collect();
                mgr.autofill_randoms(&candidates, &mut world.rng);
                mgr.shuffle_bracket(&mut world.rng);
                mgr.state = TournamentState::Ladder;
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                return actions;
            }

            if k_defend {
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
            }
            return actions;
        }

        // Ladder / MatchSelect / ControllerAssign
        if k_left || k_right {
            let step = if k_right { 1 } else { -1 };
            let next = cycle_difficulty_value(mgr.difficulty as i32, step, lf2net);
            mgr.difficulty = TournamentDifficulty::from_i32(next);
            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
        }
        if k_attack || input.is_mouse_lbutton_just_pressed() {
            let next = Self::step_next_match(roster, slots, world);
            // `0x00432AB0`, `0x00434AB0`: the fanfare belongs to the champions.
            let sound = match world.tournament_mgr.state {
                TournamentState::Victory => UiSoundId::Pass,
                _ => UiSoundId::Ok,
            };
            actions.push(HostAction::PlayUiSound(sound));
            actions.extend(next);
            return actions;
        }
        if k_defend {
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            actions.push(HostAction::ChangeScene(SceneId::ModeSelect));
        }
        actions
    }
}
