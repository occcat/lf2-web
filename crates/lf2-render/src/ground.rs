//! Ground fill colours matched to the tiles painted over them.
//!
//! LF2 backgrounds were drawn for 16-bit displays: a `rect:` layer fills the ground and opaque
//! tiles sit on top, their borders quantising to the very same RGB565 value. In 24-bit the tiles
//! keep their exact palette colour while `0x0040C710` rounds the fill up by `0x070707`, so every
//! tile shows as a darker rectangle.
//!
//! The original hides this on four maps only, by a table in its background painter
//! ([`original_fill`]). Painting a fill in the border colour of the tiles over it restores the
//! seamless ground on any map.

use crate::bmp::rgba_to_rgb24;
use crate::cache::{TextureCache, TextureEntry};
use lf2_core::{MemoryVfs, WINDOW_WIDTH};
use lf2_data::{BackgroundDef, BgLayer};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// The colour the original paints for a flat layer of `rgb`. Parity: `0x0041a250`, which swaps four
/// ground colours, whatever the map, for the ones their neighbouring bitmaps really have.
pub(crate) const fn original_fill(rgb: u32) -> u32 {
    match rgb {
        0x17_5317 => 0x10_4F10, // Lion Forest
        0x57_5347 => 0x5A_4E4B, // Stanley Prison
        0x97_7757 => 0x9A_6E5A, // The Great Wall
        0x47_3F1F => 0x42_3818, // Queen's Island
        _ => rgb,
    }
}

/// Matched fill colours of the background drawn last, one slot per layer.
#[derive(Clone, Debug, Default)]
pub(crate) struct GroundFills {
    layers: Vec<BgLayer>,
    bg_width: i32,
    texture_revision: u64,
    fills: Vec<Option<u32>>,
}

impl GroundFills {
    /// Recomputes the fills if `bg` or any loaded texture changed since the last call.
    pub(crate) fn refresh(
        &mut self,
        cache: &mut TextureCache,
        vfs: &MemoryVfs,
        bg: &BackgroundDef,
    ) {
        if self.texture_revision == cache.ordinary_revision()
            && self.bg_width == bg.width
            && self.layers == bg.layers
        {
            return;
        }

        self.fills = if bg.layers.iter().any(|l| l.rect_rgb565.is_some()) {
            let ids = cache.load_background_surfaces(vfs, bg);
            let tiles: Vec<Option<&TextureEntry>> =
                ids.into_iter().map(|id| cache.get(id?)).collect();
            match_rect_fills(bg, &tiles)
        } else {
            Vec::new()
        };
        self.layers.clone_from(&bg.layers);
        self.bg_width = bg.width;
        self.texture_revision = cache.ordinary_revision();
    }

    /// Returns the matched `0x00RRGGBB` fill, or `None` when the layer keeps its original colour.
    #[inline]
    pub(crate) fn get(&self, layer_idx: usize) -> Option<u32> {
        self.fills.get(layer_idx).copied().flatten()
    }
}

/// For each 16-bit `rect:` layer, picks the most common border colour among the overlapping
/// `images` that quantises to the layer's RGB565 value. Ties go to the lowest `0x00RRGGBB`.
fn match_rect_fills(bg: &BackgroundDef, images: &[Option<&TextureEntry>]) -> Vec<Option<u32>> {
    bg.layers
        .iter()
        .enumerate()
        .map(|(rect_idx, rect)| {
            let rgb565 = rect.rect_rgb565?;
            let mut counts = BTreeMap::new();
            for (idx, image) in images.iter().enumerate() {
                let Some(image) = image else { continue };
                if overlaps(bg, rect_idx, idx, image) {
                    count_border_matches(image, rgb565, &mut counts);
                }
            }
            counts
                .into_iter()
                .max_by_key(|&(rgb, count)| (count, Reverse(rgb)))
                .map(|(rgb, _)| rgb)
        })
        .collect()
}

/// Whether the bitmap layer can touch the `rect:` layer at any camera position.
fn overlaps(bg: &BackgroundDef, rect_idx: usize, image_idx: usize, image: &TextureEntry) -> bool {
    let rect = &bg.layers[rect_idx];
    let layer = &bg.layers[image_idx];
    if layer.y >= rect.y + rect.height || rect.y >= layer.y + image.height as i32 {
        return false;
    }

    // Layers scroll linearly, so their distance is extreme at the two ends of the camera range.
    let distance = |camera_x| {
        bg.calculate_layer_x(image_idx, camera_x) - bg.calculate_layer_x(rect_idx, camera_x)
    };
    let at_left = distance(0);
    let at_right = distance((bg.width - WINDOW_WIDTH).max(0));
    let reaches_rect = at_left.min(at_right) < rect.width;
    // A looped layer keeps repeating to the right, so it only has to start before the rect ends.
    reaches_rect && (layer.loop_x > 0 || at_left.max(at_right) + image.width as i32 > 0)
}

/// Tallies the visible outermost pixels of `image` that quantise to `rgb565`.
fn count_border_matches(image: &TextureEntry, rgb565: u16, counts: &mut BTreeMap<u32, u32>) {
    let (w, h) = (image.width, image.height);
    for y in 0..h {
        let full_row = y == 0 || y == h - 1 || w == 1;
        let step = if full_row { 1 } else { w as usize - 1 };
        for x in (0..w).step_by(step) {
            let px = image.pixel(x, y);
            let rgb = rgba_to_rgb24(px);
            if px >> 24 != 0 && quantize_rgb565(rgb) == rgb565 {
                *counts.entry(rgb).or_default() += 1;
            }
        }
    }
}

/// Truncates `0x00RRGGBB` to RGB565 like a 16-bit DirectDraw surface.
const fn quantize_rgb565(rgb: u32) -> u16 {
    ((rgb >> 8 & 0xF800) | (rgb >> 5 & 0x07E0) | (rgb >> 3 & 0x001F)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmp::{encode_bmp_24bpp_dims, unpack_rgba};
    use crate::command::RenderCommand;
    use crate::scene::Lf2Renderer;
    use lf2_data::convert_rect16_to_rgb24;

    /// RGB565 (2, 20, 2), which the original converts and leaves alone.
    const GROUND_565: u32 = 4738;
    const TILE_EDGE: u32 = 0x10_5310;
    const ORIGINAL_FILL: u32 = 0x17_5717;

    /// Encodes a tile whose border is `edge` and whose inside is `inner`.
    fn tile(w: u32, h: u32, edge: u32, inner: u32) -> Vec<u8> {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let border = x == 0 || y == 0 || x == w - 1 || y == h - 1;
                let [_, r, g, b] = if border { edge } else { inner }.to_be_bytes();
                rgba.extend([r, g, b, 255]);
            }
        }
        encode_bmp_24bpp_dims(w, h, &rgba).unwrap()
    }

    /// 1600px wide stage with one ground fill (`y` 356..528) and the given extra layers.
    fn stage(fill: &str, layers: &str) -> BackgroundDef {
        BackgroundDef::parse_content(
            &format!(
                "name: Test width: 1600\n\
                 layer: s.bmp {fill} width: 794 x: 0 y: 356 height: 172 layer_end\n{layers}"
            ),
            None,
        )
    }

    fn drawn_fill(renderer: &mut Lf2Renderer, vfs: &MemoryVfs, bg: &BackgroundDef) -> u32 {
        renderer.begin_frame();
        renderer.draw_background(vfs, bg, 0, 0);
        let rgba = renderer
            .commands()
            .iter()
            .find_map(|c| match c {
                RenderCommand::FillRect { rgba, .. } => Some(*rgba),
                _ => None,
            })
            .expect("ground fill is drawn");
        assert_eq!(unpack_rgba(rgba).3, 255);
        rgba_to_rgb24(rgba)
    }

    #[test]
    fn fill_takes_tile_border_colour_and_toggles_back_to_original() {
        let mut vfs = MemoryVfs::new();
        vfs.write_file("land.bmp", tile(20, 10, TILE_EDGE, 0x11_5011));
        let bg = stage(
            "rect: 4738",
            "layer: land.bmp transparency: 0 width: 1600 x: 0 y: 400 loop: 520 layer_end\n",
        );
        assert_eq!(convert_rect16_to_rgb24(GROUND_565), ORIGINAL_FILL);

        let mut renderer = Lf2Renderer::new();
        assert!(renderer.is_ground_blend_enabled());
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), TILE_EDGE);

        renderer.set_ground_blend(false);
        assert!(!renderer.is_ground_blend_enabled());
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), ORIGINAL_FILL);

        renderer.set_ground_blend(true);
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), TILE_EDGE);
    }

    #[test]
    fn original_fill_is_kept_without_a_matching_tile() {
        let mut vfs = MemoryVfs::new();
        // Matching colour only inside, matching tile outside the ground, and a missing file.
        vfs.write_file("inner.bmp", tile(20, 10, 0x9A_6E5A, TILE_EDGE));
        vfs.write_file("land.bmp", tile(20, 10, TILE_EDGE, TILE_EDGE));
        let bg = stage(
            "rect: 4738",
            "layer: inner.bmp width: 794 x: 0 y: 400 layer_end\n\
             layer: land.bmp width: 794 x: 0 y: 346 layer_end\n\
             layer: land.bmp width: 794 x: 0 y: 528 layer_end\n\
             layer: land.bmp width: 794 x: 794 y: 400 layer_end\n\
             layer: land.bmp width: 794 x: -20 y: 400 loop: 0 layer_end\n\
             layer: missing.bmp width: 794 x: 0 y: 400 layer_end\n",
        );
        assert_eq!(
            drawn_fill(&mut Lf2Renderer::new(), &vfs, &bg),
            ORIGINAL_FILL
        );
    }

    /// The flat layers of the four maps and the bitmap colours they sit next to in the game files.
    #[test]
    fn four_grounds_are_swapped_like_the_original_with_or_without_blending() {
        let vfs = MemoryVfs::new();
        let mut renderer = Lf2Renderer::new();
        for (map, rect, converted, painted) in [
            ("Lion Forest", 4706, 0x17_5317, 0x10_4F10),
            ("Stanley Prison", 21096, 0x57_5347, 0x5A_4E4B),
            ("The Great Wall", 37770, 0x97_7757, 0x9A_6E5A),
            ("Queen's Island", 16835, 0x47_3F1F, 0x42_3818),
        ] {
            assert_eq!(convert_rect16_to_rgb24(rect), converted, "{map}");
            for fill in [format!("rect: {rect}"), format!("rect32: {converted}")] {
                for blend in [true, false] {
                    renderer.set_ground_blend(blend);
                    let drawn = drawn_fill(&mut renderer, &vfs, &stage(&fill, ""));
                    assert_eq!(drawn, painted, "{map}: {fill}, blend {blend}");
                }
            }
            // One step of any 16-bit channel away nothing is swapped.
            for other in [
                rect - 1,
                rect + 1,
                rect - 32,
                rect + 32,
                rect - 2048,
                rect + 2048,
            ] {
                let bg = stage(&format!("rect: {other}"), "");
                let drawn = drawn_fill(&mut renderer, &vfs, &bg);
                assert_eq!(drawn, convert_rect16_to_rgb24(other), "{map}: {other}");
            }
        }
    }

    #[test]
    fn a_matching_tile_still_beats_the_swapped_colour() {
        let mut vfs = MemoryVfs::new();
        // The same RGB565 value as Lion Forest's ground, but not the colour the table names.
        vfs.write_file("land.bmp", tile(20, 10, 0x11_4C12, 0));
        let bg = stage(
            "rect: 4706",
            "layer: land.bmp width: 794 x: 0 y: 400 layer_end\n",
        );
        let mut renderer = Lf2Renderer::new();
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), 0x11_4C12);
        renderer.set_ground_blend(false);
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), 0x10_4F10);
    }

    #[test]
    fn explicit_rect32_fill_is_never_changed() {
        let mut vfs = MemoryVfs::new();
        vfs.write_file("land.bmp", tile(20, 10, TILE_EDGE, TILE_EDGE));
        // Quantises to the tile's RGB565 value, yet the data asked for this exact colour.
        let explicit = 0x12_5212;
        assert_eq!(quantize_rgb565(explicit), quantize_rgb565(TILE_EDGE));
        let bg = stage(
            &format!("rect32: {explicit}"),
            "layer: land.bmp width: 794 x: 0 y: 400 layer_end\n",
        );
        assert_eq!(drawn_fill(&mut Lf2Renderer::new(), &vfs, &bg), explicit);
    }

    #[test]
    fn most_common_border_colour_wins_and_ties_pick_the_lowest() {
        let mut vfs = MemoryVfs::new();
        vfs.write_file("small.bmp", tile(6, 6, 0x10_5010, 0));
        vfs.write_file("large.bmp", tile(20, 10, 0x12_5310, 0));
        vfs.write_file("twin.bmp", tile(20, 10, 0x11_5310, 0));
        let layer = |name: &str| format!("layer: {name}.bmp width: 794 x: 0 y: 400 layer_end\n");

        let bg = stage("rect: 4738", &(layer("small") + &layer("large")));
        assert_eq!(drawn_fill(&mut Lf2Renderer::new(), &vfs, &bg), 0x12_5310);

        let bg = stage("rect: 4738", &(layer("large") + &layer("twin")));
        assert_eq!(drawn_fill(&mut Lf2Renderer::new(), &vfs, &bg), 0x11_5310);
    }

    #[test]
    fn transparent_border_pixels_do_not_count() {
        let mut vfs = MemoryVfs::new();
        vfs.write_file("black.bmp", tile(20, 10, 0, 0xFF_FFFF));
        let layer = |t| format!("layer: black.bmp transparency: {t} width: 794 y: 400 layer_end\n");

        let keyed = stage("rect: 0", &layer(1));
        assert_eq!(drawn_fill(&mut Lf2Renderer::new(), &vfs, &keyed), 0x07_0707);
        let opaque = stage("rect: 0", &layer(0));
        assert_eq!(drawn_fill(&mut Lf2Renderer::new(), &vfs, &opaque), 0);
    }

    #[test]
    fn cached_fill_follows_background_and_texture_changes() {
        let mut vfs = MemoryVfs::new();
        let land = "layer: land.bmp width: 794 x: 0 y: 400 layer_end\n";
        let bg = stage("rect: 4738", land);
        let mut renderer = Lf2Renderer::new();

        // The tile arrives after the background was first drawn (streamed packs, slow mounts).
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), ORIGINAL_FILL);
        vfs.write_file("land.bmp", tile(20, 10, TILE_EDGE, 0));
        drawn_fill(&mut renderer, &vfs, &bg);
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), TILE_EDGE);

        // Hot reload replaces the bitmap behind the same path.
        vfs.write_file("land.bmp", tile(20, 10, 0x12_5311, 0));
        assert!(renderer.release_texture(&vfs, "land.bmp"));
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), 0x12_5311);

        // Another background never sees the previous one's fills.
        let red = stage("rect: 63488", land);
        assert_eq!(drawn_fill(&mut renderer, &vfs, &red), 0xFF_0707);
        assert_eq!(drawn_fill(&mut renderer, &vfs, &bg), 0x12_5311);
    }
}
