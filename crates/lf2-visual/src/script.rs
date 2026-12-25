//! What a check starts from and which keys it presses. Both have a text form, so every finding
//! can be played again from the command line.

use lf2_core::{Edition, FACING_LEFT, FACING_RIGHT};
use std::fmt::{self, Display};

/// The seven keys of a player, in the order of `CtrlAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Attack,
    Jump,
    Defend,
}

impl Key {
    pub const ALL: [Self; 7] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::Attack,
        Self::Jump,
        Self::Defend,
    ];

    fn letter(self) -> char {
        ['U', 'N', 'L', 'R', 'A', 'J', 'D'][self as usize]
    }

    fn from_letter(letter: char) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.letter() == letter)
    }
}

/// A key going down or up right before tick `tick`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub tick: u32,
    pub player: u8,
    pub key: Key,
    pub down: bool,
}

/// Key events ordered by tick, written as `0:1D+,1:1R+,2:1D-`: player 1 presses defend before
/// tick 0, holds it for two ticks and presses right one tick later.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Script(pub Vec<KeyEvent>);

impl Script {
    /// The events before `tick` followed by nothing.
    pub fn before(&self, tick: u32) -> Self {
        Self(self.0.iter().copied().filter(|e| e.tick < tick).collect())
    }

    /// The same keys, `ticks` later.
    pub fn later(&self, ticks: u32) -> Self {
        let later = |event: &KeyEvent| KeyEvent {
            tick: event.tick + ticks,
            ..*event
        };
        Self(self.0.iter().map(later).collect())
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || text == "-" {
            return Some(Self::default());
        }
        let event = |text: &str| {
            let (tick, rest) = text.split_once(':')?;
            let mut rest = rest.chars();
            let player = rest.next()?.to_digit(10)?.checked_sub(1)?;
            let key = Key::from_letter(rest.next()?)?;
            let down = match rest.as_str() {
                "+" => true,
                "-" => false,
                _ => return None,
            };
            Some(KeyEvent {
                tick: tick.parse().ok()?,
                player: player as u8,
                key,
                down,
            })
        };
        let mut events = text.split(',').map(event).collect::<Option<Vec<_>>>()?;
        events.sort_by_key(|event| event.tick);
        Some(Self(events))
    }
}

impl Display for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("-");
        }
        for (i, event) in self.0.iter().enumerate() {
            let comma = if i > 0 { "," } else { "" };
            let sign = if event.down { '+' } else { '-' };
            let (player, key) = (event.player + 1, event.key.letter());
            write!(f, "{comma}{}:{player}{key}{sign}", event.tick)?;
        }
        Ok(())
    }
}

/// A match right after the opening, before any key is pressed. Fighters stand in the middle of the
/// widest arena; everything after that comes from keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scene {
    pub edition: Edition,
    pub p1: u32,
    pub p2: u32,
    /// A third fighter on the side of player 1.
    pub ally: Option<u32>,
    /// Where player 2 stands relative to player 1.
    pub gap: i32,
    pub facing: u8,
    /// Hit points of player 1 and the ally; player 2 always starts with 500.
    pub hp: i32,
    /// An item dropped at the feet of player 1.
    pub item: Option<u32>,
    /// Eight fighters picked by this number play by themselves instead.
    pub crowd: Option<u32>,
    /// Player 1, played by the computer, goes through this stage instead.
    pub stage: Option<u32>,
}

impl Scene {
    pub fn duel(edition: Edition, p1: u32, p2: u32) -> Self {
        Self {
            edition,
            p1,
            p2,
            ally: None,
            gap: 60,
            facing: FACING_RIGHT,
            hp: 500,
            item: None,
            crowd: None,
            stage: None,
        }
    }

    pub fn crowd(edition: Edition, seed: u32) -> Self {
        Self {
            crowd: Some(seed),
            ..Self::duel(edition, 0, 0)
        }
    }

    pub fn stage(edition: Edition, stage: u32, p1: u32) -> Self {
        Self {
            stage: Some(stage),
            ..Self::duel(edition, p1, 0)
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let edition = words.next()?;
        let edition = Edition::ALL.into_iter().find(|e| e.as_str() == edition)?;
        let mut scene = Self::duel(edition, 0, 0);
        for word in words {
            let (name, value) = word.split_once('=')?;
            match name {
                "p1" => scene.p1 = value.parse().ok()?,
                "p2" => scene.p2 = value.parse().ok()?,
                "ally" => scene.ally = Some(value.parse().ok()?),
                "gap" => scene.gap = value.parse().ok()?,
                "hp" => scene.hp = value.parse().ok()?,
                "item" => scene.item = Some(value.parse().ok()?),
                "crowd" => scene.crowd = Some(value.parse().ok()?),
                "stage" => scene.stage = Some(value.parse().ok()?),
                "face" => {
                    scene.facing = match value {
                        "R" => FACING_RIGHT,
                        "L" => FACING_LEFT,
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        Some(scene)
    }
}

impl Display for Scene {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.edition.as_str())?;
        if let Some(seed) = self.crowd {
            return write!(f, " crowd={seed}");
        }
        if let Some(stage) = self.stage {
            return write!(f, " p1={} stage={stage}", self.p1);
        }
        write!(f, " p1={} p2={}", self.p1, self.p2)?;
        if let Some(ally) = self.ally {
            write!(f, " ally={ally}")?;
        }
        if self.gap != 60 {
            write!(f, " gap={}", self.gap)?;
        }
        if self.facing == FACING_LEFT {
            f.write_str(" face=L")?;
        }
        if self.hp != 500 {
            write!(f, " hp={}", self.hp)?;
        }
        if let Some(item) = self.item {
            write!(f, " item={item}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_survive_their_text_form() {
        let text = "0:1D+,1:1R+,2:1D-,2:2J+";
        let script = Script::parse(text).unwrap();
        assert_eq!(script.to_string(), text);
        assert_eq!(script.before(1).to_string(), "0:1D+");
        assert_eq!(script.later(9).before(10).to_string(), "9:1D+");
        assert_eq!(Script::parse("-").unwrap(), Script::default());
        assert_eq!(Script::default().to_string(), "-");
        for bad in ["0:1D", "0:0D+", "x:1D+", "0:1Q+", "0:1D+-"] {
            assert_eq!(Script::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn scenes_survive_their_text_form() {
        for text in [
            "vanilla p1=1 p2=2",
            "ntsd p1=7 p2=8 ally=9 gap=-40 face=L hp=100 item=150",
            "ver1 crowd=3",
            "ver2 p1=1 stage=12",
        ] {
            assert_eq!(Scene::parse(text).unwrap().to_string(), text);
        }
        assert_eq!(Scene::parse("nowhere p1=1 p2=2"), None);
        assert_eq!(Scene::parse("vanilla p1=one"), None);
    }
}
