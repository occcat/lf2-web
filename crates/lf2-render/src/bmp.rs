//! Zero-dependency tolerant BMP decoder (1/4/8/16/24/32bpp `BI_RGB`, 4bpp `BI_RLE4`,
//! 8bpp `BI_RLE8`, `BI_BITFIELDS`, bottom-up & top-down, transparent Zstd/zlib wrapper)
//! and 24bpp/8bpp/32bpp BMP encoders.

use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
use lf2_data::{decompress_zlib, decompress_zstd, is_zlib, is_zstd};
use std::fmt;

/// Errors returned while decoding or encoding BMP images.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BmpError {
    InvalidHeader,
    InvalidDimensions { width: i32, height: i32 },
    UnsupportedFormat { bpp: u16, compression: u32 },
    TruncatedData(&'static str),
    Decompression(String),
    InvalidBufferLength { expected: usize, actual: usize },
}

impl fmt::Display for BmpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHeader => write!(f, "invalid BMP header"),
            Self::InvalidDimensions { width, height } => {
                write!(f, "invalid BMP dimensions: {width}x{height}")
            }
            Self::UnsupportedFormat { bpp, compression } => {
                write!(
                    f,
                    "unsupported BMP format: bpp={bpp}, compression={compression}"
                )
            }
            Self::TruncatedData(ctx) => write!(f, "truncated BMP data ({ctx})"),
            Self::Decompression(msg) => write!(f, "compressed BMP unwrap failed: {msg}"),
            Self::InvalidBufferLength { expected, actual } => {
                write!(
                    f,
                    "RGBA buffer length mismatch: expected {expected}, got {actual}"
                )
            }
        }
    }
}

impl std::error::Error for BmpError {}

/// Packs `(r, g, b, a)` into canonical RGBA8888 `u32` (`r | (g << 8) | (b << 16) | (a << 24)`).
///
/// Bit 31 (`0x8000_0000`) is the high bit of the alpha channel, preserving the exact
/// single-pass solid-silhouette predicate used by `smooth_sprite_edges`.
#[inline(always)]
pub const fn pack_rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | ((a as u32) << 24)
}

/// Packs a `0x00RRGGBB` 24-bit color and alpha byte into canonical RGBA8888 `u32`.
#[inline(always)]
pub const fn pack_rgb24(rgb24: u32, a: u8) -> u32 {
    let r = ((rgb24 >> 16) & 0xFF) as u8;
    let g = ((rgb24 >> 8) & 0xFF) as u8;
    let b = (rgb24 & 0xFF) as u8;
    pack_rgba(r, g, b, a)
}

/// Unpacks canonical RGBA8888 `u32` into `(r, g, b, a)`.
#[inline(always)]
pub const fn unpack_rgba(px: u32) -> (u8, u8, u8, u8) {
    (
        (px & 0xFF) as u8,
        ((px >> 8) & 0xFF) as u8,
        ((px >> 16) & 0xFF) as u8,
        ((px >> 24) & 0xFF) as u8,
    )
}

/// Extracts `0x00RRGGBB` from a canonical RGBA8888 `u32`.
#[inline(always)]
pub const fn rgba_to_rgb24(px: u32) -> u32 {
    let (r, g, b, _) = unpack_rgba(px);
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Decoded RGBA8888 image stored as packed `u32` pixels (`r | g<<8 | b<<16 | a<<24`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

impl RgbaImage {
    pub fn new_filled(width: u32, height: u32, pixel: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![pixel; (width as usize) * (height as usize)],
        }
    }

    #[inline]
    pub fn get_pixel(&self, x: u32, y: u32) -> u32 {
        self.pixels[(y as usize) * (self.width as usize) + (x as usize)]
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, px: u32) {
        self.pixels[(y as usize) * (self.width as usize) + (x as usize)] = px;
    }

    /// Whether every pixel has full alpha.
    pub fn is_opaque(&self) -> bool {
        self.pixels.iter().all(|&px| px >> 24 == 255)
    }

    /// Converts packed pixels into tightly-packed `[R, G, B, A, ...]` bytes.
    pub fn to_rgba_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for &px in &self.pixels {
            let (r, g, b, a) = unpack_rgba(px);
            out.push(r);
            out.push(g);
            out.push(b);
            out.push(a);
        }
        out
    }
}

#[inline(always)]
fn read_u16_le(bytes: &[u8], off: usize) -> Result<u16, BmpError> {
    let slice = bytes
        .get(off..off + 2)
        .ok_or(BmpError::TruncatedData("u16 header field"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline(always)]
fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, BmpError> {
    let slice = bytes
        .get(off..off + 4)
        .ok_or(BmpError::TruncatedData("u32 header field"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline(always)]
fn read_i32_le(bytes: &[u8], off: usize) -> Result<i32, BmpError> {
    let slice = bytes
        .get(off..off + 4)
        .ok_or(BmpError::TruncatedData("i32 header field"))?;
    Ok(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline(always)]
fn pack_bmp_rgb(r: u8, g: u8, b: u8, color_key_black: bool) -> u32 {
    if color_key_black && r == 0 && g == 0 && b == 0 {
        0
    } else {
        pack_rgba(r, g, b, 255)
    }
}

#[inline]
fn extract_masked_channel(val: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_v = mask >> shift;
    if max_v == 0 {
        return 0;
    }
    let raw = (val & mask) >> shift;
    ((u64::from(raw) * 255 + u64::from(max_v) / 2) / u64::from(max_v)) as u8
}

/// Transparently unwraps Zstd (`0xFD2FB528`) or RFC 1950 zlib wrappers, then decodes a BMP.
///
/// Supports 1/4/8/16/24/32bpp `BI_RGB`, 4bpp `BI_RLE4`, 8bpp `BI_RLE8`, and 16/32bpp
/// `BI_BITFIELDS`, both bottom-up and top-down. Paletted (`< 24bpp`) images are converted
/// to RGB888 prior to `RGB(0, 0, 0)` color-keying so near-black pixels like `(4, 4, 4)`
/// remain opaque (`alpha = 255`).
pub fn decode_bmp(raw: &[u8], color_key_black: bool) -> Result<RgbaImage, BmpError> {
    let owned_unpacked;
    let bytes: &[u8] = if is_zstd(raw) {
        owned_unpacked =
            decompress_zstd(raw).map_err(|e| BmpError::Decompression(e.to_string()))?;
        &owned_unpacked
    } else if is_zlib(raw) {
        match decompress_zlib(raw) {
            Ok(v) => {
                owned_unpacked = v;
                &owned_unpacked
            }
            Err(_) => raw,
        }
    } else {
        raw
    };

    if bytes.len() < 26 || &bytes[0..2] != b"BM" {
        return Err(BmpError::InvalidHeader);
    }

    let data_off = read_u32_le(bytes, 10)? as usize;
    let dib_sz = read_u32_le(bytes, 14)? as usize;
    if 14 + dib_sz > bytes.len() {
        return Err(BmpError::TruncatedData("DIB header"));
    }

    let (w_i, h_i, bpp, comp, clr_used, palette_entry_bytes) = if dib_sz == 12 {
        // BITMAPCOREHEADER (OS/2 1.x)
        let w = i32::from(read_u16_le(bytes, 18)?);
        let h = i32::from(read_u16_le(bytes, 20)?);
        let bpp = read_u16_le(bytes, 24)?;
        (w, h, bpp, 0u32, 0usize, 3usize)
    } else if dib_sz >= 40 {
        let w = read_i32_le(bytes, 18)?;
        let h = read_i32_le(bytes, 22)?;
        let bpp = read_u16_le(bytes, 28)?;
        let comp = read_u32_le(bytes, 30)?;
        let clr_used = read_u32_le(bytes, 46)? as usize;
        (w, h, bpp, comp, clr_used, 4usize)
    } else {
        return Err(BmpError::InvalidHeader);
    };

    if w_i <= 0 || h_i == 0 || w_i > 16384 || h_i.unsigned_abs() > 16384 {
        return Err(BmpError::InvalidDimensions {
            width: w_i,
            height: h_i,
        });
    }
    let w = w_i as usize;
    let h = h_i.unsigned_abs() as usize;
    let top_down = h_i < 0;
    let mut pixels = vec![0u32; w * h];

    // Always 256 entries, so that indexing with a byte needs no bounds check.
    let read_palette = |max_entries: usize| -> Result<[u32; 256], BmpError> {
        let pal_off = 14 + dib_sz;
        let count = if clr_used == 0 {
            max_entries
        } else {
            clr_used.min(max_entries)
        };
        let mut pal = [pack_bmp_rgb(0, 0, 0, color_key_black); 256];
        for (i, slot) in pal.iter_mut().take(count).enumerate() {
            let o = pal_off + i * palette_entry_bytes;
            if o + 3 > bytes.len() {
                return Err(BmpError::TruncatedData("palette"));
            }
            // Palette bytes are stored B, G, R (, reserved)
            *slot = pack_bmp_rgb(bytes[o + 2], bytes[o + 1], bytes[o], color_key_black);
        }
        Ok(pal)
    };

    match (bpp, comp) {
        (1, 0) => {
            let pal = read_palette(2)?;
            let row_bytes = w.div_ceil(8);
            let stride = (row_bytes + 3) & !3;
            for y_bmp in 0..h {
                let row_off = data_off + y_bmp * stride;
                if row_off + row_bytes > bytes.len() {
                    return Err(BmpError::TruncatedData("1bpp BI_RGB"));
                }
                let dst_y = if top_down { y_bmp } else { h - 1 - y_bmp };
                let dst_row = &mut pixels[dst_y * w..(dst_y + 1) * w];
                for (x, dst_px) in dst_row.iter_mut().enumerate() {
                    let byte = bytes[row_off + (x >> 3)];
                    let bit = (byte >> (7 - (x & 7))) & 1;
                    *dst_px = pal[bit as usize];
                }
            }
        }
        (4, 0) => {
            let pal = read_palette(16)?;
            let row_bytes = w.div_ceil(2);
            let stride = (row_bytes + 3) & !3;
            for y_bmp in 0..h {
                let row_off = data_off + y_bmp * stride;
                if row_off + row_bytes > bytes.len() {
                    return Err(BmpError::TruncatedData("4bpp BI_RGB"));
                }
                let dst_y = if top_down { y_bmp } else { h - 1 - y_bmp };
                let dst_row = &mut pixels[dst_y * w..(dst_y + 1) * w];
                for (x, dst_px) in dst_row.iter_mut().enumerate() {
                    let byte = bytes[row_off + (x >> 1)];
                    let idx = if (x & 1) == 0 { byte >> 4 } else { byte & 0x0F };
                    *dst_px = pal[idx as usize];
                }
            }
        }
        (4, 2) => {
            // BI_RLE4
            let pal = read_palette(16)?;
            let mut p = data_off;
            let mut x = 0usize;
            let mut y = 0usize;
            while p + 1 < bytes.len() {
                let count = bytes[p];
                let val = bytes[p + 1];
                p += 2;
                if count > 0 {
                    let hi = pal[(val >> 4) as usize];
                    let lo = pal[(val & 0x0F) as usize];
                    if y < h {
                        let dst_y = if top_down { y } else { h - 1 - y };
                        for i in 0..usize::from(count) {
                            if x < w {
                                pixels[dst_y * w + x] = if (i & 1) == 0 { hi } else { lo };
                            }
                            x += 1;
                        }
                    }
                } else {
                    match val {
                        0 => {
                            x = 0;
                            y += 1;
                        }
                        1 => break,
                        2 => {
                            if p + 1 >= bytes.len() {
                                break;
                            }
                            x += usize::from(bytes[p]);
                            y += usize::from(bytes[p + 1]);
                            p += 2;
                        }
                        n => {
                            let n = usize::from(n);
                            let byte_cnt = n.div_ceil(2);
                            if p + byte_cnt > bytes.len() {
                                return Err(BmpError::TruncatedData("4bpp BI_RLE4 absolute"));
                            }
                            if y < h {
                                let dst_y = if top_down { y } else { h - 1 - y };
                                for i in 0..n {
                                    let b = bytes[p + (i >> 1)];
                                    let idx = if (i & 1) == 0 { b >> 4 } else { b & 0x0F };
                                    if x < w {
                                        pixels[dst_y * w + x] = pal[idx as usize];
                                    }
                                    x += 1;
                                }
                            }
                            p += byte_cnt + (byte_cnt & 1);
                        }
                    }
                }
            }
        }
        (8, 0) => {
            let pal = read_palette(256)?;
            let stride = (w + 3) & !3;
            for y_bmp in 0..h {
                let row_off = data_off + y_bmp * stride;
                if row_off + w > bytes.len() {
                    return Err(BmpError::TruncatedData("8bpp BI_RGB"));
                }
                let dst_y = if top_down { y_bmp } else { h - 1 - y_bmp };
                let dst_row = &mut pixels[dst_y * w..(dst_y + 1) * w];
                let src_row = &bytes[row_off..row_off + w];
                for (dst_px, &index) in dst_row.iter_mut().zip(src_row) {
                    *dst_px = pal[usize::from(index)];
                }
            }
        }
        (8, 1) => {
            // BI_RLE8 (used by all 64 stock LF2 UI bitmaps)
            let pal = read_palette(256)?;
            let mut p = data_off;
            let mut x = 0usize;
            let mut y = 0usize;
            while p + 1 < bytes.len() {
                let count = bytes[p];
                let val = bytes[p + 1];
                p += 2;
                if count > 0 {
                    let color = pal[val as usize];
                    if y < h {
                        let dst_y = if top_down { y } else { h - 1 - y };
                        for _ in 0..count {
                            if x < w {
                                pixels[dst_y * w + x] = color;
                            }
                            x += 1;
                        }
                    }
                } else {
                    match val {
                        0 => {
                            x = 0;
                            y += 1;
                        }
                        1 => break,
                        2 => {
                            if p + 1 >= bytes.len() {
                                break;
                            }
                            x += usize::from(bytes[p]);
                            y += usize::from(bytes[p + 1]);
                            p += 2;
                        }
                        n => {
                            let n = usize::from(n);
                            if p + n > bytes.len() {
                                return Err(BmpError::TruncatedData("8bpp BI_RLE8 absolute"));
                            }
                            if y < h {
                                let dst_y = if top_down { y } else { h - 1 - y };
                                for i in 0..n {
                                    if x < w {
                                        pixels[dst_y * w + x] = pal[bytes[p + i] as usize];
                                    }
                                    x += 1;
                                }
                            }
                            p += n + (n & 1);
                        }
                    }
                }
            }
        }
        (16, 0) | (16, 3) => {
            let (r_mask, g_mask, b_mask) = if comp == 3 {
                let mask_off = if dib_sz >= 52 { 54 } else { 14 + dib_sz };
                (
                    read_u32_le(bytes, mask_off)?,
                    read_u32_le(bytes, mask_off + 4)?,
                    read_u32_le(bytes, mask_off + 8)?,
                )
            } else {
                (0x7C00, 0x03E0, 0x001F)
            };
            let stride = (w * 2 + 3) & !3;
            for y_bmp in 0..h {
                let row_off = data_off + y_bmp * stride;
                if row_off + w * 2 > bytes.len() {
                    return Err(BmpError::TruncatedData("16bpp"));
                }
                let dst_y = if top_down { y_bmp } else { h - 1 - y_bmp };
                let dst_row = &mut pixels[dst_y * w..(dst_y + 1) * w];
                for (x, dst_px) in dst_row.iter_mut().enumerate() {
                    let s = row_off + x * 2;
                    let v = u32::from(u16::from_le_bytes([bytes[s], bytes[s + 1]]));
                    let r = extract_masked_channel(v, r_mask);
                    let g = extract_masked_channel(v, g_mask);
                    let b = extract_masked_channel(v, b_mask);
                    *dst_px = pack_bmp_rgb(r, g, b, color_key_black);
                }
            }
        }
        (24, 0) => {
            let stride = (w * 3 + 3) & !3;
            for y_bmp in 0..h {
                let row_off = data_off + y_bmp * stride;
                if row_off + w * 3 > bytes.len() {
                    return Err(BmpError::TruncatedData("24bpp BI_RGB"));
                }
                let dst_y = if top_down { y_bmp } else { h - 1 - y_bmp };
                let dst_row = &mut pixels[dst_y * w..(dst_y + 1) * w];
                let src = &bytes[row_off..row_off + w * 3];
                for (dst_px, bgr) in dst_row.iter_mut().zip(src.chunks_exact(3)) {
                    *dst_px = pack_bmp_rgb(bgr[2], bgr[1], bgr[0], color_key_black);
                }
            }
        }
        (32, 0) | (32, 3) => {
            let (r_mask, g_mask, b_mask) = if comp == 3 {
                let mask_off = if dib_sz >= 52 { 54 } else { 14 + dib_sz };
                (
                    read_u32_le(bytes, mask_off)?,
                    read_u32_le(bytes, mask_off + 4)?,
                    read_u32_le(bytes, mask_off + 8)?,
                )
            } else {
                (0x00FF_0000, 0x0000_FF00, 0x0000_00FF)
            };
            let stride = w * 4;
            for y_bmp in 0..h {
                let row_off = data_off + y_bmp * stride;
                if row_off + stride > bytes.len() {
                    return Err(BmpError::TruncatedData("32bpp"));
                }
                let dst_y = if top_down { y_bmp } else { h - 1 - y_bmp };
                let dst_row = &mut pixels[dst_y * w..(dst_y + 1) * w];
                let src = &bytes[row_off..row_off + stride];
                for (dst_px, bgra) in dst_row.iter_mut().zip(src.chunks_exact(4)) {
                    if comp == 0 {
                        // Windows/SDL XRGB8888 BMPs store BGRX with unused alpha byte.
                        *dst_px = pack_bmp_rgb(bgra[2], bgra[1], bgra[0], color_key_black);
                    } else {
                        let v = u32::from_le_bytes([bgra[0], bgra[1], bgra[2], bgra[3]]);
                        let r = extract_masked_channel(v, r_mask);
                        let g = extract_masked_channel(v, g_mask);
                        let b = extract_masked_channel(v, b_mask);
                        *dst_px = pack_bmp_rgb(r, g, b, color_key_black);
                    }
                }
            }
        }
        _ => {
            return Err(BmpError::UnsupportedFormat {
                bpp,
                compression: comp,
            })
        }
    }

    Ok(RgbaImage {
        width: w as u32,
        height: h as u32,
        pixels,
    })
}

/// Encodes an RGBA8888 byte buffer (`width * height * 4` bytes) into a standard bottom-up
/// 24bpp `BI_RGB` BMP file (used by `qa_visual_result` `/frame-N.bmp` and tests).
pub fn encode_bmp_24bpp_dims(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, BmpError> {
    let w = width as usize;
    let h = height as usize;
    let expected = w.saturating_mul(h).saturating_mul(4);
    if rgba.len() != expected {
        return Err(BmpError::InvalidBufferLength {
            expected,
            actual: rgba.len(),
        });
    }
    let stride = (w * 3 + 3) & !3;
    let pixel_bytes = stride * h;
    let file_size = 54 + pixel_bytes;
    let mut out = Vec::with_capacity(file_size);

    // BITMAPFILEHEADER (14 bytes)
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let pad = stride - w * 3;
    for y_bmp in 0..h {
        let src_y = h - 1 - y_bmp;
        let row = &rgba[src_y * w * 4..(src_y + 1) * w * 4];
        for x in 0..w {
            let s = x * 4;
            out.push(row[s + 2]); // B
            out.push(row[s + 1]); // G
            out.push(row[s]); // R
        }
        if pad > 0 {
            out.resize(out.len() + pad, 0);
        }
    }
    Ok(out)
}

/// Encodes a standard `794 × 550` RGBA8888 framebuffer (`1,746,800` bytes) to 24bpp BMP.
pub fn encode_bmp_24bpp(rgba_794x550: &[u8]) -> Result<Vec<u8>, BmpError> {
    encode_bmp_24bpp_dims(WINDOW_WIDTH as u32, WINDOW_HEIGHT as u32, rgba_794x550)
}

/// Encodes a paletted 8bpp `BI_RGB` BMP (useful for deterministic unit tests).
pub fn encode_bmp_8bpp(
    width: u32,
    height: u32,
    palette_rgb: &[(u8, u8, u8)],
    indices: &[u8],
) -> Result<Vec<u8>, BmpError> {
    let w = width as usize;
    let h = height as usize;
    let expected = w.saturating_mul(h);
    if indices.len() != expected {
        return Err(BmpError::InvalidBufferLength {
            expected,
            actual: indices.len(),
        });
    }
    let pal_count = palette_rgb.len().clamp(1, 256);
    let data_off = 54 + pal_count * 4;
    let stride = (w + 3) & !3;
    let pixel_bytes = stride * h;
    let file_size = data_off + pixel_bytes;
    let mut out = Vec::with_capacity(file_size);

    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(data_off as u32).to_le_bytes());

    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&(pal_count as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    for &(r, g, b) in palette_rgb.iter().take(pal_count) {
        out.push(b);
        out.push(g);
        out.push(r);
        out.push(0);
    }

    let pad = stride - w;
    for y_bmp in 0..h {
        let src_y = h - 1 - y_bmp;
        out.extend_from_slice(&indices[src_y * w..(src_y + 1) * w]);
        if pad > 0 {
            out.resize(out.len() + pad, 0);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_data::ZSTD_MAGIC;

    #[test]
    fn roundtrip_24bpp_8bpp_and_colorkey_preserves_near_black() {
        let mut rgba = vec![0u8; 4 * 2 * 4];
        // Row 0: pure black (0,0,0), near-black (4,4,4), red (255,0,0), green (0,255,0)
        let cols: [(u8, u8, u8); 4] = [(0, 0, 0), (4, 4, 4), (255, 0, 0), (0, 255, 0)];
        for (x, &(r, g, b)) in cols.iter().enumerate() {
            rgba[x * 4] = r;
            rgba[x * 4 + 1] = g;
            rgba[x * 4 + 2] = b;
            rgba[x * 4 + 3] = 255;
        }
        // Row 1: blue
        for x in 0..4 {
            let o = (4 + x) * 4;
            rgba[o + 2] = 255;
            rgba[o + 3] = 255;
        }

        let bmp24 = encode_bmp_24bpp_dims(4, 2, &rgba).unwrap();
        let dec_keyed = decode_bmp(&bmp24, true).unwrap();
        assert_eq!(dec_keyed.width, 4);
        assert_eq!(dec_keyed.height, 2);
        assert_eq!(dec_keyed.get_pixel(0, 0), 0); // RGB(0,0,0) keyed transparent
        assert_eq!(dec_keyed.get_pixel(1, 0), pack_rgba(4, 4, 4, 255)); // (4,4,4) stays opaque!
        assert_eq!(dec_keyed.get_pixel(2, 0), pack_rgba(255, 0, 0, 255));
        assert_eq!(dec_keyed.get_pixel(3, 1), pack_rgba(0, 0, 255, 255));

        let dec_opaque = decode_bmp(&bmp24, false).unwrap();
        assert_eq!(dec_opaque.get_pixel(0, 0), pack_rgba(0, 0, 0, 255));

        // Paletted 8bpp with near-black entry
        let pal = [(0, 0, 0), (4, 4, 4), (255, 0, 0)];
        let bmp8 = encode_bmp_8bpp(3, 1, &pal, &[0, 1, 2]).unwrap();
        let dec8 = decode_bmp(&bmp8, true).unwrap();
        assert_eq!(dec8.get_pixel(0, 0), 0);
        assert_eq!(dec8.get_pixel(1, 0), pack_rgba(4, 4, 4, 255));
        assert_eq!(dec8.get_pixel(2, 0), pack_rgba(255, 0, 0, 255));

        // Transparent Zstd raw-block wrapper around BMP
        let mut zstd_wrapped = Vec::new();
        zstd_wrapped.extend_from_slice(&ZSTD_MAGIC);
        zstd_wrapped.push(0x20); // single segment, 1B FCS
        zstd_wrapped.push(bmp8.len() as u8);
        let blk_hdr = ((bmp8.len() as u32) << 3) | 1;
        zstd_wrapped.push((blk_hdr & 0xFF) as u8);
        zstd_wrapped.push(((blk_hdr >> 8) & 0xFF) as u8);
        zstd_wrapped.push(((blk_hdr >> 16) & 0xFF) as u8);
        zstd_wrapped.extend_from_slice(&bmp8);
        let dec_zstd = decode_bmp(&zstd_wrapped, true).unwrap();
        assert_eq!(dec_zstd, dec8);
    }

    #[test]
    fn decodes_1bpp_4bpp_and_rle8_synthetics() {
        // 1bpp 2x1: black then white
        let mut b1 = vec![0u8; 54 + 8 + 4];
        let b1_len = b1.len() as u32;
        b1[0..2].copy_from_slice(b"BM");
        b1[2..6].copy_from_slice(&b1_len.to_le_bytes());
        b1[10..14].copy_from_slice(&62u32.to_le_bytes());
        b1[14..18].copy_from_slice(&40u32.to_le_bytes());
        b1[18..22].copy_from_slice(&2i32.to_le_bytes());
        b1[22..26].copy_from_slice(&1i32.to_le_bytes());
        b1[26..28].copy_from_slice(&1u16.to_le_bytes());
        b1[28..30].copy_from_slice(&1u16.to_le_bytes());
        b1[46..50].copy_from_slice(&2u32.to_le_bytes());
        // palette[0] = (0,0,0), palette[1] = (255,255,255)
        b1[58..61].copy_from_slice(&[255, 255, 255]);
        b1[62] = 0b0100_0000; // pixel0=0, pixel1=1
        let d1 = decode_bmp(&b1, true).unwrap();
        assert_eq!(d1.get_pixel(0, 0), 0);
        assert_eq!(d1.get_pixel(1, 0), pack_rgba(255, 255, 255, 255));

        // 4bpp 2x1: index 1 (red), index 2 (green)
        let mut b4 = vec![0u8; 54 + 12 + 4];
        let b4_len = b4.len() as u32;
        b4[0..2].copy_from_slice(b"BM");
        b4[2..6].copy_from_slice(&b4_len.to_le_bytes());
        b4[10..14].copy_from_slice(&66u32.to_le_bytes());
        b4[14..18].copy_from_slice(&40u32.to_le_bytes());
        b4[18..22].copy_from_slice(&2i32.to_le_bytes());
        b4[22..26].copy_from_slice(&1i32.to_le_bytes());
        b4[26..28].copy_from_slice(&1u16.to_le_bytes());
        b4[28..30].copy_from_slice(&4u16.to_le_bytes());
        b4[46..50].copy_from_slice(&3u32.to_le_bytes());
        b4[58..61].copy_from_slice(&[0, 0, 255]); // red
        b4[62..65].copy_from_slice(&[0, 255, 0]); // green
        b4[66] = 0x12;
        let d4 = decode_bmp(&b4, true).unwrap();
        assert_eq!(d4.get_pixel(0, 0), pack_rgba(255, 0, 0, 255));
        assert_eq!(d4.get_pixel(1, 0), pack_rgba(0, 255, 0, 255));

        // 8bpp BI_RLE8 4x1: run of 2 index-1, absolute of 2 (0, 2), EOB
        let mut rle = vec![0u8; 54 + 12];
        rle[0..2].copy_from_slice(b"BM");
        rle[10..14].copy_from_slice(&66u32.to_le_bytes());
        rle[14..18].copy_from_slice(&40u32.to_le_bytes());
        rle[18..22].copy_from_slice(&4i32.to_le_bytes());
        rle[22..26].copy_from_slice(&1i32.to_le_bytes());
        rle[26..28].copy_from_slice(&1u16.to_le_bytes());
        rle[28..30].copy_from_slice(&8u16.to_le_bytes());
        rle[30..34].copy_from_slice(&1u32.to_le_bytes()); // BI_RLE8
        rle[46..50].copy_from_slice(&3u32.to_le_bytes());
        rle[58..61].copy_from_slice(&[0, 0, 255]); // 1 = red
        rle[62..65].copy_from_slice(&[255, 0, 0]); // 2 = blue
        rle.extend_from_slice(&[2, 1, 0, 2, 0, 2, 0, 1]); // 2x red, delta? wait: 0,2 is delta! Use absolute 3+!
                                                          // Fix: in BI_RLE8, 0,2 is delta (dx, dy); absolute runs require n >= 3.
        rle.truncate(66);
        rle.extend_from_slice(&[1, 1, 0, 3, 1, 0, 2, 0, 0, 1]); // 1x red, abs(red, black, blue) + pad, EOB
        let sz = rle.len() as u32;
        rle[2..6].copy_from_slice(&sz.to_le_bytes());
        let dr = decode_bmp(&rle, true).unwrap();
        assert_eq!(dr.get_pixel(0, 0), pack_rgba(255, 0, 0, 255));
        assert_eq!(dr.get_pixel(1, 0), pack_rgba(255, 0, 0, 255));
        assert_eq!(dr.get_pixel(2, 0), 0);
        assert_eq!(dr.get_pixel(3, 0), pack_rgba(0, 0, 255, 255));
    }
}
