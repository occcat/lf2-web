//! Network Game Host / Client IP Lobby scene (`SceneId::NetLobby`).
//!
//! Parity: `lf2.exe` `0x00402B60..0x004031D0`, non-blocking web fallback,
//! and authentic IP text input widget (`net_lobby_input_t`).

use crate::input::{InputState, MenuTriggers};
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, UiSoundId, VirtualKey};

pub const DEFAULT_NET_PORT: u16 = 12345;
pub const MAX_NET_IP_LEN: usize = 299;
/// The address of a room service fits into its input box.
pub const MAX_ROOM_SERVER_LEN: usize = 40;
/// A room is named by six digits.
pub const ROOM_CODE_LEN: usize = 6;
/// The choices of the lobby, from top to bottom.
pub const LOBBY_ITEMS: [&str; 4] = ["Host Game", "Connect to Opponent", "Online Room", "Back"];
/// Top edge of the first choice, and the distance to the next one.
pub const LOBBY_ITEM_Y: i32 = 200;
pub const LOBBY_ITEM_STEP: i32 = 44;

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
    /// The player types where the room service is.
    RoomServerInput = 6,
    /// The player types the number of a room, or nothing for a new one.
    RoomCodeInput = 7,
    /// The room service was asked for a seat.
    RoomConnecting = 8,
    /// In a room, between its matches. [`NetLobbyScene::room`] is on the screen.
    Room = 9,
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

/// A line of a room that the player can do something with.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum RoomItem {
    Fighter,
    Team,
    Mode,
    Map,
    Difficulty,
    Delay,
    Computers,
    Ready,
    Start,
    Leave,
}

/// What the player asks of the room. The host of the game talks to the room service.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RoomCommand {
    /// Take a seat in room `code` of the service at `server`, or in a new room if it is empty.
    Enter { server: String, code: String },
    /// Go to the next (`1`) or the previous (`-1`) value of `item`.
    Adjust { item: RoomItem, step: i32 },
    /// The attack key on `item`.
    Choose(RoomItem),
    /// Give the seat up, or stop asking for one.
    Leave,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoomRow {
    pub item: RoomItem,
    pub label: String,
    pub value: String,
    /// Whether left and right change the value.
    pub adjustable: bool,
}

/// A room as it is shown between matches. The host of the game keeps it up to date; only printable
/// ASCII can be drawn.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RoomView {
    pub title: String,
    /// The seats and the rules, one line each.
    pub lines: Vec<String>,
    pub rows: Vec<RoomRow>,
    /// The row the player is on. The first one if it is gone.
    pub cursor: Option<RoomItem>,
    pub notice: String,
    pub notice_is_error: bool,
}

impl RoomView {
    /// Index of the row the cursor is on.
    pub fn cursor_row(&self) -> usize {
        let at = |row: &RoomRow| Some(row.item) == self.cursor;
        self.rows.iter().position(at).unwrap_or(0)
    }
}

/// Types into the address of a room service: a host name or an IP address, with a port if it is
/// not the usual one. The key of `;` and `:` gives the colon, with or without Shift.
fn type_room_server(text: &mut String, vk: u8) {
    let typed = match vk {
        b'A'..=b'Z' => vk.to_ascii_lowercase() as char,
        b'0'..=b'9' => vk as char,
        _ if vk == VirtualKey::OemPeriod.as_u8() => '.',
        _ if vk == VirtualKey::OemMinus.as_u8() => '-',
        _ if vk == VirtualKey::Oem1.as_u8() => ':',
        _ if vk == VirtualKey::Backspace.as_u8() => {
            text.pop();
            return;
        }
        _ => return,
    };
    if text.len() < MAX_ROOM_SERVER_LEN {
        text.push(typed);
    }
}

fn type_room_code(text: &mut String, vk: u8) {
    if vk.is_ascii_digit() && text.len() < ROOM_CODE_LEN {
        text.push(vk as char);
    } else if vk == VirtualKey::Backspace.as_u8() {
        text.pop();
    }
}

#[derive(Clone, Debug)]
pub struct NetLobbyScene {
    pub state: NetLobbyState,
    /// Menu cursor, an index into [`LOBBY_ITEMS`].
    pub cursor: i32,
    pub local_ip: String,
    pub status_msg: String,
    /// What a host has to know while it waits, below [`Self::status_msg`].
    pub hint: String,
    pub ip_input: NetIpInput,
    pub default_port: u16,
    /// Where the room service is, as the player typed it. Kept for the next visit.
    pub room_server: String,
    /// The number of the room that the player wants to join.
    pub room_code: String,
    pub room: RoomView,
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
            room_server: String::from("127.0.0.1"),
            room_code: String::new(),
            room: RoomView::default(),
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
        match self.state {
            NetLobbyState::ClientIpInput if self.ip_input.active => self.ip_input.handle_vk(vk),
            NetLobbyState::RoomServerInput => type_room_server(&mut self.room_server, vk),
            NetLobbyState::RoomCodeInput => type_room_code(&mut self.room_code, vk),
            _ => {}
        }
    }

    /// Asks the room service for a seat, as typed. [`Self::show_room`] or [`Self::mark_error`]
    /// follow.
    pub fn enter_room(&mut self) -> Vec<HostAction> {
        let server = self.room_server.trim().to_string();
        self.state = NetLobbyState::RoomConnecting;
        self.hint.clear();
        self.status_msg = format!("Connecting to {server}...");
        vec![
            HostAction::PlayUiSound(UiSoundId::Ok),
            HostAction::Room(RoomCommand::Enter {
                server,
                code: self.room_code.clone(),
            }),
        ]
    }

    /// The room service gave us a seat, or a match of the room is over.
    pub fn show_room(&mut self) {
        self.state = NetLobbyState::Room;
        self.status_msg.clear();
    }

    /// Steps the lobby while it has to do with a room.
    fn update_room(&mut self, input: &InputState, trig: MenuTriggers) -> Vec<HostAction> {
        let escape = input.is_vk_just_pressed(VirtualKey::Escape);
        let enter = input.is_vk_just_pressed(VirtualKey::Return);
        let ok = HostAction::PlayUiSound(UiSoundId::Ok);
        let cancel = HostAction::PlayUiSound(UiSoundId::Cancel);
        match self.state {
            // The keys of the players type here, only Escape and Enter are free.
            NetLobbyState::RoomServerInput if escape => {
                self.state = NetLobbyState::Menu;
                vec![cancel]
            }
            NetLobbyState::RoomServerInput if enter && !self.room_server.trim().is_empty() => {
                self.state = NetLobbyState::RoomCodeInput;
                vec![ok]
            }
            NetLobbyState::RoomCodeInput if escape => {
                self.state = NetLobbyState::RoomServerInput;
                vec![cancel]
            }
            NetLobbyState::RoomCodeInput
                if enter && matches!(self.room_code.len(), 0 | ROOM_CODE_LEN) =>
            {
                self.enter_room()
            }
            NetLobbyState::RoomConnecting if escape => {
                self.state = NetLobbyState::Menu;
                self.status_msg.clear();
                vec![cancel, HostAction::Room(RoomCommand::Leave)]
            }
            NetLobbyState::Room => self.update_seat(escape, enter, trig),
            _ => Vec::new(),
        }
    }

    /// Steps the lobby while the player has a seat in a room.
    fn update_seat(&mut self, escape: bool, enter: bool, trig: MenuTriggers) -> Vec<HostAction> {
        let room = &mut self.room;
        if escape {
            let cancel = HostAction::PlayUiSound(UiSoundId::Cancel);
            return vec![cancel, HostAction::Room(RoomCommand::Leave)];
        }
        if room.rows.is_empty() {
            return Vec::new();
        }
        let count = room.rows.len();
        let mut at = room.cursor_row();
        if trig.up {
            at = (at + count - 1) % count;
        } else if trig.down {
            at = (at + 1) % count;
        }
        let row = &room.rows[at];
        room.cursor = Some(row.item);
        let command = if row.adjustable && (trig.left || trig.right) {
            let step = if trig.left { -1 } else { 1 };
            RoomCommand::Adjust {
                item: row.item,
                step,
            }
        } else if trig.attack || enter {
            RoomCommand::Choose(row.item)
        } else {
            return Vec::new();
        };
        vec![
            HostAction::PlayUiSound(UiSoundId::Ok),
            HostAction::Room(command),
        ]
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
            NetLobbyState::RoomServerInput
                | NetLobbyState::RoomCodeInput
                | NetLobbyState::RoomConnecting
                | NetLobbyState::Room
        ) {
            let keys = MenuTriggers {
                up: k_up,
                down: k_down,
                left: trig.left || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Left),
                right: trig.right || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Right),
                attack: k_attack,
                ..trig
            };
            return self.update_room(input, keys);
        }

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
        let items = LOBBY_ITEMS.len() as i32;
        if (230..=564).contains(&mx) {
            for i in 0..items {
                let ry = LOBBY_ITEM_Y + i * LOBBY_ITEM_STEP;
                if my >= ry && my <= ry + 34 {
                    hovered = Some(i);
                    self.cursor = i;
                    break;
                }
            }
        }

        if k_up {
            self.cursor = (self.cursor + items - 1) % items;
        } else if k_down {
            self.cursor = (self.cursor + 1) % items;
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
                // A browser has rooms of its own, behind `HostAction::OpenOnline`.
                2 if is_web => actions.extend(self.start_host(true, self.default_port)),
                2 => {
                    self.status_msg.clear();
                    self.room_code.clear();
                    self.state = NetLobbyState::RoomServerInput;
                    actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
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
    fn a_room_is_entered_with_the_address_of_its_service_and_its_number() {
        const ENTER: u8 = VirtualKey::Return.as_u8();
        const ESCAPE: u8 = VirtualKey::Escape.as_u8();
        let ok = HostAction::PlayUiSound(UiSoundId::Ok);
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.cursor = 2;
        assert_eq!(LOBBY_ITEMS[2], "Online Room");
        assert_eq!(tap(&mut lobby, &mut input, ENTER), vec![ok.clone()]);
        assert_eq!(lobby.state, NetLobbyState::RoomServerInput);
        assert_eq!(lobby.room_server, "127.0.0.1", "the relay on this computer");

        // Letters that are controls of the players, and the colon without Shift.
        for _ in 0..9 {
            tap(&mut lobby, &mut input, VirtualKey::Backspace.as_u8());
        }
        let keys = [b'L', b'F', b'2', VirtualKey::OemMinus.as_u8(), b'A'];
        let port = [VirtualKey::Oem1.as_u8(), b'8', b'0'];
        for vk in keys.into_iter().chain(port) {
            assert_eq!(tap(&mut lobby, &mut input, vk), vec![]);
        }
        assert_eq!(lobby.room_server, "lf2-a:80");
        assert_eq!(tap(&mut lobby, &mut input, ENTER), vec![ok.clone()]);
        assert_eq!(lobby.state, NetLobbyState::RoomCodeInput);

        // A room has six digits, nothing else can be typed and nothing shorter be sent.
        for vk in [b'1', b'J', b'2', b'3'] {
            tap(&mut lobby, &mut input, vk);
        }
        assert_eq!(lobby.room_code, "123");
        assert_eq!(tap(&mut lobby, &mut input, ENTER), vec![]);
        for vk in [b'4', b'5', b'6', b'7'] {
            tap(&mut lobby, &mut input, vk);
        }
        let enter = RoomCommand::Enter {
            server: "lf2-a:80".into(),
            code: "123456".into(),
        };
        assert_eq!(
            tap(&mut lobby, &mut input, ENTER),
            vec![ok.clone(), HostAction::Room(enter)]
        );
        assert_eq!(lobby.state, NetLobbyState::RoomConnecting);
        assert_eq!(lobby.status_msg, "Connecting to lf2-a:80...");

        let leave = vec![
            HostAction::PlayUiSound(UiSoundId::Cancel),
            HostAction::Room(RoomCommand::Leave),
        ];
        assert_eq!(tap(&mut lobby, &mut input, ESCAPE), leave);
        assert_eq!(lobby.state, NetLobbyState::Menu);

        // Without a number the service opens a new room. The address is still there.
        tap(&mut lobby, &mut input, ENTER);
        tap(&mut lobby, &mut input, ENTER);
        let enter = RoomCommand::Enter {
            server: "lf2-a:80".into(),
            code: String::new(),
        };
        assert_eq!(
            tap(&mut lobby, &mut input, ENTER),
            vec![ok, HostAction::Room(enter)]
        );
    }

    #[test]
    fn the_lines_of_a_room_are_chosen_and_changed_with_the_keys_of_a_player() {
        let ctrl = ControlConfig::authentic_defaults();
        let key = |action| ctrl.action_key(0, action) as u8;
        let row = |item, adjustable| RoomRow {
            item,
            label: String::new(),
            value: String::new(),
            adjustable,
        };
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.show_room();
        assert_eq!(tap(&mut lobby, &mut input, key(CtrlAction::Attack)), vec![]);
        lobby.room.rows = vec![row(RoomItem::Fighter, true), row(RoomItem::Ready, false)];

        let command = |actions: Vec<HostAction>| match &actions[..] {
            [HostAction::PlayUiSound(UiSoundId::Ok), HostAction::Room(command)] => command.clone(),
            other => panic!("{other:?}"),
        };
        let fighter = RoomItem::Fighter;
        assert_eq!(
            command(tap(&mut lobby, &mut input, key(CtrlAction::Left))),
            RoomCommand::Adjust {
                item: fighter,
                step: -1
            }
        );
        assert_eq!(
            command(tap(&mut lobby, &mut input, key(CtrlAction::Attack))),
            RoomCommand::Choose(fighter)
        );
        assert_eq!(tap(&mut lobby, &mut input, key(CtrlAction::Down)), vec![]);
        assert_eq!(lobby.room.cursor, Some(RoomItem::Ready));
        assert_eq!(
            tap(&mut lobby, &mut input, key(CtrlAction::Right)),
            vec![],
            "nothing to change"
        );
        assert_eq!(
            command(tap(&mut lobby, &mut input, VirtualKey::Return.as_u8())),
            RoomCommand::Choose(RoomItem::Ready)
        );

        // The line is gone, for example because somebody else is the host now.
        lobby.room.rows.pop();
        assert_eq!(lobby.room.cursor_row(), 0);
        assert_eq!(
            tap(&mut lobby, &mut input, VirtualKey::Escape.as_u8()),
            vec![
                HostAction::PlayUiSound(UiSoundId::Cancel),
                HostAction::Room(RoomCommand::Leave)
            ]
        );
        assert_eq!(lobby.state, NetLobbyState::Room, "until the service agrees");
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
