//! Pictures for looking at: crops of the battle, contact sheets and PNG files.

use flate2::write::{DeflateDecoder, DeflateEncoder, ZlibEncoder};
use flate2::{Compression, Crc};
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
use lf2_render::{glyph_8x10, Software794x550Renderer};
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Three bytes per pixel, top row first.
    rgb: Vec<u8>,
}

impl Picture {
    pub fn new(width: usize, height: usize, colour: [u8; 3]) -> Self {
        Self {
            width,
            height,
            rgb: colour.repeat(width * height),
        }
    }

    pub fn screen(screen: &Software794x550Renderer) -> Self {
        let pixels = screen.as_rgba_bytes().chunks_exact(4);
        Self {
            width: WINDOW_WIDTH as usize,
            height: WINDOW_HEIGHT as usize,
            rgb: pixels.flat_map(|p| [p[0], p[1], p[2]]).collect(),
        }
    }

    /// The part around `(x, y)`, shrunk by `scale`. What lies outside the screen stays dark.
    pub fn crop(
        screen: &Software794x550Renderer,
        (x, y): (i32, i32),
        (width, height): (usize, usize),
        scale: i32,
    ) -> Self {
        let mut picture = Self::new(width, height, [16, 16, 16]);
        let pixels = screen.as_rgba_bytes();
        let left = x - width as i32 * scale / 2;
        let top = y - height as i32 * scale / 2;
        for row in 0..height {
            for column in 0..width {
                let (x, y) = (left + column as i32 * scale, top + row as i32 * scale);
                if (0..WINDOW_WIDTH).contains(&x) && (0..WINDOW_HEIGHT).contains(&y) {
                    let at = ((y * WINDOW_WIDTH + x) * 4) as usize;
                    picture.set(column, row, [pixels[at], pixels[at + 1], pixels[at + 2]]);
                }
            }
        }
        picture
    }

    fn set(&mut self, x: usize, y: usize, colour: [u8; 3]) {
        let at = (y * self.width + x) * 3;
        self.rgb[at..at + 3].copy_from_slice(&colour);
    }

    pub fn paste(&mut self, part: &Self, x: usize, y: usize) {
        for row in 0..part.height.min(self.height.saturating_sub(y)) {
            let width = part.width.min(self.width.saturating_sub(x)) * 3;
            let (from, to) = (row * part.width * 3, ((y + row) * self.width + x) * 3);
            self.rgb[to..to + width].copy_from_slice(&part.rgb[from..from + width]);
        }
    }

    pub fn text(&mut self, text: &str, x: usize, y: usize, colour: [u8; 3]) {
        for (i, letter) in text.bytes().enumerate() {
            let glyph = glyph_8x10(letter);
            for (row, bits) in glyph.iter().enumerate() {
                for column in 0..8 {
                    let (x, y) = (x + i * 8 + column, y + row);
                    if bits >> (7 - column) & 1 != 0 && x < self.width && y < self.height {
                        self.set(x, y, colour);
                    }
                }
            }
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.png()?)
    }

    fn png(&self) -> io::Result<Vec<u8>> {
        let mut rows = ZlibEncoder::new(Vec::new(), Compression::new(6));
        let stride = self.width * 3;
        for row in 0..self.height {
            // Filter 1: every byte is the difference to the pixel on its left.
            rows.write_all(&[1])?;
            let row = &self.rgb[row * stride..(row + 1) * stride];
            let left = [0; 3].iter().chain(row);
            let differences = row
                .iter()
                .zip(left)
                .map(|(now, left)| now.wrapping_sub(*left));
            rows.write_all(&differences.collect::<Vec<u8>>())?;
        }
        let mut header = Vec::from((self.width as u32).to_be_bytes());
        header.extend((self.height as u32).to_be_bytes());
        header.extend([8, 2, 0, 0, 0]);
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [
            (b"IHDR", header),
            (b"IDAT", rows.finish()?),
            (b"IEND", Vec::new()),
        ] {
            file.extend((data.len() as u32).to_be_bytes());
            let mut sum = Crc::new();
            sum.update(kind);
            sum.update(&data);
            file.extend(kind);
            file.extend(data);
            file.extend(sum.sum().to_be_bytes());
        }
        Ok(file)
    }

    /// Compact form for keeping thousands of small crops around.
    pub fn pack(&self) -> Packed {
        let mut data = DeflateEncoder::new(Vec::new(), Compression::fast());
        let written = data.write_all(&self.rgb).and_then(|()| data.finish());
        Packed {
            width: self.width,
            height: self.height,
            data: written.expect("writing to memory"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Packed {
    width: usize,
    height: usize,
    data: Vec<u8>,
}

impl Packed {
    pub fn unpack(&self) -> Picture {
        let mut rgb = DeflateDecoder::new(Vec::new());
        let written = rgb.write_all(&self.data).and_then(|()| rgb.finish());
        Picture {
            width: self.width,
            height: self.height,
            rgb: written.expect("packed by us"),
        }
    }
}

/// Lays labelled pictures of the same size out in rows, `columns` per row.
pub fn contact_sheet<'a>(
    title: &str,
    tiles: impl ExactSizeIterator<Item = (&'a str, Picture)>,
    (width, height): (usize, usize),
    columns: usize,
) -> Picture {
    const LABEL: usize = 10;
    let (cell_w, cell_h) = (width + 2, height + LABEL + 2);
    let rows = tiles.len().div_ceil(columns).max(1);
    let mut sheet = Picture::new(columns * cell_w, rows * cell_h + LABEL + 2, [48, 48, 64]);
    sheet.text(title, 2, 2, [255, 255, 255]);
    for (i, (label, tile)) in tiles.enumerate() {
        let (x, y) = (i % columns * cell_w, i / columns * cell_h + LABEL + 2);
        sheet.text(label, x + 1, y + 1, [255, 230, 120]);
        sheet.paste(&tile, x + 1, y + LABEL);
    }
    sheet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_files_have_valid_chunks() {
        let picture = Picture::new(3, 2, [1, 2, 3]);
        let file = picture.png().unwrap();
        assert_eq!(&file[..8], b"\x89PNG\r\n\x1a\n");
        // Checksum of an empty IEND chunk, as in every PNG file.
        assert_eq!(&file[file.len() - 4..], [0xAE, 0x42, 0x60, 0x82]);
        assert_eq!(&file[16..24], [0, 0, 0, 3, 0, 0, 0, 2]);
    }

    #[test]
    fn packed_pictures_come_back_unchanged() {
        let mut picture = Picture::new(20, 10, [9, 9, 9]);
        picture.text("A", 2, 1, [255, 0, 0]);
        assert_ne!(picture, Picture::new(20, 10, [9, 9, 9]));
        assert_eq!(picture.pack().unpack(), picture);
    }

    #[test]
    fn contact_sheets_grow_with_their_tiles() {
        let tile = || Picture::new(8, 6, [0; 3]);
        let sheet = contact_sheet("", vec![("a", tile()); 5].into_iter(), (8, 6), 2);
        assert_eq!((sheet.width, sheet.height), (20, 3 * 18 + 12));
    }
}
