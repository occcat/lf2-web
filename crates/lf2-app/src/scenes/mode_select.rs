//! Mode Select scene (`SceneId::ModeSelect`): 7 visible rows skipping `GameMode::Playback` (`6`).
//!
//! Parity: `lf2.exe` `0x00431D10`.

use crate::input::InputState;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, GameMode, UiSoundId, VirtualKey};

/// 7 visible mode rows `[0, 1, 2, 3, 4, 5, 7]`, skipping `6` (`GameMode::Playback`).
pub const VISIBLE_MODES: [GameMode; 7] = [
    GameMode::Vs,
    GameMode::Stage,
    GameMode::OneOnOne,
    GameMode::TwoOnTwo,
    GameMode::Battle,
    GameMode::Demo,
    GameMode::Quit,
];

pub const MODE_LABELS: [&str; 8] = [
    "VS Mode",
    "Stage Mode",
    "1 on 1 Championship",
    "2 on 2 Championship",
    "Battle Mode",
    "Demo",
    "Playback Recording",
    "Quit",
];

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ModeSelectScene {
    /// Cursor index `0..=6` into [`VISIBLE_MODES`].
    pub cursor: i32,
    /// See [`crate::Lf2App::set_borrowed`].
    pub borrowed: bool,
}

impl ModeSelectScene {
    pub const fn new() -> Self {
        Self {
            cursor: 0,
            borrowed: false,
        }
    }

    /// Whether `mode` cannot be chosen now. Survival is one of the stages.
    pub fn is_closed(&self, mode: GameMode) -> bool {
        self.borrowed && mode == GameMode::Stage
    }

    #[inline]
    pub fn selected_mode(&self) -> GameMode {
        let idx = self.cursor.clamp(0, (VISIBLE_MODES.len() - 1) as i32) as usize;
        VISIBLE_MODES[idx]
    }

    /// Steps the Mode Select scene by one tick.
    ///
    /// Returns `(chosen_mode_for_char_select, host_actions)`.
    pub fn update(
        &mut self,
        input: &mut InputState,
        ctrl: &ControlConfig,
        slots: &[CharSlotUi; 8],
    ) -> (Option<GameMode>, Vec<HostAction>) {
        let mut actions = Vec::new();
        let mut chosen_for_char_select = None;
        let trig = input.poll_menu_input_for_slots(ctrl, slots);

        let count = VISIBLE_MODES.len() as i32;
        if self.cursor < 0 || self.cursor >= count {
            self.cursor = 0;
        }

        let mut hovered: Option<i32> = None;
        let mx = input.mouse_x as i32;
        let my = input.mouse_y as i32;
        if (250..=580).contains(&mx) {
            for i in 0..count {
                let y_top = 208 + i * 30;
                if my >= y_top && my <= y_top + 24 {
                    hovered = Some(i);
                    self.cursor = i;
                    break;
                }
            }
        }

        if trig.up
            || input.is_player_key_just_pressed(ctrl, 0, CtrlAction::Up)
            || input.is_player_key_just_pressed(ctrl, 1, CtrlAction::Up)
        {
            self.cursor = (self.cursor + count - 1) % count;
        } else if trig.down
            || input.is_player_key_just_pressed(ctrl, 0, CtrlAction::Down)
            || input.is_player_key_just_pressed(ctrl, 1, CtrlAction::Down)
        {
            self.cursor = (self.cursor + 1) % count;
        }

        let clicked = hovered.is_some() && input.is_mouse_lbutton_just_pressed();
        if clicked
            || trig.attack
            || input.is_player_key_just_pressed(ctrl, 0, CtrlAction::Attack)
            || input.is_player_key_just_pressed(ctrl, 1, CtrlAction::Attack)
        {
            let mode = self.selected_mode();
            // "Quit" is the only one without a sound (`0x00431D10`).
            if self.is_closed(mode) {
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            } else if mode != GameMode::Quit {
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            }
            match mode {
                // The page says why, as long as the cursor is here.
                _ if self.is_closed(mode) => {}
                GameMode::Quit => actions.push(HostAction::ChangeScene(SceneId::Title)),
                GameMode::Demo => actions.push(HostAction::StartDemoBattle),
                GameMode::OneOnOne | GameMode::TwoOnTwo => {
                    actions.push(HostAction::EnterTournament(mode));
                }
                _ => {
                    chosen_for_char_select = Some(mode);
                    actions.push(HostAction::ChangeScene(SceneId::CharSelect));
                }
            }
        }

        if trig.defend
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
            || input.is_vk_just_pressed(VirtualKey::Escape)
        {
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            actions.push(HostAction::ChangeScene(SceneId::Title));
        }

        (chosen_for_char_select, actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_modes_skip_playback_6_and_wrap_mod_7() {
        assert!(!VISIBLE_MODES.contains(&GameMode::Playback));
        assert_eq!(VISIBLE_MODES[5], GameMode::Demo);
        assert_eq!(VISIBLE_MODES[6], GameMode::Quit);

        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        let mut ms = ModeSelectScene::new();
        let mut inp = InputState::new();

        // Up from 0 wraps to row 6 (Quit)
        inp.on_key_down(VirtualKey::Up.as_u8(), false);
        let (_, acts) = ms.update(&mut inp, &ctrl, &slots);
        assert_eq!(ms.cursor, 6);
        assert_eq!(ms.selected_mode(), GameMode::Quit);
        assert_eq!(acts, []);

        // Confirm Quit -> returns to Title
        inp.end_tick();
        inp.reset();
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        let (mode_out, acts2) = ms.update(&mut inp, &ctrl, &slots);
        assert_eq!(mode_out, None);
        assert_eq!(acts2, [HostAction::ChangeScene(SceneId::Title)]);
    }

    #[test]
    fn tournament_and_demo_rows_emit_dedicated_actions() {
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        let mut ms = ModeSelectScene {
            cursor: 2,
            ..ModeSelectScene::new()
        };
        let mut inp = InputState::new();
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        let (_, acts) = ms.update(&mut inp, &ctrl, &slots);
        assert!(acts.contains(&HostAction::EnterTournament(GameMode::OneOnOne)));

        ms.cursor = 5;
        inp.reset();
        inp.on_key_down(VirtualKey::Return.as_u8(), false);
        let (_, acts_demo) = ms.update(&mut inp, &ctrl, &slots);
        assert!(acts_demo.contains(&HostAction::StartDemoBattle));
    }

    #[test]
    fn stages_of_a_borrowed_edition_are_closed_and_nothing_else_is() {
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        let choose = |borrowed, cursor| {
            let mut ms = ModeSelectScene { cursor, borrowed };
            let mut inp = InputState::new();
            inp.on_key_down(VirtualKey::Return.as_u8(), false);
            let chosen = ms.update(&mut inp, &ctrl, &slots);
            assert_eq!(ms.cursor, cursor);
            chosen
        };
        for (row, mode) in (0..).zip(VISIBLE_MODES) {
            let closed = choose(true, row);
            if mode == GameMode::Stage {
                let cancel = HostAction::PlayUiSound(UiSoundId::Cancel);
                assert_eq!(closed, (None, vec![cancel]));
                assert_eq!(choose(false, row).0, Some(mode));
            } else {
                assert_eq!(closed, choose(false, row), "{mode:?}");
            }
        }
    }
}
