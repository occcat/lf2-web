//! Writes on the [overlay](crate::overlay) with the dots of the game's own font.
//!
//! The Chinese characters are SimSun at 12 pixels without smoothing, as Windows draws it, like those
//! of the game's menus. Those that the menus have are not repeated here.

use lf2_app::chinese_glyph;
use lf2_render::glyph_8x10;

use crate::overlay::{Rgba, Shape};

/// The width of a space, in dots.
const SPACE_W: i32 = 4;
/// The width of a Chinese character, and the height of a line.
pub const LINE_H: i32 = 12;
/// Letters begin further down than Chinese characters do.
const LETTER_DOWN: i32 = 2;

/// Twelve lines of twelve dots, the leftmost one in the highest of the bits.
#[rustfmt::skip]
const GLYPHS: [(char, [u16; 12]); 34] = [
    ('攻', [0x020, 0x020, 0xfa0, 0x23e, 0x244, 0x2a4, 0x224, 0x228, 0x390, 0xc28, 0x044, 0x082]),
    ('跳', [0xf28, 0x928, 0x9aa, 0xf6c, 0x228, 0x228, 0xb6c, 0xaaa, 0xa28, 0xb2a, 0xc4a, 0x086]),
    ('防', [0x020, 0xf10, 0x9fe, 0x920, 0xa20, 0xa3e, 0x922, 0x922, 0x922, 0xe42, 0x842, 0x88c]),
    ('推', [0x228, 0x224, 0x27e, 0xf48, 0x2c8, 0x27e, 0x348, 0xe48, 0x27e, 0x248, 0x248, 0x67e]),
    ('到', [0x002, 0xfe2, 0x20a, 0x44a, 0xfea, 0x12a, 0x10a, 0xfea, 0x10a, 0x102, 0x1e2, 0xe06]),
    ('外', [0x210, 0x210, 0x210, 0x390, 0x498, 0x494, 0xa92, 0x112, 0x110, 0x210, 0x410, 0x810]),
    ('圈', [0xffe, 0x952, 0xbfa, 0x882, 0xffe, 0x912, 0xbfa, 0xd16, 0x96a, 0x8fa, 0x802, 0xffe]),
    ('跑', [0x020, 0xf20, 0x97e, 0x982, 0xf7a, 0x24a, 0x24a, 0xb7a, 0xa46, 0xa40, 0xb42, 0xc3e]),
    ('返', [0x40e, 0x2f0, 0x080, 0x0fe, 0xe82, 0x2a2, 0x294, 0x288, 0x294, 0x322, 0x500, 0x8fe]),
    ('滑', [0x9fc, 0x504, 0x1e4, 0x124, 0xbfe, 0x602, 0x1fc, 0x104, 0x1fc, 0x504, 0x9fc, 0x10c]),
    ('動', [0x0c8, 0x708, 0x11e, 0xfea, 0x54a, 0x7ca, 0x54a, 0x7ca, 0x10a, 0x7ca, 0x112, 0xfe6]),
    ('換', [0x440, 0x478, 0xe88, 0x5fe, 0x4aa, 0x4c6, 0x692, 0xc10, 0x4fe, 0x410, 0x428, 0xcc6]),
    ('人', [0x040, 0x040, 0x040, 0x040, 0x040, 0x0a0, 0x0a0, 0x110, 0x110, 0x208, 0x404, 0x802]),
    ('選', [0x9dc, 0x554, 0x1dc, 0x112, 0xcce, 0x488, 0x5fc, 0x488, 0x7fe, 0x488, 0x504, 0xbfe]),
    ('單', [0x7bc, 0x4a4, 0x7bc, 0x000, 0x7fc, 0x444, 0x7fc, 0x444, 0x7fc, 0x040, 0xffe, 0x040]),
    ('繼', [0x4a4, 0x4ca, 0x8a4, 0xaca, 0xcfe, 0x4a4, 0xaca, 0xea4, 0x0ca, 0xaee, 0xa80, 0x8fe]),
    ('續', [0x410, 0x4fe, 0x810, 0xafe, 0xcaa, 0x4fe, 0xa44, 0xe7c, 0x044, 0xa7c, 0xa28, 0x844]),
    ('暫', [0x104, 0xff8, 0x550, 0x7de, 0x554, 0xfd4, 0x124, 0x7fc, 0x404, 0x7fc, 0x404, 0x7fc]),
    ('停', [0x110, 0x1fe, 0x200, 0x27c, 0x644, 0xa7c, 0x200, 0x2fe, 0x282, 0x27c, 0x210, 0x230]),
    ('結', [0x210, 0x210, 0x4fe, 0x910, 0xe10, 0x47c, 0x900, 0xf7c, 0x044, 0x544, 0xafc, 0x844]),
    ('束', [0x040, 0xffe, 0x040, 0x7fc, 0x444, 0x444, 0x7fc, 0x0e0, 0x150, 0x248, 0xc46, 0x040]),
    ('對', [0x284, 0xaa4, 0x6c4, 0x29e, 0xfe4, 0x444, 0x294, 0x7cc, 0x104, 0x7c4, 0x104, 0xfec]),
    ('戰', [0xee8, 0xaaa, 0xee8, 0x00e, 0xff8, 0x92a, 0xfea, 0x92c, 0xfec, 0x10a, 0xff6, 0x122]),
    ('離', [0x214, 0xf90, 0x53e, 0xaa8, 0xde8, 0xfbe, 0x228, 0xfa8, 0xabe, 0xba8, 0x8a8, 0x9be]),
    ('按', [0x210, 0x208, 0x27e, 0xf42, 0x210, 0x210, 0x37e, 0xe24, 0x224, 0x218, 0x224, 0x6c2]),
    ('中', [0x040, 0x040, 0x040, 0x7fc, 0x444, 0x444, 0x444, 0x7fc, 0x444, 0x040, 0x040, 0x040]),
    ('特', [0x210, 0x210, 0xa7c, 0xf10, 0xafe, 0x208, 0x37e, 0xe08, 0x248, 0x228, 0x208, 0x238]),
    ('透', [0x804, 0x4f8, 0x020, 0x1fe, 0xca8, 0x524, 0x4f8, 0x448, 0x45c, 0x484, 0x518, 0xbfe]),
    ('明', [0xfbe, 0x8a2, 0x8a2, 0x8be, 0xfa2, 0x8a2, 0x8be, 0x8a2, 0xfa2, 0x822, 0x042, 0x08e]),
    ('左', [0x080, 0x080, 0xffe, 0x080, 0x100, 0x100, 0x1fc, 0x220, 0x220, 0x420, 0x820, 0x3fe]),
    ('右', [0x040, 0x040, 0xffe, 0x080, 0x080, 0x100, 0x1fc, 0x304, 0x504, 0x904, 0x1fc, 0x104]),
    ('互', [0x000, 0xffe, 0x200, 0x200, 0x3f8, 0x208, 0x408, 0x408, 0x7f0, 0x010, 0x010, 0xffe]),
    ('高', [0x040, 0xffe, 0x000, 0x3f8, 0x208, 0x3f8, 0x000, 0xffe, 0x802, 0x9f2, 0x912, 0x9f6]),
    ('刷', [0x7e2, 0x422, 0x42a, 0x7ea, 0x48a, 0x48a, 0x7ea, 0x6aa, 0xaaa, 0x2a2, 0x2e2, 0x086]),
];

/// The `f` of the game's font, which could be a `t`, with its hook.
const LETTER_F: [u8; 10] = [0x60, 0x40, 0xe0, 0x40, 0x40, 0x40, 0x40, 0x40, 0, 0];

/// The lines of `c` with their dots in the highest of the 16 bits, the width, and how far down they
/// begin.
fn dots(c: char) -> ([u16; 12], i32, i32) {
    let mut lines = [0; 12];
    if let Some((_, known)) = GLYPHS.iter().find(|(known, _)| *known == c) {
        for (line, dots) in lines.iter_mut().zip(known) {
            *line = dots << 4;
        }
        return (lines, LINE_H, 0);
    }
    if let Some(known) = chinese_glyph(c) {
        for (line, dots) in lines.iter_mut().zip(known) {
            let bits = (0..16).zip(dots.bytes()).filter(|&(_, dot)| dot == b'#');
            *line = bits.map(|(at, _)| 0x8000 >> at).sum();
        }
        return (lines, LINE_H, 0);
    }
    let letter = match c {
        ' ' => return (lines, SPACE_W, 0),
        'f' => &LETTER_F,
        _ => glyph_8x10(u8::try_from(c).unwrap_or(b'?')),
    };
    for (line, dots) in lines.iter_mut().zip(letter) {
        *line = u16::from(*dots) << 8;
    }
    // Most letters begin one dot from the left. Another one is free behind each.
    let all = lines.iter().fold(0, |all, line| all | line);
    (lines, 17 - all.trailing_zeros() as i32, LETTER_DOWN)
}

/// How many dots wide [`write()`] makes `text`.
pub fn text_width(text: &str) -> i32 {
    text.chars().map(|c| dots(c).1).sum()
}

/// How a text looks.
#[derive(Clone, Copy, Debug)]
pub struct Pen {
    /// The size of a dot in pixels of the window. A whole number keeps the dots alike.
    pub dot: i32,
    pub color: Rgba,
}

/// Writes one line of text with its upper left corner at `(x, y)`, in pixels of the window.
pub fn write(out: &mut Vec<Shape>, text: &str, (mut x, y): (i32, i32), pen: Pen) {
    let px = |dots: i32| (dots * pen.dot) as f32;
    for c in text.chars() {
        let (lines, width, down) = dots(c);
        for (row, mut line) in (0..).zip(lines) {
            let mut from = 0;
            while line != 0 {
                let gap = line.leading_zeros();
                let len = (line << gap).leading_ones();
                from += gap as i32;
                let rect = [
                    x as f32 + px(from),
                    y as f32 + px(row + down),
                    px(len as i32),
                    px(1),
                ];
                out.push(Shape::block(rect, pen.color));
                from += len as i32;
                line = line.checked_shl(gap + len).unwrap_or(0);
            }
        }
        x += width * pen.dot;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEN: Pen = Pen {
        dot: 1,
        color: [255; 4],
    };

    /// What `text` looks like, line by line.
    fn picture(text: &str, pen: Pen) -> Vec<String> {
        let mut shapes = Vec::new();
        write(&mut shapes, text, (0, 0), pen);
        let (w, h) = (text_width(text) as usize, LINE_H as usize);
        let mut lines = vec![vec!['.'; w]; h];
        for shape in shapes {
            let [x, y, len, height] = shape.rect().map(|v| v as usize);
            assert_eq!(height, 1);
            for dot in &mut lines[y][x..x + len] {
                assert_eq!(std::mem::replace(dot, '#'), '.', "no dot is drawn twice");
            }
        }
        lines
            .into_iter()
            .map(|line| line.iter().collect())
            .collect()
    }

    #[test]
    fn letters_and_characters_stand_on_one_line() {
        let expected = [
            ".............#.....",
            ".............#.....",
            "...#...#####.#.....",
            "..##.....#...#####.",
            "..#.#....#..#...#..",
            ".#..#....#.#.#..#..",
            ".####....#...#..#..",
            ".#...#...#...#.#...",
            ".#...#...###..#....",
            "#....#.##....#.#...",
            "............#...#..",
            "...........#.....#.",
        ];
        assert_eq!(picture("A攻", PEN), expected);
        assert_eq!(text_width("A攻"), 7 + 12);
    }

    /// Unlike in the text that the game writes.
    #[test]
    fn narrow_letters_take_less_room() {
        let expected = [
            ".##..#..#..",
            ".#......#..",
            "###..#.###.",
            ".#...#..#..",
            ".#...#..#..",
            ".#...#..#..",
            ".#...#..#..",
            ".#...#..##.",
        ];
        assert_eq!(picture("fit", PEN)[2..10], expected);
        assert_eq!(text_width("i i"), 3 + SPACE_W + 3);
    }

    #[test]
    fn a_character_that_the_menus_have_is_theirs() {
        assert!(chinese_glyph('鍵').is_some());
        let twice = GLYPHS.iter().find(|(c, _)| chinese_glyph(*c).is_some());
        assert_eq!(twice.map(|(c, _)| c), None);
        let menu: Vec<&str> = chinese_glyph('鍵').unwrap().to_vec();
        assert_eq!(picture("鍵", PEN), menu);
    }

    #[test]
    fn dots_grow_by_whole_pixels() {
        let mut shapes = Vec::new();
        write(&mut shapes, "-", (10, 20), Pen { dot: 3, ..PEN });
        let bar = [10.0, 20.0 + 3.0 * 6.0, 6.0, 3.0];
        assert_eq!(shapes.iter().map(Shape::rect).collect::<Vec<_>>(), [bar]);
    }

    #[test]
    fn what_has_no_dots_is_a_question_mark() {
        assert_eq!(picture("\u{1f600}", PEN), picture("?", PEN));
        assert_eq!(picture(" ", PEN).concat().find('#'), None);
    }
}
