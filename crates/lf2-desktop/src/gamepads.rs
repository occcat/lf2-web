//! Gamepads, from the system to the game. What their buttons do is up to `lf2_app::devices`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};

/// What `gilrs` calls its threads. They ask gamepads that may just have been pulled out, and do not
/// expect every answer.
const THREAD: &str = "gilrs";

/// How often that went wrong.
static MISTAKES: AtomicU32 = AtomicU32::new(0);

/// Called by a thread that panics. Returns whether the game can go on without it.
pub(crate) fn outlives_mistake(thread: &str) -> bool {
    let is_ours = thread == THREAD;
    if is_ours {
        MISTAKES.fetch_add(1, Ordering::Relaxed);
    }
    is_ours
}

/// Something that happened to a gamepad. The numbers of gamepads are those of the source, and a
/// gamepad that is plugged in again can have another one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadEvent {
    Connected(i32),
    Disconnected(i32),
    /// The button counts like in the standard mapping of browsers, see
    /// [`lf2_app::devices::PAD_BUTTONS`].
    Button {
        pad: i32,
        button: u8,
        is_down: bool,
    },
    /// The left stick, from -1 to 1. Down is positive.
    Stick {
        pad: i32,
        x: f32,
        y: f32,
    },
}

/// What a gamepad does right now, as far as the game knows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Held {
    buttons: u32,
    stick: (f32, f32),
}

/// All gamepads of this computer. While another window is in front they belong to that one.
pub struct Gamepads {
    next_event: Box<dyn FnMut() -> Option<PadEvent>>,
    held: BTreeMap<i32, Held>,
    is_focused: bool,
}

impl Gamepads {
    /// Asks `next_event` until it has nothing more to tell for the moment. It must not wait.
    pub fn new(next_event: impl FnMut() -> Option<PadEvent> + 'static) -> Self {
        Self {
            next_event: Box::new(next_event),
            held: BTreeMap::new(),
            is_focused: true,
        }
    }

    /// The gamepads that the system knows. Without any way to ask for them there are none.
    pub fn of_system() -> Self {
        #[cfg(any(windows, target_os = "macos"))]
        match system::Source::open() {
            Ok(mut source) => return Self::new(move || source.next_event()),
            Err(err) => eprintln!("gamepads do not work: {err}"),
        }
        Self::new(|| None)
    }

    /// What happened since the last call.
    pub fn poll(&mut self) -> Vec<PadEvent> {
        let mut events = Vec::new();
        while let Some(event) = (self.next_event)() {
            let passes = match event {
                PadEvent::Connected(pad) => {
                    self.held.entry(pad).or_default();
                    true
                }
                PadEvent::Disconnected(pad) => self.held.remove(&pad).is_some(),
                PadEvent::Button {
                    pad,
                    button,
                    is_down,
                } => {
                    let held = self.held.entry(pad).or_default();
                    let bit = 1u32.checked_shl(u32::from(button)).unwrap_or(0);
                    let was_down = held.buttons & bit != 0;
                    if is_down && self.is_focused {
                        held.buttons |= bit;
                    } else {
                        held.buttons &= !bit;
                    }
                    was_down != (held.buttons & bit != 0)
                }
                PadEvent::Stick { pad, x, y } => {
                    self.held.entry(pad).or_default().stick = (x, y);
                    self.is_focused
                }
            };
            if passes {
                events.push(event);
            }
        }
        events
    }

    /// The window gets the input from now on, or no longer. Returns what that changes for the game:
    /// it must not go on with a button whose release it will not see.
    pub fn set_focused(&mut self, is_focused: bool) -> Vec<PadEvent> {
        if std::mem::replace(&mut self.is_focused, is_focused) == is_focused {
            return Vec::new();
        }
        let mut events = Vec::new();
        for (&pad, held) in &mut self.held {
            let buttons = std::mem::take(&mut held.buttons);
            let down = (0..32).filter(|button| buttons & 1 << button != 0);
            events.extend(down.map(|button| PadEvent::Button {
                pad,
                button,
                is_down: false,
            }));
            let (x, y) = if is_focused { held.stick } else { (0.0, 0.0) };
            events.push(PadEvent::Stick { pad, x, y });
        }
        events
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod system {
    use super::{PadEvent, MISTAKES};
    use gilrs::{Axis, Button, EventType, GamepadId, Gilrs, GilrsBuilder};
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::atomic::Ordering;

    /// Something is wrong with a computer where it happens more often.
    const MOST_MISTAKES: u32 = 10;

    pub struct Source {
        gilrs: Gilrs,
        mistakes: u32,
        sticks: BTreeMap<i32, (f32, f32)>,
        /// What is to be told first: which of them were there from the beginning, for example. Not
        /// every system does that.
        first: VecDeque<PadEvent>,
    }

    fn number(id: GamepadId) -> i32 {
        i32::try_from(usize::from(id)).unwrap_or(i32::MAX)
    }

    /// By the place on the gamepad, whatever is printed there.
    pub fn standard_button(button: Button) -> Option<u8> {
        Some(match button {
            Button::South => 0,
            Button::East => 1,
            Button::West => 2,
            Button::North => 3,
            Button::LeftTrigger => 4,
            Button::RightTrigger => 5,
            Button::LeftTrigger2 => 6,
            Button::RightTrigger2 => 7,
            Button::Select => 8,
            Button::Start => 9,
            Button::LeftThumb => 10,
            Button::RightThumb => 11,
            Button::DPadUp => 12,
            Button::DPadDown => 13,
            Button::DPadLeft => 14,
            Button::DPadRight => 15,
            Button::C | Button::Z | Button::Mode | Button::Unknown => return None,
        })
    }

    impl Source {
        pub fn open() -> Result<Self, String> {
            let mistakes = MISTAKES.load(Ordering::Relaxed);
            // Nothing here makes a gamepad shake.
            let builder = GilrsBuilder::new().with_force_feedback(false);
            let gilrs = builder.build().map_err(|err| err.to_string())?;
            let present = gilrs.gamepads();
            Ok(Self {
                first: present
                    .map(|(id, _)| PadEvent::Connected(number(id)))
                    .collect(),
                gilrs,
                mistakes,
                sticks: BTreeMap::new(),
            })
        }

        /// Begins anew when the thread that listens is gone.
        fn recover(&mut self) {
            let mistakes = MISTAKES.load(Ordering::Relaxed);
            if mistakes == self.mistakes || mistakes > MOST_MISTAKES {
                return;
            }
            self.mistakes = mistakes;
            let known = self.gilrs.gamepads().map(|(id, _)| number(id));
            let mut first: VecDeque<_> = known.map(PadEvent::Disconnected).collect();
            if let Ok(mut source) = Self::open() {
                first.append(&mut source.first);
                *self = source;
            }
            self.first = first;
        }

        pub fn next_event(&mut self) -> Option<PadEvent> {
            self.recover();
            if let Some(event) = self.first.pop_front() {
                return Some(event);
            }
            loop {
                let event = self.gilrs.next_event()?;
                let pad = number(event.id);
                let translated = match event.event {
                    EventType::Connected => Some(PadEvent::Connected(pad)),
                    EventType::Disconnected => {
                        self.sticks.remove(&pad);
                        Some(PadEvent::Disconnected(pad))
                    }
                    EventType::ButtonPressed(button, _) => {
                        standard_button(button).map(|button| PadEvent::Button {
                            pad,
                            button,
                            is_down: true,
                        })
                    }
                    EventType::ButtonReleased(button, _) => {
                        standard_button(button).map(|button| PadEvent::Button {
                            pad,
                            button,
                            is_down: false,
                        })
                    }
                    EventType::AxisChanged(axis @ (Axis::LeftStickX | Axis::LeftStickY), at, _) => {
                        let stick = self.sticks.entry(pad).or_default();
                        if axis == Axis::LeftStickX {
                            stick.0 = at;
                        } else {
                            // Here up is positive.
                            stick.1 = -at;
                        }
                        let (x, y) = *stick;
                        Some(PadEvent::Stick { pad, x, y })
                    }
                    _ => None,
                };
                if translated.is_some() {
                    return translated;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    fn gamepads() -> (Rc<RefCell<VecDeque<PadEvent>>>, Gamepads) {
        let queue = Rc::new(RefCell::new(VecDeque::new()));
        let source = Rc::clone(&queue);
        let pads = Gamepads::new(move || source.borrow_mut().pop_front());
        (queue, pads)
    }

    fn button(button: u8, is_down: bool) -> PadEvent {
        PadEvent::Button {
            pad: 3,
            button,
            is_down,
        }
    }

    fn stick(x: f32, y: f32) -> PadEvent {
        PadEvent::Stick { pad: 3, x, y }
    }

    #[test]
    fn the_game_hears_about_changes_only() {
        let (queue, mut pads) = gamepads();
        let connected = PadEvent::Connected(3);
        // As some systems do it while a button is held.
        queue.borrow_mut().extend([
            connected,
            button(2, true),
            button(2, true),
            button(40, true),
            button(40, false),
            button(2, false),
            button(2, false),
            PadEvent::Disconnected(3),
            PadEvent::Disconnected(3),
        ]);
        let heard = [
            connected,
            button(2, true),
            button(2, false),
            PadEvent::Disconnected(3),
        ];
        assert_eq!(pads.poll(), heard);
        assert!(pads.poll().is_empty());
    }

    #[test]
    fn another_window_in_front_gets_the_gamepads() {
        let (queue, mut pads) = gamepads();
        queue
            .borrow_mut()
            .extend([button(0, true), button(9, true), stick(1.0, 0.0)]);
        assert_eq!(pads.poll().len(), 3);
        let released = [button(0, false), button(9, false), stick(0.0, 0.0)];
        assert_eq!(pads.set_focused(false), released);
        assert!(pads.set_focused(false).is_empty());
        // It is still told who is there, but not what they do.
        let later = PadEvent::Connected(4);
        queue
            .borrow_mut()
            .extend([button(0, false), button(1, true), stick(0.0, -1.0), later]);
        assert_eq!(pads.poll(), [later]);
        // The stick counts where it is now. A button counts when it is pressed the next time.
        let back = pads.set_focused(true);
        assert_eq!(back[0], stick(0.0, -1.0));
        queue
            .borrow_mut()
            .extend([button(1, false), button(1, true)]);
        assert_eq!(pads.poll(), [button(1, true)]);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn buttons_are_told_by_their_place() {
        use gilrs::Button;
        use lf2_app::devices::{PAD_BACK, PAD_BUTTONS, PAD_START};
        let number = system::standard_button;
        assert_eq!(number(Button::Start), Some(PAD_START));
        assert_eq!(number(Button::Select), Some(PAD_BACK));
        assert_eq!(number(Button::DPadRight), Some(PAD_BUTTONS as u8 - 1));
        assert_eq!(number(Button::Mode), None);
    }
}
