//! The keys on a touch screen: where they are, and what fingers do to them. Every host draws them in
//! its own way, but all of them ask here.
//!
//! Lengths are in the unit that the host chooses for both the screen and the fingers. It should be
//! about as long as a pixel was on old screens: a CSS pixel, or a "dp" on Android.

use crate::devices::{PAD_BACK, PAD_START, PUSHED_FULLY, TOUCH};
use crate::engine::Lf2App;
use crate::scenes::char_select::CharSelectPhase;
use crate::scenes::net_lobby::NetLobbyState;
use crate::scenes::SceneId;
use lf2_core::constants::VirtualKey;
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
use lf2_gameplay::tournament::TournamentState;
use std::fmt::Write;

/// Fingers that touch at the same time. More than these do nothing.
pub const MAX_FINGERS: usize = 10;

/// What the player can change about the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchSettings {
    pub size_percent: i32,
    pub opacity_percent: i32,
    /// The stick is on the right, and the three keys are on the left.
    pub is_swapped: bool,
}

impl Default for TouchSettings {
    fn default() -> Self {
        Self {
            size_percent: 100,
            opacity_percent: 55,
            is_swapped: false,
        }
    }
}

impl TouchSettings {
    /// The nearest settings that one can play with.
    fn tamed(self) -> Self {
        Self {
            size_percent: self.size_percent.clamp(60, 160),
            opacity_percent: self.opacity_percent.clamp(15, 100),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Circle {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

impl Circle {
    fn distance(&self, x: f32, y: f32) -> f32 {
        (x - self.x).hypot(y - self.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    /// Whether a point is inside, or not further away than `margin`.
    fn is_near(&self, x: f32, y: f32, margin: f32) -> bool {
        let within = |at: f32, from: f32, len: f32| at >= from - margin && at < from + len + margin;
        within(x, self.x, self.w) && within(y, self.y, self.h)
    }
}

/// Where everything is on a screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchLayout {
    /// The picture of the game, as large as it can be.
    pub picture: Area,
    /// The whole stick.
    pub stick: Circle,
    /// A finger that is further from the middle of the stick than this makes the fighter run.
    pub run_from: f32,
    /// How large the part is that follows the finger.
    pub knob: f32,
    /// Attack, jump and defend, from left to right.
    pub keys: [Circle; 3],
    pub menu: Area,
    pub pause: Area,
    /// In place of the stick while there is a menu.
    pub back: Area,
}

/// What is to be seen of the keys at the moment, in the places of [`TouchLayout`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchView {
    /// The stick and the three keys are there. Otherwise this is a menu.
    pub in_match: bool,
    /// Where the knob is, seen from the middle of the stick.
    pub knob: (f32, f32),
    /// The stick is far enough out for running.
    pub runs: bool,
    /// Attack, jump and defend.
    pub keys_down: [bool; 3],
    pub has_pause: bool,
    pub has_back: bool,
    /// The fighters in this menu change when a finger slides over it, and the player has not done
    /// that yet.
    pub explains_sliding: bool,
}

// The sizes on a screen that is 412 high, like that of most phones. A larger one has larger keys, but
// not without limit, because hands are not larger.
const KEY: f32 = 56.0;
const KEY_GAP: f32 = 6.0;
const KEY_MARGIN: f32 = 10.0;
const STICK: f32 = 60.0;
const STICK_MARGIN: f32 = 8.0;
/// From the lower edge to the middle of the stick and of the keys.
const RAISED: f32 = 140.0;
const BUTTON: (f32, f32) = (72.0, 34.0);
/// What the stick and the three keys take up next to the picture. The first key may cover a little of
/// it.
const BESIDE: (f32, f32) = (STICK * 2.0 + 2.0 * STICK_MARGIN, 184.0);

impl TouchLayout {
    pub fn new(width: f32, height: f32, settings: TouchSettings) -> Self {
        let tame = |length: f32| {
            if length.is_finite() {
                length.clamp(1.0, 1e5)
            } else {
                1.0
            }
        };
        let (width, height) = (tame(width), tame(height));
        let settings = settings.tamed();

        let size = (width.min(height) / 412.0).clamp(0.7, 1.35);
        let size = size * settings.size_percent as f32 / 100.0;
        // Everything has to fit, next to each other and below the two buttons in the corners.
        let row = 2.0 * (STICK_MARGIN + STICK) + 3.0 * KEY + 2.0 * KEY_GAP + KEY_MARGIN;
        let column = RAISED + STICK + 2.0 * KEY_MARGIN + BUTTON.1;
        let u = size.min(width / row).min(height / column);

        let scale = (width / WINDOW_WIDTH as f32).min(height / WINDOW_HEIGHT as f32);
        let (w, h) = (WINDOW_WIDTH as f32 * scale, WINDOW_HEIGHT as f32 * scale);
        let (beside, below) = (width - w, height - h);
        let (left, right) = (BESIDE.0 * u, BESIDE.1 * u);
        let x = if beside > left + right {
            (beside / 2.0).clamp(left, beside - right)
        } else {
            beside * left / (left + right)
        };
        // On an upright screen everything else is below the picture, and the two buttons above it.
        let y = (below - (RAISED + STICK) * u).clamp(0.0, (2.0 * KEY_MARGIN + BUTTON.1) * u);

        let middle = height - RAISED * u;
        let stick = (STICK_MARGIN + STICK) * u;
        let step = (KEY + KEY_GAP) * u;
        let first = (KEY_MARGIN + KEY / 2.0) * u;
        let (x, stick, first) = if settings.is_swapped {
            (beside - x, width - stick, first)
        } else {
            (x, stick, width - first - 2.0 * step)
        };
        let button = |x: f32, y: f32| Area {
            x,
            y,
            w: BUTTON.0 * u,
            h: BUTTON.1 * u,
        };
        let margin = KEY_MARGIN * u;
        Self {
            picture: Area { x, y, w, h },
            stick: Circle {
                x: stick,
                y: middle,
                r: STICK * u,
            },
            run_from: 0.72 * STICK * u,
            knob: 0.42 * STICK * u,
            keys: [0.0, 1.0, 2.0].map(|at| Circle {
                x: first + at * step,
                y: middle,
                r: KEY / 2.0 * u,
            }),
            menu: button(margin, margin),
            pause: button(width - margin - BUTTON.0 * u, margin),
            back: button(margin, height - margin - BUTTON.1 * u),
        }
    }

    /// The key under a finger. It does not have to be hit exactly.
    fn key_at(&self, x: f32, y: f32) -> Option<usize> {
        let distance = |key: &Circle| key.distance(x, y) / key.r;
        let keys = self.keys.iter().map(distance).enumerate();
        let nearest = keys.min_by(|a, b| a.1.total_cmp(&b.1));
        nearest
            .filter(|&(_, away)| away <= 1.35)
            .map(|(key, _)| key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    /// The system has taken the finger away for something else.
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Menu,
    Pause,
    Back,
}

/// What a finger does until it leaves the screen. That is decided where it comes down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    /// Where it is, seen from the middle of the stick.
    Stick(f32, f32),
    /// It may slide from one key to the next, or beside them.
    Key(Option<usize>),
    /// It counts if it leaves the screen there.
    Button(Button),
    /// Points to something in a menu, which counts when it leaves the screen. Seen from here it has
    /// not moved.
    Mouse(f32, f32),
    /// Slides over a menu. From here on it has not moved far enough for another step.
    Swipe(f32, f32),
    Nothing,
}

/// The touch screen of a player.
#[derive(Clone, Debug, Default)]
pub struct TouchScreen {
    settings: TouchSettings,
    size: (f32, f32),
    layout: TouchLayout,
    fingers: Vec<(i64, Role)>,
    /// The player knows that sliding does something in a menu.
    has_slid: bool,
}

impl TouchScreen {
    fn arrange(&mut self) {
        self.layout = TouchLayout::new(self.size.0, self.size.1, self.settings);
    }

    fn button_area(&self, button: Button) -> Area {
        match button {
            Button::Menu => self.layout.menu,
            Button::Pause => self.layout.pause,
            Button::Back => self.layout.back,
        }
    }

    fn is_on_button(&self, button: Button, x: f32, y: f32) -> bool {
        let margin = self.layout.keys[0].r / 4.0;
        self.button_area(button).is_near(x, y, margin)
    }

    /// `other` is the button that is there beside the one for the menu.
    fn role(&self, x: f32, y: f32, in_match: bool, other: Option<Button>) -> Role {
        let mut buttons = [Some(Button::Menu), other].into_iter().flatten();
        if let Some(button) = buttons.find(|&button| self.is_on_button(button, x, y)) {
            return Role::Button(button);
        }
        let layout = &self.layout;
        if !in_match {
            let inside = layout.picture.is_near(x, y, 0.0);
            let is_mouse = |role| matches!(role, Role::Mouse(..) | Role::Swipe(..));
            let is_free = !self.fingers.iter().any(|&(_, role)| is_mouse(role));
            return if inside && is_free {
                Role::Mouse(x, y)
            } else {
                Role::Nothing
            };
        }
        if let Some(key) = layout.key_at(x, y) {
            return Role::Key(Some(key));
        }
        let is_free = !(self.fingers.iter()).any(|(_, role)| matches!(role, Role::Stick(..)));
        if is_free && layout.stick.distance(x, y) <= 1.5 * layout.stick.r {
            return Role::Stick(x - layout.stick.x, y - layout.stick.y);
        }
        Role::Nothing
    }

    /// The direction in which a finger has slid far enough for a step: a button of the cross.
    fn step(&self, dx: f32, dy: f32) -> Option<u8> {
        let far = self.layout.keys[0].r;
        match (dx.abs() >= dy.abs(), dx, dy) {
            (true, dx, _) if dx <= -far => Some(14),
            (true, dx, _) if dx >= far => Some(15),
            (false, _, dy) if dy <= -far => Some(12),
            (false, _, dy) if dy >= far => Some(13),
            _ => None,
        }
    }

    fn is_key_down(&self, key: usize) -> bool {
        (self.fingers.iter()).any(|&(_, role)| role == Role::Key(Some(key)))
    }

    /// Where the finger on the stick is, seen from its middle.
    fn push(&self) -> (f32, f32) {
        let mut pushes = self.fingers.iter().filter_map(|&(_, role)| match role {
            Role::Stick(x, y) => Some((x, y)),
            _ => None,
        });
        pushes.next().unwrap_or_default()
    }

    /// Where the knob is, which stays on the stick.
    fn knob(&self) -> (f32, f32) {
        let (x, y) = self.push();
        let too_far = (x.hypot(y) / self.layout.stick.r).max(1.0);
        (x / too_far, y / too_far)
    }
}

impl Lf2App {
    pub fn touch_settings(&self) -> TouchSettings {
        self.touch.settings
    }

    pub fn set_touch_settings(&mut self, settings: TouchSettings) {
        self.touch.settings = settings.tamed();
        self.touch.arrange();
    }

    /// How large the screen is, or the part of it that nothing else covers. Fingers and the picture
    /// are where [`Self::touch_layout`] says from then on. A finger that is down when the size
    /// changes does nothing more until it touches the screen again.
    pub fn set_touch_size(&mut self, width: f32, height: f32) {
        if self.touch.size != (width, height) {
            self.touch.size = (width, height);
            self.touch.arrange();
            if !self.touch.fingers.is_empty() {
                self.release_fingers();
            }
        }
    }

    pub fn touch_layout(&self) -> &TouchLayout {
        &self.touch.layout
    }

    /// Whether the keys should be on the screen: somebody has touched it, and used nothing else
    /// since.
    pub fn shows_touch_keys(&self) -> bool {
        self.router.input.devices.is_touching
    }

    /// The button that is there beside the one for the menu. A match of a room does not pause, and
    /// nothing comes before the title. A room has a line for leaving it, next to others which the
    /// button must not cover.
    fn other_button(&self) -> Option<Button> {
        if self.is_match() {
            return (!self.is_online()).then_some(Button::Pause);
        }
        let TouchLayout { back, picture, .. } = self.touch.layout;
        let in_room = self.router.net_lobby.state == NetLobbyState::Room;
        let covers = back.x + back.w > picture.x && back.y < picture.y + picture.h;
        let is_there = match self.router.scene {
            // The text about the game covers it.
            SceneId::Title => self.router.title.about_open,
            SceneId::NetLobby => !(in_room && covers),
            _ => true,
        };
        is_there.then_some(Button::Back)
    }

    /// Something happens to a finger. Returns whether the player asks for the menu of the host.
    ///
    /// During a match there are the stick and the keys. In a menu of the game a finger is the mouse,
    /// and there is a button to go back. Sliding is like pressing a direction, for what cannot be
    /// pointed to: the next fighter, for example.
    pub fn touch(&mut self, finger: i64, phase: TouchPhase, x: f32, y: f32) -> bool {
        if !(x.is_finite() && y.is_finite()) {
            return false;
        }
        self.router.input.devices.touch();
        let (in_match, other) = (self.is_match(), self.other_button());
        let known = self.touch.fingers.iter().position(|&(id, _)| id == finger);
        let mut asks_for_menu = false;
        match (phase, known) {
            (TouchPhase::Down, None) if self.touch.fingers.len() < MAX_FINGERS => {
                let role = self.touch.role(x, y, in_match, other);
                self.touch.fingers.push((finger, role));
                if let Role::Mouse(..) = role {
                    self.point_at(x, y, 0);
                }
            }
            (TouchPhase::Down | TouchPhase::Move, Some(at)) => {
                let layout = &self.touch.layout;
                let role = match self.touch.fingers[at].1 {
                    Role::Stick(..) => Role::Stick(x - layout.stick.x, y - layout.stick.y),
                    Role::Key(_) => Role::Key(layout.key_at(x, y)),
                    role @ (Role::Mouse(from_x, from_y) | Role::Swipe(from_x, from_y)) => {
                        let only_sideways =
                            matches!(role, Role::Swipe(..)) && self.has_close_lines();
                        let dy = if only_sideways { 0.0 } else { y - from_y };
                        let step = self.touch.step(x - from_x, dy);
                        let Some(button) = step.filter(|&button| self.means_step(button)) else {
                            if matches!(role, Role::Mouse(..)) && self.has_close_lines() {
                                self.point_at(x, y, 0);
                            }
                            return false;
                        };
                        self.router.input.mouse_leaves();
                        self.tap(button);
                        self.touch.has_slid = true;
                        Role::Swipe(x, y)
                    }
                    role => role,
                };
                self.touch.fingers[at].1 = role;
            }
            (TouchPhase::Up | TouchPhase::Cancel, Some(at)) => {
                let is_exact = self.has_close_lines();
                match self.touch.fingers.swap_remove(at).1 {
                    Role::Mouse(from_x, from_y) => {
                        let (x, y) = if is_exact { (x, y) } else { (from_x, from_y) };
                        if phase == TouchPhase::Up {
                            self.point_at(x, y, 1);
                            self.point_at(x, y, 0);
                        }
                        // There is no pointer over the page when nobody touches it.
                        self.router.input.mouse_leaves();
                    }
                    // The button may be gone by now.
                    Role::Button(button)
                        if phase == TouchPhase::Up
                            && (button == Button::Menu || other == Some(button))
                            && self.touch.is_on_button(button, x, y) =>
                    {
                        match button {
                            Button::Menu => asks_for_menu = true,
                            Button::Pause => self.tap(PAD_START),
                            Button::Back => self.tap(PAD_BACK),
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        self.follow_fingers();
        asks_for_menu
    }

    /// Presses and releases a key of the keyboard for a player who touches something that stands for
    /// it. The keys on the screen stay.
    pub fn tap_key(&mut self, key: VirtualKey) {
        let is_touching = self.router.input.devices.is_touching;
        self.send_vk_down(key.as_u8());
        self.send_vk_up(key.as_u8());
        self.router.input.devices.is_touching = is_touching;
    }

    /// Lets go of everything, because the screen is not for the game any more.
    pub fn release_fingers(&mut self) {
        let fingers = std::mem::take(&mut self.touch.fingers);
        let is_mouse = |role: &Role| matches!(role, Role::Mouse(..) | Role::Swipe(..));
        if fingers.iter().any(|(_, role)| is_mouse(role)) {
            self.router.input.mouse_leaves();
        }
        self.router.input.on_mouse_left(false);
        self.follow_fingers();
        self.router.input.stop_runs();
    }

    fn tap(&mut self, button: u8) {
        for is_down in [true, false] {
            self.press_button(TOUCH, button, is_down);
        }
    }

    /// Passes on what the fingers do to the keys and to the stick.
    fn follow_fingers(&mut self) {
        // The places of attack, jump and defend on a gamepad.
        for (key, button) in crate::devices::TOUCH_BUTTONS.into_iter().enumerate() {
            let is_down = self.touch.is_key_down(key);
            if is_down != self.router.input.is_part_down(TOUCH, button) {
                self.press_button(TOUCH, button, is_down);
            }
        }
        let (x, y) = self.touch.push();
        let scale = PUSHED_FULLY.0 / self.touch.layout.run_from;
        let (x, y) = (x * scale, y * scale);
        // A stick is a square with an edge of 1, and a finger can be anywhere.
        let too_far = x.hypot(y).max(1.0);
        self.push_stick(TOUCH, x / too_far, y / too_far);
    }

    fn point_at(&mut self, x: f32, y: f32, buttons: u32) {
        let picture = self.touch.layout.picture;
        let scale = WINDOW_WIDTH as f32 / picture.w;
        let at = |at: f32, from: f32, end: i32| (((at - from) * scale) as i32).clamp(0, end - 1);
        self.set_mouse(
            at(x, picture.x, WINDOW_WIDTH),
            at(y, picture.y, WINDOW_HEIGHT),
            buttons,
        );
    }

    /// Whether the lines of this menu are so close to each other that a finger may come down on the
    /// wrong one. It can move to the right one then before it leaves the screen.
    fn has_close_lines(&self) -> bool {
        let lobby = &self.router.net_lobby;
        self.router.scene == SceneId::NetLobby
            && (lobby.state == NetLobbyState::Room || lobby.takes_text())
    }

    /// Whether sliding in the direction of this button does something else than finding a line.
    fn means_step(&self, button: u8) -> bool {
        let in_room = self.router.net_lobby.state == NetLobbyState::Room;
        !self.has_close_lines() || (in_room && matches!(button, 14 | 15))
    }

    /// Whether this menu has fighters to choose, which can only be pointed to one after the other.
    fn slides_fighters(&self) -> bool {
        match self.router.scene {
            SceneId::CharSelect => matches!(
                self.router.char_select.phase,
                CharSelectPhase::Players | CharSelectPhase::Computers
            ),
            SceneId::Tournament => self.world.tournament_mgr.state == TournamentState::Select,
            _ => false,
        }
    }

    /// What to draw in the places of [`Self::touch_layout`].
    pub fn touch_view(&self) -> TouchView {
        let (touch, in_match, other) = (&self.touch, self.is_match(), self.other_button());
        TouchView {
            in_match,
            knob: touch.knob(),
            runs: self.router.input.stick(TOUCH).is_pushed_fully(),
            keys_down: [0, 1, 2].map(|key| touch.is_key_down(key)),
            has_pause: other == Some(Button::Pause),
            has_back: other == Some(Button::Back),
            explains_sliding: !touch.has_slid && self.slides_fighters(),
        }
    }

    /// All that a page needs to draw the keys, for a screen of this size. `pause` and `back` are
    /// `null` while they are not there.
    pub fn touch_json(&mut self, width: f32, height: f32) -> String {
        self.set_touch_size(width, height);
        let (layout, view) = (&self.touch.layout, self.touch_view());
        let area =
            |area: Area| format!("[{:.1},{:.1},{:.1},{:.1}]", area.x, area.y, area.w, area.h);
        let (dx, dy) = view.knob;
        let mut out = format!(
            "{{\"shown\":{},\"inMatch\":{},\"opacity\":{:.2},\"picture\":{},\"stick\":{{\"x\":{:.1},\
             \"y\":{:.1},\"r\":{:.1},\"run\":{:.1},\"knobR\":{:.1},\"dx\":{:.1},\"dy\":{:.1},\
             \"running\":{}}},\"keys\":[",
            self.shows_touch_keys(),
            view.in_match,
            self.touch.settings.opacity_percent as f32 / 100.0,
            area(layout.picture),
            layout.stick.x,
            layout.stick.y,
            layout.stick.r,
            layout.run_from,
            layout.knob,
            dx,
            dy,
            view.runs,
        );
        for (at, name) in ["attack", "jump", "defend"].into_iter().enumerate() {
            let Circle { x, y, r } = layout.keys[at];
            let comma = if at > 0 { "," } else { "" };
            let _ = write!(
                out,
                "{comma}{{\"action\":\"{name}\",\"x\":{x:.1},\"y\":{y:.1},\"r\":{r:.1},\"down\":{}}}",
                view.keys_down[at],
            );
        }
        let if_there = |is_there, place| match is_there {
            true => area(place),
            false => "null".to_string(),
        };
        let menu = area(layout.menu);
        let pause = if_there(view.has_pause, layout.pause);
        let back = if_there(view.has_back, layout.back);
        let _ = write!(
            out,
            "],\"menu\":{menu},\"pause\":{pause},\"back\":{back},\"explainsSliding\":{}}}",
            view.explains_sliding
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Phones of 20:9 and 16:9, a tablet of 4:3, and phones that are held upright.
    const SCREENS: [(f32, f32); 9] = [
        (915.0, 412.0),
        (800.0, 360.0),
        (667.0, 375.0),
        (1280.0, 720.0),
        (1024.0, 768.0),
        (1366.0, 1024.0),
        (412.0, 915.0),
        (320.0, 568.0),
        (240.0, 320.0),
    ];

    fn sizes() -> impl Iterator<Item = (f32, f32, TouchSettings)> {
        SCREENS.into_iter().flat_map(|(width, height)| {
            [60, 100, 160].into_iter().flat_map(move |size_percent| {
                [false, true].map(|is_swapped| {
                    let settings = TouchSettings {
                        size_percent,
                        is_swapped,
                        ..TouchSettings::default()
                    };
                    (width, height, settings)
                })
            })
        })
    }

    /// The square around a circle.
    fn around(circle: Circle) -> Area {
        Area {
            x: circle.x - circle.r,
            y: circle.y - circle.r,
            w: 2.0 * circle.r,
            h: 2.0 * circle.r,
        }
    }

    fn meet(a: Area, b: Area) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    #[test]
    fn a_phone_looks_like_the_draft() {
        let layout = TouchLayout::new(915.0, 412.0, TouchSettings::default());
        let near = |a: f32, b: f32| (a - b).abs() < 0.6;
        assert!(near(layout.picture.x, 136.0), "{layout:?}");
        assert!(near(layout.picture.y, 0.0) && near(layout.picture.h, 412.0));
        let [attack, jump, defend] = layout.keys;
        assert!(near(attack.r, 28.0));
        assert!(near(jump.x - attack.x, 62.0) && near(defend.x - jump.x, 62.0));
        assert!(near(915.0 - defend.x - defend.r, 10.0));
        assert!(near(attack.y, jump.y) && near(jump.y, defend.y));
        // The stick is beside the picture as a whole.
        assert!(layout.stick.x + layout.stick.r <= layout.picture.x);
    }

    #[test]
    fn everything_is_on_the_screen_and_nothing_covers_something_else() {
        for (width, height, settings) in sizes() {
            let layout = TouchLayout::new(width, height, settings);
            let what = format!("{width}x{height} {settings:?}: {layout:?}");
            let picture = layout.picture;
            let inside = |area: Area| {
                let end = (area.x + area.w, area.y + area.h);
                area.x >= -0.01
                    && area.y >= -0.01
                    && end.0 <= width + 0.01
                    && end.1 <= height + 0.01
            };
            assert!(inside(picture), "{what}");
            let ratio = picture.w / picture.h * WINDOW_HEIGHT as f32 / WINDOW_WIDTH as f32;
            assert!((ratio - 1.0).abs() < 1e-3, "{what}");
            let fills = (width - picture.w).min(height - picture.h);
            assert!(fills.abs() < 0.01, "as large as it can be: {what}");

            let keys = layout.keys.map(around);
            let in_match = [
                around(layout.stick),
                keys[0],
                keys[1],
                keys[2],
                layout.menu,
                layout.pause,
            ];
            for (at, &area) in in_match.iter().enumerate() {
                assert!(inside(area), "{at} {what}");
                let others = in_match[..at].iter();
                assert_eq!(
                    others.filter(|&&other| meet(area, other)).count(),
                    0,
                    "{at} {what}"
                );
            }
            assert!(
                inside(layout.back) && !meet(layout.back, layout.menu),
                "{what}"
            );
            assert!(layout.keys[0].x < layout.keys[1].x && layout.keys[1].x < layout.keys[2].x);
            assert_eq!(
                layout.stick.x < layout.keys[0].x,
                !settings.is_swapped,
                "{what}"
            );
            assert!(layout.knob < layout.run_from && layout.run_from < layout.stick.r);
        }
    }

    #[test]
    fn nothing_covers_the_picture_where_there_is_room() {
        for (width, height) in [(412.0, 915.0), (320.0, 568.0), (1000.0, 412.0)] {
            for is_swapped in [false, true] {
                let settings = TouchSettings {
                    is_swapped,
                    ..TouchSettings::default()
                };
                let layout = TouchLayout::new(width, height, settings);
                let [a, j, d] = layout.keys.map(around);
                for area in [around(layout.stick), a, j, d] {
                    assert!(!meet(area, layout.picture), "{width}x{height}: {layout:?}");
                }
            }
        }
    }

    #[test]
    fn sizes_that_make_no_sense_still_give_a_layout() {
        let settings = TouchSettings {
            size_percent: i32::MAX,
            opacity_percent: i32::MIN,
            is_swapped: false,
        };
        for (width, height) in [
            (0.0, 0.0),
            (-5.0, 300.0),
            (f32::NAN, f32::INFINITY),
            (1e30, 1.0),
        ] {
            let layout = TouchLayout::new(width, height, settings);
            let text = format!("{layout:?}");
            assert!(!text.contains("NaN") && !text.contains("inf"), "{text}");
        }
        assert_eq!(settings.tamed().size_percent, 160);
        assert_eq!(settings.tamed().opacity_percent, 15);
    }

    #[test]
    fn a_finger_hits_the_nearest_key() {
        let layout = TouchLayout::new(915.0, 412.0, TouchSettings::default());
        for (at, key) in layout.keys.iter().enumerate() {
            assert_eq!(layout.key_at(key.x, key.y), Some(at));
            assert_eq!(layout.key_at(key.x, key.y + 1.3 * key.r), Some(at));
            assert_eq!(layout.key_at(key.x, key.y + 1.4 * key.r), None);
        }
        let [attack, jump, _] = layout.keys;
        let between = f32::midpoint(attack.x, jump.x);
        assert_eq!(layout.key_at(between - 1.0, attack.y), Some(0));
        assert_eq!(layout.key_at(between + 1.0, attack.y), Some(1));
    }
}
