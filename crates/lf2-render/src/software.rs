//! Fast `RowSpanSprite` software rasterizer targeting a `794 × 550` RGBA8888 framebuffer
//! (`1,746,800` bytes, zero `unsafe`).

use crate::bmp::{encode_bmp_24bpp_dims, pack_rgba, unpack_rgba, BmpError, RgbaImage};
use crate::cache::{TextureCache, TextureEntry};
use crate::command::{BlendMode, RenderCommand};
use crate::font8x8::glyph_8x8;
use crate::sprite::{clip_blit_rect, Rect, RowSpanSprite};
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};

/// Exact `/ 255` rounding channel blend (`(s * a + d * (255 - a) + 127) / 255`).
#[inline(always)]
fn blend_channel(dst: u8, src: u8, alpha: u8) -> u8 {
    let a = u32::from(alpha);
    let inv = 255 - a;
    let t = u32::from(src) * a + u32::from(dst) * inv + 128;
    ((t + (t >> 8)) >> 8) as u8
}

#[inline(always)]
fn mul_alpha(a: u8, b: u8) -> u8 {
    if b == 255 {
        return a;
    }
    if a == 255 {
        return b;
    }
    let t = u32::from(a) * u32::from(b) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// Deterministic software framebuffer rasterizer (`794 × 550` RGBA8888 by default).
#[derive(Clone, Debug)]
pub struct Software794x550Renderer {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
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
        let r = ((rgb24 >> 16) & 0xFF) as u8;
        let g = ((rgb24 >> 8) & 0xFF) as u8;
        let b = (rgb24 & 0xFF) as u8;
        for px in self.rgba.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn write_pixel(&mut self, x: usize, y: usize, r: u8, g: u8, b: u8, a: u8, blend: BlendMode) {
        let off = (y * (self.width as usize) + x) * 4;
        match blend {
            BlendMode::Opaque => {
                self.rgba[off] = r;
                self.rgba[off + 1] = g;
                self.rgba[off + 2] = b;
                self.rgba[off + 3] = 255;
            }
            BlendMode::Alpha => {
                if a == 255 {
                    self.rgba[off] = r;
                    self.rgba[off + 1] = g;
                    self.rgba[off + 2] = b;
                    self.rgba[off + 3] = 255;
                } else if a > 0 {
                    self.rgba[off] = blend_channel(self.rgba[off], r, a);
                    self.rgba[off + 1] = blend_channel(self.rgba[off + 1], g, a);
                    self.rgba[off + 2] = blend_channel(self.rgba[off + 2], b, a);
                    self.rgba[off + 3] = 255;
                }
            }
            BlendMode::Additive => {
                if a > 0 {
                    let sr = if a == 255 { r } else { mul_alpha(r, a) };
                    let sg = if a == 255 { g } else { mul_alpha(g, a) };
                    let sb = if a == 255 { b } else { mul_alpha(b, a) };
                    self.rgba[off] = self.rgba[off].saturating_add(sr);
                    self.rgba[off + 1] = self.rgba[off + 1].saturating_add(sg);
                    self.rgba[off + 2] = self.rgba[off + 2].saturating_add(sb);
                    self.rgba[off + 3] = 255;
                }
            }
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: u32, blend: BlendMode) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.max(0).min(self.width as i32) as usize;
        let y0 = y.max(0).min(self.height as i32) as usize;
        let x1 = x.saturating_add(w).max(0).min(self.width as i32) as usize;
        let y1 = y.saturating_add(h).max(0).min(self.height as i32) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let (r, g, b, a) = unpack_rgba(rgba);
        let fb_w = self.width as usize;
        for py in y0..y1 {
            let row_start = (py * fb_w + x0) * 4;
            let row_end = (py * fb_w + x1) * 4;
            match blend {
                BlendMode::Opaque => {
                    for px in self.rgba[row_start..row_end].chunks_exact_mut(4) {
                        px[0] = r;
                        px[1] = g;
                        px[2] = b;
                        px[3] = 255;
                    }
                }
                BlendMode::Alpha => {
                    if a == 255 {
                        for px in self.rgba[row_start..row_end].chunks_exact_mut(4) {
                            px[0] = r;
                            px[1] = g;
                            px[2] = b;
                            px[3] = 255;
                        }
                    } else if a > 0 {
                        for px in self.rgba[row_start..row_end].chunks_exact_mut(4) {
                            px[0] = blend_channel(px[0], r, a);
                            px[1] = blend_channel(px[1], g, a);
                            px[2] = blend_channel(px[2], b, a);
                            px[3] = 255;
                        }
                    }
                }
                BlendMode::Additive => {
                    if a > 0 {
                        let sr = mul_alpha(r, a);
                        let sg = mul_alpha(g, a);
                        let sb = mul_alpha(b, a);
                        for px in self.rgba[row_start..row_end].chunks_exact_mut(4) {
                            px[0] = px[0].saturating_add(sr);
                            px[1] = px[1].saturating_add(sg);
                            px[2] = px[2].saturating_add(sb);
                            px[3] = 255;
                        }
                    }
                }
            }
        }
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: u32, blend: BlendMode) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.fill_rect(x, y, w, 1, rgba, blend);
        if h > 1 {
            self.fill_rect(x, y + h - 1, w, 1, rgba, blend);
        }
        if h > 2 {
            self.fill_rect(x, y + 1, 1, h - 2, rgba, blend);
            if w > 1 {
                self.fill_rect(x + w - 1, y + 1, 1, h - 2, rgba, blend);
            }
        }
    }

    fn blit_row_span(
        &mut self,
        sprite: &RowSpanSprite,
        dst: Rect,
        src: Rect,
        flip_x: bool,
        alpha_mod: u8,
        blend: BlendMode,
    ) {
        let sx1 = src.x.max(0) as usize;
        let sx2 = (src.x + src.w).min(sprite.width as i32).max(0) as usize;
        if sx1 >= sx2 {
            return;
        }
        let rows = dst.h.min(src.h).max(0) as usize;
        let dst_x0 = dst.x as usize;
        let dst_y0 = dst.y as usize;
        let src_w = sx2 - sx1;

        for row in 0..rows {
            let sy = src.y + row as i32;
            if sy < 0 || sy >= sprite.height as i32 {
                continue;
            }
            let dy = dst_y0 + row;
            for span in sprite.row_spans(sy as usize) {
                let sp_start = usize::from(span.x_offset);
                let sp_end = sp_start + usize::from(span.len);
                let ov_start = sp_start.max(sx1);
                let ov_end = sp_end.min(sx2);
                if ov_start >= ov_end {
                    continue;
                }
                let tex_base = span.texel_start as usize + (ov_start - sp_start);
                let count = ov_end - ov_start;
                let tex_slice = &sprite.texels[tex_base..tex_base + count];

                if !flip_x {
                    let dx_base = dst_x0 + (ov_start - sx1);
                    for (i, &px) in tex_slice.iter().enumerate() {
                        let (r, g, b, a) = unpack_rgba(px);
                        let eff_a = mul_alpha(a, alpha_mod);
                        self.write_pixel(dx_base + i, dy, r, g, b, eff_a, blend);
                    }
                } else {
                    // Flipped: source pixel at `sx` maps to `dst_x0 + (sx2 - 1 - sx)`
                    let dx_right = dst_x0 + (src_w - 1) - (ov_start - sx1);
                    for (i, &px) in tex_slice.iter().enumerate() {
                        let (r, g, b, a) = unpack_rgba(px);
                        let eff_a = mul_alpha(a, alpha_mod);
                        self.write_pixel(dx_right - i, dy, r, g, b, eff_a, blend);
                    }
                }
            }
        }
    }

    fn blit_image(
        &mut self,
        img: &RgbaImage,
        dst: Rect,
        src: Rect,
        flip_x: bool,
        alpha_mod: u8,
        blend: BlendMode,
    ) {
        let rows = dst.h.min(src.h).max(0) as usize;
        let cols = dst.w.min(src.w).max(0) as usize;
        let iw = img.width as i32;
        let ih = img.height as i32;
        let dst_x0 = dst.x as usize;
        let dst_y0 = dst.y as usize;

        for row in 0..rows {
            let sy = src.y + row as i32;
            if sy < 0 || sy >= ih {
                continue;
            }
            let s_row = (sy as usize) * (img.width as usize);
            let dy = dst_y0 + row;
            for col in 0..cols {
                let sx = if flip_x {
                    src.x + src.w - 1 - col as i32
                } else {
                    src.x + col as i32
                };
                if sx < 0 || sx >= iw {
                    continue;
                }
                let px = img.pixels[s_row + sx as usize];
                let (r, g, b, a) = unpack_rgba(px);
                let eff_a = if blend == BlendMode::Opaque {
                    255
                } else {
                    mul_alpha(a, alpha_mod)
                };
                self.write_pixel(dst_x0 + col, dy, r, g, b, eff_a, blend);
            }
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
        let full_src = src.unwrap_or_else(|| Rect::new(0, 0, entry.width as i32, entry.height as i32));
        let Some((clipped_dst, clipped_src)) = clip_blit_rect(
            dst_x,
            dst_y,
            full_src,
            self.width as i32,
            self.height as i32,
            flip_x,
        ) else {
            return;
        };

        if blend != BlendMode::Opaque {
            if let Some(ref rs) = entry.row_span {
                self.blit_row_span(rs, clipped_dst, clipped_src, flip_x, alpha, blend);
                return;
            }
        }
        self.blit_image(&entry.image, clipped_dst, clipped_src, flip_x, alpha, blend);
    }

    fn draw_text_raw(&mut self, text: &str, x: i32, y: i32, rgba: u32, scale: i32) {
        let s = scale.max(1);
        let mut cur_x = x;
        let mut cur_y = y;
        for ch in text.bytes() {
            if ch == b'\n' {
                cur_x = x;
                cur_y += 10 * s;
                continue;
            }
            let glyph = glyph_8x8(ch);
            for (row, &bits) in glyph.iter().enumerate() {
                if bits == 0 {
                    continue;
                }
                for col in 0..8 {
                    if (bits & (0x80 >> col)) != 0 {
                        if s == 1 {
                            let px = cur_x + col;
                            let py = cur_y + row as i32;
                            if px >= 0
                                && py >= 0
                                && px < self.width as i32
                                && py < self.height as i32
                            {
                                let (r, g, b, a) = unpack_rgba(rgba);
                                self.write_pixel(
                                    px as usize,
                                    py as usize,
                                    r,
                                    g,
                                    b,
                                    a,
                                    BlendMode::Alpha,
                                );
                            }
                        } else {
                            self.fill_rect(
                                cur_x + col * s,
                                cur_y + (row as i32) * s,
                                s,
                                s,
                                rgba,
                                BlendMode::Alpha,
                            );
                        }
                    }
                }
            }
            cur_x += 8 * s;
        }
    }

    /// Executes a unified `&[RenderCommand]` frame stream into the RGBA8888 framebuffer.
    pub fn execute_commands(&mut self, cmds: &[RenderCommand], cache: &TextureCache) {
        for cmd in cmds {
            match cmd {
                RenderCommand::Clear { rgb24 } => self.clear_rgb24(*rgb24),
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
                RenderCommand::DrawAtlasQuad {
                    x,
                    y,
                    w,
                    h,
                    tint_rgba,
                    blend,
                    ..
                } => {
                    // Fallback solid quad when rendering raw GPU atlas quads without GPU texture layers
                    self.fill_rect(
                        i32::from(*x),
                        i32::from(*y),
                        i32::from(*w),
                        i32::from(*h),
                        *tint_rgba,
                        *blend,
                    );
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
                        self.draw_text_raw(
                            text,
                            *x + s,
                            *y + s,
                            pack_rgba(10, 10, 20, 255),
                            s,
                        );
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
                    let bg_rgba = pack_rgba(
                        (*bg_bgr & 0xFF) as u8,
                        ((*bg_bgr >> 8) & 0xFF) as u8,
                        ((*bg_bgr >> 16) & 0xFF) as u8,
                        255,
                    );
                    let fg_rgba = pack_rgba(
                        (*fg_bgr & 0xFF) as u8,
                        ((*fg_bgr >> 8) & 0xFF) as u8,
                        ((*fg_bgr >> 16) & 0xFF) as u8,
                        255,
                    );
                    self.fill_rect(
                        *x,
                        *y,
                        (text.len() as i32) * 8 * s,
                        8 * s,
                        bg_rgba,
                        BlendMode::Opaque,
                    );
                    self.draw_text_raw(text, *x, *y, fg_rgba, s);
                }
            }
        }
    }
}
