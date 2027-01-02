//! Options / Control Settings / Recording Profile scene (`SceneId::Options`).
//!
//! Parity: `lf2.exe` `0x004246B0` + `keep_live_app_controls` + `options_virtual_key_exit_p6`.

use crate::devices::{set_pad_button, Device, Devices, ACTIONS, MAX_PADS, PAD_BACK, PAD_START};
use crate::input::InputState;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, MemoryVfs, UiSoundId, VirtualKey};
use lf2_render::Rect;

#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum OptionsSubstate {
    #[default]
    ControlSettings = 0,
    ProfileSettings = 1,
    DisplaySettings = 2,
}

/// The seven rows of a player's column, from top to bottom.
pub const KEY_ROWS: [CtrlAction; 7] = ACTIONS;

// The boxes of both screens, used for drawing them and for finding out what was clicked.
pub const DEFAULTS_BUTTON: Rect = Rect::new(70, 440, 110, 32);
pub const FULLSCREEN_BUTTON: Rect = Rect::new(200, 440, 160, 32);
pub const SAVE_BUTTON: Rect = Rect::new(550, 440, 95, 32);
pub const CANCEL_BUTTON: Rect = Rect::new(660, 440, 95, 32);
pub const BACK_BUTTON: Rect = Rect::new(340, 440, 110, 32);
/// Below the buttons on the left, and as wide as the two of them.
pub const INTERPOLATION_BOX: Rect = Rect::new(70, 480, 290, 26);

pub const fn player_column(player: usize) -> Rect {
    Rect::new(70 + player as i32 * 175, 95, 155, 330)
}

pub const fn name_box(player: usize) -> Rect {
    Rect::new(player_column(player).x + 5, 105, 145, 28)
}

/// The box with what the player plays with. Its left half goes back to the choice before, its right
/// half on to the next one.
pub const fn device_box(player: usize) -> Rect {
    Rect::new(player_column(player).x + 5, 137, 145, 22)
}

/// The box with the key of `KEY_ROWS[row]`.
pub const fn key_box(player: usize, row: usize) -> Rect {
    Rect::new(player_column(player).x + 65, 180 + row as i32 * 32, 85, 26)
}

#[derive(Clone, Debug)]
pub struct OptionsUi {
    pub substate: OptionsSubstate,
    pub cfg: ControlConfig,
    pub rebind_player: Option<usize>,
    pub rebind_action: Option<CtrlAction>,
    pub editing_player_name: Option<usize>,
    pub editing_profile_field: usize,
    pub cursor_blink_ticks: u32,
    pub cursor_visible: bool,
    /// Whether movement is drawn between the ticks, or `None` where this page does not ask: the web
    /// page has a button of its own, and a run without a window is a test. What counts is in
    /// `Lf2App`, which keeps this up to date. A change is made at once, like that of the full
    /// screen, and does not wait for "SAVE".
    pub interpolation: Option<bool>,
    /// What there is to play with at the moment. [`crate::MenuRouter`] keeps it up to date.
    pub devices: Devices,
    /// The key that ended the last edit, until it is released. While it is held down the system
    /// keeps repeating it, which must not count as a new key press.
    held_key: Option<u8>,
}

impl Default for OptionsUi {
    fn default() -> Self {
        Self::new()
    }
}

impl OptionsUi {
    pub fn new() -> Self {
        Self {
            substate: OptionsSubstate::ControlSettings,
            cfg: ControlConfig::authentic_defaults(),
            rebind_player: None,
            rebind_action: None,
            editing_player_name: None,
            editing_profile_field: 0,
            cursor_blink_ticks: 0,
            cursor_visible: true,
            interpolation: None,
            devices: Devices::default(),
            held_key: None,
        }
    }

    /// Initializes the Options UI while preserving active live P1 preset keybindings
    /// (`keep_live_app_controls`), loading profile fields from `data/control.txt` if present.
    pub fn init(&mut self, live_cfg: &ControlConfig, vfs: Option<&MemoryVfs>) {
        if let Some(fs) = vfs {
            self.reload_from_vfs(fs);
        }
        // Keep live player keybindings/names/flags, preserving VFS profile text if live is default
        let loaded_profile_name = self.cfg.profile_name.clone();
        let loaded_profile_email = self.cfg.profile_email.clone();
        let loaded_profile_info = self.cfg.profile_info.clone();
        self.cfg = live_cfg.clone();
        if self.cfg.profile_name == "<No name>" && !loaded_profile_name.is_empty() {
            self.cfg.profile_name = loaded_profile_name;
        }
        if self.cfg.profile_email == "<No email>" && !loaded_profile_email.is_empty() {
            self.cfg.profile_email = loaded_profile_email;
        }
        if self.cfg.profile_info == "<No info>" && !loaded_profile_info.is_empty() {
            self.cfg.profile_info = loaded_profile_info;
        }

        self.substate = OptionsSubstate::ControlSettings;
        self.held_key = None;
        self.reset_edit_state();
    }

    pub fn reset_edit_state(&mut self) {
        self.rebind_player = None;
        self.rebind_action = None;
        self.editing_player_name = None;
        self.editing_profile_field = 0;
    }

    pub fn set_substate(&mut self, substate: OptionsSubstate) {
        self.substate = substate;
        self.reset_edit_state();
    }

    #[inline]
    pub const fn is_rebinding(&self) -> bool {
        self.rebind_player.is_some() && self.rebind_action.is_some()
    }

    #[inline]
    pub const fn is_editing_name(&self) -> bool {
        self.editing_player_name.is_some()
    }

    pub fn start_rebind(&mut self, player_idx: usize, action: CtrlAction) {
        if player_idx < 4 {
            self.rebind_player = Some(player_idx);
            self.rebind_action = Some(action);
            self.editing_player_name = None;
        }
    }

    pub fn cancel_rebind(&mut self) {
        self.rebind_player = None;
        self.rebind_action = None;
    }

    pub fn apply_rebind(&mut self, vk_code: i32) {
        if let (Some(p), Some(act)) = (self.rebind_player, self.rebind_action) {
            self.cfg.players[p].keys[act as usize] = vk_code;
            self.rebind_player = None;
            self.rebind_action = None;
        }
    }

    /// Whether the boxes of a player are about a gamepad. While it is not there they are about the
    /// keys that the player has instead.
    pub fn shows_pad(&self, player: usize) -> bool {
        matches!(Device::of(&self.cfg.players[player]), Device::Pad(_))
            && !self.devices.has_keyboard(&self.cfg, player)
    }

    /// What a player can play with: the keyboard, every gamepad that is there, and the screen if
    /// somebody has touched it. The first gamepad can also be chosen before it is plugged in.
    fn device_choices(&self) -> Vec<Device> {
        let chosen = self.cfg.players.iter().map(Device::of);
        let chosen = chosen.filter_map(|device| match device {
            Device::Pad(pad) => Some(pad + 1),
            _ => None,
        });
        let pads = chosen.fold(self.devices.pad_places().max(1), usize::max);
        let pads = (0..pads.min(MAX_PADS)).map(Device::Pad);
        let touch = self.devices.has_touch().then_some(Device::Touch);
        let choices = [Device::Keyboard].into_iter();
        choices.chain(pads).chain(touch).collect()
    }

    /// Gives a player the next device, or the one before. Whoever had it goes back to the keyboard.
    pub fn step_device(&mut self, player: usize, step: isize) {
        let choices = self.device_choices();
        let current = Device::of(&self.cfg.players[player]);
        let at = choices.iter().position(|&choice| choice == current);
        let at = at.unwrap_or(0) as isize + step;
        let device = choices[at.rem_euclid(choices.len() as isize) as usize];
        if device != Device::Keyboard {
            for (other, control) in self.cfg.players.iter_mut().enumerate() {
                if other != player && Device::of(control) == device {
                    Device::Keyboard.give_to(control);
                }
            }
        }
        device.give_to(&mut self.cfg.players[player]);
        self.reset_edit_state();
    }

    /// A button of a gamepad went down. Returns whether this page was waiting for something, which
    /// means that the button must not do anything else.
    pub fn handle_pad_button(&mut self, button: u8) -> bool {
        if let (Some(player), Some(action)) = (self.rebind_player, self.rebind_action) {
            match button {
                PAD_BACK => self.cancel_rebind(),
                PAD_START => {}
                _ if self.shows_pad(player) => {
                    set_pad_button(&mut self.cfg.players[player], action, button);
                    self.cancel_rebind();
                }
                _ => {}
            }
            return true;
        }
        self.is_editing_name()
    }

    pub fn start_editing_name(&mut self, player_idx: usize) {
        if player_idx < 4 {
            self.editing_player_name = Some(player_idx);
            self.rebind_player = None;
            self.rebind_action = None;
        }
    }

    pub fn finish_editing_name(&mut self) {
        self.editing_player_name = None;
    }

    /// Resets what this screen shows. The recording profile has a screen of its own.
    pub fn reset_to_defaults(&mut self) {
        self.cfg.players = ControlConfig::authentic_defaults().players;
        self.reset_edit_state();
    }

    pub fn reload_from_vfs(&mut self, vfs: &MemoryVfs) -> bool {
        if let Some(bytes) = vfs.read_file("data/control.txt") {
            let text = String::from_utf8_lossy(bytes);
            if let Ok(parsed) = ControlConfig::parse(&text) {
                self.cfg = parsed;
                self.reset_edit_state();
                return true;
            }
        }
        false
    }

    /// Handles a raw key-down inside Options (key rebinding, player name editing, Escape cancel).
    /// Returns `(consumed, host_actions)`.
    pub fn handle_key_down(
        &mut self,
        vk: u8,
        shift_down: bool,
        caps_lock: bool,
        live_cfg: &ControlConfig,
    ) -> (bool, Vec<HostAction>) {
        let mut actions = Vec::new();
        if self.held_key == Some(vk) {
            return (true, actions);
        }

        // 1. Active key rebind mode
        if self.is_rebinding() {
            if vk == VirtualKey::Escape.as_u8() {
                self.cancel_rebind();
                self.held_key = Some(vk);
                return (true, actions);
            }
            if self
                .rebind_player
                .is_some_and(|player| self.shows_pad(player))
            {
                return (true, actions);
            }
            if vk != 0 {
                self.apply_rebind(vk as i32);
                self.held_key = Some(vk);
                return (true, actions);
            }
            return (false, actions);
        }

        // 2. Active player name edit mode (max length 10, Backspace, vk_to_ascii)
        if let Some(p) = self.editing_player_name {
            if vk == VirtualKey::Shift.as_u8() {
                // `InputState` keeps track of it for the following letters.
                return (false, actions);
            }
            if vk == VirtualKey::Return.as_u8() || vk == VirtualKey::Escape.as_u8() {
                self.finish_editing_name();
                self.held_key = Some(vk);
                return (true, actions);
            }
            if vk == VirtualKey::Backspace.as_u8() {
                self.cfg.players[p].name.pop();
                return (true, actions);
            }
            if let Some(ch) = VirtualKey::vk_to_ascii(vk as i32, shift_down, caps_lock) {
                if self.cfg.players[p].name.len() < 10 {
                    self.cfg.players[p].name.push(ch);
                }
                return (true, actions);
            }
            return (true, actions);
        }

        // 3. Global Escape -> discard edits & return to Title
        if vk == VirtualKey::Escape.as_u8() {
            self.cfg = live_cfg.clone();
            actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
            actions.push(HostAction::ChangeScene(SceneId::Title));
            return (true, actions);
        }

        (false, actions)
    }

    pub fn handle_key_up(&mut self, vk: u8) {
        if self.held_key == Some(vk) {
            self.held_key = None;
        }
    }

    /// Handles a left mouse click at `(mx, my)`. Names and keys are changed without a sound
    /// (`0x004246B0`).
    pub fn handle_mouse_click(
        &mut self,
        mx: i32,
        my: i32,
        live_cfg: &ControlConfig,
    ) -> Vec<HostAction> {
        let hit = |area: Rect| area.contains(mx, my);
        let ok = HostAction::PlayUiSound(UiSoundId::Ok);
        let leave = || {
            vec![
                HostAction::PlayUiSound(UiSoundId::Cancel),
                HostAction::ChangeScene(SceneId::Title),
            ]
        };

        match self.substate {
            OptionsSubstate::ControlSettings => {
                for p in 0..self.cfg.players.len() {
                    if hit(name_box(p)) {
                        self.start_editing_name(p);
                        return Vec::new();
                    }
                    let device = device_box(p);
                    if hit(device) {
                        let is_left = mx < device.x + device.w / 2;
                        self.step_device(p, if is_left { -1 } else { 1 });
                        return Vec::new();
                    }
                    if let Some(row) = (0..KEY_ROWS.len()).find(|&row| hit(key_box(p, row))) {
                        self.start_rebind(p, KEY_ROWS[row]);
                        return Vec::new();
                    }
                }
                if hit(DEFAULTS_BUTTON) {
                    self.reset_to_defaults();
                    return Vec::new();
                }
                if hit(FULLSCREEN_BUTTON) {
                    return vec![HostAction::ToggleFullscreen, ok];
                }
                if self.interpolation.is_some() && hit(INTERPOLATION_BOX) {
                    return vec![HostAction::ToggleInterpolation, ok];
                }
                if hit(SAVE_BUTTON) {
                    return vec![
                        HostAction::SaveControlConfig(Box::new(self.cfg.clone())),
                        ok,
                        HostAction::ChangeScene(SceneId::Title),
                    ];
                }
                if hit(CANCEL_BUTTON) {
                    self.cfg = live_cfg.clone();
                    return leave();
                }
            }
            OptionsSubstate::ProfileSettings => {
                if hit(BACK_BUTTON) {
                    return leave();
                }
            }
            OptionsSubstate::DisplaySettings => {}
        }
        Vec::new()
    }

    /// Advances cursor blink, handles a click and checks virtual Escape / Defend exit (`options_virtual_key_exit_p6`)
    /// when neither key-rebinding nor player-name editing is active.
    pub fn update(
        &mut self,
        input: &mut InputState,
        live_cfg: &ControlConfig,
        slots: &[CharSlotUi; 8],
    ) -> Vec<HostAction> {
        self.cursor_blink_ticks = self.cursor_blink_ticks.wrapping_add(1);
        if self.cursor_blink_ticks.is_multiple_of(16) {
            self.cursor_visible = !self.cursor_visible;
        }

        let mut actions = Vec::new();
        if input.is_mouse_lbutton_just_pressed() {
            let (mx, my) = (i32::from(input.mouse_x), i32::from(input.mouse_y));
            actions = self.handle_mouse_click(mx, my, live_cfg);
        }
        let leaving = actions.contains(&HostAction::ChangeScene(SceneId::Title));
        if !leaving && !self.is_rebinding() && !self.is_editing_name() {
            let trig = input.poll_menu_input_for_slots(live_cfg, slots);
            if trig.defend
                || input.is_vk_just_pressed(VirtualKey::Escape)
                || input.is_any_player_key_just_pressed(live_cfg, CtrlAction::Defend)
            {
                self.cfg = live_cfg.clone();
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                actions.push(HostAction::ChangeScene(SceneId::Title));
            } else if self.interpolation.is_some()
                && self.substate == OptionsSubstate::ControlSettings
                && input.is_sideways(live_cfg)
            {
                actions.push(HostAction::ToggleInterpolation);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_preserves_live_p1_preset_and_rebinds_keys() {
        let mut vfs = MemoryVfs::new();
        let mut disk_cfg = ControlConfig::authentic_defaults();
        disk_cfg.profile_name = "Kate Yang".into();
        vfs.write_file("data/control.txt", disk_cfg.to_control_txt().into_bytes());

        let mut live = ControlConfig::authentic_defaults();
        live.apply_web_preset(0, None); // P1 Up = 'W'

        let mut ui = OptionsUi::new();
        ui.init(&live, Some(&vfs));
        assert_eq!(ui.cfg.action_key(0, CtrlAction::Up), b'W' as i32);
        assert_eq!(ui.cfg.profile_name, "Kate Yang");

        // Rebind P1 Attack via keyboard, then cancel with Escape
        ui.start_rebind(0, CtrlAction::Attack);
        let (c1, a1) = ui.handle_key_down(VirtualKey::Escape.as_u8(), false, false, &live);
        assert!(c1 && !ui.is_rebinding());
        assert_eq!(a1, []);

        // Rebind P1 Attack to 'U'
        ui.start_rebind(0, CtrlAction::Attack);
        let (c2, a2) = ui.handle_key_down(b'U', false, false, &live);
        assert!(c2 && !ui.is_rebinding());
        assert_eq!(ui.cfg.action_key(0, CtrlAction::Attack), b'U' as i32);
        assert_eq!(a2, []);

        // Click Save button -> emits SaveControlConfig + ChangeScene(Title)
        let acts_save = ui.handle_mouse_click(580, 455, &live);
        assert!(acts_save.contains(&HostAction::ChangeScene(SceneId::Title)));
        let HostAction::SaveControlConfig(saved) = &acts_save[0] else {
            panic!("nothing was saved: {acts_save:?}");
        };
        let reparsed = ControlConfig::parse(&saved.to_control_txt()).unwrap();
        assert_eq!(reparsed.action_key(0, CtrlAction::Attack), b'U' as i32);
    }

    #[test]
    fn options_name_editing_and_virtual_defend_exit_guard() {
        let mut live = ControlConfig::authentic_defaults();
        live.apply_web_preset(0, None); // P1 Defend = 'L'
        let slots = [CharSlotUi::default(); 8];
        let mut ui = OptionsUi::new();
        ui.init(&live, None);

        // Start editing P1 name: virtual Defend ('L') must NOT exit while editing!
        ui.start_editing_name(0);
        ui.cfg.players[0].name.clear();
        let mut inp = InputState::new();
        inp.on_key_down(b'L', false);
        let no_exit = ui.update(&mut inp, &live, &slots);
        assert!(no_exit.is_empty());

        // Type "Hero" and Backspace -> "Her"
        for &(vk, shift) in &[(b'H', true), (b'E', false), (b'R', false), (b'O', false)] {
            ui.handle_key_down(vk, shift, false, &live);
        }
        assert_eq!(ui.cfg.players[0].name, "Hero");
        ui.handle_key_down(VirtualKey::Backspace.as_u8(), false, false, &live);
        assert_eq!(ui.cfg.players[0].name, "Her");
        ui.handle_key_down(VirtualKey::Return.as_u8(), false, false, &live);
        assert!(!ui.is_editing_name());

        // Now virtual Defend ('L') exits cleanly to Title
        inp.reset();
        inp.on_key_down(b'L', false);
        let exit_acts = ui.update(&mut inp, &live, &slots);
        assert!(exit_acts.contains(&HostAction::ChangeScene(SceneId::Title)));
    }
}
