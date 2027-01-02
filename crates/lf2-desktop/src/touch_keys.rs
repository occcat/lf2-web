//! How the keys of the touch screen look. Where they are, and which of them are down, comes from
//! `lf2_app::touch`.

use lf2_app::touch::{Area, Circle};
use lf2_app::{TouchLayout, TouchView};

use crate::overlay::{Drawing, Rgba, Shape};
use crate::overlay_text::{text_width, write, Pen, LINE_H};

/// From the unit of a layout to the pixels of a window, and how it is drawn there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The pixels of a unit.
    pub scale: f32,
    /// The pixel where the layout begins.
    pub origin: (f32, f32),
    /// 1 lets nothing through of what is behind it that the design does not.
    pub opacity: f32,
    /// How much there is to see of everything, while it comes or goes.
    pub shown: f32,
    /// The pictures of the edition have no Chinese words.
    pub is_english: bool,
}

impl Look {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.origin.0 + x * self.scale,
            self.origin.1 + y * self.scale,
        )
    }

    pub fn rect(&self, area: Area) -> [f32; 4] {
        let (x, y) = self.at(area.x, area.y);
        // The edges are on whole pixels, which makes straight lines sharp.
        let [x, y] = [x, y].map(f32::round);
        [
            x,
            y,
            (area.w * self.scale).round(),
            (area.h * self.scale).round(),
        ]
    }

    /// The size of a dot of a text that is as large as `units` for each of its dots.
    pub fn dot(&self, units: f32) -> i32 {
        ((units * self.scale).round() as i32).max(1)
    }

    fn line_width(&self, units: f32) -> f32 {
        (units * self.scale).round().max(1.0)
    }
}

const fn white(percent: u32) -> Rgba {
    [255, 255, 255, (percent * 255 / 100) as u8]
}

const TEXT: Rgba = [0xd7, 0xdb, 0xe6, 255];
const DASHES: u32 = 40;

/// Draws the keys that [`TouchView`] says are there.
pub fn draw_keys(out: &mut Vec<Shape>, layout: &TouchLayout, view: &TouchView, look: Look) {
    let from = out.len();
    // How large everything is, compared to a screen that is 412 high.
    let u = layout.keys[0].r / 28.0;
    if view.in_match {
        draw_stick(out, layout, view, look, u);
        let keys = [
            (Drawing::A, 0.9, "攻"),
            (Drawing::J, 0.62, "跳"),
            (Drawing::D, 0.8, "防"),
        ];
        for (at, key) in keys.into_iter().enumerate() {
            let is_down = view.keys_down[at];
            draw_key(out, layout.keys[at], key, at == 0, is_down, look);
        }
    }

    let (x, y, w, h) = draw_button(out, layout.menu, look, u);
    let bar = (2.5 * u * look.scale).round().max(1.0);
    for line in [-1.0, 0.0, 1.0] {
        let wide = (20.0 * u * look.scale).round();
        let top = (y + h / 2.0 + line * 6.0 * u * look.scale - bar / 2.0).round();
        let left = (x + (w - wide) / 2.0).round();
        out.push(Shape::block([left, top, wide, bar], white(90)));
    }
    if view.has_pause {
        let (x, y, w, h) = draw_button(out, layout.pause, look, u);
        let (bar, tall) = (4.0 * u * look.scale, 16.0 * u * look.scale);
        for side in [-5.0, 5.0] {
            let left = (x + w / 2.0 + side * u * look.scale - bar / 2.0).round();
            let top = (y + (h - tall) / 2.0).round();
            out.push(Shape::block(
                [left, top, bar.round().max(1.0), tall.round()],
                white(90),
            ));
        }
    }
    if view.has_back {
        draw_back(out, layout.back, look, u);
    }
    for shape in &mut out[from..] {
        *shape = shape.faded(look.opacity * look.shown);
    }
    if view.explains_sliding {
        let from = out.len();
        explain_sliding(out, layout, look, u);
        for shape in &mut out[from..] {
            *shape = shape.faded(look.shown);
        }
    }
}

/// Makes what is behind a key darker, because the picture can be as bright as the key. One cannot
/// see it beside the picture.
fn shade(key: Shape, line: f32) -> Shape {
    let [x, y, w, h] = key.rect();
    let larger = [x - line, y - line, w + 2.0 * line, h + 2.0 * line];
    Shape::block(larger, [0, 0, 0, 100])
}

fn draw_stick(out: &mut Vec<Shape>, layout: &TouchLayout, view: &TouchView, look: Look, u: f32) {
    let stick = layout.stick;
    let middle = look.at(stick.x, stick.y);
    let r = |units: f32| units * look.scale;
    let line = look.line_width(2.0 * u);
    // Out here the fighter runs.
    let outer = Shape::disc(middle, r(stick.r), white(if view.runs { 10 } else { 0 }));
    let ring = white(if view.runs { 80 } else { 40 });
    out.push(outer.line(line, ring).dashed(DASHES));
    let inner = Shape::disc(middle, r(layout.run_from), white(10));
    out.push(shade(inner, line).round(f32::MAX));
    out.push(inner.line(line, white(55)));
    let knob = look.at(stick.x + view.knob.0, stick.y + view.knob.1);
    out.push(Shape::disc(knob, r(layout.knob), white(75)));

    let text = if look.is_english {
        "Further out = run"
    } else {
        "推到外圈 = 跑 Run"
    };
    let pen = Pen {
        dot: look.dot(u),
        color: TEXT,
    };
    let y = middle.1 + r(stick.r + 8.0 * u);
    let behind = Pen {
        color: [0, 0, 0, 160],
        ..pen
    };
    let dot = pen.dot as f32;
    write_in_middle(out, text, (middle.0 + dot, y + dot), behind);
    write_in_middle(out, text, (middle.0, y), pen);
}

fn draw_key(
    out: &mut Vec<Shape>,
    key: Circle,
    (letter, width, word): (Drawing, f32, &str),
    is_first: bool,
    is_down: bool,
    look: Look,
) {
    let (x, y) = look.at(key.x, key.y);
    let r = key.r * look.scale;
    let (fill, line) = match (is_down, is_first) {
        (true, _) => (60, 100),
        (false, true) => (20, 70),
        (false, false) => (14, 55),
    };
    let u = key.r / 28.0;
    let circle = Shape::disc((x, y), r, white(fill));
    let edge = look.line_width(2.0 * u);
    out.push(shade(circle, edge).round(f32::MAX));
    out.push(circle.line(edge, white(line)));
    let (high, thick) = (0.6 * r, 0.12 * r);
    let wide = high * width;
    // With a word below it, both are in the middle together.
    let up = if look.is_english { 0.0 } else { 0.26 * r };
    let rect = [x - wide / 2.0, y - up - high / 2.0, wide, high];
    out.push(Shape::drawing(letter, rect, thick, white(100)));
    if !look.is_english {
        let pen = Pen {
            dot: look.dot(u),
            color: white(100),
        };
        let middle = y + 0.46 * r;
        let top = middle - (LINE_H * pen.dot) as f32 / 2.0;
        write_in_middle(out, word, (x, top), pen);
    }
}

/// Draws the frame of a button and returns where it is.
fn draw_button(out: &mut Vec<Shape>, area: Area, look: Look, u: f32) -> (f32, f32, f32, f32) {
    let rect = look.rect(area);
    let (round, width) = (10.0 * u * look.scale, look.line_width(2.0 * u));
    let frame = Shape::block(rect, white(14)).round(round);
    out.push(shade(frame, width).round(round + width));
    out.push(frame.line(width, white(55)));
    (rect[0], rect[1], rect[2], rect[3])
}

fn draw_back(out: &mut Vec<Shape>, area: Area, look: Look, u: f32) {
    let (x, y, w, h) = draw_button(out, area, look, u);
    let word = if look.is_english { "Back" } else { "返回" };
    let pen = Pen {
        dot: look.dot(1.1 * u),
        color: white(100),
    };
    let arrow = (11.0 * u * look.scale, 11.0 * u * look.scale);
    let gap = 6.0 * u * look.scale;
    let all = arrow.0 + gap + (text_width(word) * pen.dot) as f32;
    let left = x + (w - all) / 2.0;
    let rect = [left, y + (h - arrow.1) / 2.0, arrow.0, arrow.1];
    out.push(Shape::drawing(
        Drawing::Arrow,
        rect,
        2.2 * u * look.scale,
        white(100),
    ));
    let top = y + (h - (LINE_H * pen.dot) as f32) / 2.0;
    let text_x = left + arrow.0 + gap;
    write(out, word, (text_x.round() as i32, top.round() as i32), pen);
}

/// Nobody finds out alone that sliding changes the fighter.
fn explain_sliding(out: &mut Vec<Shape>, layout: &TouchLayout, look: Look, u: f32) {
    let lines = if look.is_english {
        ["< Swipe >", "next fighter"]
    } else {
        ["< Swipe (滑動) >", "next fighter (換人)"]
    };
    let pen = Pen {
        dot: look.dot(u),
        color: [255, 232, 154, 255],
    };
    let text_w = lines.map(text_width).into_iter().max().unwrap_or_default();
    let line_h = ((LINE_H + 4) * pen.dot) as f32;
    let pad = 8.0 * u * look.scale;
    let (w, h) = (
        (text_w * pen.dot) as f32 + 2.0 * pad,
        2.0 * line_h + 2.0 * pad - (4 * pen.dot) as f32,
    );
    // Beside the picture at the end that has more room, or else on it.
    let picture = look.rect(layout.picture);
    let pause = look.rect(layout.pause);
    let margin = pause[0] - look.origin.0 + pause[2] + 10.0 * u * look.scale;
    let right = margin + look.origin.0 - (picture[0] + picture[2]);
    let left = picture[0] - look.origin.0;
    let back = look.rect(layout.back);
    let bottom = back[1] + back[3];
    let middle = if right >= w {
        picture[0] + picture[2] + right / 2.0
    } else if left >= w {
        // Above the button to go back.
        look.origin.0 + left / 2.0
    } else {
        picture[0] + picture[2] / 2.0
    };
    let bottom = if right < w && left >= w {
        back[1] - pad
    } else {
        bottom
    };
    let rect = [
        (middle - w / 2.0).round(),
        (bottom - h).round(),
        w.round(),
        h.round(),
    ];
    let frame = Shape::block(rect, [0, 0, 0, 165]).round(10.0 * u * look.scale);
    out.push(frame.line(look.line_width(u), white(40)));
    for (at, line) in lines.into_iter().enumerate() {
        let y = rect[1] + pad + at as f32 * line_h;
        write_in_middle(out, line, (middle, y), pen);
    }
}

/// `x` is the middle of the text and `y` its upper edge.
fn write_in_middle(out: &mut Vec<Shape>, text: &str, (x, y): (f32, f32), pen: Pen) {
    let left = x - (text_width(text) * pen.dot) as f32 / 2.0;
    write(out, text, (left.round() as i32, y.round() as i32), pen);
}
