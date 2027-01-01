//! Text about online rooms that has Chinese words in it.
//!
//! The page of the character selection names its lines in both languages, like `Player (玩家):`. The
//! font of the game has no Chinese characters, so the few that a room needs are kept here as dots.
//! They are SimSun at 12 pixels without smoothing, as Windows draws it: the page has MingLiU of
//! about that size, which was not at hand. Like the page they are written in the traditional way.
//! The sheets of NTSD are in English only, and so is a room there.

use lf2_render::Lf2Renderer;

use crate::option_label::draw_label;

/// The width of a letter of the game's font.
const LETTER_W: i32 = 8;
/// The width of a Chinese character, and its height.
const GLYPH_W: i32 = 12;

type Glyph = [&'static str; 12];

/// Every Chinese character that is used.
const GLYPHS: [(char, Glyph); 12] = [
    (
        '同',
        [
            "............",
            ".##########.",
            ".#........#.",
            ".#.######.#.",
            ".#........#.",
            ".#.######.#.",
            ".#.#....#.#.",
            ".#.#....#.#.",
            ".#.######.#.",
            ".#........#.",
            ".#........#.",
            ".#......###.",
        ],
    ),
    (
        '步',
        [
            ".....#......",
            "..#..#......",
            "..#..#####..",
            "..#..#......",
            "..#..#......",
            "###########.",
            "............",
            "...#.#...#..",
            "..#..#..#...",
            ".#...###....",
            "....##......",
            ".###........",
        ],
    ),
    (
        '方',
        [
            "....#.......",
            ".....#......",
            "###########.",
            "...#........",
            "...#........",
            "...#######..",
            "...#.....#..",
            "...#.....#..",
            "..#......#..",
            "..#......#..",
            ".#.......#..",
            "#.....###...",
        ],
    ),
    (
        '式',
        [
            ".......#.#..",
            ".......#..#.",
            ".......#....",
            "###########.",
            ".......#....",
            ".......#....",
            ".#####.#....",
            "...#...#....",
            "...#....#...",
            "...#....#.#.",
            "...####..##.",
            "###.......#.",
        ],
    ),
    (
        '回',
        [
            "............",
            ".##########.",
            ".#........#.",
            ".#........#.",
            ".#..####..#.",
            ".#..#..#..#.",
            ".#..#..#..#.",
            ".#..####..#.",
            ".#........#.",
            ".#........#.",
            ".##########.",
            ".#........#.",
        ],
    ),
    (
        '滾',
        [
            ".......#....",
            "#..########.",
            ".#..#....#..",
            "...#......#.",
            "....######..",
            "#...#....#..",
            ".#..######..",
            "......#...#.",
            ".....#.#.#..",
            ".#..##..#...",
            "#..#.##..#..",
            ".....#....#.",
        ],
    ),
    (
        '鎖',
        [
            ".#..#..#..#.",
            "#.#..#.#.#..",
            ".......#....",
            "###.#######.",
            ".#..#.....#.",
            ".#..#######.",
            "###.#.....#.",
            ".#..#######.",
            ".##.#.....#.",
            "##..#######.",
            ".##..#...#..",
            "##..#.....#.",
        ],
    ),
    (
        '限',
        [
            "####.#####..",
            "#..#.#...#..",
            "#..#.#...#..",
            "#.#..#####..",
            "#.#..#...#..",
            "#..#.#...#..",
            "#..#.#####..",
            "#..#.#.#..#.",
            "#..#.#.#.#..",
            "###..#..#...",
            "#....##..#..",
            "#....#....#.",
        ],
    ),
    (
        '聯',
        [
            "......#..#..",
            "####.#..#...",
            "#.#.#.#.#.#.",
            "#.#..#...#..",
            "###.#.#.#.#.",
            "#.#.###.###.",
            "###.........",
            "#.#.#.#.#.#.",
            "#.###.#.#.#.",
            "###.###.###.",
            "..#...#.#...",
            "..#..#..#...",
        ],
    ),
    (
        '機',
        [
            ".#..#..#.#..",
            ".#..#..#.#..",
            ".#.#.#.##.#.",
            "###.#..#.#..",
            ".#.#.#.##.#.",
            ".#.###.####.",
            "###.#..#.#..",
            "##.########.",
            ".#..#..#.#..",
            ".#..##..#.#.",
            ".#..#..#.##.",
            ".#.#..#...#.",
        ],
    ),
    (
        '房',
        [
            "......#.....",
            ".##########.",
            ".#........#.",
            ".##########.",
            ".#...#......",
            ".#....#.....",
            ".##########.",
            ".#..#.......",
            ".#..######..",
            ".#..#....#..",
            ".#.#.....#..",
            "#.#....##...",
        ],
    ),
    (
        '間',
        [
            "####...####.",
            "#..#...#..#.",
            "####...####.",
            "#..#...#..#.",
            "####...####.",
            "#.........#.",
            "#..#####..#.",
            "#..#...#..#.",
            "#..#####..#.",
            "#..#...#..#.",
            "#..#####..#.",
            "#........##.",
        ],
    ),
];

fn glyph(c: char) -> Option<&'static Glyph> {
    let known = GLYPHS.iter().find(|(known, _)| *known == c);
    known.map(|(_, dots)| dots)
}

/// How wide [`draw_room_text`] makes `text`.
pub(crate) fn room_text_width(text: &str) -> i32 {
    let width = |c| glyph(c).map_or(LETTER_W, |_| GLYPH_W);
    text.chars().map(width).sum()
}

/// Draws `text` like the other lines of a room, with its letters at `(x, y)`.
pub(crate) fn draw_room_text(
    renderer: &mut Lf2Renderer,
    text: &str,
    mut x: i32,
    y: i32,
    [r, g, b]: [u8; 3],
) {
    let mut rest = text;
    while !rest.is_empty() {
        // A run of letters is one command, as elsewhere.
        let end = rest.find(|c| glyph(c).is_some()).unwrap_or(rest.len());
        let (letters, others) = rest.split_at(end);
        renderer.draw_text(letters, x, y, r, g, b, 1, false);
        x += room_text_width(letters);
        let mut others = others.chars();
        if let Some(dots) = others.next().and_then(glyph) {
            // The letters are 8 dots high. The characters stand out on both sides, as on the page.
            draw_label(renderer, dots, x, y - 2, (r, g, b));
            x += GLYPH_W;
        }
        rest = others.as_str();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_character_has_the_size_of_its_cell() {
        for (c, dots) in &GLYPHS {
            assert!(
                dots.iter().all(|line| line.len() == GLYPH_W as usize),
                "{c}"
            );
            assert!(dots.iter().all(|line| line.ends_with('.')), "{c} has a gap");
            assert!(dots.concat().contains('#'), "{c}");
        }
        assert_eq!(room_text_width("Sync (同步方式): "), 9 * 8 + 4 * 12);
        assert_eq!(room_text_width("Sync: "), 6 * 8);
    }
}
