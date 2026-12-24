//! Options / Control Settings / Recording Profile scene (`SceneId::Options`).
//!
//! Parity: `lf2.exe` `0x004246B0` + `keep_live_app_controls` + `options_virtual_key_exit_p6`.

use crate::input::InputState;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, MemoryVfs, UiSoundId, VirtualKey};

#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum OptionsSubstate {
    #[default]
    ControlSettings = 0,
    ProfileSettings = 1,
    DisplaySettings = 2,
}

const ALL_CTRL_ACTIONS: [CtrlAction; 7] = [
    CtrlAction::Up,
    CtrlAction::Down,
    CtrlAction::Left,
    CtrlAction::Right,
    CtrlAction::Attack,
    CtrlAction::Jump,
    CtrlAction::Defend,
];

#[derive(Clone, Debug)]
pub struct OptionsUi {
    pub substate: OptionsSubstate,
    pub cfg: ControlConfig,
    pub rebind_player: Option<usize>,
    pub rebind_action: Option<CtrlAction>,
    pub editing_player_name: Option<usize>,
    pub editing_profile_field: usize,
    pub fullscreen: bool,
    pub cursor_blink_ticks: u32,
    pub cursor_visible: bool,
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
            fullscreen: false,
            cursor_blink_ticks: 0,
            cursor_visible: true,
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

    pub fn reset_to_defaults(&mut self) {
        self.cfg = ControlConfig::authentic_defaults();
        self.reset_edit_state();
    }

    #[inline]
    pub const fn is_auto_record_enabled(&self) -> bool {
        self.cfg.replay_mode != 0
    }

    #[inline]
    pub fn set_auto_record(&mut self, enabled: bool) {
        self.cfg.replay_mode = if enabled { 1 } else { 0 };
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

    pub fn save_to_vfs(&self, vfs: &mut MemoryVfs) {
        let content = self.cfg.to_control_txt();
        vfs.write_file("data/control.txt", content.into_bytes());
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

        // 1. Active key rebind mode
        if self.is_rebinding() {
            if vk == VirtualKey::Escape.as_u8() {
                self.cancel_rebind();
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                return (true, actions);
            }
            if vk != 0 {
                self.apply_rebind(vk as i32);
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                return (true, actions);
            }
            return (false, actions);
        }

        // 2. Active player name edit mode (max length 10, Backspace, vk_to_ascii)
        if let Some(p) = self.editing_player_name {
            if vk == VirtualKey::Return.as_u8() || vk == VirtualKey::Escape.as_u8() {
                self.finish_editing_name();
                actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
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

    /// Handles a gamepad button press during key rebinding (`1000 + button_idx`).
    pub fn handle_gamepad_button(&mut self, button_idx: i32) -> (bool, Vec<HostAction>) {
        if self.is_rebinding() && (0..16).contains(&button_idx) {
            self.apply_rebind(1000 + button_idx);
            return (true, vec![HostAction::PlayUiSound(UiSoundId::Ok)]);
        }
        (false, Vec::new())
    }

    /// Handles a left mouse click at `(mx, my)` matching `0x004246B0` button hitboxes.
    pub fn handle_mouse_click(
        &mut self,
        mx: i32,
        my: i32,
        live_cfg: &ControlConfig,
        vfs: Option<&mut MemoryVfs>,
    ) -> (bool, Vec<HostAction>) {
        let mut actions = Vec::new();

        match self.substate {
            OptionsSubstate::ControlSettings => {
                for p in 0..4 {
                    let col_x = 70 + p as i32 * 175;
                    // Name box (y: 110..=136)
                    if mx >= col_x && mx <= col_x + 155 && (110..=136).contains(&my) {
                        self.start_editing_name(p);
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                        return (true, actions);
                    }
                    // Device toggle (y: 145..=170)
                    if mx >= col_x && mx <= col_x + 155 && (145..=170).contains(&my) {
                        let next_dev = (self.cfg.players[p].device + 1) % 3;
                        self.cfg.players[p].device = next_dev;
                        self.cfg.players[p].keys[0] = next_dev;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                        return (true, actions);
                    }
                    // Action keys 1..=7 (y: 185 + k * 32, h = 26)
                    for (k, &action) in ALL_CTRL_ACTIONS.iter().enumerate() {
                        let ky = 185 + k as i32 * 32;
                        if mx >= col_x + 65 && mx <= col_x + 155 && my >= ky && my <= ky + 26 {
                            self.start_rebind(p, action);
                            actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                            return (true, actions);
                        }
                    }
                }

                // Bottom row buttons (y: 440..=472)
                if (440..=472).contains(&my) {
                    if (70..=180).contains(&mx) {
                        // Defaults
                        self.reset_to_defaults();
                        actions.push(HostAction::PlayUiSound(UiSoundId::Join));
                        return (true, actions);
                    }
                    if (200..=360).contains(&mx) {
                        // Fullscreen toggle
                        self.fullscreen = !self.fullscreen;
                        actions.push(HostAction::ToggleFullscreen);
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                        return (true, actions);
                    }
                    if (380..=530).contains(&mx) {
                        // Auto-Record toggle
                        self.set_auto_record(!self.is_auto_record_enabled());
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                        return (true, actions);
                    }
                    if (550..=645).contains(&mx) {
                        // Save
                        if let Some(fs) = vfs {
                            self.save_to_vfs(fs);
                        }
                        actions.push(HostAction::SaveControlConfig(Box::new(self.cfg.clone())));
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                        actions.push(HostAction::ChangeScene(SceneId::Title));
                        return (true, actions);
                    }
                    if (660..=755).contains(&mx) {
                        // Cancel
                        self.cfg = live_cfg.clone();
                        actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                        actions.push(HostAction::ChangeScene(SceneId::Title));
                        return (true, actions);
                    }
                }
            }
            OptionsSubstate::ProfileSettings => {
                // Back button: (340..=450, 440..=472)
                if (340..=450).contains(&mx) && (440..=472).contains(&my) {
                    actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                    actions.push(HostAction::ChangeScene(SceneId::Title));
                    return (true, actions);
                }
            }
            OptionsSubstate::DisplaySettings => {}
        }

        (false, actions)
    }

    /// Advances cursor blink and checks virtual Escape / Defend exit (`options_virtual_key_exit_p6`)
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
        if !self.is_rebinding() && !self.is_editing_name() {
            let trig = input.poll_menu_input_for_slots(live_cfg, slots);
            if trig.defend
                || input.is_vk_just_pressed(VirtualKey::Escape)
                || input.is_any_player_key_just_pressed(live_cfg, CtrlAction::Defend)
            {
                self.cfg = live_cfg.clone();
                actions.push(HostAction::PlayUiSound(UiSoundId::Cancel));
                actions.push(HostAction::ChangeScene(SceneId::Title));
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_preserves_live_p1_preset_and_rebinds_keyboard_and_gamepad() {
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
        assert_eq!(a1, vec![HostAction::PlayUiSound(UiSoundId::Cancel)]);

        // Rebind P1 Attack to 'U'
        ui.start_rebind(0, CtrlAction::Attack);
        let (c2, a2) = ui.handle_key_down(b'U', false, false, &live);
        assert!(c2 && !ui.is_rebinding());
        assert_eq!(ui.cfg.action_key(0, CtrlAction::Attack), b'U' as i32);
        assert_eq!(a2, vec![HostAction::PlayUiSound(UiSoundId::Ok)]);

        // Rebind P2 Jump via gamepad button 3 -> 1003
        ui.start_rebind(1, CtrlAction::Jump);
        let (cg, ag) = ui.handle_gamepad_button(3);
        assert!(cg && !ui.is_rebinding());
        assert_eq!(ui.cfg.action_key(1, CtrlAction::Jump), 1003);
        assert_eq!(ag, vec![HostAction::PlayUiSound(UiSoundId::Ok)]);

        // Click Save button -> writes VFS & emits SaveControlConfig + ChangeScene(Title)
        let (cs, acts_save) = ui.handle_mouse_click(580, 455, &live, Some(&mut vfs));
        assert!(cs);
        assert!(acts_save.contains(&HostAction::ChangeScene(SceneId::Title)));
        let saved_bytes = vfs
            .read_file("data/control.txt")
            .expect("saved control.txt");
        let reparsed = ControlConfig::parse(&String::from_utf8_lossy(saved_bytes)).unwrap();
        assert_eq!(reparsed.action_key(0, CtrlAction::Attack), b'U' as i32);
        assert_eq!(reparsed.action_key(1, CtrlAction::Jump), 1003);
    }

    #[test]
    fn options_name_editing_and_virtual_defend_exit_guard() {
        let mut live = ControlConfig::authentic_defaults();
        live.apply_web_preset(0, None); // P1 Defend = 'L'
        let slots = CharSlotUi::default_char_select_slots();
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
