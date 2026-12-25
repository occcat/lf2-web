//! Fast `RowSpanSprite` software rasterizer targeting a `794 × 550` RGBA8888 framebuffer
//! (`1,746,800` bytes, zero `unsafe`).
//!
//! Framebuffer bytes and packed texels share one layout, so opaque runs are plain copies. Clipping
//! and the choice of blend equation happen once per blit or run, never per pixel.
//! `tests/raster_reference.rs` pins the output to a naive per-pixel reference.

use crate::bmp::{encode_bmp_24bpp_dims, pack_rgb24, pack_rgba, BmpError};
use crate::cache::{TextureCache, TextureEntry};
use crate::command::{BlendMode, RenderCommand};
use crate::font8x10::{glyph_8x10, GLYPH_ROWS};
use crate::sprite::{clip_blit_rect, Rect};
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
use std::ops::Range;

/// `[r, g, b, a]`, the little-endian bytes of a packed texel.
type Pixel = [u8; 4];

const OPAQUE: u32 = 0xFF00_0000;

#[inline(always)]
fn mul_alpha(a: u8, b: u8) -> u8 {
    let t = u32::from(a) * u32::from(b) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// Exact `/ 255` rounding source-over blend (`(s * a + d * (255 - a) + 127) / 255`), computing two
/// channels per multiplication. The result is opaque.
#[inline(always)]
fn blend_over(dst: Pixel, src: u32, alpha: u8) -> Pixel {
    const LANES: u32 = 0x00FF_00FF;
    let a = u32::from(alpha);
    let mix = |s: u32, d: u32| {
        // At most 255 * 255 + 128 + 254 per 16-bit lane, so lanes never carry into each other.
        let t = (s & LANES) * a + (d & LANES) * (255 - a) + 0x0080_0080;
        ((t + ((t >> 8) & LANES)) >> 8) & LANES
    };
    let dst = u32::from_le_bytes(dst);
    (mix(src, dst) | mix(src >> 8, dst >> 8) << 8 | OPAQUE).to_le_bytes()
}

/// Adds `src` scaled by `alpha` to the colour channels of `dst`.
#[inline(always)]
fn blend_add(dst: &mut Pixel, src: u32, alpha: u8) {
    let [r, g, b, _] = src.to_le_bytes();
    *dst = [
        dst[0].saturating_add(mul_alpha(r, alpha)),
        dst[1].saturating_add(mul_alpha(g, alpha)),
        dst[2].saturating_add(mul_alpha(b, alpha)),
        255,
    ];
}

/// The part of a filled rectangle inside a `width x height` screen, as columns and rows.
pub(crate) fn visible_rect(
    (x, y, w, h): (i32, i32, i32, i32),
    width: u32,
    height: u32,
) -> Option<(Range<usize>, Range<usize>)> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let visible = |start: i32, len: i32, limit: u32| {
        let limit = limit as i32;
        start.clamp(0, limit) as usize..start.saturating_add(len).clamp(0, limit) as usize
    };
    let columns = visible(x, w, width);
    let rows = visible(y, h, height);
    (!columns.is_empty() && !rows.is_empty()).then_some((columns, rows))
}

/// The part of a blit that is on the screen and inside the texture. Both ranges of an axis have the
/// same length; a mirrored blit shows `texels_x` from right to left.
pub(crate) struct VisibleBlit {
    pub columns: Range<usize>,
    pub rows: Range<usize>,
    pub texels_x: Range<usize>,
    pub texels_y: Range<usize>,
}

impl VisibleBlit {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        entry: &TextureEntry,
        src: Option<Rect>,
        dst_x: i32,
        dst_y: i32,
        flip_x: bool,
        blend: BlendMode,
        width: u32,
        height: u32,
    ) -> Option<Self> {
        let (tex_w, tex_h) = (entry.width as i32, entry.height as i32);
        let (dst, src) = clip_blit_rect(
            dst_x,
            dst_y,
            src.unwrap_or(Rect::new(0, 0, tex_w, tex_h)),
            width as i32,
            height as i32,
            flip_x,
        )?;
        // The source rectangle may still reach past the texture.
        let (left, right) = (src.x.max(0), (src.x + src.w).min(tex_w));
        let (top, bottom) = (src.y.max(0), (src.y + src.h).min(tex_h));
        if left >= right || top >= bottom {
            return None;
        }
        // Columns missing from the texture leave a gap in images, while keyed sprites close it.
        let gap = if entry.row_span.is_some() && blend != BlendMode::Opaque {
            0
        } else if flip_x {
            src.x + src.w - right
        } else {
            left - src.x
        };
        let first_column = (dst.x + gap) as usize;
        let first_row = (dst.y + top - src.y) as usize;
        Some(Self {
            columns: first_column..first_column + (right - left) as usize,
            rows: first_row..first_row + (bottom - top) as usize,
            texels_x: left as usize..right as usize,
            texels_y: top as usize..bottom as usize,
        })
    }
}

/// The filled rectangles that make up a 1px outline. They do not overlap.
pub(crate) fn outline(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> impl Iterator<Item = (i32, i32, i32, i32)> {
    let sides = h - 2;
    [
        (x, y, w, 1),
        (x, y + h - 1, w, i32::from(h > 1)),
        (x, y + 1, 1, sides),
        (x + w - 1, y + 1, i32::from(w > 1), sides),
    ]
    .into_iter()
    .filter(move |&(_, _, part_w, part_h)| w > 0 && h > 0 && part_w > 0 && part_h > 0)
}

/// Every character of `text` with the position of its 8x10 cell, enlarged `scale` times.
pub(crate) fn glyph_cells(
    text: &str,
    x: i32,
    y: i32,
    scale: i32,
) -> impl Iterator<Item = (u8, i32, i32)> + '_ {
    let mut at = (x, y);
    text.bytes().filter_map(move |ch| {
        if ch == b'\n' {
            at = (x, at.1 + 10 * scale);
            return None;
        }
        let cell = (ch, at.0, at.1);
        at.0 += 8 * scale;
        Some(cell)
    })
}

pub(crate) const TEXT_SHADOW: u32 = pack_rgba(10, 10, 20, 255);

/// An opaque colour given as `0x00BBGGRR`.
pub(crate) fn pack_bgr(bgr: u32) -> u32 {
    let [r, g, b, _] = bgr.to_le_bytes();
    pack_rgba(r, g, b, 255)
}

/// How the texels of one blit combine with the framebuffer.
#[derive(Copy, Clone)]
struct RunStyle {
    flip_x: bool,
    alpha: u8,
    blend: BlendMode,
}

impl RunStyle {
    /// Draws `src`, mirrored if requested, over the equally long `dst`. `opaque` promises that every
    /// texel has full alpha.
    fn draw(self, dst: &mut [Pixel], src: &[u32], opaque: bool) {
        #[inline(always)]
        fn each(dst: &mut [Pixel], src: &[u32], flip_x: bool, op: impl Fn(&mut Pixel, u32)) {
            if flip_x {
                for (d, &s) in dst.iter_mut().zip(src.iter().rev()) {
                    op(d, s);
                }
            } else {
                for (d, &s) in dst.iter_mut().zip(src) {
                    op(d, s);
                }
            }
        }

        let alpha = self.alpha;
        match self.blend {
            BlendMode::Opaque if !opaque => {
                each(dst, src, self.flip_x, |d, s| {
                    *d = (s | OPAQUE).to_le_bytes()
                });
            }
            BlendMode::Alpha if !opaque => each(dst, src, self.flip_x, |d, s| {
                let alpha = mul_alpha((s >> 24) as u8, alpha);
                if alpha > 0 {
                    *d = blend_over(*d, s, alpha);
                }
            }),
            BlendMode::Alpha if alpha < 255 => {
                each(dst, src, self.flip_x, |d, s| *d = blend_over(*d, s, alpha));
            }
            BlendMode::Opaque | BlendMode::Alpha => {
                each(dst, src, self.flip_x, |d, s| *d = s.to_le_bytes());
            }
            BlendMode::Additive => each(dst, src, self.flip_x, |d, s| {
                let alpha = mul_alpha((s >> 24) as u8, alpha);
                if alpha > 0 {
                    blend_add(d, s, alpha);
                }
            }),
        }
    }
}

/// A `Clear` that has been requested but not carried out.
///
/// Backgrounds and menus repaint nearly the whole screen right after clearing it. Each row
/// therefore only remembers which columns still need the colour, and opaque drawing cancels them.
#[derive(Clone, Debug, Default)]
struct OwedClear {
    pixel: Pixel,
    /// Columns owed per framebuffer row, empty when there are none.
    rows: Vec<Range<usize>>,
    /// Number of rows that are not empty.
    count: usize,
}

/// Deterministic software framebuffer rasterizer (`794 × 550` RGBA8888 by default).
#[derive(Clone, Debug)]
pub struct Software794x550Renderer {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    owed_clear: OwedClear,
}

impl Default for Software794x550Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Software794x550Renderer {
    /// Creates a standard `794 × 550` RGBA8888 software renderer (`1,746,800` bytes).
    pub fn new() -> Self {
        Self::with_dimensions(WINDOW_WIDTH as u32, WINDOW_HEIGHT as u32)
    }

    /// Creates a software renderer with custom `(width, height)` dimensions (e.g. `32×32` tests).
    pub fn with_dimensions(width: u32, height: u32) -> Self {
        let len = (width as usize) * (height as usize) * 4;
        let mut rgba = vec![0u8; len];
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Self {
            width,
            height,
            rgba,
            owed_clear: OwedClear {
                rows: vec![0..0; height as usize],
                ..OwedClear::default()
            },
        }
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Returns the tightly-packed RGBA8888 framebuffer bytes (`794 * 550 * 4 = 1,746,800` bytes).
    #[inline]
    pub fn as_rgba_bytes(&self) -> &[u8] {
        &self.rgba
    }

    /// Mutable access to the raw RGBA8888 framebuffer bytes.
    #[inline]
    pub fn as_rgba_bytes_mut(&mut self) -> &mut [u8] {
        &mut self.rgba
    }

    /// Samples `(x, y)` as `0x00RRGGBB` (`0` if out of bounds).
    #[inline]
    pub fn sample_rgb24(&self, x: i32, y: i32) -> u32 {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return 0;
        }
        let off = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        (u32::from(self.rgba[off]) << 16)
            | (u32::from(self.rgba[off + 1]) << 8)
            | u32::from(self.rgba[off + 2])
    }

    /// Encodes the current framebuffer to a 24bpp `BI_RGB` BMP (for `qa_visual_result`).
    pub fn encode_bmp_24bpp(&self) -> Result<Vec<u8>, BmpError> {
        encode_bmp_24bpp_dims(self.width, self.height, &self.rgba)
    }

    /// Clears the entire framebuffer to `0x00RRGGBB` with opaque alpha `255`.
    pub fn clear_rgb24(&mut self, rgb24: u32) {
        self.owe_clear(rgb24);
        self.settle_all();
    }

    /// Requests a clear without touching any pixel yet.
    fn owe_clear(&mut self, rgb24: u32) {
        let columns = 0..self.width as usize;
        if columns.is_empty() {
            return;
        }
        let owed = &mut self.owed_clear;
        owed.pixel = pack_rgb24(rgb24, 255).to_le_bytes();
        owed.count = owed.rows.len();
        owed.rows.fill(columns);
    }

    /// Carries out what is left of the last clear.
    fn settle_all(&mut self) {
        self.settle(0..self.width as usize, 0..self.height as usize, false);
    }

    /// Prepares the rectangle `x` by `y` for drawing by carrying out the owed clear below it.
    /// `overwrites` promises that every pixel of the rectangle will be replaced.
    fn settle(&mut self, x: Range<usize>, y: Range<usize>, overwrites: bool) {
        if self.owed_clear.count == 0 {
            return;
        }
        for row in y {
            let owed = &mut self.owed_clear.rows[row];
            if Range::is_empty(owed) || x.end <= owed.start || owed.end <= x.start {
                continue;
            }
            if overwrites && x.start <= owed.start {
                owed.start = x.end.min(owed.end);
            } else if overwrites && x.end >= owed.end {
                owed.end = x.start;
            } else {
                let columns = std::mem::take(owed);
                let pixel = self.owed_clear.pixel;
                self.row_mut(row, columns).fill(pixel);
            }
            if self.owed_clear.rows[row].is_empty() {
                self.owed_clear.count -= 1;
            }
        }
    }

    /// The pixels of row `y` in the given columns.
    #[inline]
    fn row_mut(&mut self, y: usize, columns: Range<usize>) -> &mut [Pixel] {
        let start = y * self.width as usize;
        let bytes = &mut self.rgba[(start + columns.start) * 4..(start + columns.end) * 4];
        bytes.as_chunks_mut().0
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: u32, blend: BlendMode) {
        let alpha = (rgba >> 24) as u8;
        if alpha == 0 && blend != BlendMode::Opaque {
            return;
        }
        let Some((columns, rows)) = visible_rect((x, y, w, h), self.width, self.height) else {
            return;
        };
        let overwrites = match blend {
            BlendMode::Opaque => true,
            BlendMode::Alpha => alpha == 255,
            BlendMode::Additive => false,
        };
        self.settle(columns.clone(), rows.clone(), overwrites);
        for row in rows {
            let line = self.row_mut(row, columns.clone());
            if overwrites {
                line.fill((rgba | OPAQUE).to_le_bytes());
            } else if blend == BlendMode::Alpha {
                for px in line {
                    *px = blend_over(*px, rgba, alpha);
                }
            } else {
                for px in line {
                    blend_add(px, rgba, alpha);
                }
            }
        }
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: u32, blend: BlendMode) {
        for (x, y, w, h) in outline(x, y, w, h) {
            self.fill_rect(x, y, w, h, rgba, blend);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn blit_entry(
        &mut self,
        entry: &TextureEntry,
        src: Option<Rect>,
        dst_x: i32,
        dst_y: i32,
        flip_x: bool,
        alpha: u8,
        blend: BlendMode,
    ) {
        if alpha == 0 && blend != BlendMode::Opaque {
            return;
        }
        let visible = VisibleBlit::new(
            entry,
            src,
            dst_x,
            dst_y,
            flip_x,
            blend,
            self.width,
            self.height,
        );
        let Some(visible) = visible else {
            return;
        };
        let (columns, rows, texels) = (visible.columns, visible.rows, visible.texels_x);
        let spans = entry
            .row_span
            .as_ref()
            .filter(|_| blend != BlendMode::Opaque);
        let image = spans.is_none().then(|| entry.to_image());

        let style = RunStyle {
            flip_x,
            alpha,
            blend,
        };
        let overwrites = match blend {
            BlendMode::Opaque => true,
            BlendMode::Alpha => alpha == 255 && entry.opaque,
            BlendMode::Additive => false,
        };
        self.settle(columns.clone(), rows.clone(), overwrites);

        for (row, tex_row) in rows.zip(visible.texels_y) {
            let line = self.row_mut(row, columns.clone());
            if let Some(image) = &image {
                let start = tex_row * entry.width as usize;
                let run = &image.pixels[start + texels.start..start + texels.end];
                style.draw(line, run, entry.opaque);
                continue;
            }
            let Some(sprite) = spans else {
                continue;
            };
            for span in sprite.row_spans(tex_row) {
                let span_start = usize::from(span.x_offset);
                let start = span_start.max(texels.start);
                let end = (span_start + usize::from(span.len)).min(texels.end);
                if start >= end {
                    continue;
                }
                let first = span.texel_start as usize + (start - span_start);
                let run = &sprite.texels[first..first + (end - start)];
                let at = if flip_x {
                    texels.end - end
                } else {
                    start - texels.start
                };
                let opaque = sprite.is_opaque(span);
                style.draw(&mut line[at..at + run.len()], run, opaque);
            }
        }
    }

    fn draw_text_raw(&mut self, text: &str, x: i32, y: i32, rgba: u32, scale: i32) {
        let s = scale.max(1);
        for (ch, cur_x, cur_y) in glyph_cells(text, x, y, s) {
            for (row, &bits) in (0..).zip(glyph_8x10(ch)) {
                // Bit 7 is the leftmost column. Fill each run of set bits at once.
                let mut bits = bits;
                while bits != 0 {
                    let start = bits.leading_zeros();
                    let len = (bits << start).leading_ones();
                    self.fill_rect(
                        cur_x + start as i32 * s,
                        cur_y + row * s,
                        len as i32 * s,
                        s,
                        rgba,
                        BlendMode::Alpha,
                    );
                    bits &= (0xFF_u32 >> (start + len)) as u8;
                }
            }
        }
    }

    /// Executes a unified `&[RenderCommand]` frame stream into the RGBA8888 framebuffer.
    pub fn execute_commands(&mut self, cmds: &[RenderCommand], cache: &TextureCache) {
        for cmd in cmds {
            match cmd {
                RenderCommand::Clear { rgb24 } => self.owe_clear(*rgb24),
                RenderCommand::FillRect {
                    x,
                    y,
                    w,
                    h,
                    rgba,
                    blend,
                } => self.fill_rect(*x, *y, *w, *h, *rgba, *blend),
                RenderCommand::StrokeRect {
                    x,
                    y,
                    w,
                    h,
                    rgba,
                    blend,
                } => self.stroke_rect(*x, *y, *w, *h, *rgba, *blend),
                RenderCommand::BlitSprite {
                    texture,
                    src,
                    dst_x,
                    dst_y,
                    flip_x,
                    alpha,
                    blend,
                } => {
                    if let Some(entry) = cache.get(*texture) {
                        self.blit_entry(entry, *src, *dst_x, *dst_y, *flip_x, *alpha, *blend);
                    }
                }
                RenderCommand::DrawText {
                    text,
                    x,
                    y,
                    rgba,
                    scale,
                    shadow,
                } => {
                    let s = (*scale).max(1);
                    if *shadow {
                        self.draw_text_raw(text, *x + s, *y + s, TEXT_SHADOW, s);
                    }
                    self.draw_text_raw(text, *x, *y, *rgba, s);
                }
                RenderCommand::DrawTextOpaque {
                    text,
                    x,
                    y,
                    bg_bgr,
                    fg_bgr,
                    scale,
                } => {
                    if text.is_empty() {
                        continue;
                    }
                    let s = (*scale).max(1);
                    self.fill_rect(
                        *x,
                        *y,
                        (text.len() as i32) * 8 * s,
                        GLYPH_ROWS as i32 * s,
                        pack_bgr(*bg_bgr),
                        BlendMode::Opaque,
                    );
                    self.draw_text_raw(text, *x, *y, pack_bgr(*fg_bgr), s);
                }
            }
        }
        self.settle_all();
    }
}
