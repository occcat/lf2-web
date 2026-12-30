//! The words of the match option for the health.
//!
//! The other rows of the match options are painted on `MENU_CLIP3.bmp`, which has no picture of
//! this one. Its words are kept here as dots, made to look like those of the sheet:
//!
//! - `HP` is Verdana Bold at 15 pixels without smoothing, as Windows draws it. The letters of
//!   the sheet are the same dot for dot.
//! - The brackets and the colon are those that the sheet has around `難度`.
//! - `血量` comes from the 15-pixel dots of SimSun. The sheet has MingLiU of that size, which was
//!   not at hand. The two have the same strokes and the same measure of 14 by 14 dots.
//!
//! The sheet of NTSD has English words only, in white, so that one gets `HP:` alone.

use lf2_render::Lf2Renderer;

/// `HP(血量):`, for the sheet that the original and Kate's editions share.
pub(crate) const HP_LABEL: [&str; 15] = [
    ".....................................#..........#########................",
    "##......##..#######..................#..........#..#....#................",
    "##......##..##....##.......#........#...........#...#...#.....#..........",
    "##......##..##.....##.....#.....###########.....#########......#.........",
    "##......##..##.....##....#......#..#...#..#.....................#........",
    "##......##..##.....##....#......#..#...#..#...#############.....#......##",
    "##########..##....##....#.......#..#...#..#.....#...#...#........#.....##",
    "##......##..#######.....#.......#..#...#..#.....#########........#.......",
    "##......##..##..........#.......#..#...#..#.....#...#...#........#.......",
    "##......##..##..........#.......#..#...#..#.....#########........#.......",
    "##......##..##..........#.......#..#...#..#.........#............#.....##",
    "##......##..##...........#......#..#...#..#....###########......#......##",
    ".........................#......#..#...#..#.........#...........#........",
    "..........................#....#############..#############....#.........",
    "...........................#..................................#..........",
];

/// `HP:`, for a sheet without Chinese words.
pub(crate) const HP_LABEL_PLAIN: [&str; 15] = [
    "..........................",
    "##......##..#######.......",
    "##......##..##....##......",
    "##......##..##.....##.....",
    "##......##..##.....##.....",
    "##......##..##.....##...##",
    "##########..##....##....##",
    "##......##..#######.......",
    "##......##..##............",
    "##......##..##............",
    "##......##..##..........##",
    "##......##..##..........##",
    "..........................",
    "..........................",
    "..........................",
];

/// Draws the dots of `label` with their upper left corner at `(x, y)`.
pub(crate) fn draw_label(
    renderer: &mut Lf2Renderer,
    label: &[&str],
    x: i32,
    y: i32,
    (r, g, b): (u8, u8, u8),
) {
    for (line, dots) in label.iter().enumerate() {
        let mut from = None;
        // One rectangle for each run of dots. The space after the line ends the last one.
        for (at, dot) in dots.bytes().chain([b'.']).enumerate() {
            match (dot == b'#', from) {
                (true, None) => from = Some(at),
                (false, Some(start)) => {
                    let (start, len) = (start as i32, (at - start) as i32);
                    renderer.draw_rect(x + start, y + line as i32, len, 1, r, g, b, 255, true);
                    from = None;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_labels_are_whole() {
        for label in [&HP_LABEL, &HP_LABEL_PLAIN] {
            let width = label[0].len();
            assert!(label.iter().all(|line| line.len() == width));
            assert!(label
                .iter()
                .all(|line| line.bytes().all(|dot| dot == b'#' || dot == b'.')));
            // Both end with the colon, in the lines where the sheet has it.
            let colon: Vec<usize> = (0..label.len())
                .filter(|&line| label[line].ends_with("##"))
                .collect();
            assert_eq!(colon, [5, 6, 10, 11]);
        }
        assert_eq!((HP_LABEL[0].len(), HP_LABEL_PLAIN[0].len()), (73, 26));
    }
}
