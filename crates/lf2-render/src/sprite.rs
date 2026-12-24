//! Sprite sheet slicing (`0x0040be70`), `lf2_clip_rect` (`0x0043ef70`), horizontal mirror
//! subrect math (`0x0043f010`), exact bit-31 single-pass `smooth_sprite_edges`, Kate `+140 -> +130`
//! bank remapping, `pic_offset` OOB sheet fallback, and `RowSpanSprite` non-transparent span compiler.

use crate::bmp::RgbaImage;
use lf2_core::{to_lower_posix_path, Edition, MAX_BMP_SHEETS, MAX_FRAMES};
use lf2_data::FileDef;

/// Integer 2D rectangle (replaces `SDL_Rect`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    #[inline]
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Authentic software rectangle clipping routine.
///
/// Parity: `0x0043ef70` (`lf2_clip_rect`).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn lf2_clip_rect(
    dst_x1: &mut i32,
    dst_y1: &mut i32,
    dst_x2: &mut i32,
    dst_y2: &mut i32,
    src_x1: &mut i32,
    src_y1: &mut i32,
    src_x2: &mut i32,
    src_y2: &mut i32,
    screen_w: i32,
    screen_h: i32,
) -> bool {
    if *dst_x1 < 0 && *dst_x2 < 0 {
        return false;
    }
    if *dst_x1 > screen_w && *dst_x2 > screen_w {
        return false;
    }
    if *dst_y1 < 0 && *dst_y2 < 0 {
        return false;
    }
    if *dst_y1 > screen_h && *dst_y2 > screen_h {
        return false;
    }

    if *dst_x1 < 0 {
        let clip = -*dst_x1;
        *src_x1 += clip;
        *dst_x1 = 0;
    }
    if *dst_y1 < 0 {
        let clip = -*dst_y1;
        *src_y1 += clip;
        *dst_y1 = 0;
    }
    if *dst_x2 > screen_w {
        let clip = *dst_x2 - screen_w;
        *src_x2 -= clip;
        *dst_x2 = screen_w;
    }
    if *dst_y2 > screen_h {
        let clip = *dst_y2 - screen_h;
        *src_y2 -= clip;
        *dst_y2 = screen_h;
    }

    *dst_x1 < *dst_x2 && *dst_y1 < *dst_y2 && *src_x1 < *src_x2 && *src_y1 < *src_y2
}

/// Clips a sprite blit against `(clip_w, clip_h)` and applies horizontal mirror subrect math.
///
/// Parity: `0x0043f010` (`draw_sprite`). Returns `(clipped_dst, clipped_src)`.
#[inline]
pub fn clip_blit_rect(
    dst_x: i32,
    dst_y: i32,
    src: Rect,
    clip_w: i32,
    clip_h: i32,
    flip_horizontal: bool,
) -> Option<(Rect, Rect)> {
    if src.w <= 0 || src.h <= 0 {
        return None;
    }
    let orig_sx = src.x;
    let orig_sw = src.w;

    let mut dst_x1 = dst_x;
    let mut dst_y1 = dst_y;
    let mut dst_x2 = dst_x + src.w;
    let mut dst_y2 = dst_y + src.h;

    let mut src_x1 = src.x;
    let mut src_y1 = src.y;
    let mut src_x2 = src.x + src.w;
    let mut src_y2 = src.y + src.h;

    if !lf2_clip_rect(
        &mut dst_x1,
        &mut dst_y1,
        &mut dst_x2,
        &mut dst_y2,
        &mut src_x1,
        &mut src_y1,
        &mut src_x2,
        &mut src_y2,
        clip_w,
        clip_h,
    ) {
        return None;
    }

    if flip_horizontal {
        let mirrored_x1 = orig_sx + ((orig_sx + orig_sw) - src_x2);
        let mirrored_x2 = orig_sx + ((orig_sx + orig_sw) - src_x1);
        src_x1 = mirrored_x1;
        src_x2 = mirrored_x2;
    }

    Some((
        Rect::new(dst_x1, dst_y1, dst_x2 - dst_x1, dst_y2 - dst_y1),
        Rect::new(src_x1, src_y1, src_x2 - src_x1, src_y2 - src_y1),
    ))
}

/// Looks up the sprite sheet index and cell subrect for `pic` with authentic 1px inner gutter
/// math (`col * (w + 1)`, `row * (h + 1)`), requiring no trailing gutter.
///
/// Parity: `0x0040be70` (`get_sprite_rect`).
pub fn get_sprite_rect(file: &FileDef, pic: u32) -> Option<(usize, Rect)> {
    let pic_val = pic as i32;
    for (i, sheet) in file.sheets.iter().take(MAX_BMP_SHEETS).enumerate() {
        let frames_per_row = sheet.row;
        let num_rows = sheet.col;
        let total_frames = frames_per_row.saturating_mul(num_rows);
        if total_frames <= 0 {
            continue;
        }
        let start = sheet.start_idx;
        if pic_val >= start && pic_val < start.saturating_add(total_frames) {
            let sub_idx = pic_val - start;
            let col_idx = sub_idx % frames_per_row;
            let row_idx = sub_idx / frames_per_row;
            let w = sheet.w;
            let h = sheet.h;
            return Some((i, Rect::new(col_idx * (w + 1), row_idx * (h + 1), w, h)));
        }
    }
    None
}

/// Parity: `0x0040bf30` (`get_frame_width`).
pub fn get_frame_width(file: &FileDef, frame_id: i32) -> i32 {
    if frame_id < 0 || (frame_id as usize) >= MAX_FRAMES {
        return 0;
    }
    let Some(frame) = file.frames.get(frame_id as usize) else {
        return 0;
    };
    let pic = frame.pic as i32;
    for sheet in file.sheets.iter().take(MAX_BMP_SHEETS) {
        let total = sheet.row.saturating_mul(sheet.col);
        if pic >= sheet.start_idx && pic < sheet.start_idx.saturating_add(total) {
            return sheet.w;
        }
    }
    0
}

/// Parity: `0x0040bfb0` (`get_frame_height`).
pub fn get_frame_height(file: &FileDef, frame_id: i32) -> i32 {
    if frame_id < 0 || (frame_id as usize) >= MAX_FRAMES {
        return 0;
    }
    let Some(frame) = file.frames.get(frame_id as usize) else {
        return 0;
    };
    let pic = frame.pic as i32;
    for sheet in file.sheets.iter().take(MAX_BMP_SHEETS) {
        let total = sheet.row.saturating_mul(sheet.col);
        if pic >= sheet.start_idx && pic < sheet.start_idx.saturating_add(total) {
            return sheet.h;
        }
    }
    0
}

/// Resolves the effective sprite `(sheet_idx, src_rect)` for a frame's `base_pic` and
/// `pic_offset`, applying:
/// 1. `pic == 999` invisible sentinel.
/// 2. Repeated 130-cell bank `+140 -> +130` remap when `base_pic in 280..410`
///    (Kate `Edition::Kate1..=Kate3` ice/skill bank parity, commit `b77f859` / `a7a3cc7`).
/// 3. `transformed_pic_offset_fallback_p4`: validates the shifted subrect fits within the
///    actual texture bounds BEFORE on-screen clipping, falling back to `base_pic` when OOB
///    or missing.
pub fn resolve_sprite_pic<F>(
    file: &FileDef,
    base_pic: u32,
    pic_offset: i32,
    edition: Option<Edition>,
    mut sheet_dims: F,
) -> Option<(usize, Rect)>
where
    F: FnMut(usize) -> Option<(u32, u32)>,
{
    if base_pic == 999 {
        return None;
    }

    if pic_offset != 0 {
        let mut shifted = i64::from(base_pic) + i64::from(pic_offset);

        // Kate repeats the first 140 poses, then repeats the 130-cell ice/skill bank.
        // A +140 lookup can land in bounds on the same BMP but one row off.
        let allow_kate_remap = edition.is_none_or(Edition::is_kate);
        if allow_kate_remap && pic_offset == 140 && (280..410).contains(&base_pic) {
            if let (Some((base_sheet, rect_a)), Some((copy_sheet, rect_b))) = (
                get_sprite_rect(file, base_pic),
                get_sprite_rect(file, base_pic + 130),
            ) {
                let s_base = &file.sheets[base_sheet];
                let s_copy = &file.sheets[copy_sheet];
                if s_copy.start_idx - s_base.start_idx == 130
                    && to_lower_posix_path(&s_base.path) == to_lower_posix_path(&s_copy.path)
                    && rect_a == rect_b
                {
                    shifted = i64::from(base_pic) + 130;
                }
            }
        }

        if (0..=i64::from(i32::MAX)).contains(&shifted) {
            if let Some((sheet_idx, rect)) = get_sprite_rect(file, shifted as u32) {
                if let Some((tex_w, tex_h)) = sheet_dims(sheet_idx) {
                    let tw = tex_w as i32;
                    let th = tex_h as i32;
                    if rect.x >= 0
                        && rect.y >= 0
                        && rect.w > 0
                        && rect.h > 0
                        && rect.x <= tw - rect.w
                        && rect.y <= th - rect.h
                    {
                        return Some((sheet_idx, rect));
                    }
                }
            }
        }
    }

    get_sprite_rect(file, base_pic)
}

/// Exact bit-31 (`0x8000_0000`) single-pass diagonal edge smoothing (`apply_phase7_patches.py`).
///
/// - Normalizes RGB(0,0,0) -> `0` and any non-black RGB (including `(4,4,4)`) -> `0xFF00_0000 | rgb`.
/// - Samples within each `(cell_w, cell_h)` cell separated by 1px gutters, skipping outer cell borders.
/// - Solid continuous diagonal corner pixels receive `alpha = 0xDF (223)` (bit 31 stays `1`).
/// - Clear continuous diagonal corner pixels receive `alpha = 0x20 (32)` (bit 31 stays `0`)
///   with carry-free RGB average `((a & 0xFEFEFE) >> 1) + ((b & 0xFEFEFE) >> 1) + (a & b & 0x010101)`.
pub fn smooth_sprite_edges(img: &mut RgbaImage, cell_w: u32, cell_h: u32) {
    smooth_sheet_rows(img, cell_w, cell_h, 0, img.height as usize);
}

/// [`smooth_sprite_edges`] for `img` holding the rows from `first_row` on of a sheet that is
/// `sheet_h` rows high. Every row looks at the ones above and below it, so the outermost rows are
/// only right if they are the outermost rows of the sheet.
pub(crate) fn smooth_sheet_rows(
    img: &mut RgbaImage,
    cell_w: u32,
    cell_h: u32,
    first_row: usize,
    sheet_h: usize,
) {
    let w = img.width as usize;
    let h = img.height as usize;
    let cw = cell_w as usize;
    let ch = cell_h as usize;

    // Pass 1: color-key RGB(0,0,0) -> 0, non-black -> opaque 0xFF00_0000 | rgb
    for px in &mut img.pixels {
        let rgb = *px & 0x00FF_FFFF;
        *px = if rgb != 0 { 0xFF00_0000 | rgb } else { 0 };
    }

    if cw < 3 || ch < 3 || cw > w || ch > sheet_h {
        return;
    }

    // One bit per pixel: is it solid? Smoothing never changes that, nor the colour of a solid
    // pixel, so all corners can be found up front, 64 pixels at a time.
    let words = w.div_ceil(64);
    let mut solid = vec![0u64; words * h];
    for (row, bits) in img
        .pixels
        .chunks_exact(w)
        .zip(solid.chunks_exact_mut(words))
    {
        for (pixels, word) in row.chunks(64).zip(bits) {
            for (i, &px) in pixels.iter().enumerate() {
                *word |= u64::from(px >> 31) << i;
            }
        }
    }
    let mut inner_columns = vec![0u64; words];
    for left in (0..=w - cw).step_by(cw + 1) {
        for x in left + 1..left + cw - 1 {
            inner_columns[x / 64] |= 1 << (x % 64);
        }
    }

    for y in 1..h.saturating_sub(1) {
        let in_cell = (first_row + y) % (ch + 1);
        let whole_cell = first_row + y - in_cell + ch <= sheet_h;
        if !whole_cell || !(1..ch - 1).contains(&in_cell) {
            continue;
        }
        let rows = [y - 1, y, y + 1].map(|y| &solid[y * words..(y + 1) * words]);
        for (i, &inner) in inner_columns.iter().enumerate() {
            let center = rows[1][i];
            // Bit n tells whether the neighbour of pixel n differs from pixel n itself.
            let west = |row: &[u64]| {
                let carry = if i > 0 { row[i - 1] >> 63 } else { 0 };
                (row[i] << 1 | carry) ^ center
            };
            let east = |row: &[u64]| {
                let carry = row.get(i + 1).map_or(0, |next| next << 63);
                (row[i] >> 1 | carry) ^ center
            };
            let [above, here, below] = rows;
            let (up, down) = (above[i] ^ center, below[i] ^ center);
            let (left, right) = (west(here), east(here));
            let (nw, ne, sw, se) = (west(above), east(above), west(below), east(below));

            // A corner differs from exactly one horizontal and one vertical neighbour and
            // from the diagonal one between them.
            let mut corners = inner
                & (left ^ right)
                & (up ^ down)
                & (left & up & nw & !(ne | sw | se)
                    | right & up & ne & !(nw | sw | se)
                    | left & down & sw & !(nw | ne | se)
                    | right & down & se & !(nw | ne | sw));
            while corners != 0 {
                let bit = corners.trailing_zeros() as usize;
                corners &= corners - 1;
                let idx = y * w + i * 64 + bit;
                let is_set = |mask: u64| mask >> bit & 1 != 0;
                img.pixels[idx] = if is_set(center) {
                    0xDF00_0000 | (img.pixels[idx] & 0x00FF_FFFF)
                } else {
                    let a = img.pixels[if is_set(left) { idx - 1 } else { idx + 1 }];
                    let b = img.pixels[if is_set(up) { idx - w } else { idx + w }];
                    let rgb =
                        ((a & 0x00FE_FEFE) >> 1) + ((b & 0x00FE_FEFE) >> 1) + (a & b & 0x0001_0101);
                    0x2000_0000 | rgb
                };
            }
        }
    }
}

/// A contiguous horizontal run of pixels within a sprite row that are either all opaque
/// (`alpha == 255`) or all translucent (`0 < alpha < 255`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RowSpan {
    pub x_offset: u16,
    pub len: u16,
    pub texel_start: u32,
}

/// Memory-compact non-transparent row-span compiled sprite (eliminates 72%–85% black pixels
/// and skips transparent runs in zero branches during software rasterization).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowSpanSprite {
    pub width: u32,
    pub height: u32,
    /// `row_offsets[y]..row_offsets[y + 1]` indexes `spans` for scanline `y`.
    pub row_offsets: Vec<u32>,
    pub spans: Vec<RowSpan>,
    /// Packed non-transparent RGBA8888 pixels (`alpha > 0`).
    pub texels: Vec<u32>,
}

impl RowSpanSprite {
    /// Compiles an `RgbaImage` into compact non-transparent horizontal spans.
    pub fn from_image(img: &RgbaImage) -> Self {
        let w = img.width as usize;
        let h = img.height as usize;
        let mut row_offsets = Vec::with_capacity(h + 1);
        let mut spans = Vec::with_capacity(h * 2);
        let mut texels = Vec::with_capacity((w * h) / 3);

        for y in 0..h {
            row_offsets.push(spans.len() as u32);
            let row = &img.pixels[y * w..(y + 1) * w];
            let mut x = 0usize;
            while x < w {
                let rest = &row[x..];
                let alpha = rest[0] >> 24;
                let end = match alpha {
                    0 => rest.iter().position(|px| px >> 24 != 0),
                    255 => rest.iter().position(|px| px >> 24 != 255),
                    _ => rest.iter().position(|px| matches!(px >> 24, 0 | 255)),
                };
                let len = end.unwrap_or(rest.len()).min(usize::from(u16::MAX));
                if alpha != 0 {
                    spans.push(RowSpan {
                        x_offset: x as u16,
                        len: len as u16,
                        texel_start: texels.len() as u32,
                    });
                    texels.extend_from_slice(&rest[..len]);
                }
                x += len;
            }
        }
        row_offsets.push(spans.len() as u32);

        Self {
            width: img.width,
            height: img.height,
            row_offsets,
            spans,
            texels,
        }
    }

    /// Returns the non-transparent spans on scanline `y`.
    #[inline]
    pub fn row_spans(&self, y: usize) -> &[RowSpan] {
        let start = self.row_offsets[y] as usize;
        let end = self.row_offsets[y + 1] as usize;
        &self.spans[start..end]
    }

    /// Whether the texels of `span` are opaque. Runs never mix both kinds, so one texel decides.
    #[inline]
    pub fn is_opaque(&self, span: &RowSpan) -> bool {
        self.texels[span.texel_start as usize] >> 24 == 255
    }

    /// Total heap bytes consumed by this compiled sprite representation.
    pub fn memory_bytes(&self) -> usize {
        self.row_offsets.len() * std::mem::size_of::<u32>()
            + self.spans.len() * std::mem::size_of::<RowSpan>()
            + self.texels.len() * std::mem::size_of::<u32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmp::pack_rgba;

    #[test]
    fn clip_rect_and_mirror_subrect_math() {
        let (dst, src) = clip_blit_rect(-10, 5, Rect::new(0, 0, 30, 20), 794, 550, false).unwrap();
        assert_eq!(dst, Rect::new(0, 5, 20, 20));
        assert_eq!(src, Rect::new(10, 0, 20, 20));

        // Horizontal flip mirrors clipped src inside the original cell
        let (dst_f, src_f) =
            clip_blit_rect(-10, 5, Rect::new(100, 0, 30, 20), 794, 550, true).unwrap();
        assert_eq!(dst_f, Rect::new(0, 5, 20, 20));
        assert_eq!(src_f, Rect::new(100, 0, 20, 20));

        // Completely off-screen is rejected
        assert!(clip_blit_rect(-40, 0, Rect::new(0, 0, 30, 20), 794, 550, false).is_none());
        assert!(clip_blit_rect(800, 0, Rect::new(0, 0, 30, 20), 794, 550, false).is_none());
    }

    #[test]
    fn rowspan_sprite_skips_transparent_pixels() {
        let mut img = RgbaImage::new_filled(10, 3, 0);
        let red = pack_rgba(255, 0, 0, 255);
        img.set_pixel(2, 0, red);
        img.set_pixel(3, 0, red);
        img.set_pixel(7, 0, red);
        img.set_pixel(5, 2, red);

        let rs = RowSpanSprite::from_image(&img);
        assert_eq!(rs.row_spans(0).len(), 2);
        assert_eq!(
            rs.row_spans(0)[0],
            RowSpan {
                x_offset: 2,
                len: 2,
                texel_start: 0
            }
        );
        assert_eq!(
            rs.row_spans(0)[1],
            RowSpan {
                x_offset: 7,
                len: 1,
                texel_start: 2
            }
        );
        assert!(rs.row_spans(1).is_empty());
        assert_eq!(rs.row_spans(2).len(), 1);
        assert_eq!(rs.texels.len(), 4);
    }
}
