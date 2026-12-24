//! The compose shaders written in Rust, to check [`FrameComposer`] without a graphics card.
//!
//! Follows `compose.glsl` line by line, wrapping arithmetic and all. Far too slow for playing.

use crate::cache::TextureCache;
use crate::command::RenderCommand;
use crate::compose::{FrameComposer, PageUpload, ATLAS_LAYERS, LAYER_SIZE};
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};

/// A graphics card's side of the job: the atlas and the pixel shader.
#[derive(Clone, Debug)]
pub struct ReferenceGpu {
    atlas: Vec<u32>,
}

impl Default for ReferenceGpu {
    fn default() -> Self {
        Self::new(ATLAS_LAYERS)
    }
}

impl ReferenceGpu {
    pub fn new(layers: u32) -> Self {
        Self {
            // Texels nobody uploaded are conspicuous.
            atlas: vec![0xFFFF_00FF; (layers * LAYER_SIZE * LAYER_SIZE) as usize],
        }
    }

    pub fn upload(&mut self, page: &PageUpload<'_>) {
        for (row, texels) in (0..).zip(page.texels.chunks_exact(page.w as usize)) {
            let at = atlas_index(page.x, page.y + row, page.layer);
            self.atlas[at..at + texels.len()].copy_from_slice(texels);
        }
    }

    /// Returns the RGBA8 bytes of a picture whose pages have been uploaded.
    pub fn draw(&self, picture: &FrameComposer) -> Vec<u8> {
        let mut bytes = Vec::with_capacity((WINDOW_WIDTH * WINDOW_HEIGHT * 4) as usize);
        for y in 0..WINDOW_HEIGHT as u32 {
            for x in 0..WINDOW_WIDTH as u32 {
                let [r, g, b] = self.shade(picture, x, y).map(|channel| channel as u8);
                bytes.extend([r, g, b, 255]);
            }
        }
        bytes
    }

    /// Prepares, uploads and draws a picture.
    pub fn render(
        &mut self,
        composer: &mut FrameComposer,
        commands: &[RenderCommand],
        cache: &TextureCache,
    ) -> Result<Vec<u8>, &'static str> {
        composer.compose(commands, cache)?;
        while let Some(page) = composer.next_page(cache) {
            self.upload(&page);
        }
        Ok(self.draw(composer))
    }

    fn atlas(&self, x: u32, y: u32, layer: u32) -> [u32; 4] {
        self.atlas[atlas_index(x, y, layer)]
            .to_le_bytes()
            .map(u32::from)
    }

    /// `main` of the shader for one pixel.
    fn shade(&self, picture: &FrameComposer, pixel_x: u32, pixel_y: u32) -> [u32; 3] {
        let words = picture.words();
        let quads = picture.quads();
        let tile = words[((pixel_y >> 5) * 25 + (pixel_x >> 5)) as usize];
        let first = tile & 0xF_FFFF;
        let mut rgb = [0; 3];
        for next in first..first + (tile >> 20) {
            let pair = words[(next >> 1) as usize];
            let index = if next & 1 == 0 {
                pair & 0xFFFF
            } else {
                pair >> 16
            };
            let quad = quads[index as usize];
            let (width, height) = (quad[1] & 1023, quad[1] >> 10);
            let mut x = pixel_x.wrapping_sub(quad[0] & 1023);
            let y = pixel_y.wrapping_sub((quad[0] >> 10) & 1023);
            if x >= width || y >= height {
                continue;
            }

            let [r, g, b, mut alpha] = quad[3].to_le_bytes().map(u32::from);
            let mut source = [r, g, b];
            match (quad[0] >> 23) & 3 {
                1 => {
                    if (quad[0] >> 20) & 1 != 0 {
                        x = width - 1 - x;
                    }
                    let (left, top) = (quad[2] & 2047, (quad[2] >> 11) & 2047);
                    let [r, g, b, a] = self.atlas(left + x, top + y, quad[2] >> 22);
                    source = [r, g, b];
                    alpha = by255(a * alpha);
                }
                2 => {
                    let scale = quad[0] >> 25;
                    let cell_x = (x + (quad[2] & 1023)) / scale;
                    let cell_y = (y + ((quad[2] >> 10) & 1023)) / scale;
                    let glyph = quad[2] >> 20;
                    let texel =
                        self.atlas((glyph & 15) * 8 + cell_x, (glyph >> 4) * 10 + cell_y, 0);
                    if texel[3] == 0 {
                        continue;
                    }
                }
                _ => {}
            }

            for (channel, source) in rgb.iter_mut().zip(source) {
                *channel = match (quad[0] >> 21) & 3 {
                    0 => by255(source * alpha + *channel * (255 - alpha)),
                    1 => source,
                    _ => (*channel + by255(source * alpha)).min(255),
                };
            }
        }
        rgb
    }
}

fn atlas_index(x: u32, y: u32, layer: u32) -> usize {
    ((layer * LAYER_SIZE + y) * LAYER_SIZE + x) as usize
}

fn by255(value: u32) -> u32 {
    let t = value + 128;
    (t + (t >> 8)) >> 8
}
