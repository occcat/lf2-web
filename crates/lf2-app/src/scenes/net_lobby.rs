//! Network Game Host / Client IP Lobby scene (`SceneId::NetLobby`).
//!
//! Parity: `lf2.exe` `0x00402B60..0x004031D0`, non-blocking web fallback,
//! and authentic IP text input widget (`net_lobby_input_t`).

use crate::input::{InputState, MenuTriggers};
use crate::scenes::net_places::InputSpot;
use crate::scenes::{CharSlotUi, HostAction, SceneId};
use lf2_core::{ControlConfig, CtrlAction, UiSoundId, VirtualKey};

pub const DEFAULT_NET_PORT: u16 = 12345;
/// An address fits into its input box: that of an opponent, or that of a room service.
pub const MAX_ADDRESS_LEN: usize = 40;
/// How many addresses each of the two lists of [`RecentServers`] keeps.
pub const MAX_RECENT_SERVERS: usize = 8;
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

/// The input box for the address of an opponent (`0x004031B0`). The original takes digits, the
/// period and some letters only (`0x004031D0`), and always connects to the same port. Here the
/// box takes what [`type_address`] does, so that a port can follow the address.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NetIpInput {
    pub active: bool,
    pub text: String,
}

impl NetIpInput {
    /// Parity `0x004031B0`: resets control fields while preserving `text`.
    pub fn reset_control_fields(&mut self) {
        self.active = false;
    }

    pub fn clear_and_activate(&mut self) {
        self.text.clear();
        self.active = true;
    }
}

/// Where the player went before: opponents that hosted a game, and room services. The newest
/// comes first. The host of the game keeps the lists between two runs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RecentServers {
    pub hosts: Vec<String>,
    pub rooms: Vec<String>,
}

impl RecentServers {
    /// Reads what [`Self::to_text`] wrote. Lines that make no sense are left out.
    pub fn parse(text: &str) -> Self {
        let mut recent = Self::default();
        for line in text.lines() {
            let Some((kind, address)) = line.trim().split_once(' ') else {
                continue;
            };
            let list = match kind {
                "host" => &mut recent.hosts,
                "room" => &mut recent.rooms,
                _ => continue,
            };
            let address = clean_address(address);
            if !address.is_empty() && list.len() < MAX_RECENT_SERVERS && !list.contains(&address) {
                list.push(address);
            }
        }
        recent
    }

    /// One address in a line, after `host` or `room`.
    pub fn to_text(&self) -> String {
        let hosts = self.hosts.iter().map(|address| format!("host {address}\n"));
        let rooms = self.rooms.iter().map(|address| format!("room {address}\n"));
        hosts.chain(rooms).collect()
    }
}

/// Puts `address` in front of `list`, where it is only once.
fn remember(list: &mut Vec<String>, address: &str) {
    let address = address.trim();
    if address.is_empty() {
        return;
    }
    list.retain(|old| old != address);
    list.insert(0, address.to_string());
    list.truncate(MAX_RECENT_SERVERS);
}

/// What of `text` can be an address: a host name or an IP address, with a port or without. Text
/// from elsewhere may be a whole link, of which the host and the port are kept.
pub fn clean_address(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or("");
    let line = line.split_once("://").map_or(line, |(_, rest)| rest);
    let end = line.find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace());
    let kept = line[..end.unwrap_or(line.len())].chars().filter_map(|c| {
        // A keyboard set to Chinese gives these for the colon and the period.
        let c = match c {
            '\u{FF1A}' => ':',
            '\u{3002}' => '.',
            _ => c.to_ascii_lowercase(),
        };
        matches!(c, 'a'..='z' | '0'..='9' | '.' | '-' | ':' | '[' | ']').then_some(c)
    });
    kept.take(MAX_ADDRESS_LEN).collect()
}

/// The host and the port of the address of an opponent. The port is `default` unless the address
/// ends with a colon and a number. An IPv6 address needs brackets to have a port.
pub fn split_port(address: &str, default: u16) -> (String, u16) {
    let address = address.trim();
    let port = |text: &str| text.parse::<u16>().ok().filter(|port| *port != 0);
    if let Some((host, tail)) = address.strip_prefix('[').and_then(|a| a.split_once(']')) {
        match tail.strip_prefix(':').map(port) {
            Some(Some(port)) => return (host.to_string(), port),
            None if tail.is_empty() => return (host.to_string(), default),
            _ => {}
        }
    } else if let Some((host, tail)) = address.rsplit_once(':') {
        if let (false, Some(port)) = (host.contains(':'), port(tail)) {
            return (host.to_string(), port);
        }
    }
    (address.to_string(), default)
}

/// A line of a room that the player can do something with.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum RoomItem {
    Fighter,
    Team,
    Mode,
    Map,
    Difficulty,
    /// The health that the fighters of a versus match start with.
    Hp,
    Delay,
    /// How the players of a match stay in step: rollback or lockstep.
    Sync,
    Computers,
    /// Other editions whose fighters play along.
    Guests,
    Ready,
    Start,
    Leave,
    /// Get the files that the room needs from the others.
    Fetch,
    /// Play on without them.
    Cancel,
    /// What is missing, how much of it has come, and how long the rest will take. Nothing to change.
    Missing,
    Progress,
    TimeLeft,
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
    /// Shown, but not for this player to change: the rules are the host's, for example.
    pub locked: bool,
}

/// What the others have to know about a seat before a match.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum RoomSeatState {
    #[default]
    NotReady,
    Ready,
    /// Without the files for what the room plays.
    Fetching,
    /// The connection is lost, and the room keeps the seat for a while.
    Offline,
    /// Nobody has to get ready here.
    Computer,
}

/// Which way things come from somebody else in the room.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SeatWay {
    /// Straight from their computer.
    Direct,
    /// By way of the room service.
    Relay,
}

impl SeatWay {
    /// What it says at the seat, and in which color.
    pub(crate) const fn label(self) -> (&'static str, [u8; 3]) {
        match self {
            Self::Direct => ("DIRECT", [96, 255, 120]),
            Self::Relay => ("RELAY", [180, 200, 235]),
        }
    }
}

/// Somebody who takes part in the next match.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RoomSeat {
    pub name: String,
    /// The `id` of the fighter in the data files, for the picture.
    pub fighter: u32,
    pub fighter_name: String,
    /// `1..=4` for red, blue, green and yellow, and `0` where everybody is on one side.
    pub team: u8,
    pub team_name: String,
    pub state: RoomSeatState,
    /// How long the room service takes to answer this player, in milliseconds.
    pub round_trip_ms: Option<u32>,
    /// How the files that are on their way go between this computer and that one.
    pub way: Option<SeatWay>,
    pub is_host: bool,
    /// The seat of this computer. [`RoomItem::Fighter`] and [`RoomItem::Team`] are about it.
    pub is_mine: bool,
}

/// How many seats a room has, the computers among them.
pub const ROOM_SEATS: usize = 8;

/// A room as it is shown between matches. The host of the game keeps it up to date. Only printable
/// ASCII can be drawn, and in the rows also the Chinese words that `room_label.rs` has.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RoomView {
    pub title: String,
    /// The edition, and how long the room service takes to answer.
    pub detail: String,
    /// The players in the order of their seats, then the computers.
    pub seats: Vec<RoomSeat>,
    /// In the order in which the cursor goes through them.
    pub rows: Vec<RoomRow>,
    /// The row the player went to. The first one that is not locked if it is gone.
    pub cursor: Option<RoomItem>,
    /// Next to [`RoomItem::Sync`]: why the next match cannot do what that row says, or why there is
    /// no choice.
    pub sync_note: String,
    /// How much of the files for this room has come, in thousandths, while they are on their way.
    pub progress: Option<u32>,
    pub notice: String,
    pub notice_is_error: bool,
}

impl RoomView {
    /// The row the cursor is on. There is none if everything is locked.
    pub fn cursor_row(&self) -> Option<&RoomRow> {
        let mut open = self.rows.iter().filter(|row| !row.locked);
        let chosen = open.clone().find(|row| Some(row.item) == self.cursor);
        chosen.or_else(|| open.next())
    }

    /// Moves the cursor to the next (`1`) or the previous (`-1`) row that is not locked.
    fn move_cursor(&mut self, step: i32) {
        let open = self.rows.iter().filter(|row| !row.locked);
        let open: Vec<_> = open.map(|row| row.item).collect();
        let current = self.cursor_row().map(|row| row.item);
        if let Some(at) = open.iter().position(|item| Some(*item) == current) {
            let next = (at as i32 + step).rem_euclid(open.len() as i32);
            self.cursor = Some(open[next as usize]);
        }
    }
}

/// Types into an address: a host name or an IP address, with a port if it is not the usual one.
/// The key of `;` and `:` gives the colon, with or without Shift. With `replace`, a character
/// takes the place of what is there. Says whether the key was one that types or deletes.
fn type_address(text: &mut String, vk: u8, replace: bool) -> bool {
    let typed = match vk {
        b'A'..=b'Z' => vk.to_ascii_lowercase() as char,
        b'0'..=b'9' => vk as char,
        _ if vk == VirtualKey::OemPeriod.as_u8() => '.',
        _ if vk == VirtualKey::OemMinus.as_u8() => '-',
        _ if vk == VirtualKey::Oem1.as_u8() => ':',
        _ if vk == VirtualKey::Backspace.as_u8() => {
            text.pop();
            return true;
        }
        _ => return false,
    };
    if replace {
        text.clear();
    }
    if text.len() < MAX_ADDRESS_LEN {
        text.push(typed);
    }
    true
}

/// Down asks for the next recent address (`1`), Up for the one before (`-1`).
fn recent_step(input: &InputState, ctrl: &ControlConfig) -> i32 {
    let pressed =
        |key, action| input.is_vk_just_pressed(key) || input.is_any_pad_just_pressed(ctrl, action);
    i32::from(pressed(VirtualKey::Down, CtrlAction::Down))
        - i32::from(pressed(VirtualKey::Up, CtrlAction::Up))
}

/// Whether the player leaves an input box or a room. Most keys are text there.
fn is_escape(input: &InputState, ctrl: &ControlConfig) -> bool {
    input.is_vk_just_pressed(VirtualKey::Escape)
        || input.is_any_pad_just_pressed(ctrl, CtrlAction::Defend)
}

/// Whether the player is done with an input box.
fn is_enter(input: &InputState, ctrl: &ControlConfig) -> bool {
    input.is_vk_just_pressed(VirtualKey::Return)
        || input.is_any_pad_just_pressed(ctrl, CtrlAction::Attack)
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
    /// The player wants to reach the others without the room service where that is possible. They
    /// get to know the address of this computer then.
    pub direct: bool,
    pub room: RoomView,
    /// The addresses that worked before, to pick from with Up and Down.
    pub recent: RecentServers,
    /// Which of them is in the input box, unless the player typed something else.
    pub recent_at: Option<usize>,
    /// The address in the input box was put there for the player, who has not changed it yet.
    /// Typing replaces it, as if it were selected. Backspace corrects it.
    pub input_fresh: bool,
    /// The address of the opponent that was tried last, as typed.
    pub dialed: String,
    /// Where the mouse was the last time. The cursor goes there when it moves, and is free otherwise.
    pub(crate) pointer: (i32, i32),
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
            direct: true,
            room: RoomView::default(),
            recent: RecentServers::default(),
            recent_at: None,
            input_fresh: false,
            dialed: String::new(),
            pointer: (-1, -1),
        }
    }

    /// Takes the addresses of earlier runs. The room service used last is the one to start with.
    pub fn set_recent(&mut self, recent: RecentServers) {
        if let Some(server) = recent.rooms.first() {
            self.room_server = server.clone();
        }
        self.recent = recent;
        self.recent_at = None;
    }

    /// The opponent that was tried last has started a match with us.
    pub fn remember_host(&mut self) {
        remember(&mut self.recent.hosts, &self.dialed);
    }

    /// The addresses to choose from while an address is being typed.
    pub(crate) fn recent_servers(&self) -> &[String] {
        match self.state {
            NetLobbyState::ClientIpInput => &self.recent.hosts,
            NetLobbyState::RoomServerInput => &self.recent.rooms,
            _ => &[],
        }
    }

    /// The list and the input box that belong together, while the player types an address.
    fn address_input(&mut self) -> Option<(&[String], &mut String)> {
        match self.state {
            NetLobbyState::ClientIpInput => Some((&self.recent.hosts, &mut self.ip_input.text)),
            NetLobbyState::RoomServerInput => Some((&self.recent.rooms, &mut self.room_server)),
            _ => None,
        }
    }

    /// A key that the player pressed while an address is being typed.
    fn type_in_address(&mut self, vk: u8) {
        let replace = self.input_fresh;
        let Some((_, text)) = self.address_input() else {
            return;
        };
        if type_address(text, vk, replace) {
            self.input_fresh = false;
            self.find_recent();
        }
    }

    /// The input box of an address opens with what is in it, for the player to keep or replace.
    fn open_address_input(&mut self, state: NetLobbyState) {
        self.state = state;
        self.find_recent();
        self.input_fresh = self
            .address_input()
            .is_some_and(|(_, text)| !text.is_empty());
    }

    /// Notes which recent address the input box starts with, if any.
    fn find_recent(&mut self) {
        let found = self
            .address_input()
            .and_then(|(list, text)| list.iter().position(|address| *address == *text));
        self.recent_at = found;
    }

    /// Puts the next (`1`) or the previous (`-1`) recent address into the input box.
    fn show_recent(&mut self, step: i32) -> bool {
        let before = self.recent_at;
        let count = self.recent_servers().len() as i32;
        if count == 0 {
            return false;
        }
        let at = match before {
            Some(at) => (at as i32 + step).rem_euclid(count),
            None if step > 0 => 0,
            None => count - 1,
        } as usize;
        self.take_recent(at);
        true
    }

    /// Puts a recent address into the input box.
    fn take_recent(&mut self, at: usize) {
        let Some((list, text)) = self.address_input() else {
            return;
        };
        if let Some(address) = list.get(at) {
            text.clone_from(address);
            self.recent_at = Some(at);
            self.input_fresh = true;
        }
    }

    /// Does what is clicked now on a page where something is typed, or where the player waits. Says
    /// whether the player goes back or on, which the keys can do as well. A click beside everything
    /// is neither.
    fn click_input(&mut self, input: &InputState) -> (bool, bool) {
        let click = input.is_mouse_lbutton_just_pressed();
        let Some(spot) = click.then(|| self.input_spot_at(self.pointer)).flatten() else {
            return (false, false);
        };
        match spot {
            InputSpot::Digit(digit) => type_room_code(&mut self.room_code, b'0' + digit),
            InputSpot::Delete => {
                type_room_code(&mut self.room_code, VirtualKey::Backspace.as_u8());
            }
            InputSpot::Direct => self.direct = !self.direct,
            InputSpot::Recent(at) => self.take_recent(at),
            InputSpot::Back => return (true, false),
            InputSpot::Enter => return (false, true),
        }
        (false, false)
    }

    /// Whether an input box is open that [`Self::paste`] can fill.
    pub fn takes_text(&self) -> bool {
        match self.state {
            NetLobbyState::ClientIpInput => self.ip_input.active,
            NetLobbyState::RoomServerInput | NetLobbyState::RoomCodeInput => true,
            _ => false,
        }
    }

    /// Text from the clipboard takes the place of what is in the input box, as far as it fits
    /// there. Says whether it did.
    pub fn paste(&mut self, text: &str) -> bool {
        if !self.takes_text() {
            return false;
        }
        match self.state {
            NetLobbyState::ClientIpInput | NetLobbyState::RoomServerInput => {
                let address = clean_address(text);
                if address.is_empty() {
                    return false;
                }
                if let Some((_, input)) = self.address_input() {
                    *input = address;
                }
                // What follows is added to it, a port for example.
                self.input_fresh = false;
                self.find_recent();
                true
            }
            NetLobbyState::RoomCodeInput => {
                let digits = text.chars().filter(char::is_ascii_digit);
                let code: String = digits.take(ROOM_CODE_LEN).collect();
                if code.is_empty() {
                    return false;
                }
                self.room_code = code;
                true
            }
            _ => false,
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

    /// Forwards keystrokes to the input box that is open.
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
            NetLobbyState::ClientIpInput if self.ip_input.active => self.type_in_address(vk),
            NetLobbyState::RoomServerInput => self.type_in_address(vk),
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
        if self.state == NetLobbyState::RoomConnecting {
            remember(&mut self.recent.rooms, &self.room_server);
        }
        self.state = NetLobbyState::Room;
        self.status_msg.clear();
    }

    /// Steps the lobby while it has to do with a room.
    fn update_room(
        &mut self,
        input: &InputState,
        ctrl: &ControlConfig,
        trig: MenuTriggers,
    ) -> Vec<HostAction> {
        let had_direct = self.direct;
        let (back, on) = self.click_input(input);
        let escape = is_escape(input, ctrl) || back;
        let enter = is_enter(input, ctrl) || on;
        let ok = HostAction::PlayUiSound(UiSoundId::Ok);
        let cancel = HostAction::PlayUiSound(UiSoundId::Cancel);
        let recent = recent_step(input, ctrl);
        match self.state {
            // The keys of the players type here, only Escape, Enter and the arrows are free.
            NetLobbyState::RoomServerInput if escape => {
                self.state = NetLobbyState::Menu;
                vec![cancel]
            }
            NetLobbyState::RoomServerInput if recent != 0 => {
                self.show_recent(recent);
                Vec::new()
            }
            NetLobbyState::RoomServerInput if enter && self.can_enter() => {
                self.state = NetLobbyState::RoomCodeInput;
                vec![ok]
            }
            NetLobbyState::RoomCodeInput if escape => {
                self.open_address_input(NetLobbyState::RoomServerInput);
                vec![cancel]
            }
            NetLobbyState::RoomCodeInput if enter && self.can_enter() => self.enter_room(),
            NetLobbyState::RoomCodeInput if self.direct != had_direct => vec![ok],
            NetLobbyState::RoomCodeInput if input.is_sideways(ctrl) => {
                self.direct = !self.direct;
                vec![ok]
            }
            NetLobbyState::RoomConnecting if escape => {
                self.state = NetLobbyState::Menu;
                self.status_msg.clear();
                vec![cancel, HostAction::Room(RoomCommand::Leave)]
            }
            NetLobbyState::Room => {
                let click = input.is_mouse_lbutton_just_pressed();
                self.update_seat(escape, enter, click, trig)
            }
            _ => Vec::new(),
        }
    }

    /// Steps the lobby while the player has a seat in a room.
    fn update_seat(
        &mut self,
        escape: bool,
        enter: bool,
        click: bool,
        trig: MenuTriggers,
    ) -> Vec<HostAction> {
        let (x, y) = self.pointer;
        let room = &mut self.room;
        if escape {
            let cancel = HostAction::PlayUiSound(UiSoundId::Cancel);
            return vec![cancel, HostAction::Room(RoomCommand::Leave)];
        }
        if trig.up {
            room.move_cursor(-1);
        } else if trig.down {
            room.move_cursor(1);
        }
        let clicked = click.then(|| room.row_at(x, y)).flatten();
        let Some(row) = clicked.map(|(row, _)| row).or_else(|| room.cursor_row()) else {
            return Vec::new();
        };
        let command = if let Some((_, step)) = clicked.filter(|_| row.adjustable) {
            RoomCommand::Adjust {
                item: row.item,
                step,
            }
        } else if clicked.is_some() {
            RoomCommand::Choose(row.item)
        } else if row.adjustable && (trig.left || trig.right) {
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
        let pointer = (i32::from(input.mouse_x), i32::from(input.mouse_y));
        if std::mem::replace(&mut self.pointer, pointer) != pointer
            && self.state == NetLobbyState::Room
        {
            if let Some((row, _)) = self.room.row_at(pointer.0, pointer.1) {
                self.room.cursor = Some(row.item);
            }
        }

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
            return self.update_room(input, ctrl, keys);
        }

        if matches!(
            self.state,
            NetLobbyState::HostWaiting | NetLobbyState::ClientConnecting
        ) {
            // A click on the empty page is not a way back, see `crate::scenes`.
            let (back, _) = self.click_input(input);
            if k_defend || back {
                return self.cancel_and_exit();
            }
            return Vec::new();
        }

        if self.state == NetLobbyState::ClientIpInput {
            // The keys of the players type here, only Escape, Enter and the arrows are free.
            let (back, on) = self.click_input(input);
            if is_escape(input, ctrl) || back {
                self.state = NetLobbyState::Menu;
                return vec![HostAction::PlayUiSound(UiSoundId::Cancel)];
            }
            let recent = recent_step(input, ctrl);
            if recent != 0 {
                self.show_recent(recent);
                return Vec::new();
            }
            if !self.ip_input.active || is_enter(input, ctrl) || on {
                let address = self.ip_input.text.trim().to_string();
                if address.is_empty() {
                    self.ip_input.active = true;
                    return Vec::new();
                }
                let (ip, port) = split_port(&address, self.default_port);
                self.dialed = address;
                return self.connect_client(is_web, &ip, port);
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
                        // What was tried last may only need a correction.
                        let known = self.recent.hosts.first();
                        let start = Some(&self.dialed).filter(|dialed| !dialed.is_empty());
                        self.ip_input.text = start.or(known).cloned().unwrap_or_default();
                        self.open_address_input(NetLobbyState::ClientIpInput);
                        actions.push(HostAction::PlayUiSound(UiSoundId::Ok));
                    }
                }
                // A browser has rooms of its own, behind `HostAction::OpenOnline`.
                2 if is_web => actions.extend(self.start_host(true, self.default_port)),
                2 => {
                    self.status_msg.clear();
                    self.room_code.clear();
                    self.open_address_input(NetLobbyState::RoomServerInput);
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

    /// Clicks at `(x, y)`, then runs one tick.
    fn click_at(
        lobby: &mut NetLobbyScene,
        input: &mut InputState,
        (x, y): (i16, i16),
    ) -> Vec<HostAction> {
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        input.on_mouse_move(x, y);
        input.on_mouse_left(true);
        input.on_mouse_left(false);
        let actions = lobby.update(false, input, &ctrl, &slots);
        input.end_tick();
        actions
    }

    #[test]
    fn a_click_on_the_empty_page_is_not_a_way_back() {
        const ENTER: u8 = VirtualKey::Return.as_u8();
        const ESCAPE: u8 = VirtualKey::Escape.as_u8();
        const EMPTY: [(i16, i16); 3] = [(20, 20), (400, 560), (780, 300)];
        let cancel = HostAction::PlayUiSound(UiSoundId::Cancel);
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();

        // Next to the choices of the menu.
        for at in EMPTY {
            assert_eq!(click_at(&mut lobby, &mut input, at), vec![]);
            assert_eq!(lobby.state, NetLobbyState::Menu);
        }

        // While an address is typed, and what was typed stays.
        lobby.cursor = 1;
        tap(&mut lobby, &mut input, ENTER);
        for vk in [b'1', b'0'] {
            tap(&mut lobby, &mut input, vk);
        }
        for at in EMPTY {
            assert_eq!(click_at(&mut lobby, &mut input, at), vec![]);
            assert_eq!(lobby.state, NetLobbyState::ClientIpInput);
            assert_eq!(lobby.ip_input.text, "10");
        }
        assert_eq!(tap(&mut lobby, &mut input, ESCAPE), vec![cancel]);
        assert_eq!(lobby.state, NetLobbyState::Menu);

        // While the other side is waited for.
        for waiting in [NetLobbyState::HostWaiting, NetLobbyState::ClientConnecting] {
            lobby.state = waiting;
            for at in EMPTY {
                assert_eq!(click_at(&mut lobby, &mut input, at), vec![]);
                assert_eq!(lobby.state, waiting);
            }
            let left = tap(&mut lobby, &mut input, ESCAPE);
            assert!(left.contains(&HostAction::NetCancelAndExit), "{left:?}");
            assert_eq!(lobby.state, NetLobbyState::Menu);
        }

        // On the pages of a room.
        for page in [
            NetLobbyState::RoomServerInput,
            NetLobbyState::RoomCodeInput,
            NetLobbyState::RoomConnecting,
            NetLobbyState::Room,
        ] {
            lobby.state = page;
            for at in EMPTY {
                assert_eq!(click_at(&mut lobby, &mut input, at), vec![]);
                assert_eq!(lobby.state, page);
            }
        }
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
    fn direct_ways_are_turned_off_next_to_the_number_of_a_room() {
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        let (left, right) = (VirtualKey::Left.as_u8(), VirtualKey::Right.as_u8());
        lobby.open_address_input(NetLobbyState::RoomServerInput);
        assert_eq!(tap(&mut lobby, &mut input, left), vec![]);
        assert!(lobby.direct, "only where it is shown");
        lobby.state = NetLobbyState::RoomCodeInput;
        let ok = HostAction::PlayUiSound(UiSoundId::Ok);
        assert_eq!(tap(&mut lobby, &mut input, left), vec![ok.clone()]);
        assert!(!lobby.direct);

        // The second player goes left and right with digits, which belong to the number here.
        for digit in [4, 6] {
            let vk = VirtualKey::Numpad0.as_u8() + digit;
            assert_eq!(tap(&mut lobby, &mut input, vk), vec![]);
        }
        assert_eq!((lobby.room_code.as_str(), lobby.direct), ("46", false));
        assert_eq!(tap(&mut lobby, &mut input, right), vec![ok]);
        assert!(lobby.direct);
        assert_eq!(lobby.state, NetLobbyState::RoomCodeInput);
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
            locked: false,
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
        assert_eq!(lobby.room.cursor_row().unwrap().item, fighter);
        assert_eq!(
            tap(&mut lobby, &mut input, VirtualKey::Escape.as_u8()),
            vec![
                HostAction::PlayUiSound(UiSoundId::Cancel),
                HostAction::Room(RoomCommand::Leave)
            ]
        );
        assert_eq!(lobby.state, NetLobbyState::Room, "until the service agrees");
    }

    /// Moves the mouse to `(x, y)`, clicks there if it should, and runs one tick.
    fn point(
        lobby: &mut NetLobbyScene,
        input: &mut InputState,
        (x, y): (i32, i32),
        click: bool,
    ) -> Vec<HostAction> {
        input.on_mouse_move(x as i16, y as i16);
        if click {
            input.on_mouse_left(true);
            input.on_mouse_left(false);
        }
        let ctrl = ControlConfig::authentic_defaults();
        let slots = [CharSlotUi::default(); 8];
        let actions = lobby.update(false, input, &ctrl, &slots);
        input.end_tick();
        actions
    }

    fn click_spot(
        lobby: &mut NetLobbyScene,
        input: &mut InputState,
        wanted: InputSpot,
    ) -> Vec<HostAction> {
        let spots = lobby.input_spots();
        let found = spots.iter().find(|(spot, _)| *spot == wanted);
        let area = found.unwrap_or_else(|| panic!("no {wanted:?}")).1;
        let middle = (area.x + area.w / 2, area.y + area.h / 2);
        point(lobby, input, middle, true)
    }

    #[test]
    fn a_room_can_be_entered_without_a_keyboard() {
        let ok = HostAction::PlayUiSound(UiSoundId::Ok);
        let cancel = HostAction::PlayUiSound(UiSoundId::Cancel);
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.recent.rooms = vec!["first".into(), "second:80".into()];
        let online = LOBBY_ITEM_Y + 2 * LOBBY_ITEM_STEP + 10;
        point(&mut lobby, &mut input, (300, online), true);
        assert_eq!(lobby.state, NetLobbyState::RoomServerInput);

        // Beside everything.
        assert_eq!(point(&mut lobby, &mut input, (180, 300), true), vec![]);
        let picked = click_spot(&mut lobby, &mut input, InputSpot::Recent(1));
        assert_eq!((picked, lobby.room_server.as_str()), (vec![], "second:80"));
        let next = click_spot(&mut lobby, &mut input, InputSpot::Enter);
        assert_eq!(next, vec![ok.clone()]);
        assert_eq!(lobby.state, NetLobbyState::RoomCodeInput);

        for digit in [1, 2, 3, 4, 5, 9] {
            click_spot(&mut lobby, &mut input, InputSpot::Digit(digit));
        }
        click_spot(&mut lobby, &mut input, InputSpot::Delete);
        assert_eq!(lobby.room_code, "12345");
        let too_short = click_spot(&mut lobby, &mut input, InputSpot::Enter);
        assert_eq!(too_short, vec![]);
        assert_eq!(lobby.state, NetLobbyState::RoomCodeInput);
        click_spot(&mut lobby, &mut input, InputSpot::Digit(0));
        let direct = click_spot(&mut lobby, &mut input, InputSpot::Direct);
        assert_eq!((direct, lobby.direct), (vec![ok.clone()], false));

        let back = click_spot(&mut lobby, &mut input, InputSpot::Back);
        assert_eq!(back, vec![cancel.clone()]);
        assert_eq!(lobby.state, NetLobbyState::RoomServerInput);
        click_spot(&mut lobby, &mut input, InputSpot::Enter);
        let enter = RoomCommand::Enter {
            server: "second:80".into(),
            code: "123450".into(),
        };
        let entered = click_spot(&mut lobby, &mut input, InputSpot::Enter);
        assert_eq!(entered, vec![ok, HostAction::Room(enter)]);
        assert_eq!(point(&mut lobby, &mut input, (300, 300), true), vec![]);
        assert_eq!(lobby.state, NetLobbyState::RoomConnecting);
        let given_up = click_spot(&mut lobby, &mut input, InputSpot::Back);
        assert_eq!(given_up, vec![cancel, HostAction::Room(RoomCommand::Leave)]);
    }

    #[test]
    fn an_opponent_can_be_picked_with_the_mouse() {
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.recent.hosts = vec!["10.0.0.1".into(), "10.0.0.2:90".into()];
        let connect = (300, LOBBY_ITEM_Y + LOBBY_ITEM_STEP + 10);
        point(&mut lobby, &mut input, connect, true);
        assert_eq!(lobby.state, NetLobbyState::ClientIpInput);
        click_spot(&mut lobby, &mut input, InputSpot::Back);
        assert_eq!(lobby.state, NetLobbyState::Menu);
        point(&mut lobby, &mut input, connect, true);
        click_spot(&mut lobby, &mut input, InputSpot::Recent(1));
        let actions = click_spot(&mut lobby, &mut input, InputSpot::Enter);
        let dial = HostAction::NetConnectClient {
            ip: "10.0.0.2".into(),
            port: 90,
        };
        assert!(actions.contains(&dial), "{actions:?}");

        for waiting in [NetLobbyState::ClientConnecting, NetLobbyState::HostWaiting] {
            lobby.state = waiting;
            let given_up = click_spot(&mut lobby, &mut input, InputSpot::Back);
            assert!(given_up.contains(&HostAction::NetCancelAndExit));
            assert_eq!(lobby.state, NetLobbyState::Menu);
        }
    }

    #[test]
    fn the_lines_of_a_room_can_be_clicked() {
        let row = |item, value: &str, adjustable| RoomRow {
            item,
            label: "Label".into(),
            value: value.into(),
            adjustable,
            locked: false,
        };
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.show_room();
        lobby.room.rows = vec![
            row(RoomItem::Ready, "No", false),
            row(RoomItem::Mode, "Versus", true),
        ];
        let ready = (50, 489);
        // `Label: < Versus >` begins at 224.
        let (before, after) = ((284, 489), (360, 489));

        assert_eq!(point(&mut lobby, &mut input, before, false), vec![]);
        assert_eq!(lobby.room.cursor, Some(RoomItem::Mode));
        // A mouse that rests there leaves the cursor to the keys.
        let ctrl = ControlConfig::authentic_defaults();
        let up = ctrl.action_key(0, CtrlAction::Up) as u8;
        tap(&mut lobby, &mut input, up);
        assert_eq!(lobby.room.cursor, Some(RoomItem::Ready));
        tap(&mut lobby, &mut input, b'P');
        assert_eq!(lobby.room.cursor, Some(RoomItem::Ready));

        let mut click = |place| match &point(&mut lobby, &mut input, place, true)[..] {
            [HostAction::PlayUiSound(UiSoundId::Ok), HostAction::Room(command)] => command.clone(),
            other => panic!("{other:?}"),
        };
        let adjust = |step| RoomCommand::Adjust {
            item: RoomItem::Mode,
            step,
        };
        assert_eq!(click(before), adjust(-1));
        assert_eq!(click(after), adjust(1));
        assert_eq!(click(ready), RoomCommand::Choose(RoomItem::Ready));
        assert_eq!(point(&mut lobby, &mut input, (400, 250), true), vec![]);
    }

    #[test]
    fn the_cursor_of_a_room_passes_over_what_is_locked_and_comes_back() {
        let ctrl = ControlConfig::authentic_defaults();
        let key = |action| ctrl.action_key(0, action) as u8;
        let (up, down) = (key(CtrlAction::Up), key(CtrlAction::Down));
        let items = [
            RoomItem::Fighter,
            RoomItem::Team,
            RoomItem::Ready,
            RoomItem::Mode,
            RoomItem::Map,
            RoomItem::Leave,
        ];
        let rows = |open: &[RoomItem]| {
            let row = |item: RoomItem| RoomRow {
                item,
                label: String::new(),
                value: String::new(),
                adjustable: true,
                locked: !open.contains(&item),
            };
            items.map(row).to_vec()
        };
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.show_room();
        let guest = [
            RoomItem::Fighter,
            RoomItem::Team,
            RoomItem::Ready,
            RoomItem::Leave,
        ];
        lobby.room.rows = rows(&guest);
        let mut visited = Vec::new();
        for vk in [down, down, down, down, up, up] {
            assert_eq!(tap(&mut lobby, &mut input, vk), vec![]);
            visited.push(lobby.room.cursor_row().unwrap().item);
        }
        let expected = [
            RoomItem::Team,
            RoomItem::Ready,
            RoomItem::Leave,
            RoomItem::Fighter,
            RoomItem::Leave,
            RoomItem::Ready,
        ];
        assert_eq!(visited, expected);

        // While a match is set up there is only the way out. The cursor does not stay there.
        lobby.room.rows = rows(&[RoomItem::Leave]);
        tap(&mut lobby, &mut input, VirtualKey::Shift.as_u8());
        assert_eq!(lobby.room.cursor_row().unwrap().item, RoomItem::Leave);
        lobby.room.rows = rows(&guest);
        assert_eq!(lobby.room.cursor_row().unwrap().item, RoomItem::Ready);

        lobby.room.rows = rows(&[]);
        assert_eq!(lobby.room.cursor_row(), None);
        assert_eq!(tap(&mut lobby, &mut input, key(CtrlAction::Right)), vec![]);
        assert_eq!(tap(&mut lobby, &mut input, down), vec![]);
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
    fn the_address_of_an_opponent_can_name_a_port() {
        const ENTER: u8 = VirtualKey::Return.as_u8();
        let colon = VirtualKey::Oem1.as_u8();
        let dot = VirtualKey::OemPeriod.as_u8();
        let connect = |ip: &str, port| {
            vec![
                HostAction::PlayUiSound(UiSoundId::Ok),
                HostAction::NetConnectClient {
                    ip: ip.into(),
                    port,
                },
            ]
        };
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.cursor = 1;
        tap(&mut lobby, &mut input, ENTER);
        for vk in [
            b'1', b'0', dot, b'7', dot, b'3', dot, b'2', colon, b'9', b'0',
        ] {
            tap(&mut lobby, &mut input, vk);
        }
        assert_eq!(lobby.ip_input.text, "10.7.3.2:90");
        assert_eq!(tap(&mut lobby, &mut input, ENTER), connect("10.7.3.2", 90));
        assert_eq!(lobby.status_msg, "Connecting to 10.7.3.2:90...");
        assert_eq!(lobby.dialed, "10.7.3.2:90");

        // It did not work. What was typed is there to be corrected.
        lobby.mark_error("no answer");
        tap(&mut lobby, &mut input, ENTER);
        assert_eq!(lobby.state, NetLobbyState::ClientIpInput);
        assert_eq!(lobby.ip_input.text, "10.7.3.2:90");
        tap(&mut lobby, &mut input, VirtualKey::Backspace.as_u8());
        assert_eq!(tap(&mut lobby, &mut input, ENTER), connect("10.7.3.2", 9));

        for (address, host, port) in [
            ("10.7.3.2", "10.7.3.2", DEFAULT_NET_PORT),
            (" 10.7.3.2:80 ", "10.7.3.2", 80),
            ("lf2.example:65535", "lf2.example", 65535),
            ("[::1]:80", "::1", 80),
            ("[fe80::2]", "fe80::2", DEFAULT_NET_PORT),
            // No port: the address is tried as it is, and the host of the game says what is wrong.
            ("::1", "::1", DEFAULT_NET_PORT),
            ("10.7.3.2:", "10.7.3.2:", DEFAULT_NET_PORT),
            ("10.7.3.2:0", "10.7.3.2:0", DEFAULT_NET_PORT),
            ("10.7.3.2:65536", "10.7.3.2:65536", DEFAULT_NET_PORT),
            ("[::1]:x", "[::1]:x", DEFAULT_NET_PORT),
        ] {
            let split = split_port(address, DEFAULT_NET_PORT);
            assert_eq!(split, (host.to_string(), port), "{address}");
        }
    }

    #[test]
    fn pasted_text_replaces_what_is_in_the_input_box() {
        const ENTER: u8 = VirtualKey::Return.as_u8();
        for (pasted, address) in [
            ("120.78.198.102:18767", "120.78.198.102:18767"),
            ("  LF2.Example \n", "lf2.example"),
            ("ws://192.168.1.20:18766/ws", "192.168.1.20:18766"),
            ("https://lf2.example/room?x=1", "lf2.example"),
            ("120.78.198.102\u{FF1A}18767", "120.78.198.102:18767"),
            ("10.7.3.2 port 80", "10.7.3.2"),
            ("[::1]:80", "[::1]:80"),
            ("first.example\nsecond.example", "first.example"),
            ("\u{4F60}\u{597D}", ""),
        ] {
            assert_eq!(clean_address(pasted), address, "{pasted:?}");
        }
        assert_eq!(clean_address(&"a".repeat(99)).len(), MAX_ADDRESS_LEN);

        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        assert!(!lobby.takes_text());
        assert!(!lobby.paste("10.7.3.2"), "no input box in the menu");

        lobby.cursor = 2;
        tap(&mut lobby, &mut input, ENTER);
        assert_eq!(lobby.room_server, "127.0.0.1");
        assert!(lobby.paste("tcp://LF2.example/"));
        assert_eq!(lobby.room_server, "lf2.example");
        // What is typed after it is added to it.
        for vk in [VirtualKey::Oem1.as_u8(), b'8', b'0'] {
            tap(&mut lobby, &mut input, vk);
        }
        assert_eq!(lobby.room_server, "lf2.example:80");
        assert!(!lobby.paste(" \n"), "nothing of an address");
        assert_eq!(lobby.room_server, "lf2.example:80");

        tap(&mut lobby, &mut input, ENTER);
        assert_eq!(lobby.state, NetLobbyState::RoomCodeInput);
        assert!(lobby.takes_text());
        assert!(lobby.paste("room 123 456 7"));
        assert_eq!(lobby.room_code, "123456");
        assert!(!lobby.paste("none"));
        assert_eq!(lobby.room_code, "123456");

        lobby.state = NetLobbyState::Menu;
        lobby.cursor = 1;
        tap(&mut lobby, &mut input, ENTER);
        assert!(lobby.paste("10.7.3.2:90"));
        assert_eq!(lobby.ip_input.text, "10.7.3.2:90");
    }

    #[test]
    fn addresses_that_worked_are_offered_again() {
        const ENTER: u8 = VirtualKey::Return.as_u8();
        let (up, down) = (VirtualKey::Up.as_u8(), VirtualKey::Down.as_u8());
        let mut lobby = NetLobbyScene::new();
        let mut input = InputState::new();
        lobby.set_recent(RecentServers::parse(
            "room relay.example:80\nhost 10.7.3.2\nroom 192.168.1.20\nhost 10.7.3.9:90\n",
        ));
        assert_eq!(lobby.recent.hosts, ["10.7.3.2", "10.7.3.9:90"]);
        assert_eq!(lobby.recent.rooms, ["relay.example:80", "192.168.1.20"]);

        // The room service of the last time is there to begin with.
        lobby.cursor = 2;
        tap(&mut lobby, &mut input, ENTER);
        assert_eq!(lobby.room_server, "relay.example:80");
        assert_eq!(lobby.recent_at, Some(0));
        assert_eq!(tap(&mut lobby, &mut input, down), vec![]);
        assert_eq!(lobby.room_server, "192.168.1.20");
        tap(&mut lobby, &mut input, down);
        assert_eq!(lobby.room_server, "relay.example:80", "around the end");
        tap(&mut lobby, &mut input, up);
        assert_eq!(
            (lobby.room_server.as_str(), lobby.recent_at),
            ("192.168.1.20", Some(1))
        );
        // An address that was put into the box is replaced by what the player types, while keys
        // that type nothing leave it alone. The arrows come back to the ends of the list.
        tap(&mut lobby, &mut input, VirtualKey::Shift.as_u8());
        assert!(lobby.input_fresh);
        tap(&mut lobby, &mut input, b'7');
        tap(&mut lobby, &mut input, b'7');
        assert_eq!((lobby.room_server.as_str(), lobby.recent_at), ("77", None));
        tap(&mut lobby, &mut input, up);
        assert_eq!(lobby.room_server, "192.168.1.20");
        // Backspace corrects it instead.
        tap(&mut lobby, &mut input, VirtualKey::Backspace.as_u8());
        tap(&mut lobby, &mut input, b'1');
        assert_eq!(
            (lobby.room_server.as_str(), lobby.recent_at),
            ("192.168.1.21", None)
        );

        // Only a service that gave a seat is kept, in front of the others.
        tap(&mut lobby, &mut input, ENTER);
        tap(&mut lobby, &mut input, ENTER);
        assert_eq!(lobby.state, NetLobbyState::RoomConnecting);
        assert_eq!(lobby.recent.rooms.len(), 2);
        lobby.show_room();
        assert_eq!(
            lobby.recent.rooms,
            ["192.168.1.21", "relay.example:80", "192.168.1.20"]
        );
        lobby.show_room();
        assert_eq!(lobby.recent.rooms.len(), 3, "after a match of the room");

        // The opponents have a list of their own.
        lobby.state = NetLobbyState::Menu;
        lobby.cursor = 1;
        tap(&mut lobby, &mut input, ENTER);
        assert_eq!(lobby.ip_input.text, "10.7.3.2");
        tap(&mut lobby, &mut input, down);
        assert_eq!(lobby.ip_input.text, "10.7.3.9:90");
        tap(&mut lobby, &mut input, ENTER);
        assert_eq!(lobby.state, NetLobbyState::ClientConnecting);
        assert_eq!(lobby.recent.hosts[0], "10.7.3.2", "no match yet");
        lobby.remember_host();
        assert_eq!(lobby.recent.hosts, ["10.7.3.9:90", "10.7.3.2"]);

        // The lists are written and read without change, and stay short.
        assert_eq!(RecentServers::parse(&lobby.recent.to_text()), lobby.recent);
        for i in 0..20 {
            remember(&mut lobby.recent.rooms, &format!("10.0.0.{i}"));
        }
        assert_eq!(lobby.recent.rooms.len(), MAX_RECENT_SERVERS);
        assert_eq!(lobby.recent.rooms[0], "10.0.0.19");
        let damaged = "host\nroom \nother 10.7.3.2\nhost 10.7.3.2\nhost 10.7.3.2\n\u{0}";
        assert_eq!(RecentServers::parse(damaged).hosts, ["10.7.3.2"]);

        // Without a list the arrows do nothing.
        let mut lobby = NetLobbyScene::new();
        lobby.cursor = 1;
        tap(&mut lobby, &mut input, ENTER);
        tap(&mut lobby, &mut input, b'7');
        tap(&mut lobby, &mut input, down);
        assert_eq!((lobby.ip_input.text.as_str(), lobby.recent_at), ("7", None));
    }

    #[test]
    fn the_browser_has_no_lobby_of_its_own_and_the_desktop_hosts() {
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
