//! Resumable texture decoding.
//!
//! The largest sprite sheets hold 3.2 million pixels, far too much work for one frame. A BMP with
//! uncompressed rows can be cut into horizontal strips that are BMPs themselves, so every strip
//! goes through the ordinary decode, smoothing and span code and only the strip has to exist as a
//! full picture. Smoothing looks at the row above and below, so strips are decoded with one extra
//! row on either side.
//!
//! Packed assets are compressed with Zstandard. Their size is read from the first block alone,
//! and for cutting them up they are unpacked once, as a whole.

use crate::bmp::{decode_bmp, BmpError, RgbaImage};
use crate::sprite::{smooth_sheet_rows, RowSpan, RowSpanSprite};
use lf2_data::{decompress_zstd, is_zstd};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};
use std::io::Read;

/// Pixels per strip, unless a single row is larger.
const STRIP_PIXELS: usize = 64 * 1024;

/// Bytes at the start of a BMP that hold its size and format.
const HEADER_BYTES: usize = 54;

/// Decoded pixels in the only form the rasterizer needs for that kind of texture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TexturePixels {
    /// No colour key: every pixel is drawn.
    Full(RgbaImage),
    /// Colour-keyed: visible runs only.
    Spans(RowSpanSprite),
}

/// Row layout of a BMP whose pixel rows can be decoded independently.
#[derive(Copy, Clone, Debug)]
struct RowLayout {
    data_off: usize,
    stride: usize,
    top_down: bool,
}

/// A texture on its way from BMP bytes to [`TexturePixels`].
#[derive(Clone, Debug)]
pub(crate) struct TextureBuild {
    width: usize,
    height: usize,
    /// `None` when the format has to be decoded in one go.
    layout: Option<RowLayout>,
    /// Sprite cell size to smooth within, or `None` to leave the pixels alone.
    cell: Option<(u32, u32)>,
    color_key: bool,
    next_row: usize,
    pixels: TexturePixels,
    strip: Vec<u8>,
    /// The BMP itself if the file is compressed, kept for all the strips.
    unpacked: Option<Vec<u8>>,
}

impl TextureBuild {
    /// Prepares decoding `raw`. Broken files are reported by [`Self::step`].
    pub(crate) fn new(raw: &[u8], color_key: bool, cell: Option<(u32, u32)>) -> Self {
        // A file that cannot be unpacked has no layout and fails in the plain decoder.
        let unpacked = is_zstd(raw).then(|| decompress_zstd(raw).ok()).flatten();
        let raw = unpacked.as_deref().unwrap_or(raw);
        let (width, height) = bmp_dimensions(raw).unwrap_or((0, 0));
        let pixels = if color_key {
            TexturePixels::Spans(RowSpanSprite {
                width: width as u32,
                height: height as u32,
                row_offsets: vec![0],
                spans: Vec::new(),
                texels: Vec::new(),
            })
        } else {
            TexturePixels::Full(RgbaImage {
                width: width as u32,
                height: height as u32,
                pixels: Vec::new(),
            })
        };
        Self {
            width,
            height,
            layout: row_layout(raw),
            cell: cell.filter(|_| color_key),
            color_key,
            next_row: 0,
            pixels,
            strip: Vec::new(),
            unpacked,
        }
    }

    /// Decodes strips of `raw` until `budget` pixels are used up, always at least one.
    /// Returns `true` once the texture is complete.
    pub(crate) fn step(&mut self, raw: &[u8], budget: &mut i64) -> Result<bool, BmpError> {
        let unpacked = self.unpacked.take();
        let done = self.decode_strips(unpacked.as_deref().unwrap_or(raw), budget);
        self.unpacked = unpacked;
        done
    }

    fn decode_strips(&mut self, raw: &[u8], budget: &mut i64) -> Result<bool, BmpError> {
        let Some(layout) = self.layout else {
            let image = decode_bmp(raw, self.color_key)?;
            *budget -= image.pixels.len() as i64;
            self.set_size(image.width as usize, image.height as usize);
            self.append(image, 0, self.height);
            return Ok(true);
        };
        loop {
            let rows = (STRIP_PIXELS / self.width.max(1)).max(1);
            let end = (self.next_row + rows).min(self.height);
            let context = usize::from(self.cell.is_some());
            let from = self.next_row.saturating_sub(context);
            self.cut_strip(raw, layout, from, (end + context).min(self.height));
            let strip = decode_bmp(&self.strip, self.color_key)?;
            *budget -= ((end - self.next_row) * self.width) as i64;
            self.append(strip, from, end);
            self.next_row = end;
            if end == self.height {
                return Ok(true);
            }
            if *budget <= 0 {
                return Ok(false);
            }
        }
    }

    /// Hands out the finished pixels without spare capacity.
    pub(crate) fn finish(mut self) -> TexturePixels {
        match &mut self.pixels {
            TexturePixels::Full(image) => image.pixels.shrink_to_fit(),
            TexturePixels::Spans(sprite) => {
                sprite.spans.shrink_to_fit();
                sprite.texels.shrink_to_fit();
            }
        }
        self.pixels
    }

    fn set_size(&mut self, width: usize, height: usize) {
        (self.width, self.height) = (width, height);
        let (w, h) = match &mut self.pixels {
            TexturePixels::Full(image) => (&mut image.width, &mut image.height),
            TexturePixels::Spans(sprite) => (&mut sprite.width, &mut sprite.height),
        };
        (*w, *h) = (width as u32, height as u32);
    }

    /// Writes rows `start..end` of `raw` into `self.strip` as a BMP of their own.
    fn cut_strip(&mut self, raw: &[u8], layout: RowLayout, start: usize, end: usize) {
        let RowLayout {
            data_off,
            stride,
            top_down,
        } = layout;
        let rows = (end - start) as i32;
        let first = if top_down { start } else { self.height - end };
        // Truncated files yield a short strip, which the decoder rejects like the full file.
        let from = (data_off + first * stride).min(raw.len());
        let to = (from + rows as usize * stride).min(raw.len());
        self.strip.clear();
        self.strip.extend_from_slice(&raw[..data_off]);
        let height = if top_down { -rows } else { rows };
        self.strip[22..26].copy_from_slice(&height.to_le_bytes());
        self.strip.extend_from_slice(&raw[from..to]);
    }

    /// Adds rows `next_row..end`. `strip` starts at row `from` and may go beyond both.
    fn append(&mut self, mut strip: RgbaImage, from: usize, end: usize) {
        if let Some((w, h)) = self.cell {
            smooth_sheet_rows(&mut strip, w, h, from, self.height);
        }
        strip.pixels.truncate((end - from) * self.width);
        strip.pixels.drain(..(self.next_row - from) * self.width);
        strip.height = (end - self.next_row) as u32;
        match &mut self.pixels {
            TexturePixels::Full(image) if image.pixels.is_empty() => {
                image.pixels = strip.pixels;
                let rest = self.width * self.height - image.pixels.len();
                image.pixels.reserve_exact(rest);
            }
            TexturePixels::Full(image) => image.pixels.extend_from_slice(&strip.pixels),
            TexturePixels::Spans(sprite) => {
                let below = RowSpanSprite::from_image(&strip);
                let done = end as f64 / self.height as f64;
                make_room(&mut sprite.spans, below.spans.len(), done);
                make_room(&mut sprite.texels, below.texels.len(), done);
                sprite.append(below);
            }
        }
    }
}

/// Makes room for `more` items, and for as many as the finished texture will have if the rest of it
/// is like the part that is `done`. Large sheets hold megabytes, too much to move at every doubling.
fn make_room<T>(items: &mut Vec<T>, more: usize, done: f64) {
    if items.capacity() - items.len() < more {
        let expected = (items.len() + more) as f64 / done * 1.05;
        items.reserve_exact(more.max(expected as usize - items.len()));
    }
}

impl RowSpanSprite {
    /// Adds the rows of `below` underneath.
    fn append(&mut self, below: RowSpanSprite) {
        let spans = self.spans.len() as u32;
        let texels = self.texels.len() as u32;
        let offsets = below.row_offsets.iter().skip(1);
        self.row_offsets.extend(offsets.map(|&o| o + spans));
        self.spans.extend(below.spans.iter().map(|s| RowSpan {
            texel_start: s.texel_start + texels,
            ..*s
        }));
        self.texels.extend_from_slice(&below.texels);
    }

    /// Whether every pixel is there and has full alpha.
    pub(crate) fn covers_everything(&self) -> bool {
        self.texels.len() == self.width as usize * self.height as usize
            && self.texels.iter().all(|px| px >> 24 == 255)
    }

    /// The pixel at `(x, y)`, `0` where the sprite is transparent.
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        let spans = self.row_spans(y as usize);
        let next = spans.partition_point(|s| u32::from(s.x_offset) <= x);
        let Some(span) = next.checked_sub(1).map(|i| &spans[i]) else {
            return 0;
        };
        let into = x - u32::from(span.x_offset);
        if into < u32::from(span.len) {
            self.texels[(span.texel_start + into) as usize]
        } else {
            0
        }
    }

    /// Expands the spans back into the picture they were compiled from. Colour-keyed pixels are
    /// always `0`, so nothing is lost; a GPU backend can upload the result.
    pub fn to_image(&self) -> RgbaImage {
        let mut image = RgbaImage::new_filled(self.width, self.height, 0);
        for (y, row) in image
            .pixels
            .chunks_exact_mut((self.width as usize).max(1))
            .enumerate()
        {
            for span in self.row_spans(y) {
                let (x, len) = (usize::from(span.x_offset), usize::from(span.len));
                let texels = span.texel_start as usize;
                row[x..x + len].copy_from_slice(&self.texels[texels..texels + len]);
            }
        }
        image
    }
}

/// Reads width and height from the header of a BMP, compressed or not, without decoding pixels.
pub(crate) fn bmp_dimensions(raw: &[u8]) -> Option<(usize, usize)> {
    if is_zstd(raw) {
        return plain_dimensions(&first_block(raw)?);
    }
    plain_dimensions(raw)
}

/// Unpacks only the first block of a Zstandard file, at most 128 KB. Decoders hand out nothing until
/// they have a full window, which for our files is all of it, so the block is passed off as the last.
fn first_block(packed: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = FrameDecoder::new();
    let mut blocks = packed;
    decoder.init(&mut blocks).ok()?;
    let (flags, rest) = blocks.split_first()?;
    let last = [flags | 1];
    let block = last.chain(rest);
    decoder
        .decode_blocks(block, BlockDecodingStrategy::All)
        .ok()?;
    decoder.collect()
}

fn plain_dimensions(raw: &[u8]) -> Option<(usize, usize)> {
    if raw.len() < HEADER_BYTES || !raw.starts_with(b"BM") || read_u32(raw, 14)? < 40 {
        return None;
    }
    let width = read_u32(raw, 18)? as i32;
    let height = read_u32(raw, 22)? as i32;
    let valid = (1..=16384).contains(&width) && (1..=16384).contains(&height.unsigned_abs());
    valid.then_some((width as usize, height.unsigned_abs() as usize))
}

fn row_layout(raw: &[u8]) -> Option<RowLayout> {
    let (width, _) = plain_dimensions(raw)?;
    let bpp = usize::from(u16::from_le_bytes([raw[28], raw[29]]));
    let uncompressed = read_u32(raw, 30)? == 0;
    if !uncompressed || !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    let data_off = read_u32(raw, 10)? as usize;
    let colors = if bpp <= 8 {
        let all = 1usize << bpp;
        match read_u32(raw, 46)? as usize {
            0 => all,
            used => used.min(all),
        }
    } else {
        0
    };
    // The strip repeats everything before the pixels, so the palette has to end there.
    let palette_end = (read_u32(raw, 14)? as usize).checked_add(14 + colors * 4)?;
    (palette_end <= data_off && data_off <= raw.len()).then_some(RowLayout {
        data_off,
        stride: (width * bpp).div_ceil(32) * 4,
        top_down: (read_u32(raw, 22)? as i32) < 0,
    })
}

fn read_u32(raw: &[u8], at: usize) -> Option<u32> {
    let bytes = raw.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmp::{encode_bmp_24bpp_dims, encode_bmp_8bpp};
    use crate::sprite::smooth_sprite_edges;
    use ruzstd::encoding::{compress_to_vec, CompressionLevel};

    /// Deterministic blobs on black, so that smoothing has plenty of diagonal corners to work on.
    fn picture(w: usize, h: usize) -> Vec<u32> {
        let mut seed = 0x1234_5678u32;
        let mut cells = vec![0u32; (w / 3 + 1) * (h / 3 + 1)];
        for cell in &mut cells {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *cell = if seed >> 30 == 0 { 0 } else { seed >> 8 };
        }
        let at = |x: usize, y: usize| cells[(y + x / 5) / 3 % (h / 3 + 1) * (w / 3 + 1) + x / 3];
        (0..w * h).map(|i| at(i % w, i / w)).collect()
    }

    fn bmp24(w: usize, h: usize) -> Vec<u8> {
        let rgba: Vec<u8> = picture(w, h)
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255])
            .collect();
        encode_bmp_24bpp_dims(w as u32, h as u32, &rgba).unwrap()
    }

    /// The straightforward pipeline: whole picture, whole smoothing pass, whole span pass.
    fn reference(raw: &[u8], color_key: bool, cell: Option<(u32, u32)>) -> TexturePixels {
        let mut image = decode_bmp(raw, color_key).unwrap();
        if !color_key {
            return TexturePixels::Full(image);
        }
        if let Some((w, h)) = cell {
            smooth_sprite_edges(&mut image, w, h);
        }
        TexturePixels::Spans(RowSpanSprite::from_image(&image))
    }

    fn build(raw: &[u8], color_key: bool, cell: Option<(u32, u32)>, slice: i64) -> TexturePixels {
        let mut build = TextureBuild::new(raw, color_key, cell);
        loop {
            if build.step(raw, &mut { slice }).unwrap() {
                return build.finish();
            }
        }
    }

    #[test]
    fn strips_give_the_same_pixels_as_the_whole_picture() {
        // Cells that fit exactly, leave a rest, are too small or too large to smooth.
        let cells = [None, Some((79, 79)), Some((40, 33)), Some((2, 2))];
        for (w, h) in [(800, 560), (801, 333), (90, 1500)] {
            let raw = bmp24(w, h);
            for cell in cells.into_iter().chain([Some((900, 70)), Some((70, 2000))]) {
                for color_key in [false, true] {
                    let want = reference(&raw, color_key, cell);
                    for slice in [1, 200_000, i64::MAX] {
                        let got = build(&raw, color_key, cell, slice);
                        assert!(got == want, "{w}x{h} {cell:?} key={color_key} {slice}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_small_budget_spreads_the_work() {
        let raw = bmp24(800, 560);
        let mut build = TextureBuild::new(&raw, true, Some((79, 79)));
        let mut steps = 1;
        while !build.step(&raw, &mut 1).unwrap() {
            steps += 1;
        }
        assert_eq!(steps, 7, "81 rows per step");
    }

    #[test]
    fn palettes_and_top_down_rows_survive_the_cut() {
        let palette: Vec<(u8, u8, u8)> = (0..=255u8).map(|i| (i & 0xFE, i / 3, i & 1)).collect();
        let indices: Vec<u8> = (0..300 * 700).map(|i| (i * 7 / 5) as u8).collect();
        let mut raw = encode_bmp_8bpp(300, 700, &palette, &indices).unwrap();
        assert!(build(&raw, true, None, 1) == reference(&raw, true, None));
        raw[22..26].copy_from_slice(&(-700i32).to_le_bytes());
        assert!(build(&raw, true, None, 1) == reference(&raw, true, None));
    }

    /// What every step of decoding left of its budget, and the finished pixels.
    fn steps(raw: &[u8], cell: Option<(u32, u32)>, slice: i64) -> (Vec<i64>, TexturePixels) {
        let mut build = TextureBuild::new(raw, true, cell);
        let mut left = Vec::new();
        loop {
            let mut budget = slice;
            let done = build.step(raw, &mut budget).unwrap();
            left.push(budget);
            if done {
                return (left, build.finish());
            }
        }
    }

    #[test]
    fn compressed_files_are_cut_up_like_plain_ones() {
        let palette: Vec<(u8, u8, u8)> = (0..=255u8).map(|i| (i, i / 3, i & 1)).collect();
        let indices: Vec<u8> = (0..300 * 700).map(|i| (i * 7 / 5) as u8).collect();
        let mut top_down = encode_bmp_8bpp(300, 700, &palette, &indices).unwrap();
        top_down[22..26].copy_from_slice(&(-700i32).to_le_bytes());
        for plain in [bmp24(800, 560), bmp24(16, 16), top_down] {
            let packed = compress_to_vec(&plain[..], CompressionLevel::Fastest);
            assert!(is_zstd(&packed));
            assert!(bmp_dimensions(&plain).is_some());
            assert_eq!(bmp_dimensions(&packed), bmp_dimensions(&plain));
            for slice in [1, 200_000, i64::MAX] {
                let cell = Some((79, 79));
                assert!(steps(&packed, cell, slice) == steps(&plain, cell, slice));
            }
        }
    }

    #[test]
    fn the_size_of_a_compressed_file_is_in_its_first_block() {
        let plain = bmp24(800, 560);
        let packed = compress_to_vec(&plain[..], CompressionLevel::Fastest);
        let half = &packed[..packed.len() / 2];
        assert!(decompress_zstd(half).is_err(), "the rest is missing");
        assert_eq!(bmp_dimensions(half), Some((800, 560)));
        // Without all of it there is no picture, and that is an error like in the plain decoder.
        assert!(decode_bmp(half, true).is_err());
        let mut build = TextureBuild::new(half, true, None);
        assert!(build.step(half, &mut 1).is_err());
        for broken in [&packed[..5], &packed[..20]] {
            assert_eq!(bmp_dimensions(broken), None);
        }
    }

    #[test]
    fn broken_files_fail_like_the_plain_decoder() {
        let raw = bmp24(400, 800);
        for len in [0, 20, 60, raw.len() / 2, raw.len() - 1] {
            let raw = &raw[..len];
            let mut build = TextureBuild::new(raw, true, None);
            let result = loop {
                match build.step(raw, &mut 1) {
                    Ok(false) => {}
                    done => break done.is_ok(),
                }
            };
            assert_eq!(result, decode_bmp(raw, true).is_ok(), "{len} bytes");
        }
    }

    #[test]
    fn spans_expand_back_to_the_picture() {
        let raw = bmp24(200, 120);
        let mut image = decode_bmp(&raw, true).unwrap();
        smooth_sprite_edges(&mut image, 49, 39);
        let sprite = RowSpanSprite::from_image(&image);
        assert!(sprite.to_image() == image);
        for (i, &px) in image.pixels.iter().enumerate() {
            assert_eq!(sprite.pixel(i as u32 % 200, i as u32 / 200), px);
        }
    }
}
