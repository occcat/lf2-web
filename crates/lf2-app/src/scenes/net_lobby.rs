//! Network Game Host / Client IP Lobby scene (`SceneId::NetLobby`).
//!
//! Parity: `lf2.exe` `0x00402B60..0x004031D0`, non-blocking web fallback,
//! and authentic IP text input widget (`net_lobby_input_t`).

use crate::input::InputState;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, UiSoundId, VirtualKey};

pub const DEFAULT_NET_PORT: u16 = 12345;
pub const MAX_NET_IP_LEN: usize = 299;

/// Sub-state of `SceneId::NetLobby` (serialized as `netLobbyState` in `state_json`).
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum NetLobbyState {
    #[default]
    Menu = 0,
    HostWaiting = 1,
    ClientIpInput = 2,
    ClientConnecting = 3,
    Connected = 4,
    Error = 5,
}

impl NetLobbyState {
    #[inline]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Authentic IP/Lobby text input widget (`0x004031B0` / `0x004031D0`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NetIpInput {
    pub active: bool,
    pub text: String,
    pub key_count: i32,
}

impl NetIpInput {
    /// Parity `0x004031B0`: resets control fields while preserving `text`.
    pub fn reset_control_fields(&mut self) {
        self.active = false;
        self.key_count = 0;
    }

    pub fn clear_and_activate(&mut self) {
        self.text.clear();
        self.active = true;
        self.key_count = 0;
    }

    /// Parity `0x004031D0` (`net_lobby_key_msg`): accepts `' '`, `'.'` (`0xBE`), `'B'..='Y'`
    /// (intentionally excluding `'A'` and `'Z'` per binary), `'0'..='9'`, Backspace, and Enter.
    pub fn handle_vk(&mut self, vk: u8) {
        let accepted_char = if vk == 0x20 {
            Some(' ')
        } else if vk == VirtualKey::OemPeriod.as_u8() {
            Some('.')
        } else if (0x42..=0x59).contains(&vk) || (0x30..=0x39).contains(&vk) {
            Some(vk as char)
        } else {
            None
        };

        if let Some(ch) = accepted_char {
            if self.text.len() < MAX_NET_IP_LEN {
                self.text.push(ch);
                self.key_count += 1;
            }
            return;
        }

        if vk == VirtualKey::Backspace.as_u8() {
            self.text.pop();
        } else if vk == VirtualKey::Return.as_u8() {
            self.active = false;
        }
    }
}

#[derive(Clone, Debug)]
pub struct NetLobbyScene {
    pub state: NetLobbyState,
    /// Menu cursor `0..=2`: `0 = Host Game`, `1 = Connect to Opponent`, `2 = Back`.
    pub cursor: i32,
    pub local_ip: String,
    pub status_msg: String,
    /// What a host has to know while it waits, below [`Self::status_msg`].
    pub hint: String,
    pub ip_input: NetIpInput,
    pub default_port: u16,
}

impl Default for NetLobbyScene {
    fn default() -> Self {
        Self::new()
    }
}

impl NetLobbyScene {
    pub fn new() -> Self {
        Self {
            state: NetLobbyState::Menu,
            cursor: 0,
            local_ip: String::from("127.0.0.1"),
            status_msg: String::new(),
            hint: String::new(),
            ip_input: NetIpInput::default(),
            default_port: DEFAULT_NET_PORT,
        }
    }

    pub fn enter(&mut self, local_ip: impl Into<String>) {
        self.local_ip = local_ip.into();
        self.ip_input.reset_control_fields();
        self.ip_input.text.clear();
        self.state = NetLobbyState::Menu;
        self.cursor = 0;
        self.status_msg.clear();
    }

    /// Forwards keystrokes to the IP input widget while in `ClientIpInput`.
    ///
    /// The digits and the period of the numeric keypad count as well. The original ignores them.
    pub fn on_key_down(&mut self, vk: u8) {
        const NUMPAD_0: u8 = VirtualKey::Numpad0.as_u8();
        const NUMPAD_9: u8 = VirtualKey::Numpad9.as_u8();
        const DECIMAL: u8 = VirtualKey::Decimal.as_u8();
        let vk = match vk {
            NUMPAD_0..=NUMPAD_9 => vk - NUMPAD_0 + b'0',
            DECIMAL => VirtualKey::OemPeriod.as_u8(),
            _ => vk,
        };
        if self.state == NetLobbyState::ClientIpInput && self.ip_input.active {
            self.ip_input.handle_vk(vk);
        }
    }

    pub fn start_host(&mut self, is_web: bool, port: u16) -> Vec<HostAction> {
        if is_web {
            self.state = NetLobbyState::Menu;
            self.status_msg =
                "Browser build uses local 1-4P / AI modes (raw TCP unavailable)".into();
            return vec![HostAction::PlayUiSound(UiSoundId::Cancel)];
        }
        self.state = NetLobbyState::HostWaiting;
        self.hint.clear();
        self.status_msg = format!("Waiting for opponent on {}:{}", self.local_ip, port);
        vec![
            HostAction::PlayUiSound(UiSoundId::Ok),
            HostAction::NetStartHost { port },
        ]
    }

    pub fn connect_client(&mut self, is_web: bool, ip: &str, port: u16) -> Vec<HostAction> {
        if is_web {
            self.state = NetLobbyState::Menu;
            self.status_msg =
                "Browser build uses local 1-4P / AI modes (raw TCP unavailable)".into();
            return vec![HostAction::PlayUiSound(UiSoundId::Cancel)];
        }
        self.state = NetLobbyState::ClientConnecting;
        self.hint.clear();
        self.status_msg = format!("Connecting to {ip}:{port}...");
        vec![
            HostAction::PlayUiSound(UiSoundId::Ok),
            HostAction::NetConnectClient {
                ip: ip.to_string(),
                port,
            },
        ]
    }

    pub fn mark_connected(&mut self) -> Vec<HostAction> {
        self.state = NetLobbyState::Connected;
        self.status_msg = "Connected!".into();
        vec![HostAction::ChangeScene(SceneId::ModeSelect)]
    }

    pub fn mark_error(&mut self, reason: impl Into<String>) {
        self.state = NetLobbyState::Error;
        self.status_msg = reason.into();
    }

    pub fn cancel_and_exit(&mut self) -> Vec<HostAction> {
        self.state = NetLobbyState::Menu;
        vec![
            HostAction::PlayUiSound(UiSoundId::Cancel),
            HostAction::NetCancelAndExit,
            HostAction::ChangeScene(SceneId::Title),
        ]
    }

    /// Steps the Net Lobby scene by one tick (`app.cpp:5252-5317`).
    pub fn update(
        &mut self,
        is_web: bool,
        input: &mut InputState,
        ctrl: &ControlConfig,
        slots: &[CharSlotUi; 8],
    ) -> Vec<HostAction> {
        let trig = input.poll_menu_input_for_slots(ctrl, slots);
        let k_up = trig.up || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Up);
        let k_down = trig.down || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Down);
        let k_attack =
            trig.attack || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack);
        let k_defend = trig.defend
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Defend)
            || input.is_vk_just_pressed(VirtualKey::Escape);

        if matches!(
            self.state,
            NetLobbyState::HostWaiting | NetLobbyState::ClientConnecting
        ) {
            if k_defend || input.is_mouse_lbutton_just_pressed() {
                return self.cancel_and_exit();
            }
            return Vec::new();
        }

        if self.state == NetLobbyState::ClientIpInput {
            // The keys of the players type here, only Escape is free.
            if input.is_vk_just_pressed(VirtualKey::Escape) || input.is_mouse_lbutton_just_pressed()
            {
                self.state = NetLobbyState::Menu;
                return vec![HostAction::PlayUiSound(UiSoundId::Cancel)];
            }
            if !self.ip_input.active || input.is_vk_just_pressed(VirtualKey::Return) {
                let ip = self.ip_input.text.trim().to_string();
                if ip.is_empty() {
                    self.ip_input.active = true;
                    return Vec::new();
                }
                return self.connect_client(is_web, &ip, self.default_port);
            }
            return Vec::new();
        }

        let mut actions = Vec::new();
        let mx = input.mouse_x as i32;
        let my = input.mouse_y as i32;
        let mut hovered: Option<i32> = None;
        if (230..=564).contains(&mx) {
            for i in 0..3 {
                let ry = 210 + i * 48;
                if my >= ry && my <= ry + 34 {
                    hovered = Some(i);
                    self.cursor = i;
                    break;
                }
            }
        }

        if k_up {
            self.cursor = (self.cursor + 2) % 3;
        } else if k_down {
            self.cursor = (self.cursor + 1) % 3;
        }

        if k_attack || (hovered.is_some() && input.is_mouse_lbutton_just_pressed()) {
            match self.cursor {
                0 => actions.extend(self.start_host(is_web, self.default_port)),
                1 => {
                    if is_web {
                        actions.extend(self.connect_client(true, "127.0.0.1", self.default_port));
                    } else {
                        self.status_msg.clear();
                        self.ip_input.clear_and_activate();
                        self.state = NetLobbyState::ClientIpInput;
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    }
                }
                _ => actions.extend(self.cancel_and_exit()),
            }
            return actions;
        }

        if k_defend {
            actions.extend(self.cancel_and_exit());
        }

        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Presses and releases `vk`, then runs one tick.
    fn tap(lobby: &mut NetLobbyScene, input: &mut InputState, vk: u8) -> Vec<HostAction> {
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        input.on_key_down(vk, false);
        lobby.on_key_down(vk);
        input.on_key_up(vk);
        let actions = lobby.update(false, input, &ctrl, &slots);
        input.end_tick();
        actions
    }

    #[test]
    fn an_address_can_be_typed_with_keys_that_are_also_controls() {
        const DOT: u8 = VirtualKey::OemPeriod.as_u8();
        const ENTER: u8 = VirtualKey::Return.as_u8();
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.cursor = 1;
        let ok = HostAction::PlayUiSound(UiSoundId::Ok);
        assert_eq!(tap(&mut lobby, &mut input, ENTER), vec![ok]);
        assert_eq!(lobby.state, NetLobbyState::ClientIpInput);
        assert_eq!(tap(&mut lobby, &mut input, ENTER), vec![], "still empty");
        assert_eq!(lobby.state, NetLobbyState::ClientIpInput);

        // The right half of the address comes from the numeric keypad, where the defaults keep
        // attack, jump and defend of the second player.
        let keypad = |digit: u8| VirtualKey::Numpad0.as_u8() + digit;
        let decimal = VirtualKey::Decimal.as_u8();
        for vk in [b'1', b'0', DOT, b'7', DOT, keypad(3), decimal, keypad(2)] {
            assert_eq!(tap(&mut lobby, &mut input, vk), vec![]);
        }
        assert_eq!(
            tap(&mut lobby, &mut input, ENTER),
            vec![
                HostAction::PlayUiSound(UiSoundId::Ok),
                HostAction::NetConnectClient {
                    ip: "10.7.3.2".into(),
                    port: DEFAULT_NET_PORT
                }
            ]
        );
        assert_eq!(lobby.state, NetLobbyState::ClientConnecting);
    }

    #[test]
    fn waiting_ignores_everything_but_cancel() {
        for state in [NetLobbyState::HostWaiting, NetLobbyState::ClientConnecting] {
            let mut lobby = NetLobbyScene::new();
            let mut input = InputState::new();
            lobby.state = state;
            assert_eq!(
                tap(&mut lobby, &mut input, VirtualKey::Return.as_u8()),
                vec![]
            );
            assert_eq!(lobby.state, state);
            assert_eq!(
                tap(&mut lobby, &mut input, VirtualKey::Escape.as_u8()),
                vec![
                    HostAction::PlayUiSound(UiSoundId::Cancel),
                    HostAction::NetCancelAndExit,
                    HostAction::ChangeScene(SceneId::Title)
                ]
            );
        }
    }

    #[test]
    fn ip_input_widget_matches_0x004031d0_filter_and_web_fallback_is_nonblocking() {
        let mut ip = NetIpInput::default();
        ip.clear_and_activate();
        for &vk in &[
            b'1',
            b'2',
            b'7',
            VirtualKey::OemPeriod.as_u8(),
            b'0',
            b'A', // rejected by authentic 0x004031D0
            b'Z', // rejected by authentic 0x004031D0
            b'B', // accepted
            VirtualKey::Backspace.as_u8(),
            VirtualKey::OemPeriod.as_u8(),
            b'0',
            VirtualKey::OemPeriod.as_u8(),
            b'1',
        ] {
            ip.handle_vk(vk);
        }
        assert_eq!(ip.text, "127.0.0.1");
        assert!(ip.active);
        ip.handle_vk(VirtualKey::Return.as_u8());
        assert!(!ip.active);

        // Web non-blocking guard stays in Menu with informative status
        let mut lobby = NetLobbyScene::new();
        let web_acts = lobby.start_host(true, DEFAULT_NET_PORT);
        assert_eq!(lobby.state, NetLobbyState::Menu);
        assert!(lobby.status_msg.contains("raw TCP unavailable"));
        assert_eq!(web_acts, vec![HostAction::PlayUiSound(UiSoundId::Cancel)]);

        // Desktop starts host waiting
        let desk_acts = lobby.start_host(false, DEFAULT_NET_PORT);
        assert_eq!(lobby.state, NetLobbyState::HostWaiting);
        assert_eq!(
            desk_acts,
            vec![
                HostAction::PlayUiSound(UiSoundId::Ok),
                HostAction::NetStartHost {
                    port: DEFAULT_NET_PORT
                }
            ]
        );
    }
}
