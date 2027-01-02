//! Gamepads and the touch screen, beside the keyboard: who plays with which of them, and what their
//! parts stand for.
//!
//! All of them end up in the one table of [`InputState`]. So a tap is kept for the next tick, and a
//! menu takes it once, no matter where it comes from. The keys of the keyboard are its first 256
//! entries. The parts of every other device follow, and then the actions that a host presses by
//! itself.

use crate::engine::Lf2App;
use crate::input::InputState;
use crate::scenes::SceneId;
use lf2_core::{ControlConfig, CtrlAction, PlayerControl, VirtualKey};

/// The players on one computer.
pub const PLAYERS: usize = 4;
/// More gamepads than this have no player.
pub const MAX_PADS: usize = 4;

/// The buttons of a gamepad that count. They have the numbers of the "standard gamepad" of web
/// browsers, which go by the place of a button and not by what is printed on it.
pub const PAD_BUTTONS: usize = 16;
const SOUTH: u8 = 0;
const EAST: u8 = 1;
const WEST: u8 = 2;
const RIGHT_SHOULDER: u8 = 5;
pub const PAD_BACK: u8 = 8;
pub const PAD_START: u8 = 9;

/// A key code that is this or up to 15 more is a button of a gamepad. The original has the same.
pub const PAD_KEY_CODE: i32 = 1000;

/// The seven actions in the order of their key codes in `data/control.txt`.
pub const ACTIONS: [CtrlAction; 7] = [
    CtrlAction::Up,
    CtrlAction::Down,
    CtrlAction::Left,
    CtrlAction::Right,
    CtrlAction::Attack,
    CtrlAction::Jump,
    CtrlAction::Defend,
];

/// What a gamepad does until its player changes it, in the order of [`ACTIONS`].
const DEFAULT_BUTTONS: [u8; 7] = [12, 13, 14, 15, WEST, SOUTH, EAST];
/// Attack, jump and defend on the screen.
pub(crate) const TOUCH_BUTTONS: [u8; 3] = [WEST, SOUTH, EAST];

const KEYBOARD_KEYS: usize = 256;
/// The buttons, and the four directions of the stick in the order of [`ACTIONS`].
const PARTS: usize = PAD_BUTTONS + 4;
/// The touch screen works like one more gamepad whose buttons are on the screen.
pub(crate) const TOUCH: usize = MAX_PADS;
const UNITS: usize = MAX_PADS + 1;
/// The number of entries in the table of [`InputState`].
pub(crate) const TABLE: usize = KEYBOARD_KEYS + UNITS * PARTS + PLAYERS * ACTIONS.len();

pub(crate) const fn part_key(unit: usize, part: usize) -> usize {
    KEYBOARD_KEYS + unit * PARTS + part
}

const fn action_key(player: usize, action: CtrlAction) -> usize {
    KEYBOARD_KEYS + UNITS * PARTS + player * ACTIONS.len() + action as usize - 1
}

/// What a player has chosen to play with. It is the first number of their line in
/// `data/control.txt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Keyboard,
    /// A gamepad, counted from 0.
    Pad(usize),
    Touch,
}

impl Device {
    pub fn of(player: &PlayerControl) -> Self {
        match player.keys[0] {
            -1 => Self::Touch,
            code @ 1..=4 => Self::Pad(code as usize - 1),
            _ => Self::Keyboard,
        }
    }

    pub fn give_to(self, player: &mut PlayerControl) {
        player.keys[0] = match self {
            Self::Keyboard => 0,
            Self::Pad(pad) => pad as i32 + 1,
            Self::Touch => -1,
        };
        player.device = player.keys[0];
    }

    /// The name that pages know it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Keyboard => "keyboard",
            Self::Pad(pad) => ["pad1", "pad2", "pad3", "pad4"][pad.min(MAX_PADS - 1)],
            Self::Touch => "touch",
        }
    }
}

/// The number in the line of a player that has the buttons of their gamepad, four bits for each
/// action. The original writes it and does not use it. Older versions of this program keep it.
const BUTTONS_AT: usize = 8;
/// Set if there are any.
const HAS_BUTTONS: i32 = 1 << 28;

/// The button of a gamepad that does `action` for this player. Everybody can change them, whatever
/// they play with at the moment.
pub fn pad_button(player: &PlayerControl, action: CtrlAction) -> u8 {
    let (kept, at) = (player.keys[BUTTONS_AT], action as usize - 1);
    let button = (kept >> (4 * at) & 15) as u8;
    // Those two have a meaning of their own.
    if kept >> 28 == 1 && !matches!(button, PAD_BACK | PAD_START) {
        button
    } else {
        DEFAULT_BUTTONS[at]
    }
}

pub fn set_pad_button(player: &mut PlayerControl, action: CtrlAction, button: u8) {
    let mut kept = HAS_BUTTONS;
    for other in ACTIONS {
        let button = if other == action {
            button & 15
        } else {
            pad_button(player, other)
        };
        kept |= i32::from(button) << (4 * (other as usize - 1));
    }
    player.keys[BUTTONS_AT] = kept;
}

/// What is printed on most gamepads that have the button there.
pub fn pad_button_name(button: u8) -> &'static str {
    const NAMES: [&str; PAD_BUTTONS] = [
        "A", "B", "X", "Y", "LB", "RB", "LT", "RT", "BACK", "START", "LS", "RS", "D-UP", "D-DOWN",
        "D-LEFT", "D-RIGHT",
    ];
    NAMES.get(usize::from(button)).copied().unwrap_or("-")
}

/// Brings controls from a file in order. A file may have the buttons of a gamepad among the keys, as
/// the original writes them, and give one gamepad to two players.
pub fn adopt_controls(cfg: &mut ControlConfig) {
    let defaults = ControlConfig::authentic_defaults();
    let mut taken = [false; MAX_PADS];
    for (player, default) in cfg.players.iter_mut().zip(&defaults.players) {
        for action in ACTIONS {
            let code = player.keys[action as usize];
            if let Ok(button @ 0..16) = u8::try_from(code.wrapping_sub(PAD_KEY_CODE)) {
                set_pad_button(player, action, button);
                player.keys[action as usize] = default.keys[action as usize];
            }
        }
        let device = match Device::of(player) {
            Device::Pad(pad) if std::mem::replace(&mut taken[pad], true) => Device::Keyboard,
            device => device,
        };
        device.give_to(player);
    }
}

/// How far from the middle a stick begins to count, and where it stops to. Its edge is at 1.
const PUSHED: (f32, f32) = (0.3, 0.22);
/// The same for all the way, which makes the fighter run.
pub(crate) const PUSHED_FULLY: (f32, f32) = (0.9, 0.75);
/// The same for how much a diagonal has to lean to each of its two sides.
const LEANS: (f32, f32) = (0.46, 0.36);
/// A direction that was pressed up to this many ticks ago counts as the first press of two.
const FIRST_PRESS_TICKS: u8 = 8;

const LEFT: usize = 2;
const RIGHT: usize = 3;

/// A stick, which presses the keys of four directions. Pushed all the way to the left or right it
/// presses that one twice, because that is what makes a fighter run. This goes by ticks, so it is
/// the same input as that of a player who does it on a keyboard.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stick {
    x: f32,
    y: f32,
    /// The directions that it points to, as bits.
    sides: u8,
    fully: bool,
    /// The ticks since it began to point to the left or right.
    ticks: u8,
    /// The steps that are left of pressing `twice` twice. The key is down in the odd ones.
    steps: u8,
    twice: usize,
}

impl Stick {
    fn look(&self) -> (u8, bool) {
        let limit = |(on, off): (f32, f32), is_on: bool| if is_on { off } else { on };
        let reach = self.x.hypot(self.y);
        if reach < limit(PUSHED, self.sides != 0) {
            return (0, false);
        }
        let (x, y) = (self.x, self.y);
        let sides = [(-y, x), (y, x), (-x, y), (x, y)];
        let sides = sides.into_iter().enumerate();
        let sides = sides.fold(0, |sides, (at, (along, across))| {
            let leans = along > across.abs() * limit(LEANS, self.sides & 1 << at != 0);
            sides | u8::from(leans) << at
        });
        (sides, reach >= limit(PUSHED_FULLY, self.fully))
    }

    pub(crate) fn is_pushed_fully(&self) -> bool {
        self.fully && self.sides & (1 << LEFT | 1 << RIGHT) != 0
    }
}

/// The devices that are there, apart from the keyboard.
#[derive(Clone, Debug, Default)]
pub struct Devices {
    /// The gamepads, by the number that the host gave them.
    pads: [Option<i32>; MAX_PADS],
    sticks: [Stick; UNITS],
    /// The buttons that the host has pressed, as bits. Telling about one again changes nothing.
    pressed: [u16; UNITS],
    /// The key that Back and Start have pressed for each of them.
    pressing: [[Option<VirtualKey>; 2]; UNITS],
    /// Somebody has touched the screen.
    has_touch: bool,
    /// Nothing else was used since then.
    pub(crate) is_touching: bool,
}

impl Devices {
    fn find(&self, id: i32) -> Option<usize> {
        self.pads.iter().position(|&pad| pad == Some(id))
    }

    /// The place of a gamepad, which gets the first free one if it is new.
    fn place(&mut self, id: i32) -> Option<usize> {
        self.find(id).or_else(|| {
            let free = self.pads.iter().position(Option::is_none)?;
            self.pads[free] = Some(id);
            Some(free)
        })
    }

    pub fn has_pad(&self, pad: usize) -> bool {
        matches!(self.pads.get(pad), Some(Some(_)))
    }

    /// The number of places up to the last gamepad.
    pub fn pad_places(&self) -> usize {
        let last = self.pads.iter().rposition(Option::is_some);
        last.map_or(0, |last| last + 1)
    }

    pub fn has_touch(&self) -> bool {
        self.has_touch
    }

    /// Somebody touches the screen.
    pub(crate) fn touch(&mut self) {
        self.has_touch = true;
        self.is_touching = true;
    }

    /// The player that each device belongs to. A gamepad that nobody has chosen goes to the first
    /// player with a keyboard who has none yet, and plays beside that. So one that is plugged in
    /// works at once.
    fn owners(&self, ctrl: &ControlConfig) -> [Option<usize>; UNITS] {
        let chosen = ctrl.players.each_ref().map(Device::of);
        let by_choice = |device| chosen.iter().position(|&choice| choice == device);
        let mut owners = [None; UNITS];
        for pad in (0..MAX_PADS).filter(|&pad| self.has_pad(pad)) {
            owners[pad] = by_choice(Device::Pad(pad));
        }
        let mut waiting = (0..PLAYERS).filter(|&player| chosen[player] == Device::Keyboard);
        for pad in (0..MAX_PADS).filter(|&pad| self.has_pad(pad)) {
            owners[pad] = owners[pad].or_else(|| waiting.next());
        }
        owners[TOUCH] = Some(by_choice(Device::Touch).unwrap_or(0));
        owners
    }

    /// The gamepad of a player, whether they have chosen it or not.
    pub fn pad_of(&self, ctrl: &ControlConfig, player: usize) -> Option<usize> {
        let owners = self.owners(ctrl);
        (0..MAX_PADS).find(|&pad| owners[pad] == Some(player))
    }

    /// Whether a player has the keys of the keyboard. Whoever has chosen something else gets them
    /// back while it is not there.
    pub fn has_keyboard(&self, ctrl: &ControlConfig, player: usize) -> bool {
        match ctrl.players.get(player).map(Device::of) {
            Some(Device::Pad(pad)) => self.owners(ctrl)[pad] != Some(player),
            Some(Device::Touch) => !self.has_touch,
            Some(Device::Keyboard) | None => true,
        }
    }

    /// What a player really plays with: what they have chosen, or the keyboard while that is not
    /// there.
    pub fn in_use(&self, ctrl: &ControlConfig, player: usize) -> Device {
        if self.has_keyboard(ctrl, player) {
            Device::Keyboard
        } else {
            Device::of(&ctrl.players[player])
        }
    }

    /// The codes of the keys or buttons that a player has, in the order of [`ACTIONS`]. The touch
    /// screen has none, so these are the keys of the keyboard then.
    pub fn key_codes(&self, ctrl: &ControlConfig, player: usize) -> [i32; 7] {
        let control = &ctrl.players[player];
        let device = self.in_use(ctrl, player);
        ACTIONS.map(|action| match device {
            Device::Pad(_) => PAD_KEY_CODE + i32::from(pad_button(control, action)),
            Device::Keyboard | Device::Touch => control.keys[action as usize],
        })
    }
}

/// Whether a part of a device does `action`. The screen has the same buttons for everybody.
fn does(control: &PlayerControl, unit: usize, part: usize, action: CtrlAction) -> bool {
    let at = action as usize - 1;
    let button_of = |action: CtrlAction| {
        if unit == TOUCH {
            DEFAULT_BUTTONS[action as usize - 1]
        } else {
            pad_button(control, action)
        }
    };
    match u8::try_from(part) {
        Ok(PAD_START) => action == CtrlAction::Attack,
        Ok(PAD_BACK) => action == CtrlAction::Defend,
        Ok(button @ 0..16) => {
            button_of(action) == button
                // One more to defend with, unless it is in use.
                || (button, action) == (RIGHT_SHOULDER, CtrlAction::Defend)
                    && ACTIONS.iter().all(|&action| button_of(action) != button)
        }
        _ => part == PAD_BUTTONS + at,
    }
}

impl InputState {
    /// The parts of the gamepads and of the screen that do `action` for a player.
    fn parts<'a>(
        &self,
        ctrl: &'a ControlConfig,
        player: usize,
        action: CtrlAction,
    ) -> impl Iterator<Item = usize> + 'a {
        let owners = self.devices.owners(ctrl);
        let units = (0..UNITS).filter(move |&unit| owners[unit] == Some(player));
        units.flat_map(move |unit| {
            let parts = 0..PARTS;
            let parts = parts.filter(move |&part| does(&ctrl.players[player], unit, part, action));
            parts.map(move |part| part_key(unit, part))
        })
    }

    /// All entries of the table that do `action` for a player.
    pub(crate) fn sources<'a>(
        &self,
        ctrl: &'a ControlConfig,
        player: usize,
        action: CtrlAction,
    ) -> impl Iterator<Item = usize> + 'a {
        let key = u8::try_from(ctrl.action_key(player, action)).ok();
        let key = key.filter(|_| self.devices.has_keyboard(ctrl, player));
        let by_host = (player < PLAYERS).then(|| action_key(player, action));
        let parts = self.parts(ctrl, player, action);
        key.map(usize::from).into_iter().chain(by_host).chain(parts)
    }

    /// Whether a player has just pressed `action` on a gamepad or on the screen. Unlike the keys of
    /// the keyboard this is never text. Start attacks and Back defends, which is to say that they
    /// choose something in a menu and leave it.
    pub(crate) fn is_pad_just_pressed(
        &self,
        ctrl: &ControlConfig,
        player: usize,
        action: CtrlAction,
    ) -> bool {
        let mut parts = self.parts(ctrl, player, action);
        parts.any(|key| self.is_entry_just_pressed(key))
    }

    pub(crate) fn is_any_pad_just_pressed(&self, ctrl: &ControlConfig, action: CtrlAction) -> bool {
        (0..PLAYERS).any(|player| self.is_pad_just_pressed(ctrl, player, action))
    }

    /// What is down on all devices but the keyboard, as the byte that online matches are played
    /// with. They have one fighter on this computer, so it does not matter which player somebody
    /// chose a gamepad for. That only says what its buttons do.
    fn online_bits(&self, ctrl: &ControlConfig) -> u8 {
        let owners = self.devices.owners(ctrl);
        let is_down = |action: CtrlAction| {
            let by_host = (0..PLAYERS).map(|player| action_key(player, action));
            let by_parts = (0..UNITS).flat_map(|unit| {
                let control = &ctrl.players[owners[unit].unwrap_or(0)];
                let parts = (0..PARTS).filter(move |&part| does(control, unit, part, action));
                parts.map(move |part| part_key(unit, part))
            });
            by_host.chain(by_parts).any(|key| self.is_entry_down(key))
        };
        let down = ACTIONS.into_iter().filter(|&action| is_down(action));
        down.fold(0, |bits, action| bits | (0x100 >> action as u32) as u8)
    }

    fn move_stick(&mut self, unit: usize, x: f32, y: f32, in_match: bool) {
        let tame = |value: f32| {
            if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        let stick = &mut self.devices.sticks[unit];
        (stick.x, stick.y) = (tame(x), tame(y));
        self.follow_stick(unit, in_match);
    }

    /// Presses and releases what the stick points to now.
    fn follow_stick(&mut self, unit: usize, in_match: bool) {
        let mut stick = self.devices.sticks[unit];
        let (before, was_fully) = (stick.sides, stick.fully);
        (stick.sides, stick.fully) = stick.look();
        let points_to = |side: usize| stick.sides & 1 << side != 0;
        let side = [LEFT, RIGHT].into_iter().find(|&side| points_to(side));

        if stick.steps > 0 && side.is_some_and(|side| side != stick.twice) {
            stick.steps = 0;
            self.release(part_key(unit, PAD_BUTTONS + stick.twice));
        }
        for at in 0..4 {
            let changed = before & 1 << at != stick.sides & 1 << at;
            if !changed || stick.steps > 0 && at == stick.twice {
                continue;
            }
            let key = part_key(unit, PAD_BUTTONS + at);
            if points_to(at) {
                self.press(key);
                if at >= LEFT {
                    stick.ticks = 0;
                }
            } else {
                self.release(key);
            }
        }
        if let Some(side) = side.filter(|_| in_match && stick.fully && stick.steps == 0) {
            let is_new = before & 1 << side == 0;
            if is_new || !was_fully {
                stick.twice = side;
                stick.steps = match stick.ticks {
                    _ if is_new => 3,
                    0..=FIRST_PRESS_TICKS => 2,
                    _ => 4,
                };
            }
        }
        self.devices.sticks[unit] = stick;
    }

    /// Call it before every tick of a match that takes the input of the players.
    pub(crate) fn step_sticks(&mut self) {
        for unit in 0..UNITS {
            // It may still point somewhere since before all keys were released.
            self.follow_stick(unit, true);
            let stick = &mut self.devices.sticks[unit];
            stick.ticks = stick.ticks.saturating_add(1);
            if stick.steps == 0 {
                continue;
            }
            let is_down = stick.steps % 2 == 1;
            stick.steps -= 1;
            let stays = stick.sides & 1 << stick.twice != 0;
            let is_last = stick.steps == 0;
            let key = part_key(unit, PAD_BUTTONS + stick.twice);
            self.put(key, is_down);
            if is_last && !stays {
                self.release_after_tick(key);
            }
        }
    }

    /// A menu would take the second press for another step, so there is none.
    pub(crate) fn stop_runs(&mut self) {
        for unit in 0..UNITS {
            let stick = &mut self.devices.sticks[unit];
            if std::mem::take(&mut stick.steps) > 0 {
                let stays = stick.sides & 1 << stick.twice != 0;
                let key = part_key(unit, PAD_BUTTONS + stick.twice);
                self.put(key, stays);
            }
        }
    }

    /// Forgets what the buttons and sticks have pressed, but not where the sticks are. Back and
    /// Start do something at once when they go down, so they have to go up first to do it again.
    pub(crate) fn reset_devices(&mut self) {
        for pressed in &mut self.devices.pressed {
            *pressed &= 1 << PAD_BACK | 1 << PAD_START;
        }
        for stick in &mut self.devices.sticks {
            let (x, y) = (stick.x, stick.y);
            *stick = Stick {
                x,
                y,
                ..Stick::default()
            };
        }
    }

    pub(crate) fn is_part_down(&self, unit: usize, button: u8) -> bool {
        self.is_entry_held(part_key(unit, usize::from(button)))
    }

    pub(crate) fn stick(&self, unit: usize) -> &Stick {
        &self.devices.sticks[unit]
    }
}

/// What the hosts tell about the other devices. Nothing of it has to make sense.
impl Lf2App {
    /// Whether the players are in a match and not in a menu.
    pub(crate) fn is_match(&self) -> bool {
        self.is_online() || matches!(self.router.scene, SceneId::Loading | SceneId::Battle)
    }

    /// A gamepad is there. `id` is how the host tells it from others. The first four get a player.
    pub fn connect_pad(&mut self, id: i32) {
        self.router.input.devices.place(id);
        self.request_redraw();
    }

    /// A gamepad is gone, and all that was down on it is up. The next one gets its place.
    pub fn disconnect_pad(&mut self, id: i32) {
        let Some(unit) = self.router.input.devices.find(id) else {
            return;
        };
        for button in [PAD_BACK, PAD_START] {
            self.press_button(unit, button, false);
        }
        let input = &mut self.router.input;
        input.devices.sticks[unit] = Stick::default();
        input.devices.pressed[unit] = 0;
        input.devices.pads[unit] = None;
        for part in 0..PARTS {
            input.put(part_key(unit, part), false);
        }
        self.request_redraw();
    }

    /// A button of a gamepad went down or up, see [`PAD_BUTTONS`]. Hosts may tell about it more than
    /// once.
    ///
    /// During a match Start pauses it like `F1`. Back is `Escape`, or ends a match that is paused
    /// like `F4`. This returns the key that they pressed, for hosts that do something about it
    /// themselves. In a menu both belong to the player.
    pub fn pad_button(&mut self, id: i32, button: u8, is_down: bool) -> Option<VirtualKey> {
        if usize::from(button) >= PAD_BUTTONS {
            return None;
        }
        let unit = self.router.input.devices.place(id)?;
        if is_down {
            self.router.input.devices.is_touching = false;
        }
        self.press_button(unit, button, is_down)
    }

    /// Where the left stick of a gamepad is. The middle is 0, and 1 is right or down.
    pub fn pad_stick(&mut self, id: i32, x: f32, y: f32) {
        let Some(unit) = self.router.input.devices.place(id) else {
            return;
        };
        self.push_stick(unit, x, y);
        if self.router.input.stick(unit).sides != 0 {
            self.router.input.devices.is_touching = false;
        }
    }

    /// Lets go of everything, because the player has to do with the host instead of the game now.
    pub fn let_go_of_everything(&mut self) {
        self.online_clear_input();
        self.rollback_clear_input();
        if !self.is_online() {
            self.release_devices();
        }
    }

    /// Lets go of all that is down on any device, also of a stick that stays where it is. It counts
    /// again when the host tells about it again. A finger has to touch the screen again.
    pub(crate) fn release_devices(&mut self) {
        self.release_fingers();
        let input = &mut self.router.input;
        input.reset();
        input.devices.sticks = Default::default();
        input.devices.pressed = Default::default();
        input.devices.pressing = Default::default();
    }

    pub(crate) fn push_stick(&mut self, unit: usize, x: f32, y: f32) {
        let in_match = self.is_match();
        self.router.input.move_stick(unit, x, y, in_match);
        if !in_match {
            self.request_redraw();
        }
    }

    pub(crate) fn press_button(
        &mut self,
        unit: usize,
        button: u8,
        is_down: bool,
    ) -> Option<VirtualKey> {
        let pressed = &mut self.router.input.devices.pressed[unit];
        let was_down = *pressed & 1 << button != 0;
        if is_down {
            *pressed |= 1 << button;
            if was_down {
                return None;
            }
        } else {
            *pressed &= !(1 << button);
        }
        let system = match button {
            PAD_BACK => Some(0),
            PAD_START => Some(1),
            _ => None,
        };
        if let Some(system) = system {
            let pressing = &mut self.router.input.devices.pressing[unit][system];
            if let Some(key) = pressing.take() {
                self.send_vk_up(key.as_u8());
            }
            if is_down && self.is_match() {
                let key = self.match_key(button)?;
                self.router.input.devices.pressing[unit][system] = Some(key);
                let was_touching = self.router.input.devices.is_touching;
                self.send_vk_down(key.as_u8());
                self.router.input.devices.is_touching = was_touching;
                return Some(key);
            }
        }
        let in_match = self.is_match();
        self.router.on_part(unit, button, is_down);
        if !in_match {
            self.request_redraw();
        }
        None
    }

    /// The key that Back or Start stands for during a match. One online does not pause.
    fn match_key(&self, button: u8) -> Option<VirtualKey> {
        if self.is_online() {
            return (button == PAD_BACK).then_some(VirtualKey::Escape);
        }
        Some(match button {
            PAD_START => VirtualKey::F1,
            _ if self.world.battle_paused => VirtualKey::F4,
            _ => VirtualKey::Escape,
        })
    }

    /// A player presses or releases an action (`1..=7`, see [`ACTIONS`]) on something that only the
    /// host knows. No key settings apply to it.
    pub fn player_action(&mut self, player: usize, action: usize, is_down: bool) {
        let Some(&action) = ACTIONS
            .get(action.wrapping_sub(1))
            .filter(|_| player < PLAYERS)
        else {
            return;
        };
        let (key, in_match) = (action_key(player, action), self.is_match());
        let input = &mut self.router.input;
        if is_down {
            input.press(key);
        } else {
            input.release(key);
        }
        if !in_match {
            self.request_redraw();
        }
    }

    /// What the player on this computer does in the next tick of an online match, apart from the keys
    /// of the keyboard. Those do not get into the table during one.
    pub(crate) fn take_device_bits(&mut self) -> u8 {
        let router = &mut self.router;
        router.input.step_sticks();
        let bits = router.input.online_bits(&router.control_cfg);
        router.input.end_tick();
        bits
    }

    /// The keys of the keyboard for an online match: those of player 1, also if they have chosen
    /// something else to play with.
    pub(crate) fn online_keys(&self) -> [i32; 11] {
        self.router.control_cfg.players[0].keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugged(pads: usize) -> InputState {
        let mut input = InputState::new();
        for id in 0..pads {
            input.devices.place(id as i32);
        }
        input
    }

    /// The direction keys that the next ticks of a match see, `>` and `<` for right and left. `push`
    /// moves the stick before each tick.
    fn ticks(count: usize, mut push: impl FnMut(&mut InputState, usize)) -> String {
        let (mut input, ctrl) = (plugged(1), ControlConfig::authentic_defaults());
        let seen = (0..count).map(|tick| {
            push(&mut input, tick);
            input.step_sticks();
            let bits = input.online_bits(&ctrl);
            input.end_tick();
            match bits & 0x30 {
                0x10 => '>',
                0x20 => '<',
                0 => '.',
                _ => '?',
            }
        });
        seen.collect()
    }

    fn push(input: &mut InputState, x: f32) {
        input.move_stick(0, x, 0.0, true);
    }

    #[test]
    fn a_stick_pushed_all_the_way_presses_its_direction_twice() {
        let at = |from: usize, x: f32| {
            move |input: &mut InputState, tick: usize| {
                if tick == from {
                    push(input, x);
                }
            }
        };
        assert_eq!(ticks(7, at(1, 1.0)), ".>.>>>>");
        assert_eq!(ticks(7, at(1, -1.0)), ".<.<<<<");
        // Part of the way is walking.
        assert_eq!(ticks(7, at(1, 0.6)), ".>>>>>>");

        // Most of the time it gets there by and by. The first press still counts for a while.
        let slowly = |full_at: usize| {
            move |input: &mut InputState, tick: usize| {
                let x = if tick < full_at { 0.5 } else { 1.0 };
                push(input, x);
            }
        };
        assert_eq!(ticks(7, slowly(2)), ">>.>>>>");
        assert_eq!(ticks(12, slowly(8)), ">>>>>>>>.>>>");
        assert_eq!(ticks(14, slowly(9)), ">>>>>>>>>.>.>>");

        // It does so once. Another run takes another push.
        assert_eq!(
            ticks(12, |input, tick| {
                push(input, if tick == 6 { 0.5 } else { 1.0 });
            }),
            ">.>>>>>.>>>>"
        );
    }

    #[test]
    fn a_flick_runs_and_turning_around_does_not_wait() {
        // Shorter than one tick.
        let flick = |input: &mut InputState, tick: usize| {
            if tick == 1 {
                push(input, 1.0);
                push(input, 0.0);
            }
        };
        assert_eq!(ticks(7, flick), ".>.>...");
        let turn = |input: &mut InputState, tick: usize| match tick {
            0 => push(input, 1.0),
            1 => push(input, -1.0),
            _ => {}
        };
        assert_eq!(ticks(6, turn), "><.<<<");
    }

    #[test]
    fn a_stick_between_two_directions_does_not_flicker() {
        let angle = |degrees: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            (0.8 * cos, -0.8 * sin)
        };
        let (mut input, ctrl) = (plugged(1), ControlConfig::authentic_defaults());
        let mut point = |degrees: f32| {
            let (x, y) = angle(degrees);
            input.move_stick(0, x, y, true);
            input.step_sticks();
            let bits = input.online_bits(&ctrl);
            input.end_tick();
            bits
        };
        assert_eq!(
            [0.0, 45.0, 90.0, 135.0].map(&mut point),
            [0x10, 0x90, 0x80, 0xa0]
        );
        assert_eq!(
            [180.0, 225.0, 270.0, 315.0].map(&mut point),
            [0x20, 0x60, 0x40, 0x50]
        );
        // On the border it stays what it was.
        assert_eq!([0.0, 22.0, 24.0, 22.0].map(&mut point), [0x10; 4]);
        assert_eq!([45.0, 24.0, 22.0, 24.0].map(&mut point), [0x90; 4]);
        // The same goes for how far it is pushed.
        let mut at = |x: f32| {
            input.move_stick(0, x, 0.0, true);
            input.step_sticks();
            let bits = input.online_bits(&ctrl);
            input.end_tick();
            bits
        };
        assert_eq!(
            [0.0, 0.25, 0.35, 0.25, 0.2].map(&mut at),
            [0, 0, 0x10, 0x10, 0]
        );
    }

    #[test]
    fn a_gamepad_that_nobody_chose_goes_to_the_first_player_without_one() {
        let mut ctrl = ControlConfig::authentic_defaults();
        let pads = |input: &InputState, ctrl: &ControlConfig| {
            [0, 1, 2, 3].map(|player| input.devices.pad_of(ctrl, player))
        };
        assert_eq!(pads(&plugged(0), &ctrl), [None; 4]);
        assert_eq!(pads(&plugged(2), &ctrl), [Some(0), Some(1), None, None]);
        assert_eq!(
            pads(&plugged(4), &ctrl),
            [Some(0), Some(1), Some(2), Some(3)]
        );
        // Player 1 plays with the keyboard alone if player 2 has chosen the gamepad.
        Device::Pad(0).give_to(&mut ctrl.players[1]);
        assert_eq!(pads(&plugged(1), &ctrl), [None, Some(0), None, None]);
        assert_eq!(pads(&plugged(2), &ctrl), [Some(1), Some(0), None, None]);
        assert!(plugged(1).devices.has_keyboard(&ctrl, 0));
        assert!(!plugged(1).devices.has_keyboard(&ctrl, 1));
        assert!(
            plugged(0).devices.has_keyboard(&ctrl, 1),
            "nothing else is there"
        );
        // Who has chosen one that is missing waits for it and does not get another one.
        Device::Pad(3).give_to(&mut ctrl.players[0]);
        assert_eq!(pads(&plugged(2), &ctrl), [None, Some(0), Some(1), None]);
    }

    #[test]
    fn the_buttons_of_a_player_survive_the_file() {
        let mut cfg = ControlConfig::authentic_defaults();
        assert_eq!(
            ACTIONS.map(|action| pad_button(&cfg.players[0], action)),
            DEFAULT_BUTTONS
        );
        set_pad_button(&mut cfg.players[0], CtrlAction::Attack, 7);
        set_pad_button(&mut cfg.players[0], CtrlAction::Up, 0);
        Device::Touch.give_to(&mut cfg.players[0]);
        Device::Pad(2).give_to(&mut cfg.players[1]);
        let text = cfg.to_control_txt();
        let mut read = ControlConfig::parse_saved(&text).unwrap();
        adopt_controls(&mut read);
        assert_eq!(read, cfg);
        let buttons = ACTIONS.map(|action| pad_button(&read.players[0], action));
        assert_eq!(buttons, [0, 13, 14, 15, 7, SOUTH, EAST]);
        assert_eq!(Device::of(&read.players[1]), Device::Pad(2));
    }

    #[test]
    fn a_file_of_the_original_or_of_nobody_is_brought_in_order() {
        let mut cfg = ControlConfig::authentic_defaults();
        let keys = cfg.clone();
        // One gamepad for two players, buttons among the keys, and what no version has written.
        cfg.players[0].keys = [1, 1012, 1013, 1014, 1015, 1003, 96, 107, 0, 0, 0];
        cfg.players[1].keys[0] = 1;
        cfg.players[2].keys[0] = 77;
        cfg.players[2].keys[BUTTONS_AT] = i32::MAX;
        cfg.players[3].keys[BUTTONS_AT] = HAS_BUTTONS | 0x998_8998;
        adopt_controls(&mut cfg);
        let devices = cfg.players.each_ref().map(Device::of);
        let keyboard = Device::Keyboard;
        assert_eq!(devices, [Device::Pad(0), keyboard, keyboard, keyboard]);
        assert_eq!(cfg.players[0].keys[1..8], keys.players[0].keys[1..8]);
        assert_eq!(pad_button(&cfg.players[0], CtrlAction::Attack), 3);
        for player in [2, 3] {
            let buttons = ACTIONS.map(|action| pad_button(&cfg.players[player], action));
            assert_eq!(buttons, DEFAULT_BUTTONS);
        }
    }

    #[test]
    fn the_right_shoulder_defends_until_it_does_something_else() {
        let mut player = PlayerControl::default();
        let shoulder = usize::from(RIGHT_SHOULDER);
        let done = |player: &PlayerControl| {
            let done = ACTIONS.into_iter();
            let done = done.filter(|&action| does(player, 0, shoulder, action));
            done.collect::<Vec<_>>()
        };
        assert_eq!(done(&player), [CtrlAction::Defend]);
        set_pad_button(&mut player, CtrlAction::Attack, RIGHT_SHOULDER);
        assert_eq!(done(&player), [CtrlAction::Attack]);
        // The buttons on the screen cannot be changed.
        assert!(does(&player, TOUCH, usize::from(WEST), CtrlAction::Attack));
        assert!(!does(&player, 0, usize::from(WEST), CtrlAction::Attack));
    }
}
