//! The menu that the button in the corner of the touch screen opens: what the function keys do on a
//! keyboard, and how the keys of the touch screen look.
//!
//! It has the blue of the game's own menus. The host does what it says, see [`PanelAct`].

use lf2_app::TouchSettings;

use crate::overlay::{Rgba, Shape};
use crate::overlay_text::{text_width, write, Pen, LINE_H};
use crate::touch_keys::Look;

/// What the player wants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelAct {
    /// Goes on with what was there before.
    Close,
    Pause,
    EndMatch,
    Leave,
    Settings(TouchSettings),
    Smooth(bool),
    Direct(bool),
}

/// What the menu is about while it is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelState {
    pub place: PanelPlace,
    pub settings: TouchSettings,
    /// Movement is drawn between the ticks.
    pub smooth: bool,
    pub direct: bool,
    /// The pictures of the edition have no Chinese words.
    pub is_english: bool,
}

/// Where the player is when it opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelPlace {
    Menu,
    Match,
    /// A match online, which goes on behind the menu.
    Online {
        can_leave: bool,
    },
}

/// A key for those who have them while the menu is open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelKey {
    Up,
    Down,
    Left,
    Right,
    Choose,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Line {
    Resume,
    Pause,
    EndMatch,
    Leave,
    Size,
    Opacity,
    Swap,
    Smooth,
    Direct,
}

/// The sizes of the keys in percent, and their names.
const SIZES: [(i32, &str, &str); 4] = [
    (80, "S", "小"),
    (100, "M", "中"),
    (125, "L", "大"),
    (150, "XL", "特大"),
];
/// Keys that one can hardly see are of no use.
const OPACITY: (i32, i32) = (20, 100);

impl PanelState {
    fn lines(&self) -> Vec<Line> {
        let first: &[Line] = match self.place {
            PanelPlace::Menu => &[Line::Resume],
            PanelPlace::Match => &[Line::Resume, Line::Pause, Line::EndMatch],
            PanelPlace::Online { can_leave: true } => &[Line::Resume, Line::Leave],
            PanelPlace::Online { can_leave: false } => &[Line::Resume],
        };
        let rest = [
            Line::Size,
            Line::Opacity,
            Line::Swap,
            Line::Smooth,
            Line::Direct,
        ];
        first.iter().copied().chain(rest).collect()
    }

    /// What a line is called, and what is at its other end.
    fn text(&self, line: Line) -> (String, String) {
        let switch = |on: bool| match (on, self.is_english) {
            (true, false) => "< On (開) >".to_string(),
            (false, false) => "< Off (關) >".to_string(),
            (true, true) => "< On >".to_string(),
            (false, true) => "< Off >".to_string(),
        };
        let (english, chinese, end) = match line {
            Line::Resume => ("Resume", "繼續", String::new()),
            Line::Pause => ("Pause", "暫停", "F1".into()),
            Line::EndMatch => ("End match", "結束對戰", "F4".into()),
            Line::Leave => ("Leave", "離開", String::new()),
            Line::Size => {
                let size = self.settings.size_percent;
                let known = SIZES.iter().find(|(percent, ..)| *percent == size);
                let name = match known {
                    Some((_, name, _)) if self.is_english => (*name).to_string(),
                    Some((_, name, chinese)) => format!("{name} ({chinese})"),
                    None => format!("{size}%"),
                };
                ("Button size", "按鍵大小", format!("< {name} >"))
            }
            Line::Opacity => {
                let value = format!("< {}% >", self.settings.opacity_percent);
                ("Button opacity", "按鍵透明度", value)
            }
            Line::Swap => ("Swap sides", "左右互換", switch(self.settings.is_swapped)),
            Line::Smooth => ("Smooth", "高刷補幀", switch(self.smooth)),
            // The ways of a room are there from the start.
            Line::Direct if matches!(self.place, PanelPlace::Online { .. }) => {
                ("Direct in the next room", "直連", switch(self.direct))
            }
            Line::Direct => ("Direct", "直連", switch(self.direct)),
        };
        let name = if self.is_english {
            english.to_string()
        } else {
            format!("{english} ({chinese})")
        };
        (name, end)
    }

    /// What a line does. `step` is 1, or -1 for the arrow to the left.
    fn act(&self, line: Line, step: i32) -> PanelAct {
        let settings = self.settings;
        match line {
            Line::Resume => PanelAct::Close,
            Line::Pause => PanelAct::Pause,
            Line::EndMatch => PanelAct::EndMatch,
            Line::Leave => PanelAct::Leave,
            Line::Size => {
                let mut sizes = SIZES.map(|(percent, ..)| percent);
                if step < 0 {
                    sizes.reverse();
                }
                let is_next = |size: &i32| (*size - settings.size_percent) * step > 0;
                let size = sizes.into_iter().find(is_next);
                PanelAct::Settings(TouchSettings {
                    size_percent: size.unwrap_or(settings.size_percent),
                    ..settings
                })
            }
            Line::Opacity => {
                let now = settings.opacity_percent;
                let next = match step {
                    1 => now / 10 * 10 + 10,
                    _ => (now - 1) / 10 * 10,
                };
                PanelAct::Settings(TouchSettings {
                    opacity_percent: next.clamp(OPACITY.0, OPACITY.1),
                    ..settings
                })
            }
            Line::Swap => PanelAct::Settings(TouchSettings {
                is_swapped: !settings.is_swapped,
                ..settings
            }),
            Line::Smooth => PanelAct::Smooth(!self.smooth),
            Line::Direct => PanelAct::Direct(!self.direct),
        }
    }
}

const WIDTH: f32 = 440.0;
const ROW: f32 = 34.0;
const TITLE: f32 = 32.0;
const PAD: f32 = 14.0;
const BORDER: f32 = 4.0;
const DOT: f32 = 1.5;
/// Between the name of a line and its value, in dots.
const GAP: i32 = 20;

/// Where everything is, in pixels of the window.
#[derive(Clone, Debug, PartialEq)]
struct Places {
    frame: [f32; 4],
    title_h: f32,
    row_h: f32,
    border: f32,
    pad: f32,
    dot: i32,
}

impl Places {
    /// `over` is the picture of the game, and `window` the part of the window that can be used.
    fn new(state: &PanelState, look: Look, over: [f32; 4], window: [f32; 4]) -> Self {
        let lines = state.lines();
        let texts = lines.iter().map(|&line| state.text(line));
        let widths = texts.map(|(name, end)| text_width(&name) + GAP + text_width(&end));
        let dots = widths.max().unwrap_or_default();
        let rows = lines.len() as f32;
        let needed = TITLE + rows * ROW + 2.0 * BORDER;
        let [left, top, w, h] = window;
        let scale = (look.scale)
            .min(0.98 * h / needed)
            .min(0.98 * w / (WIDTH + 2.0 * BORDER));
        let (border, pad) = ((BORDER * scale).round(), (PAD * scale).round());
        let room = w - 2.0 * (border + pad);
        let largest = (room / dots as f32) as i32;
        let dot = ((DOT * scale).round() as i32).min(largest).max(1);
        let inner = (WIDTH * scale).max((dots * dot) as f32 + 2.0 * pad).round();
        let (title_h, row_h) = ((TITLE * scale).round(), (ROW * scale).round());
        let (frame_w, frame_h) = (inner + 2.0 * border, title_h + rows * row_h + 2.0 * border);
        let middle = (over[0] + over[2] / 2.0, over[1] + over[3] / 2.0);
        let inside = |from: f32, len: f32, start: f32, room: f32| {
            from.min(start + room - len).max(start).round()
        };
        Self {
            frame: [
                inside(middle.0 - frame_w / 2.0, frame_w, left, w),
                inside(middle.1 - frame_h / 2.0, frame_h, top, h),
                frame_w,
                frame_h,
            ],
            title_h,
            row_h,
            border,
            pad,
            dot,
        }
    }

    fn row(&self, at: usize) -> [f32; 4] {
        let [x, y, w, _] = self.frame;
        [
            x + self.border,
            y + self.border + self.title_h + at as f32 * self.row_h,
            w - 2.0 * self.border,
            self.row_h,
        ]
    }

    /// Where the value of a line begins.
    fn end_x(&self, at: usize, end: &str) -> f32 {
        let [x, _, w, _] = self.row(at);
        x + w - self.pad - (text_width(end) * self.dot) as f32
    }
}

const BLUE: Rgba = [0x1f, 0x35, 0x91, 255];
const EDGE: Rgba = [0x8f, 0xa8, 0xff, 255];
const DARK_EDGE: Rgba = [0x0e, 0x1a, 0x4f, 255];
const CHOSEN: Rgba = [0x4a, 0x6f, 0xe0, 255];
const WHITE: Rgba = [255; 4];
const YELLOW: Rgba = [0xff, 0xe9, 0x8a, 255];

/// The menu while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    /// The line that is marked.
    chosen: usize,
    /// The finger that is down, and the line that it came down on, if it was one.
    finger: Option<(u64, Option<usize>)>,
}

/// Where the menu is drawn: the look of the keys, the picture of the game, the part of the window
/// that can be used and the key that opens the menu, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    pub look: Look,
    pub picture: [f32; 4],
    pub window: [f32; 4],
    pub menu_key: [f32; 4],
}

fn is_inside([x, y, w, h]: [f32; 4], (px, py): (f32, f32)) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

impl Panel {
    fn row_at(&self, state: &PanelState, canvas: Canvas, at: (f32, f32)) -> Option<usize> {
        let places = Places::new(state, canvas.look, canvas.picture, canvas.window);
        (0..state.lines().len()).find(|&row| is_inside(places.row(row), at))
    }

    /// A finger came down, or the button of a mouse.
    pub fn press(&mut self, state: &PanelState, canvas: Canvas, finger: u64, at: (f32, f32)) {
        if self.finger.is_none() {
            let row = self.row_at(state, canvas, at);
            self.chosen = row.unwrap_or(self.chosen);
            self.finger = Some((finger, row));
        }
    }

    /// A finger left the screen, which counts if it is still on the same line. The key that has opened
    /// the menu closes it again. Everywhere else beside the menu nothing happens.
    pub fn release(
        &mut self,
        state: &PanelState,
        canvas: Canvas,
        finger: u64,
        at: (f32, f32),
    ) -> Option<PanelAct> {
        let (_, from) = self.finger.take_if(|(id, _)| *id == finger)?;
        let places = Places::new(state, canvas.look, canvas.picture, canvas.window);
        let row = self.row_at(state, canvas, at);
        let Some(row) = row else {
            let is_key = is_inside(canvas.menu_key, at) && !is_inside(places.frame, at);
            return (from.is_none() && is_key).then_some(PanelAct::Close);
        };
        if from != Some(row) {
            return None;
        }
        let line = *state.lines().get(row)?;
        let (_, end) = state.text(line);
        // The arrows are small, so everything up to the middle between them is the left one.
        let x = places.end_x(row, &end);
        let half = (text_width(&end) * places.dot) as f32 / 2.0;
        let margin = (GAP / 2 * places.dot) as f32;
        let is_left = at.0 >= x - margin && at.0 < x + half;
        Some(state.act(line, if is_left { -1 } else { 1 }))
    }

    /// The system needed the finger for something else.
    pub fn cancel(&mut self, finger: u64) {
        self.finger.take_if(|(id, _)| *id == finger);
    }

    pub fn cancel_all(&mut self) {
        self.finger = None;
    }

    pub fn key(&mut self, state: &PanelState, key: PanelKey) -> Option<PanelAct> {
        let lines = state.lines();
        let chosen = self.chosen.min(lines.len() - 1);
        let line = lines[chosen];
        let has_arrows = state.text(line).1.starts_with('<');
        match key {
            PanelKey::Up => self.chosen = (chosen + lines.len() - 1) % lines.len(),
            PanelKey::Down => self.chosen = (chosen + 1) % lines.len(),
            PanelKey::Left if has_arrows => return Some(state.act(line, -1)),
            PanelKey::Right if has_arrows => return Some(state.act(line, 1)),
            PanelKey::Left | PanelKey::Right => {}
            PanelKey::Choose => return Some(state.act(line, 1)),
            PanelKey::Close => return Some(PanelAct::Close),
        }
        None
    }

    pub fn draw(&self, out: &mut Vec<Shape>, state: &PanelState, canvas: Canvas) {
        let places = Places::new(state, canvas.look, canvas.picture, canvas.window);
        let edge = (places.border / 2.0).max(1.0);
        let [x, y, w, h] = places.frame;
        out.push(Shape::block([x, y, w, h], DARK_EDGE));
        let inner = [x + edge, y + edge, w - 2.0 * edge, h - 2.0 * edge];
        out.push(Shape::block(inner, BLUE).line(edge, EDGE));

        let pen = |color| Pen {
            dot: places.dot,
            color,
        };
        let text_h = (LINE_H * places.dot) as f32;
        let title = if state.is_english {
            "Menu"
        } else {
            "Menu (選單)"
        };
        let title_x = x + (w - (text_width(title) * places.dot) as f32) / 2.0;
        let title_y = y + places.border + (places.title_h - text_h) / 2.0;
        let at = |x: f32, y: f32| (x.round() as i32, y.round() as i32);
        write(out, title, at(title_x, title_y), pen(WHITE));

        for (row, line) in state.lines().into_iter().enumerate() {
            let area = places.row(row);
            if row == self.chosen {
                out.push(Shape::block(area, CHOSEN));
            }
            let (name, end) = state.text(line);
            let text_y = area[1] + (area[3] - text_h) / 2.0;
            let name_at = at(area[0] + places.pad, text_y);
            write(out, &name, name_at, pen(WHITE));
            let end_at = at(places.end_x(row, &end), text_y);
            write(out, &end, end_at, pen(YELLOW));
        }
    }
}

/// Where a finger has to go for the line that is called `name` in English: its name, and the left
/// and the right end of its value.
#[cfg(test)]
pub(crate) fn targets(state: &PanelState, canvas: Canvas, name: &str) -> [(f32, f32); 3] {
    let lines = state.lines();
    let is_it = |line: &Line| state.text(*line).0.split(" (").next() == Some(name);
    let at = lines.iter().position(is_it).expect("a line of that name");
    let places = Places::new(state, canvas.look, canvas.picture, canvas.window);
    let [x, y, w, h] = places.row(at);
    let value = places.end_x(at, &state.text(lines[at]).1);
    let end = x + w - places.pad;
    [x + 5.0, value + 1.0, end - 1.0].map(|x| (x, y + h / 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: PanelState = PanelState {
        place: PanelPlace::Match,
        settings: TouchSettings {
            size_percent: 100,
            opacity_percent: 55,
            is_swapped: false,
        },
        smooth: true,
        direct: true,
        is_english: false,
    };

    fn canvas(w: f32, h: f32, scale: f32) -> Canvas {
        let look = Look {
            scale,
            origin: (0.0, 0.0),
            opacity: 1.0,
            shown: 1.0,
            is_english: false,
        };
        let window = [0.0, 0.0, w, h];
        Canvas {
            look,
            picture: window,
            window,
            menu_key: [10.0 * scale, 10.0 * scale, 70.0 * scale, 32.0 * scale],
        }
    }

    const PHONE: (f32, f32, f32) = (2745.0, 1236.0, 3.0);

    fn tap(state: &PanelState, at: (f32, f32)) -> Option<PanelAct> {
        let mut panel = Panel::default();
        panel.press(state, phone(), 7, at);
        panel.release(state, phone(), 7, at)
    }

    fn phone() -> Canvas {
        canvas(PHONE.0, PHONE.1, PHONE.2)
    }

    #[test]
    fn every_line_does_what_it_says() {
        let target = |name| targets(&STATE, phone(), name);
        assert_eq!(tap(&STATE, target("Resume")[0]), Some(PanelAct::Close));
        assert_eq!(tap(&STATE, target("Pause")[2]), Some(PanelAct::Pause));
        assert_eq!(
            tap(&STATE, target("End match")[0]),
            Some(PanelAct::EndMatch)
        );

        let settings = |change: fn(&mut TouchSettings)| {
            let mut settings = STATE.settings;
            change(&mut settings);
            Some(PanelAct::Settings(settings))
        };
        let [name, left, right] = target("Button size");
        assert_eq!(tap(&STATE, left), settings(|s| s.size_percent = 80));
        assert_eq!(tap(&STATE, right), settings(|s| s.size_percent = 125));
        assert_eq!(tap(&STATE, name), tap(&STATE, right));
        let [_, left, right] = target("Button opacity");
        assert_eq!(tap(&STATE, left), settings(|s| s.opacity_percent = 50));
        assert_eq!(tap(&STATE, right), settings(|s| s.opacity_percent = 60));
        for at in target("Swap sides") {
            assert_eq!(tap(&STATE, at), settings(|s| s.is_swapped = true));
        }
        for at in target("Smooth") {
            assert_eq!(tap(&STATE, at), Some(PanelAct::Smooth(false)));
        }
        assert_eq!(
            tap(&STATE, target("Direct")[1]),
            Some(PanelAct::Direct(false))
        );
    }

    #[test]
    fn sizes_and_opacities_end_somewhere() {
        let walk = |line: Line, step: i32, percent: fn(TouchSettings) -> i32, from: PanelState| {
            let (mut state, mut seen) = (from, Vec::new());
            for _ in 0..12 {
                let Some(PanelAct::Settings(next)) = Some(state.act(line, step)) else {
                    unreachable!("these are settings");
                };
                if next == state.settings {
                    break;
                }
                state.settings = next;
                seen.push(percent(next));
            }
            seen
        };
        let mut odd = STATE;
        odd.settings.size_percent = 110;
        assert_eq!(odd.text(Line::Size).1, "< 110% >");
        assert_eq!(walk(Line::Size, 1, |s| s.size_percent, odd), [125, 150]);
        assert_eq!(walk(Line::Size, -1, |s| s.size_percent, odd), [100, 80]);
        let opacity = |s: TouchSettings| s.opacity_percent;
        assert_eq!(
            walk(Line::Opacity, 1, opacity, STATE),
            [60, 70, 80, 90, 100]
        );
        assert_eq!(walk(Line::Opacity, -1, opacity, STATE), [50, 40, 30, 20]);
        odd.settings.opacity_percent = 15;
        assert_eq!(walk(Line::Opacity, -1, opacity, odd), [20]);
    }

    #[test]
    fn a_finger_that_leaves_the_line_or_is_beside_the_menu_does_nothing() {
        let canvas = phone();
        let (pause, end) = (
            targets(&STATE, canvas, "Pause")[0],
            targets(&STATE, canvas, "End match")[0],
        );
        let (corner, title) = ((3.0, 3.0), (pause.0, pause.1 - 60.0 * PHONE.2));
        let mut panel = Panel::default();
        let mut slide = |from, to| {
            panel.press(&STATE, canvas, 1, from);
            panel.release(&STATE, canvas, 1, to)
        };
        assert_eq!(slide(pause, end), None);
        assert_eq!(slide(pause, corner), None);
        assert_eq!(slide(corner, pause), None);
        assert_eq!(slide(title, title), None);
        assert_eq!(slide(corner, corner), None);
        let menu_key = (30.0 * PHONE.2, 20.0 * PHONE.2);
        assert_eq!(slide(menu_key, menu_key), Some(PanelAct::Close));
        assert_eq!(slide(pause, menu_key), None);

        // A second finger does not count, and neither does one that the system took.
        panel.press(&STATE, canvas, 1, pause);
        panel.press(&STATE, canvas, 2, end);
        assert_eq!(panel.release(&STATE, canvas, 2, end), None);
        panel.cancel(1);
        assert_eq!(panel.release(&STATE, canvas, 1, pause), None);
    }

    #[test]
    fn keys_go_through_all_lines() {
        let mut panel = Panel::default();
        for _ in 0..4 {
            assert_eq!(panel.key(&STATE, PanelKey::Down), None);
        }
        let opacity = |percent| {
            Some(PanelAct::Settings(TouchSettings {
                opacity_percent: percent,
                ..STATE.settings
            }))
        };
        assert_eq!(panel.key(&STATE, PanelKey::Left), opacity(50));
        assert_eq!(panel.key(&STATE, PanelKey::Right), opacity(60));
        for _ in 0..5 {
            panel.key(&STATE, PanelKey::Up);
        }
        assert_eq!(panel.chosen, STATE.lines().len() - 1);
        assert_eq!(
            panel.key(&STATE, PanelKey::Choose),
            Some(PanelAct::Direct(false))
        );
        // The line may be gone when the match is over.
        let menu = PanelState {
            place: PanelPlace::Menu,
            ..STATE
        };
        assert_eq!(
            panel.key(&menu, PanelKey::Choose),
            Some(PanelAct::Direct(false))
        );
        panel.key(&STATE, PanelKey::Down);
        assert_eq!(panel.key(&STATE, PanelKey::Left), None);
        assert_eq!(panel.key(&STATE, PanelKey::Choose), Some(PanelAct::Close));
        assert_eq!(panel.key(&STATE, PanelKey::Close), Some(PanelAct::Close));
    }

    #[test]
    fn online_there_is_no_pause() {
        let names = |place| -> Vec<String> {
            let state = PanelState { place, ..STATE };
            let lines = state.lines().into_iter();
            lines.map(|line| state.text(line).0).collect()
        };
        let online = names(PanelPlace::Online { can_leave: true });
        assert_eq!(online[..2], ["Resume (繼續)", "Leave (離開)"]);
        assert_eq!(online[6], "Direct in the next room (直連)");
        let duel = names(PanelPlace::Online { can_leave: false });
        assert_eq!(duel[..2], ["Resume (繼續)", "Button size (按鍵大小)"]);
        assert_eq!(names(PanelPlace::Match)[2], "End match (結束對戰)");
        assert_eq!(names(PanelPlace::Menu)[1], "Button size (按鍵大小)");
    }

    /// Phones, a small window on an old screen, a tablet, and a phone that is held upright.
    #[test]
    fn it_fits_into_every_window() {
        let windows = [
            PHONE,
            (1334.0, 750.0, 2.0),
            (1280.0, 640.0, 2.0),
            (794.0, 550.0, 1.0),
            (397.0, 275.0, 1.0),
            (794.0, 550.0, 2.0),
            (2732.0, 2048.0, 2.0),
            (1236.0, 2745.0, 3.0),
            (1920.0, 1080.0, 1.5),
        ];
        let places = [
            PanelPlace::Menu,
            PanelPlace::Match,
            PanelPlace::Online { can_leave: true },
        ];
        for (w, h, scale) in windows {
            for (place, is_english) in places.into_iter().flat_map(|p| [(p, false), (p, true)]) {
                let state = PanelState {
                    place,
                    is_english,
                    ..STATE
                };
                let mut shapes = Vec::new();
                Panel::default().draw(&mut shapes, &state, canvas(w, h, scale));
                let frame = shapes[0].rect();
                assert!(is_within(frame, [0.0, 0.0, w, h]), "{frame:?} in {w}x{h}");
                for shape in &shapes {
                    let rect = shape.rect();
                    assert!(is_within(rect, frame), "{rect:?} in {frame:?}, {w}x{h}");
                }
            }
        }
    }

    fn is_within([x, y, w, h]: [f32; 4], [left, top, width, height]: [f32; 4]) -> bool {
        x >= left && y >= top && x + w <= left + width && y + h <= top + height
    }

    #[test]
    fn the_english_menu_has_nothing_else() {
        for place in [
            PanelPlace::Match,
            PanelPlace::Menu,
            PanelPlace::Online { can_leave: true },
        ] {
            let state = PanelState {
                place,
                is_english: true,
                ..STATE
            };
            for line in state.lines() {
                let (name, end) = state.text(line);
                assert!((name + &end).is_ascii());
            }
        }
    }
}
