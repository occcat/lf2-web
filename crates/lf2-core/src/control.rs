//! `data/control.txt` parser/writer (1:1 parity `0x00423480` / `0x00423230`) and 4P web presets.

use crate::constants::{CtrlAction, VirtualKey, KEYS_PER_PLAYER, MAX_CONTROL_PLAYERS};
use crate::vfs::MemoryVfs;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlParseError {
    UnexpectedEof {
        section: &'static str,
    },
    InvalidInt {
        section: &'static str,
        token: String,
    },
    /// No keyboard or gamepad has this key.
    UnknownKey {
        code: i32,
    },
}

impl fmt::Display for ControlParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof { section } => {
                write!(f, "unexpected EOF while reading control.txt {section}")
            }
            Self::InvalidInt { section, token } => {
                write!(f, "invalid integer '{token}' in control.txt {section}")
            }
            Self::UnknownKey { code } => write!(f, "there is no key {code}"),
        }
    }
}

impl std::error::Error for ControlParseError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerControl {
    /// 0 = keyboard, >0 = joystick. Mirrors `keys[0]`.
    pub device: i32,
    /// Authentic 11-integer control.txt row (`[0]=device, [1]=Up, [2]=Down, [3]=Left, [4]=Right, [5]=Attack, [6]=Jump, [7]=Defend, [8..11]=reserved`).
    pub keys: [i32; KEYS_PER_PLAYER],
    /// Player display name (spaces decoded from backticks `` ` ``).
    pub name: String,
}

impl Default for PlayerControl {
    fn default() -> Self {
        Self {
            device: 0,
            keys: [0; KEYS_PER_PLAYER],
            name: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlConfig {
    pub players: [PlayerControl; MAX_CONTROL_PLAYERS],
    pub demo_mode: i32,
    pub replay_mode: i32,
    pub profile_name: String,
    pub profile_email: String,
    pub profile_info: String,
}

impl Default for ControlConfig {
    fn default() -> Self {
        Self::authentic_defaults()
    }
}

impl ControlConfig {
    /// Authentic LF2 default keybindings from `0x00419a60` / `0x00423480`.
    pub fn authentic_defaults() -> Self {
        let mut cfg = Self {
            players: [
                PlayerControl {
                    device: 0,
                    keys: [0, 104, 98, 100, 102, 101, 96, 107, 0, 0, 0],
                    name: "1".into(),
                },
                PlayerControl {
                    device: 0,
                    keys: [0, 87, 88, 65, 68, 83, 9, 192, 0, 0, 0],
                    name: "2".into(),
                },
                PlayerControl {
                    device: 0,
                    keys: [0, 38, 40, 37, 39, 13, 16, 17, 0, 0, 0],
                    name: "3".into(),
                },
                PlayerControl {
                    device: 0,
                    keys: [0, 73, 188, 74, 76, 75, 32, 190, 0, 0, 0],
                    name: "4".into(),
                },
            ],
            demo_mode: 1,
            replay_mode: 0,
            profile_name: "<No name>".into(),
            profile_email: "<No email>".into(),
            profile_info: "<No info>".into(),
        };
        for p in &mut cfg.players {
            p.device = p.keys[0];
        }
        cfg
    }

    /// Parses an authentic `data/control.txt` document (1:1 parity `0x00423480`).
    ///
    /// - Reads 4 × 11 integers (player device & key codes)
    /// - Reads 4 whitespace-delimited player names, converting backtick `` ` `` -> `' '`
    /// - Reads `demo_mode` and `replay_mode`
    /// - Reads 3 newline-terminated profile lines (name, email, info), trimming `\r`
    pub fn parse(text: &str) -> Result<Self, ControlParseError> {
        let mut cursor = TextCursor::new(text);
        let mut cfg = Self::authentic_defaults();

        for p in 0..MAX_CONTROL_PLAYERS {
            for k in 0..KEYS_PER_PLAYER {
                let tok = cursor
                    .next_token()
                    .ok_or(ControlParseError::UnexpectedEof {
                        section: "player_keys",
                    })?;
                let val = tok
                    .parse::<i32>()
                    .map_err(|_| ControlParseError::InvalidInt {
                        section: "player_keys",
                        token: tok.to_string(),
                    })?;
                cfg.players[p].keys[k] = val;
            }
            cfg.players[p].device = cfg.players[p].keys[0];
        }

        for p in 0..MAX_CONTROL_PLAYERS {
            let raw_name = cursor
                .next_token()
                .ok_or(ControlParseError::UnexpectedEof {
                    section: "player_names",
                })?;
            cfg.players[p].name = raw_name.replace('`', " ");
        }

        if let Some(tok) = cursor.next_token() {
            cfg.demo_mode = tok.parse::<i32>().unwrap_or(0);
        }
        if let Some(tok) = cursor.next_token() {
            cfg.replay_mode = tok.parse::<i32>().unwrap_or(0);
        }

        // Discard remainder of the replay_mode line (matches `std::getline(file, dummy)`).
        let _ = cursor.read_line();
        if let Some(line) = cursor.read_line() {
            cfg.profile_name = line;
        }
        if let Some(line) = cursor.read_line() {
            cfg.profile_email = line;
        }
        if let Some(line) = cursor.read_line() {
            cfg.profile_info = line;
        }

        Ok(cfg)
    }

    /// Reads back what [`Self::to_control_txt`] wrote for a player. It was kept outside the game, so
    /// it is only trusted if every key exists.
    pub fn parse_saved(text: &str) -> Result<Self, ControlParseError> {
        let cfg = Self::parse(text)?;
        let actions = CtrlAction::Up as usize..=CtrlAction::Defend as usize;
        let mut keys = cfg.players.iter().flat_map(|p| &p.keys[actions.clone()]);
        match keys.find(|key| !matches!(key, 0..=255 | 1000..=1015)) {
            Some(&code) => Err(ControlParseError::UnknownKey { code }),
            None => Ok(cfg),
        }
    }

    /// Serializes to authentic `data/control.txt` format (1:1 parity `0x00423230`),
    /// encoding spaces in player names as backticks `` ` ``.
    pub fn to_control_txt(&self) -> String {
        let mut out = String::with_capacity(512);
        for p in 0..MAX_CONTROL_PLAYERS {
            for k in 0..KEYS_PER_PLAYER {
                if k > 0 {
                    out.push(' ');
                }
                out.push_str(&self.players[p].keys[k].to_string());
            }
            out.push('\n');
        }
        for p in 0..MAX_CONTROL_PLAYERS {
            let raw = if self.players[p].name.is_empty() {
                "Player"
            } else {
                self.players[p].name.as_str()
            };
            out.push_str(&raw.replace(' ', "`"));
            out.push('\n');
        }
        out.push_str(&format!("{}\n{}\n", self.demo_mode, self.replay_mode));
        out.push_str(&self.profile_name);
        out.push('\n');
        out.push_str(&self.profile_email);
        out.push('\n');
        out.push_str(&self.profile_info);
        out.push('\n');
        out
    }

    /// Applies one of the 3 non-overlapping 4P web presets (`_lf2_web_set_p1_preset`):
    /// - `0`: P1 WASD + JKL, P2 Arrows + Numpad 1/2/3, P3 Numpad 8/5/4/6 + 7/9/+, P4 TGFH + RYU
    /// - `1`: P1 Arrows + ZXC, P2 WASD + FGH, P3 IKJL + UOP, P4 Numpad 8/5/4/6 + 1/2/3
    /// - `2` (or any other value): reload `data/control.txt` from `vfs` if available, else authentic defaults
    pub fn apply_web_preset(&mut self, preset_id: i32, vfs: Option<&MemoryVfs>) {
        let mut bind = |p: usize, u: i32, d: i32, l: i32, r: i32, a: i32, j: i32, df: i32| {
            self.players[p].device = 0;
            self.players[p].keys[0] = 0;
            self.players[p].keys[1] = u;
            self.players[p].keys[2] = d;
            self.players[p].keys[3] = l;
            self.players[p].keys[4] = r;
            self.players[p].keys[5] = a;
            self.players[p].keys[6] = j;
            self.players[p].keys[7] = df;
        };

        match preset_id {
            0 => {
                bind(
                    0,
                    b'W' as i32,
                    b'S' as i32,
                    b'A' as i32,
                    b'D' as i32,
                    b'J' as i32,
                    b'K' as i32,
                    b'L' as i32,
                );
                bind(
                    1,
                    VirtualKey::Up.as_i32(),
                    VirtualKey::Down.as_i32(),
                    VirtualKey::Left.as_i32(),
                    VirtualKey::Right.as_i32(),
                    VirtualKey::Numpad1.as_i32(),
                    VirtualKey::Numpad2.as_i32(),
                    VirtualKey::Numpad3.as_i32(),
                );
                bind(
                    2,
                    VirtualKey::Numpad8.as_i32(),
                    VirtualKey::Numpad5.as_i32(),
                    VirtualKey::Numpad4.as_i32(),
                    VirtualKey::Numpad6.as_i32(),
                    VirtualKey::Numpad7.as_i32(),
                    VirtualKey::Numpad9.as_i32(),
                    VirtualKey::Add.as_i32(),
                );
                bind(
                    3,
                    b'T' as i32,
                    b'G' as i32,
                    b'F' as i32,
                    b'H' as i32,
                    b'R' as i32,
                    b'Y' as i32,
                    b'U' as i32,
                );
            }
            1 => {
                bind(
                    0,
                    VirtualKey::Up.as_i32(),
                    VirtualKey::Down.as_i32(),
                    VirtualKey::Left.as_i32(),
                    VirtualKey::Right.as_i32(),
                    b'Z' as i32,
                    b'X' as i32,
                    b'C' as i32,
                );
                bind(
                    1,
                    b'W' as i32,
                    b'S' as i32,
                    b'A' as i32,
                    b'D' as i32,
                    b'F' as i32,
                    b'G' as i32,
                    b'H' as i32,
                );
                bind(
                    2,
                    b'I' as i32,
                    b'K' as i32,
                    b'J' as i32,
                    b'L' as i32,
                    b'U' as i32,
                    b'O' as i32,
                    b'P' as i32,
                );
                bind(
                    3,
                    VirtualKey::Numpad8.as_i32(),
                    VirtualKey::Numpad5.as_i32(),
                    VirtualKey::Numpad4.as_i32(),
                    VirtualKey::Numpad6.as_i32(),
                    VirtualKey::Numpad1.as_i32(),
                    VirtualKey::Numpad2.as_i32(),
                    VirtualKey::Numpad3.as_i32(),
                );
            }
            _ => {
                if let Some(fs) = vfs {
                    if let Some(bytes) = fs.read_file("data/control.txt") {
                        let text = String::from_utf8_lossy(bytes);
                        if let Ok(loaded) = Self::parse(&text) {
                            *self = loaded;
                            return;
                        }
                    }
                }
                *self = Self::authentic_defaults();
            }
        }
    }

    #[inline]
    pub fn action_key(&self, player: usize, action: CtrlAction) -> i32 {
        self.players
            .get(player)
            .map(|p| p.keys[action as usize])
            .unwrap_or(0)
    }
}

struct TextCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> TextCursor<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn next_token(&mut self) -> Option<&'a str> {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        while self.pos < self.bytes.len() && !self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.pos]).ok()
    }

    fn read_line(&mut self) -> Option<String> {
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
            self.pos += 1;
        }
        let mut end = self.pos;
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
            self.pos += 1;
        }
        if end > start && self.bytes[end - 1] == b'\r' {
            end -= 1;
        }
        Some(String::from_utf8_lossy(&self.bytes[start..end]).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn control_txt_backtick_roundtrip() {
        let mut cfg = ControlConfig::authentic_defaults();
        cfg.players[0].name = "Marti Wong".into();
        cfg.players[1].name = "Starsky Wong".into();
        cfg.players[2].name = "Player 3".into();
        cfg.players[3].name = "".into();
        cfg.demo_mode = 0;
        cfg.replay_mode = 1;
        cfg.profile_name = "Test User".into();
        cfg.profile_email = "test@example.com".into();
        cfg.profile_info = "LF2 Pure Rust".into();

        let serialized = cfg.to_control_txt();
        assert!(serialized.contains("Marti`Wong\n"));
        assert!(serialized.contains("Player\n"));

        let reparsed = ControlConfig::parse(&serialized).expect("parse control.txt");
        assert_eq!(reparsed.players[0].name, "Marti Wong");
        assert_eq!(reparsed.players[1].name, "Starsky Wong");
        assert_eq!(reparsed.players[3].name, "Player");
        assert_eq!(reparsed.demo_mode, 0);
        assert_eq!(reparsed.replay_mode, 1);
        assert_eq!(reparsed.profile_name, "Test User");
        assert_eq!(reparsed.profile_email, "test@example.com");
        assert_eq!(reparsed.profile_info, "LF2 Pure Rust");
        assert_eq!(reparsed.players[0].keys, cfg.players[0].keys);
    }

    #[test]
    fn damaged_saved_controls_are_refused() {
        let mut cfg = ControlConfig::authentic_defaults();
        cfg.players[2].name = "Lin 2".into();
        cfg.players[3].keys[CtrlAction::Defend as usize] = b'Q' as i32;
        let text = cfg.to_control_txt();
        assert_eq!(ControlConfig::parse_saved(&text), Ok(cfg));

        let keys = text.lines().take(4).collect::<Vec<_>>().join("\n");
        let damaged = [
            String::new(),
            "\0".repeat(200),
            keys[..keys.len() / 2].to_string(),
            keys.clone(),
            text.replacen("104", "1O4", 1),
            text.replacen("104", "10498", 1),
            text.replacen("104", "-104", 1),
            text.replacen("104", "99999999999", 1),
        ];
        for text in damaged {
            assert!(ControlConfig::parse_saved(&text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn web_presets_0_and_1_are_completely_non_overlapping() {
        for preset in [0, 1] {
            let mut cfg = ControlConfig::authentic_defaults();
            cfg.apply_web_preset(preset, None);
            let mut used = HashSet::new();
            for p in 0..4 {
                for k in 1..=7 {
                    let vk = cfg.players[p].keys[k];
                    assert!(
                        used.insert(vk),
                        "preset {preset} has duplicate VK {vk} on player {p} slot {k}"
                    );
                }
            }
            assert_eq!(used.len(), 28);
        }

        // Preset 2 loads from VFS control.txt
        let mut vfs = MemoryVfs::new();
        let mut custom = ControlConfig::authentic_defaults();
        custom.players[0].name = "Custom P1".into();
        vfs.write_file("data/control.txt", custom.to_control_txt().into_bytes());

        let mut cfg = ControlConfig::authentic_defaults();
        cfg.apply_web_preset(0, None);
        assert_eq!(cfg.action_key(0, CtrlAction::Up), b'W' as i32);
        cfg.apply_web_preset(2, Some(&vfs));
        assert_eq!(cfg.players[0].name, "Custom P1");
        assert_eq!(
            cfg.action_key(0, CtrlAction::Up),
            VirtualKey::Numpad8.as_i32()
        );
    }
}
