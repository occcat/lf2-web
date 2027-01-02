//! Input latching, 256-byte Win32 VK table, `<33ms` sub-tick tap latches, Phase-0 F1..F9 latch,
//! 7-bit rising-edge menu polling, secret cheat FSMs, and F11/F12 volume control.
//!
//! Parity: `lf2.exe` `0x0043B3D0`, `0x00431B70`, `0x00431C70`, `0x004028A0`.

use crate::devices::{Devices, TABLE};
use crate::scenes::CharSlotUi;
use lf2_core::{ControlConfig, CtrlAction, VirtualKey};

/// Authentic LF2 pressed key state sentinel (`'d'`).
pub const KEY_DOWN: u8 = b'd';
/// Authentic LF2 released key state sentinel (`'u'`).
pub const KEY_UP: u8 = b'u';

pub const VOLUME_MIN: i32 = 0;
pub const VOLUME_MAX: i32 = 1000;
pub const VOLUME_STEP: i32 = 50;
pub const VOLUME_DISPLAY_TICKS: i32 = 100;

/// Per-tick rising-edge menu action triggers returned by [`InputState::poll_menu_input`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct MenuTriggers {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub attack: bool,
    pub jump: bool,
    pub defend: bool,
}

impl MenuTriggers {
    #[inline]
    pub const fn any(&self) -> bool {
        self.up || self.down || self.left || self.right || self.attack || self.jump || self.defend
    }
}

/// Optional per-slot battle-object click inputs (`world.objects[p].click_*`) folded into menu polling.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct SlotKeyClick {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub attack: bool,
    pub jump: bool,
    pub defend: bool,
}

/// Secret cheat code unlocked during [`InputState::on_key_down`].
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CheatUnlockEvent {
    /// `"lf2.net"` — unlocks hidden characters & `CRAZY!` difficulty.
    Lf2Net,
    /// `"herofighter.com"` — unlocks F6..F9 helper keys in Stage mode.
    Herofighter,
    /// `"ABC"` — enables developer frame debugger (`F10`).
    DevMode,
}

/// Side-effect summary emitted by [`InputState::on_key_down`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct KeyDownOutcome {
    pub cheat_unlocked: Option<CheatUnlockEvent>,
    /// New volume level (`0..=1000`) when F11 or F12 adjusted master volume.
    pub volume_changed: Option<i32>,
    /// `true` if `F10` toggled the developer frame/hitbox debugger.
    pub toggled_frame_debugger: bool,
    /// Latched battle function key VK (`F1..=F9`) when `in_battle` is true.
    pub fkey_latched: Option<u8>,
}

/// Authentic 256-key input state with `<33ms` sub-tick tap preservation, Phase-0 F-key latches,
/// non-colliding 7-bit menu rising-edge detector, cheat FSMs, and F11/F12 volume control.
///
/// The table of the keys goes on behind those of the keyboard, see [`crate::devices`].
#[derive(Clone, Debug)]
pub struct InputState {
    /// Current 256-byte Win32 VK state table (`b'd'` pressed, `b'u'` released).
    pub key_states: [u8; TABLE],
    /// Previous tick's 256-byte Win32 VK state table for edge detection.
    pub prev_key_states: [u8; TABLE],
    /// Sub-tick latch: `true` if key transitioned to pressed since the last [`Self::end_tick`].
    pub key_pressed_since_update: [bool; TABLE],
    /// Sub-tick deferred release: `true` if key went down and back up within the same `<33ms` tick.
    pub key_pending_up: [bool; TABLE],
    /// Tracks keys released since the last [`Self::poll_menu_input`] so back-to-back `<33ms` taps
    /// re-arm only the released action without disturbing concurrently held actions.
    key_released_since_poll: [bool; TABLE],
    /// Who has which gamepad, and where its stick is.
    pub devices: Devices,

    pub mouse_x: i16,
    pub mouse_y: i16,
    pub mouse_lbutton: bool,
    pub mouse_rbutton: bool,
    pub prev_mouse_lbutton: bool,
    pub mouse_lbutton_pressed_since_update: bool,
    pub mouse_lbutton_pending_up: bool,
    /// Nothing points anywhere once the button is up.
    mouse_leaves: bool,

    /// Phase-0 battle function-key latches (`index 0..9` = `F1..=F9`, `0..12` = `F1..=F12`).
    pub fkey_latched: [bool; 12],
    /// Independent 7-bit rising-edge latch per slot (`0..8`) for menu navigation.
    pub menu_join_latch: [u8; 8],
    /// Last computed menu triggers.
    pub menu_triggers: MenuTriggers,

    /// `"lf2.net"` unlocked flag (`'d'` in original binary).
    pub cheat_lf2net: bool,
    /// `"herofighter.com"` unlocked flag (`'d'` in original binary).
    pub cheat_herofighter: bool,
    cheat_lf2net_idx: u8,
    cheat_herofighter_idx: u8,
    cheat_abc_idx: u8,
    /// `"ABC"` developer mode unlocked flag.
    pub cheat_dev_mode: bool,
    /// Developer frame / hitbox debugger toggle (toggled via `F10` after `"ABC"`).
    pub frame_debugger_active: bool,

    /// Authentic volume level (`0..=1000`, step `50`, displayed as `volume_level / 10`).
    pub volume_level: i32,
    /// Remaining ticks to display the green `"Volume: XX"` OSD (`100` on F11/F12 press).
    pub volume_display_timer: i32,
}

impl Default for InputState {
    fn default() -> Self {
        Self::new()
    }
}

impl InputState {
    pub fn new() -> Self {
        Self {
            key_states: [KEY_UP; TABLE],
            prev_key_states: [KEY_UP; TABLE],
            key_pressed_since_update: [false; TABLE],
            key_pending_up: [false; TABLE],
            key_released_since_poll: [false; TABLE],
            devices: Devices::default(),
            mouse_x: 0,
            mouse_y: 0,
            mouse_lbutton: false,
            mouse_rbutton: false,
            prev_mouse_lbutton: false,
            mouse_lbutton_pressed_since_update: false,
            mouse_lbutton_pending_up: false,
            mouse_leaves: false,
            fkey_latched: [false; 12],
            menu_join_latch: [0; 8],
            menu_triggers: MenuTriggers::default(),
            cheat_lf2net: false,
            cheat_herofighter: false,
            cheat_lf2net_idx: 0,
            cheat_herofighter_idx: 0,
            cheat_abc_idx: 0,
            cheat_dev_mode: false,
            frame_debugger_active: false,
            volume_level: VOLUME_MAX,
            volume_display_timer: 0,
        }
    }

    /// Resets transient key/mouse/menu/F-key latches (parity: `0x00431C70`).
    /// Preserves cheat unlock flags, dev mode, and volume setting.
    pub fn reset(&mut self) {
        self.key_states.fill(KEY_UP);
        self.prev_key_states.fill(KEY_UP);
        self.key_pressed_since_update.fill(false);
        self.key_pending_up.fill(false);
        self.key_released_since_poll.fill(false);
        self.reset_devices();
        self.mouse_lbutton = false;
        self.mouse_rbutton = false;
        self.prev_mouse_lbutton = false;
        self.mouse_lbutton_pressed_since_update = false;
        self.mouse_lbutton_pending_up = false;
        self.menu_triggers = MenuTriggers::default();
        self.menu_join_latch.fill(0);
        self.fkey_latched.fill(false);
    }

    /// Makes the menus ignore the keys that are down now until they are released.
    pub fn ignore_held_menu_keys(&mut self) {
        self.menu_join_latch.fill(u8::MAX);
        self.key_released_since_poll.fill(false);
    }

    #[inline]
    pub fn clear_fkey_latches(&mut self) {
        self.fkey_latched.fill(false);
    }

    /// Consumes a latched F-key (`F1..=F12`) if present.
    pub fn take_fkey_latched(&mut self, vk: VirtualKey) -> bool {
        let code = vk.as_u8();
        let f1 = VirtualKey::F1.as_u8();
        let f12 = VirtualKey::F12.as_u8();
        if code >= f1 && code <= f12 {
            let idx = (code - f1) as usize;
            let was = self.fkey_latched[idx];
            self.fkey_latched[idx] = false;
            return was;
        }
        false
    }

    #[inline]
    pub fn is_fkey_latched(&self, vk: VirtualKey) -> bool {
        let code = vk.as_u8();
        let f1 = VirtualKey::F1.as_u8();
        let f12 = VirtualKey::F12.as_u8();
        if code >= f1 && code <= f12 {
            self.fkey_latched[(code - f1) as usize]
        } else {
            false
        }
    }

    #[inline]
    pub fn set_cheat_flags(&mut self, lf2net: bool, herofighter: bool) {
        self.cheat_lf2net = lf2net;
        self.cheat_herofighter = herofighter;
    }

    #[inline]
    pub fn toggle_lf2net(&mut self) -> bool {
        self.cheat_lf2net = !self.cheat_lf2net;
        self.cheat_lf2net
    }

    #[inline]
    pub fn toggle_herofighter(&mut self) -> bool {
        self.cheat_herofighter = !self.cheat_herofighter;
        self.cheat_herofighter
    }

    /// Sets volume from a 0..=100 percentage (used by Web slider / `_lf2_web_set_master_volume`).
    #[inline]
    pub fn set_master_volume_pct(&mut self, pct: i32) {
        self.volume_level = pct.clamp(0, 100) * 10;
    }

    #[inline]
    pub const fn master_volume_pct(&self) -> i32 {
        self.volume_level / 10
    }

    /// Handles the keys that change nothing but this computer: its volume (`F11`, `F12`) and what
    /// its screen shows (`F10`, once `"ABC"` has unlocked it).
    ///
    /// These also work during an online match, where no other key may get past the player's buttons.
    pub fn on_device_key(&mut self, vk: u8) -> KeyDownOutcome {
        let mut outcome = KeyDownOutcome::default();

        // Developer Frame Debugger toggle (requires A-B-C dev mode unlocked)
        if self.cheat_dev_mode && vk == VirtualKey::F10.as_u8() {
            self.frame_debugger_active = !self.frame_debugger_active;
            outcome.toggled_frame_debugger = true;
        }

        // Authentic F11 / F12 volume control (0x004028A0)
        if vk == VirtualKey::F11.as_u8() {
            self.volume_level = (self.volume_level - VOLUME_STEP).max(VOLUME_MIN);
            self.volume_display_timer = VOLUME_DISPLAY_TICKS;
            outcome.volume_changed = Some(self.volume_level);
        } else if vk == VirtualKey::F12.as_u8() {
            self.volume_level = (self.volume_level + VOLUME_STEP).min(VOLUME_MAX);
            self.volume_display_timer = VOLUME_DISPLAY_TICKS;
            outcome.volume_changed = Some(self.volume_level);
        }

        outcome
    }

    /// Handles a key-down event for Win32 VK `vk` (parity: `0x0043B3D0`).
    ///
    /// - Sets `<33ms` sub-tick latch so a press+release before the next 30 Hz tick is never lost.
    /// - Advances `"lf2.net"`, `"herofighter.com"`, and `"ABC"` cheat FSMs.
    /// - Latches `F1..=F9` during battle (`in_battle == true`) for Phase-0 dispatch.
    /// - Toggles `frame_debugger_active` on `F10` once `"ABC"` dev mode is unlocked.
    /// - Adjusts master volume on `F11` (`-50`) / `F12` (`+50`) within `0..=1000` (`timer = 100`).
    pub fn on_key_down(&mut self, vk: u8, in_battle: bool) -> KeyDownOutcome {
        self.press(usize::from(vk));

        let mut outcome = self.on_device_key(vk);

        // Secret Cheat Code 1: "lf2.net"
        let is_period = vk == VirtualKey::OemPeriod.as_u8() || vk == b'.';
        match self.cheat_lf2net_idx {
            0 => {
                if vk == b'L' {
                    self.cheat_lf2net_idx = 1;
                }
            }
            1 => {
                if vk == b'F' {
                    self.cheat_lf2net_idx = 2;
                } else if vk != b'L' {
                    self.cheat_lf2net_idx = 0;
                }
            }
            2 => {
                if vk == b'2' {
                    self.cheat_lf2net_idx = 3;
                } else if vk == b'L' {
                    self.cheat_lf2net_idx = 1;
                } else {
                    self.cheat_lf2net_idx = 0;
                }
            }
            3 => {
                if is_period {
                    self.cheat_lf2net_idx = 4;
                } else if vk == b'L' {
                    self.cheat_lf2net_idx = 1;
                } else {
                    self.cheat_lf2net_idx = 0;
                }
            }
            4 => {
                if vk == b'N' {
                    self.cheat_lf2net_idx = 5;
                } else if vk == b'L' {
                    self.cheat_lf2net_idx = 1;
                } else {
                    self.cheat_lf2net_idx = 0;
                }
            }
            5 => {
                if vk == b'E' {
                    self.cheat_lf2net_idx = 6;
                } else if vk == b'L' {
                    self.cheat_lf2net_idx = 1;
                } else {
                    self.cheat_lf2net_idx = 0;
                }
            }
            6 => {
                if vk == b'T' {
                    self.cheat_lf2net = true;
                    outcome.cheat_unlocked = Some(CheatUnlockEvent::Lf2Net);
                }
                self.cheat_lf2net_idx = if vk == b'L' { 1 } else { 0 };
            }
            _ => self.cheat_lf2net_idx = 0,
        }

        // Secret Cheat Code 2: "herofighter.com"
        match self.cheat_herofighter_idx {
            0 => {
                if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                }
            }
            1 => {
                if vk == b'E' {
                    self.cheat_herofighter_idx = 2;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            2 => {
                if vk == b'R' {
                    self.cheat_herofighter_idx = 3;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            3 => {
                if vk == b'O' {
                    self.cheat_herofighter_idx = 4;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            4 => {
                if vk == b'F' {
                    self.cheat_herofighter_idx = 5;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            5 => {
                if vk == b'I' {
                    self.cheat_herofighter_idx = 6;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            6 => {
                if vk == b'G' {
                    self.cheat_herofighter_idx = 7;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            7 => {
                if vk == b'H' {
                    self.cheat_herofighter_idx = 8;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            8 => {
                if vk == b'T' {
                    self.cheat_herofighter_idx = 9;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            9 => {
                if vk == b'E' {
                    self.cheat_herofighter_idx = 10;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            10 => {
                if vk == b'R' {
                    self.cheat_herofighter_idx = 11;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            11 => {
                if is_period {
                    self.cheat_herofighter_idx = 12;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            12 => {
                if vk == b'C' {
                    self.cheat_herofighter_idx = 13;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            13 => {
                if vk == b'O' {
                    self.cheat_herofighter_idx = 14;
                } else if vk == b'H' {
                    self.cheat_herofighter_idx = 1;
                } else {
                    self.cheat_herofighter_idx = 0;
                }
            }
            14 => {
                if vk == b'M' {
                    self.cheat_herofighter = true;
                    outcome.cheat_unlocked = Some(CheatUnlockEvent::Herofighter);
                }
                self.cheat_herofighter_idx = if vk == b'H' { 1 } else { 0 };
            }
            _ => self.cheat_herofighter_idx = 0,
        }

        // Secret Dev Mode Cheat: "A-B-C"
        match self.cheat_abc_idx {
            0 => {
                if vk == b'A' {
                    self.cheat_abc_idx = 1;
                }
            }
            1 => {
                if vk == b'B' {
                    self.cheat_abc_idx = 2;
                } else if vk != b'A' {
                    self.cheat_abc_idx = 0;
                }
            }
            2 => {
                if vk == b'C' {
                    self.cheat_abc_idx = 3;
                    self.cheat_dev_mode = true;
                    outcome.cheat_unlocked = Some(CheatUnlockEvent::DevMode);
                } else if vk != b'B' {
                    self.cheat_abc_idx = 0;
                }
            }
            _ => {}
        }

        // Phase-0 F1..F9 latch: ensures <33ms taps arriving on input_phase == 1 are never dropped.
        let f1 = VirtualKey::F1.as_u8();
        let f9 = VirtualKey::F9.as_u8();
        if in_battle && vk >= f1 && vk <= f9 {
            self.fkey_latched[(vk - f1) as usize] = true;
            outcome.fkey_latched = Some(vk);
        }

        outcome
    }

    /// Handles a key-up event for Win32 VK `vk`.
    /// Defers the release to [`Self::end_tick`] if the key was pressed in the current tick.
    #[inline]
    pub fn on_key_up(&mut self, vk: u8) {
        self.release(usize::from(vk));
    }

    /// Notes that an entry of the table went down.
    pub(crate) fn press(&mut self, idx: usize) {
        if self.key_states[idx] != KEY_DOWN {
            self.key_pressed_since_update[idx] = true;
        }
        self.key_pending_up[idx] = false;
        self.key_states[idx] = KEY_DOWN;
    }

    /// Notes that an entry of the table went up, which takes effect after the next tick if that has
    /// not seen it down yet.
    pub(crate) fn release(&mut self, idx: usize) {
        if self.key_pressed_since_update[idx] {
            self.key_pending_up[idx] = true;
        } else {
            self.key_states[idx] = KEY_UP;
            self.key_released_since_poll[idx] = true;
        }
    }

    /// Decides what the next tick sees, whatever happened since the last one.
    pub(crate) fn put(&mut self, idx: usize, is_down: bool) {
        self.key_states[idx] = if is_down { KEY_DOWN } else { KEY_UP };
        self.key_pressed_since_update[idx] = false;
        self.key_pending_up[idx] = false;
    }

    pub(crate) fn release_after_tick(&mut self, idx: usize) {
        self.key_pending_up[idx] = true;
    }

    /// Whether an entry of the table is down and was not released since then.
    pub(crate) fn is_entry_held(&self, idx: usize) -> bool {
        self.key_states[idx] == KEY_DOWN && !self.key_pending_up[idx]
    }

    #[inline]
    pub(crate) fn is_entry_down(&self, idx: usize) -> bool {
        self.key_states[idx] == KEY_DOWN
    }

    #[inline]
    pub fn on_mouse_move(&mut self, x: i16, y: i16) {
        self.mouse_x = x;
        self.mouse_y = y;
        self.mouse_leaves = false;
    }

    /// The finger that was the mouse is gone. The next tick still finds out what it has pressed.
    pub(crate) fn mouse_leaves(&mut self) {
        self.mouse_leaves = true;
    }

    /// Handles left mouse button press/release with the same `<33ms` sub-tick latch.
    #[inline]
    pub fn on_mouse_left(&mut self, down: bool) {
        if down {
            if !self.mouse_lbutton {
                self.mouse_lbutton_pressed_since_update = true;
            }
            self.mouse_lbutton_pending_up = false;
            self.mouse_lbutton = true;
        } else if self.mouse_lbutton_pressed_since_update {
            self.mouse_lbutton_pending_up = true;
        } else {
            self.mouse_lbutton = false;
        }
    }

    #[inline]
    pub fn on_mouse_right(&mut self, down: bool) {
        self.mouse_rbutton = down;
    }

    /// Flushes edge detectors and releases any sub-tick deferred key/mouse ups at end of tick.
    pub fn end_tick(&mut self) {
        self.prev_key_states = self.key_states;
        self.prev_mouse_lbutton = self.mouse_lbutton;

        for k in 0..TABLE {
            self.key_pressed_since_update[k] = false;
            if self.key_pending_up[k] {
                self.key_states[k] = KEY_UP;
                // Reflect the deferred release in prev_key_states too so an immediate
                // back-to-back <33ms tap on the very next tick registers as a fresh press.
                self.prev_key_states[k] = KEY_UP;
                self.key_pending_up[k] = false;
                self.key_released_since_poll[k] = true;
            }
        }

        self.mouse_lbutton_pressed_since_update = false;
        if self.mouse_lbutton_pending_up {
            self.mouse_lbutton = false;
            self.prev_mouse_lbutton = false;
            self.mouse_lbutton_pending_up = false;
        }
        if self.mouse_leaves && !self.mouse_lbutton {
            self.on_mouse_move(-1, -1);
        }
    }

    /// Advances the green `"Volume: XX"` OSD countdown by one tick and returns the label when active.
    pub fn tick_volume_osd(&mut self) -> Option<String> {
        if self.volume_display_timer > 0 {
            self.volume_display_timer -= 1;
            Some(format!("Volume: {}", self.master_volume_pct()))
        } else {
            None
        }
    }

    #[inline]
    pub fn is_key_down(&self, vk: u8) -> bool {
        self.key_states[vk as usize] == KEY_DOWN
    }

    #[inline]
    pub fn is_key_just_pressed(&self, vk: u8) -> bool {
        self.is_entry_just_pressed(usize::from(vk))
    }

    pub(crate) fn is_entry_just_pressed(&self, idx: usize) -> bool {
        self.key_states[idx] == KEY_DOWN && self.prev_key_states[idx] != KEY_DOWN
    }

    #[inline]
    pub fn is_vk_down(&self, vk: VirtualKey) -> bool {
        self.is_key_down(vk.as_u8())
    }

    #[inline]
    pub fn is_vk_just_pressed(&self, vk: VirtualKey) -> bool {
        self.is_key_just_pressed(vk.as_u8())
    }

    /// Left and Right of the keyboard or of a gamepad, for a choice next to an input box. The keys
    /// of the players may be digits or letters, which are typed there.
    pub(crate) fn is_sideways(&self, ctrl: &ControlConfig) -> bool {
        self.is_vk_just_pressed(VirtualKey::Left)
            || self.is_vk_just_pressed(VirtualKey::Right)
            || self.is_any_pad_just_pressed(ctrl, CtrlAction::Left)
            || self.is_any_pad_just_pressed(ctrl, CtrlAction::Right)
    }

    #[inline]
    pub fn is_mouse_lbutton_just_pressed(&self) -> bool {
        self.mouse_lbutton && !self.prev_mouse_lbutton
    }

    #[inline]
    pub fn is_player_key_down(
        &self,
        ctrl: &ControlConfig,
        player_idx: usize,
        action: CtrlAction,
    ) -> bool {
        let mut sources = self.sources(ctrl, player_idx, action);
        sources.any(|idx| self.is_entry_down(idx))
    }

    #[inline]
    pub fn is_player_key_just_pressed(
        &self,
        ctrl: &ControlConfig,
        player_idx: usize,
        action: CtrlAction,
    ) -> bool {
        let mut sources = self.sources(ctrl, player_idx, action);
        sources.any(|idx| self.is_entry_just_pressed(idx))
    }

    pub fn is_any_player_key_just_pressed(&self, ctrl: &ControlConfig, action: CtrlAction) -> bool {
        (0..4).any(|p| self.is_player_key_just_pressed(ctrl, p, action))
    }

    #[inline]
    fn is_player_key_rearmed(
        &self,
        ctrl: &ControlConfig,
        player_idx: usize,
        action: CtrlAction,
    ) -> bool {
        let mut sources = self.sources(ctrl, player_idx, action);
        sources.any(|idx| self.is_entry_rearmed(idx))
    }

    #[inline]
    fn is_vk_rearmed(&self, vk: VirtualKey) -> bool {
        self.is_entry_rearmed(usize::from(vk.as_u8()))
    }

    fn is_entry_rearmed(&self, idx: usize) -> bool {
        self.key_states[idx] == KEY_DOWN && self.key_released_since_poll[idx]
    }

    /// Independent 7-bit rising-edge menu input poller (parity: `0x00431B70`).
    ///
    /// Only P1 (`p == 0`) or joined human slots (`p < 4 && joined_humans[p]`) drive the global
    /// menu cursor, preventing unjoined P3/P4 default keys (such as P4 Left `'J'`) from colliding
    /// with P1 WASD+JKL (`'J'` Attack). P1 also ORs Arrow keys, Return (Attack), and Escape (Defend).
    pub fn poll_menu_input(
        &mut self,
        ctrl: &ControlConfig,
        joined_humans: &[bool; 4],
        slot_clicks: Option<&[SlotKeyClick; 8]>,
    ) -> MenuTriggers {
        let mut trig = MenuTriggers::default();

        for p in 0..8 {
            let mut up = false;
            let mut down = false;
            let mut right = false;
            let mut left = false;
            let mut attack = false;
            let mut jump = false;
            let mut defend = false;

            if let Some(clicks) = slot_clicks {
                let c = clicks[p];
                up |= c.up;
                down |= c.down;
                right |= c.right;
                left |= c.left;
                attack |= c.attack;
                jump |= c.jump;
                defend |= c.defend;
            }

            let mut rearmed_mask: u8 = 0;

            if p == 0 || (p < 4 && joined_humans[p]) {
                up |= self.is_player_key_down(ctrl, p, CtrlAction::Up);
                down |= self.is_player_key_down(ctrl, p, CtrlAction::Down);
                right |= self.is_player_key_down(ctrl, p, CtrlAction::Right);
                left |= self.is_player_key_down(ctrl, p, CtrlAction::Left);
                attack |= self.is_player_key_down(ctrl, p, CtrlAction::Attack);
                jump |= self.is_player_key_down(ctrl, p, CtrlAction::Jump);
                defend |= self.is_player_key_down(ctrl, p, CtrlAction::Defend);

                if self.is_player_key_rearmed(ctrl, p, CtrlAction::Up) {
                    rearmed_mask |= 1 << 0;
                }
                if self.is_player_key_rearmed(ctrl, p, CtrlAction::Down) {
                    rearmed_mask |= 1 << 1;
                }
                if self.is_player_key_rearmed(ctrl, p, CtrlAction::Right) {
                    rearmed_mask |= 1 << 2;
                }
                if self.is_player_key_rearmed(ctrl, p, CtrlAction::Left) {
                    rearmed_mask |= 1 << 3;
                }
                if self.is_player_key_rearmed(ctrl, p, CtrlAction::Attack) {
                    rearmed_mask |= 1 << 4;
                }
                if self.is_player_key_rearmed(ctrl, p, CtrlAction::Jump) {
                    rearmed_mask |= 1 << 5;
                }
                if self.is_player_key_rearmed(ctrl, p, CtrlAction::Defend) {
                    rearmed_mask |= 1 << 6;
                }
            }

            if p == 0 {
                up |= self.is_vk_down(VirtualKey::Up);
                down |= self.is_vk_down(VirtualKey::Down);
                right |= self.is_vk_down(VirtualKey::Right);
                left |= self.is_vk_down(VirtualKey::Left);
                attack |= self.is_vk_down(VirtualKey::Return);
                defend |= self.is_vk_down(VirtualKey::Escape);

                if self.is_vk_rearmed(VirtualKey::Up) {
                    rearmed_mask |= 1 << 0;
                }
                if self.is_vk_rearmed(VirtualKey::Down) {
                    rearmed_mask |= 1 << 1;
                }
                if self.is_vk_rearmed(VirtualKey::Right) {
                    rearmed_mask |= 1 << 2;
                }
                if self.is_vk_rearmed(VirtualKey::Left) {
                    rearmed_mask |= 1 << 3;
                }
                if self.is_vk_rearmed(VirtualKey::Return) {
                    rearmed_mask |= 1 << 4;
                }
                if self.is_vk_rearmed(VirtualKey::Escape) {
                    rearmed_mask |= 1 << 6;
                }
            }

            let mut cur_mask: u8 = 0;
            if up {
                cur_mask |= 1 << 0;
            }
            if down {
                cur_mask |= 1 << 1;
            }
            if right {
                cur_mask |= 1 << 2;
            }
            if left {
                cur_mask |= 1 << 3;
            }
            if attack {
                cur_mask |= 1 << 4;
            }
            if jump {
                cur_mask |= 1 << 5;
            }
            if defend {
                cur_mask |= 1 << 6;
            }

            let rising = (cur_mask & !self.menu_join_latch[p]) | (cur_mask & rearmed_mask);
            self.menu_join_latch[p] = cur_mask;

            if (rising & (1 << 0)) != 0 {
                trig.up = true;
            }
            if (rising & (1 << 1)) != 0 {
                trig.down = true;
            }
            if (rising & (1 << 2)) != 0 {
                trig.right = true;
            }
            if (rising & (1 << 3)) != 0 {
                trig.left = true;
            }
            if (rising & (1 << 4)) != 0 {
                trig.attack = true;
            }
            if (rising & (1 << 5)) != 0 {
                trig.jump = true;
            }
            if (rising & (1 << 6)) != 0 {
                trig.defend = true;
            }
        }

        self.key_released_since_poll.fill(false);
        self.menu_triggers = trig;
        trig
    }

    /// Convenience wrapper extracting `joined && is_human` for slots `0..4`.
    pub fn poll_menu_input_for_slots(
        &mut self,
        ctrl: &ControlConfig,
        slots: &[CharSlotUi; 8],
    ) -> MenuTriggers {
        let joined_humans = [
            slots[0].joined && slots[0].is_human,
            slots[1].joined && slots[1].is_human,
            slots[2].joined && slots[2].is_human,
            slots[3].joined && slots[3].is_human,
        ];
        self.poll_menu_input(ctrl, &joined_humans, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtick_tap_latch_survives_until_end_tick_and_releases_after() {
        let mut inp = InputState::new();
        // Press and release within the same <33ms frame before update reads it
        inp.on_key_down(b'J', false);
        inp.on_key_up(b'J');
        assert!(inp.is_key_down(b'J'));
        assert!(inp.is_key_just_pressed(b'J'));

        // Same for left mouse button
        inp.on_mouse_left(true);
        inp.on_mouse_left(false);
        assert!(inp.mouse_lbutton);
        assert!(inp.is_mouse_lbutton_just_pressed());

        // End tick flushes pending ups
        inp.end_tick();
        assert!(!inp.is_key_down(b'J'));
        assert!(!inp.is_key_just_pressed(b'J'));
        assert!(!inp.mouse_lbutton);
        assert!(!inp.is_mouse_lbutton_just_pressed());
    }

    #[test]
    fn phase0_fkey_latch_captures_f1_to_f9_only_in_battle() {
        let mut inp = InputState::new();
        let out_menu = inp.on_key_down(VirtualKey::F6.as_u8(), false);
        assert_eq!(out_menu.fkey_latched, None);
        assert!(!inp.is_fkey_latched(VirtualKey::F6));

        let out_battle = inp.on_key_down(VirtualKey::F6.as_u8(), true);
        assert_eq!(out_battle.fkey_latched, Some(VirtualKey::F6.as_u8()));
        assert!(inp.is_fkey_latched(VirtualKey::F6));
        assert!(inp.take_fkey_latched(VirtualKey::F6));
        assert!(!inp.is_fkey_latched(VirtualKey::F6));
    }

    #[test]
    fn poll_menu_input_7bit_rising_edge_and_no_p1_j_vs_p4_left_collision() {
        let mut inp = InputState::new();
        // Authentic defaults have P4 Left = 'J' (74). Now apply custom P1 Attack = 'J' while keeping P4 default!
        let mut ctrl = ControlConfig::authentic_defaults();
        ctrl.players[0].keys[CtrlAction::Attack as usize] = b'J' as i32;
        assert_eq!(ctrl.action_key(3, CtrlAction::Left), b'J' as i32);

        // With P4 NOT joined, pressing 'J' must trigger ONLY Attack (not Left!)
        let joined = [false, false, false, false];
        inp.on_key_down(b'J', false);
        let trig = inp.poll_menu_input(&ctrl, &joined, None);
        assert!(trig.attack);
        assert!(!trig.left);

        // Holding 'J' while rolling onto 'K' (Jump on P1) must fire Jump without re-firing Attack
        ctrl.players[0].keys[CtrlAction::Jump as usize] = b'K' as i32;
        inp.on_key_down(b'K', false);
        let trig2 = inp.poll_menu_input(&ctrl, &joined, None);
        assert!(!trig2.attack);
        assert!(trig2.jump);

        // Holding Right while double-tapping Attack (<33ms) on consecutive ticks re-arms ONLY Attack
        inp.reset();
        ctrl.players[0].keys[CtrlAction::Right as usize] = b'D' as i32;
        inp.on_key_down(b'D', false);
        inp.on_key_down(b'J', false);
        inp.on_key_up(b'J');
        let t1 = inp.poll_menu_input(&ctrl, &joined, None);
        assert!(t1.right && t1.attack);
        inp.end_tick();

        inp.on_key_down(b'J', false);
        inp.on_key_up(b'J');
        let t2 = inp.poll_menu_input(&ctrl, &joined, None);
        assert!(!t2.right, "held Right must not re-fire");
        assert!(t2.attack, "back-to-back <33ms Attack tap must fire");
    }

    #[test]
    fn all_three_secret_cheat_fsms_and_f10_dev_debugger() {
        let mut inp = InputState::new();
        // Type "llf2.net" (testing prefix recovery on doubled 'L')
        for &vk in &[
            b'L',
            b'L',
            b'F',
            b'2',
            VirtualKey::OemPeriod.as_u8(),
            b'N',
            b'E',
            b'T',
        ] {
            inp.on_key_down(vk, false);
        }
        assert!(inp.cheat_lf2net);
        assert!(!inp.cheat_herofighter);

        // Type "herofighter.com"
        for &vk in &[
            b'H',
            b'E',
            b'R',
            b'O',
            b'F',
            b'I',
            b'G',
            b'H',
            b'T',
            b'E',
            b'R',
            VirtualKey::OemPeriod.as_u8(),
            b'C',
            b'O',
            b'M',
        ] {
            inp.on_key_down(vk, false);
        }
        assert!(inp.cheat_herofighter);

        // F10 before "ABC" does nothing
        assert!(
            !inp.on_key_down(VirtualKey::F10.as_u8(), false)
                .toggled_frame_debugger
        );
        assert!(!inp.frame_debugger_active);

        // Type "ABC"
        inp.on_key_down(b'A', false);
        inp.on_key_down(b'B', false);
        let dev = inp.on_key_down(b'C', false);
        assert_eq!(dev.cheat_unlocked, Some(CheatUnlockEvent::DevMode));
        assert!(inp.cheat_dev_mode);

        // Now F10 toggles frame debugger
        assert!(
            inp.on_key_down(VirtualKey::F10.as_u8(), false)
                .toggled_frame_debugger
        );
        assert!(inp.frame_debugger_active);
    }

    #[test]
    fn f11_f12_volume_step_clamp_and_osd_timer() {
        let mut inp = InputState::new();
        assert_eq!(inp.volume_level, 1000);

        let down = inp.on_key_down(VirtualKey::F11.as_u8(), false);
        assert_eq!(down.volume_changed, Some(950));
        assert_eq!(inp.volume_display_timer, 100);
        assert_eq!(inp.tick_volume_osd().as_deref(), Some("Volume: 95"));
        assert_eq!(inp.volume_display_timer, 99);

        // Clamp at 0
        for _ in 0..30 {
            inp.on_key_down(VirtualKey::F11.as_u8(), false);
        }
        assert_eq!(inp.volume_level, 0);

        // Clamp at 1000
        for _ in 0..30 {
            inp.on_key_down(VirtualKey::F12.as_u8(), false);
        }
        assert_eq!(inp.volume_level, 1000);
    }
}
