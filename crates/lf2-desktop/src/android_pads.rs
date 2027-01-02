//! Gamepads on Android, where the activity of the app has to pass on what they do. It speaks in the
//! numbers of Android, and here they become [`PadEvent`]s.
//!
//! The system sends a pressed button again and again, and it does not say that a stick is back in the
//! middle when the gamepad is pulled out. [`crate::gamepads::Gamepads`] is prepared for both.

use std::collections::{BTreeMap, VecDeque};

use crate::gamepads::PadEvent;

/// How far a trigger has to be pulled to count as pressed, if it says how far it is.
const PULLED: f32 = 0.5;

const LEFT_TRIGGER: u8 = 6;
const RIGHT_TRIGGER: u8 = 7;
const UP: u8 = 12;
const DOWN: u8 = 13;
const LEFT: u8 = 14;
const RIGHT: u8 = 15;

/// What a `MotionEvent` of a gamepad says.
#[derive(Clone, Copy, Debug, Default)]
pub struct Axes {
    /// `AXIS_X` and `AXIS_Y`, down is positive.
    pub stick: (f32, f32),
    /// `AXIS_HAT_X` and `AXIS_HAT_Y`. Most gamepads have their cross of four directions there.
    pub hat: (f32, f32),
    /// The left and the right one.
    pub triggers: (f32, f32),
}

impl Axes {
    /// The buttons that are pressed this way, as bits.
    fn buttons(&self) -> u16 {
        let is_down = [
            (LEFT_TRIGGER, self.triggers.0 > PULLED),
            (RIGHT_TRIGGER, self.triggers.1 > PULLED),
            (UP, self.hat.1 < -PULLED),
            (DOWN, self.hat.1 > PULLED),
            (LEFT, self.hat.0 < -PULLED),
            (RIGHT, self.hat.0 > PULLED),
        ];
        let down = is_down.into_iter().filter(|(_, is_down)| *is_down);
        down.fold(0, |bits, (button, _)| bits | 1 << button)
    }
}

/// The button of a gamepad that a `KeyEvent.KEYCODE_...` is about. Gamepads that are no Xbox
/// controllers for the system send the codes of a remote control for some.
fn button_of(key_code: i32) -> Option<u8> {
    Some(match key_code {
        // BUTTON_A, B, X and Y, by their places.
        96 => 0,
        97 => 1,
        99 => 2,
        100 => 3,
        // BUTTON_L1, R1, L2 and R2.
        102 => 4,
        103 => 5,
        104 => LEFT_TRIGGER,
        105 => RIGHT_TRIGGER,
        // BUTTON_SELECT and BACK.
        109 | 4 => 8,
        // BUTTON_START and MENU.
        108 | 82 => 9,
        // BUTTON_THUMBL and THUMBR.
        106 => 10,
        107 => 11,
        19 => UP,
        20 => DOWN,
        21 => LEFT,
        22 => RIGHT,
        _ => return None,
    })
}

/// What the activity has told and the game has not heard yet.
#[derive(Debug, Default)]
pub struct AndroidPads {
    events: VecDeque<PadEvent>,
    /// The buttons that each gamepad holds down with its axes. The same ones can also come as keys.
    pressed: BTreeMap<i32, u16>,
}

impl AndroidPads {
    pub const fn new() -> Self {
        Self {
            events: VecDeque::new(),
            pressed: BTreeMap::new(),
        }
    }

    pub fn connected(&mut self, pad: i32) {
        self.events.push_back(PadEvent::Connected(pad));
    }

    pub fn disconnected(&mut self, pad: i32) {
        self.pressed.remove(&pad);
        self.events.push_back(PadEvent::Disconnected(pad));
    }

    /// Returns whether the key belongs to the game. The others are for the system.
    pub fn key(&mut self, pad: i32, key_code: i32, is_down: bool) -> bool {
        let Some(button) = button_of(key_code) else {
            return false;
        };
        self.events.push_back(PadEvent::Button {
            pad,
            button,
            is_down,
        });
        true
    }

    pub fn axes(&mut self, pad: i32, axes: &Axes) {
        let now = axes.buttons();
        let before = self.pressed.insert(pad, now).unwrap_or(0);
        for button in LEFT_TRIGGER..=RIGHT {
            let bit = 1 << button;
            if (now ^ before) & bit != 0 {
                self.events.push_back(PadEvent::Button {
                    pad,
                    button,
                    is_down: now & bit != 0,
                });
            }
        }
        let (x, y) = axes.stick;
        let stick = PadEvent::Stick { pad, x, y };
        // A moving stick tells much more often than the game asks.
        match self.events.back_mut() {
            Some(last @ PadEvent::Stick { .. }) if is_about(last, pad) => *last = stick,
            _ => self.events.push_back(stick),
        }
    }

    pub fn next_event(&mut self) -> Option<PadEvent> {
        self.events.pop_front()
    }
}

fn is_about(event: &PadEvent, wanted: i32) -> bool {
    matches!(event, PadEvent::Stick { pad, .. } if *pad == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(pads: &mut AndroidPads) -> Vec<PadEvent> {
        std::iter::from_fn(|| pads.next_event()).collect()
    }

    fn button(button: u8, is_down: bool) -> PadEvent {
        PadEvent::Button {
            pad: 7,
            button,
            is_down,
        }
    }

    fn stick(x: f32, y: f32) -> PadEvent {
        PadEvent::Stick { pad: 7, x, y }
    }

    #[test]
    fn keys_become_the_buttons_at_the_same_places() {
        let mut pads = AndroidPads::new();
        for (key_code, expected) in [(96, 0), (97, 1), (99, 2), (103, 5), (109, 8), (108, 9)] {
            assert!(pads.key(7, key_code, true) && pads.key(7, key_code, false));
            let both = [button(expected, true), button(expected, false)];
            assert_eq!(all(&mut pads), both);
        }
        // The volume, and numbers that do not exist.
        for key_code in [24, 25, 0, -1, i32::MAX, i32::MIN] {
            assert!(!pads.key(7, key_code, true));
        }
        assert_eq!(all(&mut pads), []);
    }

    #[test]
    fn the_cross_and_the_triggers_press_buttons_once() {
        let mut pads = AndroidPads::new();
        let mut axes = Axes {
            hat: (1.0, -1.0),
            triggers: (0.0, 0.8),
            ..Axes::default()
        };
        pads.axes(7, &axes);
        let down = [7, UP, RIGHT].map(|part| button(part, true));
        assert_eq!(all(&mut pads), [&down[..], &[stick(0.0, 0.0)]].concat());
        // The stick moves, and a direction that came as a key stays down.
        pads.key(7, 21, true);
        axes.stick = (0.25, 0.5);
        pads.axes(7, &axes);
        assert_eq!(all(&mut pads), [button(LEFT, true), stick(0.25, 0.5)]);
        pads.axes(7, &Axes::default());
        let up = [7, UP, RIGHT].map(|part| button(part, false));
        assert_eq!(all(&mut pads), [&up[..], &[stick(0.0, 0.0)]].concat());
    }

    #[test]
    fn a_stick_that_nobody_asks_for_is_told_once() {
        let mut pads = AndroidPads::new();
        for step in 0..1000 {
            let stick = (step as f32 / 1000.0, f32::NAN);
            let axes = Axes {
                stick,
                hat: (f32::NAN, f32::INFINITY),
                triggers: (f32::NAN, f32::NEG_INFINITY),
            };
            pads.axes(7, &axes);
            pads.axes(8, &Axes::default());
        }
        // Two of them take turns, so they are all there, but nothing else is.
        assert_eq!(all(&mut pads).len(), 2001);
        for _ in 0..1000 {
            pads.axes(7, &Axes::default());
        }
        assert_eq!(all(&mut pads).len(), 2);
    }

    #[test]
    fn a_gamepad_that_is_gone_holds_nothing() {
        let mut pads = AndroidPads::new();
        let hat = Axes {
            hat: (-1.0, 0.0),
            ..Axes::default()
        };
        pads.connected(7);
        pads.axes(7, &hat);
        pads.disconnected(7);
        pads.axes(7, &hat);
        let again = [button(LEFT, true), stick(0.0, 0.0)];
        let expected = [
            &[PadEvent::Connected(7)],
            &again[..],
            &[PadEvent::Disconnected(7)],
            &again[..],
        ];
        assert_eq!(all(&mut pads), expected.concat());
    }
}
