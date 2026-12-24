//! What a single sheet cell looks like, to tell a proper picture from a broken one.

use lf2_render::{Rect, TextureCache, TextureId};
use std::collections::HashMap;

/// Smoothing leaves faint corner pixels around the outline; those do not count.
const SOLID: u32 = 0x80;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cell {
    /// Pixels that hide what is behind them.
    pub solid: u32,
    /// Smallest rectangle around them, relative to the cell. Empty if there are none.
    pub bounds: Rect,
    pub centre: (f32, f32),
    /// Every solid pixel has the same colour.
    pub single_colour: bool,
    /// The solid part is a full rectangle: the sheet was not keyed, or is a plain block.
    pub block: bool,
    /// The cell reaches beyond the sheet.
    pub outside: bool,
    /// Solid pixels directly outside the cell that continue ones at its border.
    pub spill: [u32; 4],
}

impl Cell {
    fn measure(texture: &lf2_render::TextureEntry, cell: Rect) -> Self {
        let (width, height) = (texture.width as i32, texture.height as i32);
        let pixel = |x: i32, y: i32| {
            let inside = (0..width).contains(&x) && (0..height).contains(&y);
            let colour = if inside {
                texture.pixel(x as u32, y as u32)
            } else {
                0
            };
            (colour >> 24 >= SOLID).then_some(colour & 0x00FF_FFFF)
        };
        let mut found = Self {
            single_colour: true,
            outside: cell.x + cell.w > width || cell.y + cell.h > height,
            ..Self::default()
        };
        let mut colour = None;
        let (mut left, mut top, mut right, mut bottom) = (cell.w, cell.h, -1, -1);
        let (mut sum_x, mut sum_y) = (0u64, 0u64);
        for y in 0..cell.h {
            for x in 0..cell.w {
                let Some(rgb) = pixel(cell.x + x, cell.y + y) else {
                    continue;
                };
                found.solid += 1;
                found.single_colour &= *colour.get_or_insert(rgb) == rgb;
                (left, right) = (left.min(x), right.max(x));
                (top, bottom) = (top.min(y), bottom.max(y));
                sum_x += x as u64;
                sum_y += y as u64;
            }
        }
        if found.solid == 0 {
            found.single_colour = false;
            return found;
        }
        let count = found.solid as f32;
        found.centre = (sum_x as f32 / count, sum_y as f32 / count);
        found.bounds = Rect::new(left, top, right + 1 - left, bottom + 1 - top);
        found.block = found.solid == (found.bounds.w * found.bounds.h) as u32;

        let (last_x, last_y) = (cell.x + cell.w - 1, cell.y + cell.h - 1);
        let across = |inner: (i32, i32), outer: (i32, i32)| {
            pixel(inner.0, inner.1).is_some() && pixel(outer.0, outer.1).is_some()
        };
        let rows = || cell.y..cell.y + cell.h;
        let columns = || cell.x..cell.x + cell.w;
        found.spill = [
            rows()
                .filter(|&y| across((cell.x, y), (cell.x - 1, y)))
                .count() as u32,
            columns()
                .filter(|&x| across((x, cell.y), (x, cell.y - 1)))
                .count() as u32,
            rows()
                .filter(|&y| across((last_x, y), (last_x + 1, y)))
                .count() as u32,
            columns()
                .filter(|&x| across((x, last_y), (x, last_y + 1)))
                .count() as u32,
        ];
        found
    }
}

/// Cells already looked at, by the serial number of their texture.
#[derive(Default)]
pub struct Cells(HashMap<(u64, Rect), Cell>);

impl Cells {
    pub fn get(&mut self, cache: &TextureCache, texture: TextureId, cell: Rect) -> Cell {
        let Some(entry) = cache.get(texture) else {
            return Cell::default();
        };
        let known = self.0.entry((entry.serial(), cell));
        *known.or_insert_with(|| Cell::measure(entry, cell))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_render::RgbaImage;

    /// Two 4×4 cells side by side with the usual gap of one pixel.
    fn sheet(paint: impl Fn(u32, u32) -> u32) -> (TextureCache, TextureId) {
        let mut image = RgbaImage::new_filled(9, 4, 0);
        for y in 0..4 {
            for x in 0..9 {
                let rgb = paint(x, y);
                let alpha = if rgb == 0 { 0 } else { 0xFF00_0000 };
                image.pixels[(y * 9 + x) as usize] = alpha | rgb;
            }
        }
        let mut cache = TextureCache::new();
        let id = cache.insert_image("sheet.bmp", image, true);
        (cache, id)
    }

    #[test]
    fn a_cell_reports_its_outline_and_centre() {
        let paint = |x, y| u32::from((1..3).contains(&x) && y == 2) * (0x10 + x);
        let (cache, id) = sheet(paint);
        let cell = Cells::default().get(&cache, id, Rect::new(0, 0, 4, 4));
        assert_eq!(cell.solid, 2);
        assert_eq!(cell.bounds, Rect::new(1, 2, 2, 1));
        assert_eq!(cell.centre, (1.5, 2.0));
        assert!(cell.block && !cell.single_colour && !cell.outside);
        assert_eq!(cell.spill, [0; 4]);
    }

    #[test]
    fn a_picture_running_into_the_next_cell_is_noticed() {
        let (cache, id) = sheet(|x, y| u32::from((3..6).contains(&x) && y < 2) * 7);
        let mut cells = Cells::default();
        let left = cells.get(&cache, id, Rect::new(0, 0, 4, 4));
        assert_eq!(left.spill, [0, 0, 2, 0]);
        let right = cells.get(&cache, id, Rect::new(5, 0, 4, 4));
        assert_eq!(right.spill, [2, 0, 0, 0]);
        assert!(right.single_colour);
        assert!(cells.get(&cache, id, Rect::new(6, 0, 4, 4)).outside);
        assert_eq!(cells.get(&cache, id, Rect::new(5, 2, 4, 2)).solid, 0);
    }
}
