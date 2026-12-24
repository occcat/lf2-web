//! Decoded images and what is visible in a part of them.

use lf2_core::MemoryVfs;
use lf2_render::sprite::Rect;
use lf2_render::{decode_bmp, RgbaImage};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Images of one edition by path, black taken out, each decoded once.
pub struct Bitmaps<'a> {
    vfs: &'a MemoryVfs,
    decoded: RefCell<HashMap<String, Option<Rc<RgbaImage>>>>,
}

impl<'a> Bitmaps<'a> {
    pub fn new(vfs: &'a MemoryVfs) -> Self {
        Self {
            vfs,
            decoded: RefCell::default(),
        }
    }

    pub fn vfs(&self) -> &'a MemoryVfs {
        self.vfs
    }

    /// `None` if the file is missing or cannot be decoded.
    pub fn get(&self, path: &str) -> Option<Rc<RgbaImage>> {
        let key = lf2_core::to_lower_posix_path(path);
        let mut decoded = self.decoded.borrow_mut();
        let image = decoded.entry(key).or_insert_with_key(|key| {
            let raw = self.vfs.read_file(key)?;
            decode_bmp(raw, true).ok().map(Rc::new)
        });
        image.clone()
    }
}

/// The visible part of a sprite cell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Visible {
    pub pixels: u32,
    /// Smallest rectangle around the visible pixels, relative to the cell.
    pub bounds: Rect,
    /// Centre of the visible pixels in the cell.
    pub middle: (i32, i32),
}

/// How much of `rect` lies inside an image.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Overlap {
    Inside,
    Partly,
    Outside,
}

pub fn overlap(image: &RgbaImage, rect: Rect) -> Overlap {
    let (w, h) = (image.width as i32, image.height as i32);
    if rect.x >= w || rect.y >= h || rect.x + rect.w <= 0 || rect.y + rect.h <= 0 {
        Overlap::Outside
    } else if rect.x < 0 || rect.y < 0 || rect.x + rect.w > w || rect.y + rect.h > h {
        Overlap::Partly
    } else {
        Overlap::Inside
    }
}

/// The pixels of `rect` from left to right and top to bottom, 0 where nothing is drawn.
pub fn pixels(image: &RgbaImage, rect: Rect) -> impl Iterator<Item = (i32, i32, u32)> + '_ {
    let (w, h) = (image.width as i32, image.height as i32);
    (0..rect.h).flat_map(move |y| {
        (0..rect.w).map(move |x| {
            let (ix, iy) = (rect.x + x, rect.y + y);
            let inside = (0..w).contains(&ix) && (0..h).contains(&iy);
            let px = if inside {
                image.get_pixel(ix as u32, iy as u32)
            } else {
                0
            };
            (x, y, if px >> 24 == 0 { 0 } else { px })
        })
    })
}

pub fn visible(image: &RgbaImage, rect: Rect) -> Visible {
    let (mut left, mut top, mut right, mut bottom) = (i32::MAX, i32::MAX, -1, -1);
    let (mut count, mut sum_x, mut sum_y) = (0u32, 0i64, 0i64);
    for (x, y, px) in pixels(image, rect) {
        if px != 0 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
            count += 1;
            sum_x += i64::from(x);
            sum_y += i64::from(y);
        }
    }
    if count == 0 {
        return Visible::default();
    }
    let mean = |sum: i64| (sum / i64::from(count)) as i32;
    Visible {
        pixels: count,
        bounds: Rect::new(left, top, right - left + 1, bottom - top + 1),
        middle: (mean(sum_x), mean(sum_y)),
    }
}

/// Whether two cells show the same thing, no matter in which colours.
pub fn same_shape(a: (&RgbaImage, Rect), b: (&RgbaImage, Rect)) -> bool {
    if (a.1.w, a.1.h) != (b.1.w, b.1.h) {
        return false;
    }
    let (mut either, mut both) = (0u32, 0u32);
    for ((_, _, a), (_, _, b)) in pixels(a.0, a.1).zip(pixels(b.0, b.1)) {
        either += u32::from(a != 0 || b != 0);
        both += u32::from(a != 0 && b != 0);
    }
    // Recoloured by hand, with a pixel more or less here and there.
    both * 10 >= either * 9
}

/// Whether two cells look the same.
pub fn same_picture(a: (&RgbaImage, Rect), b: (&RgbaImage, Rect)) -> bool {
    a.1.w == b.1.w && a.1.h == b.1.h && pixels(a.0, a.1).eq(pixels(b.0, b.1))
}
