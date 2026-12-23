//! Unified `RenderCommand` stream, `2048×2048×N` `Texture2DArray` shelf packer with tight
//! cell bbox trimming and `<= 1024px` horizontal BG wall tiling, and 32-byte `GpuQuadInstance`
//! batcher shared by both `wgpu` Desktop and WebGL2 Web hosts.

use crate::bmp::{pack_rgb24, pack_rgba, unpack_rgba, RgbaImage};
use crate::font8x8::glyph_8x8;
use crate::sprite::Rect;
use std::collections::HashMap;

/// Opaque handle to a loaded texture inside `TextureCache`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

/// Blend mode shared across software and GPU backends.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendMode {
    /// Standard source-over alpha blending (or premultiplied alpha on GPU).
    #[default]
    Alpha,
    /// Direct opaque copy (ignores alpha / replaces destination).
    Opaque,
    /// Additive glow blend for hit sparks / energy flashes.
    Additive,
}

/// Normalized sub-region inside a `Texture2DArray` layer (`0..=65535`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct AtlasRegion {
    pub layer: u16,
    pub u0: u16,
    pub v0: u16,
    pub u1: u16,
    pub v1: u16,
}

/// Packed sub-region metadata for a single tightly-trimmed cell or tiled image slice.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PackedTile {
    /// Offset relative to the logical source image/cell origin.
    pub src_x: u32,
    pub src_y: u32,
    pub w: u32,
    pub h: u32,
    /// Placement inside the `Texture2DArray`.
    pub layer: u16,
    pub atlas_x: u16,
    pub atlas_y: u16,
    pub region: AtlasRegion,
}

/// Tightly-trimmed cell placement inside `GpuAtlasPacker`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackedCell {
    pub cell_index: u32,
    /// Non-transparent bbox offsets inside the original `(cell_w, cell_h)` cell.
    pub trim_x: u16,
    pub trim_y: u16,
    pub trim_w: u16,
    pub trim_h: u16,
    pub tiles: Vec<PackedTile>,
}

/// Unified platform-independent rendering command consumed by both `Software794x550Renderer`
/// and `GpuAtlasBatcher`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderCommand {
    /// Clears the entire `794×550` surface to `0x00RRGGBB`.
    Clear { rgb24: u32 },
    /// Solid or translucent axis-aligned filled rectangle.
    FillRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rgba: u32,
        blend: BlendMode,
    },
    /// 1px axis-aligned rectangle outline.
    StrokeRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rgba: u32,
        blend: BlendMode,
    },
    /// Blits a cached texture or subrect with optional horizontal flip and alpha modulation.
    BlitSprite {
        texture: TextureId,
        src: Option<Rect>,
        dst_x: i32,
        dst_y: i32,
        flip_x: bool,
        alpha: u8,
        blend: BlendMode,
    },
    /// Direct pre-packed GPU atlas quad (supported by both GPU batcher and software fallback).
    DrawAtlasQuad {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        region: AtlasRegion,
        tint_rgba: u32,
        flip_x: bool,
        blend: BlendMode,
    },
    /// Draws 8×8 bitmap text with optional drop shadow.
    DrawText {
        text: String,
        x: i32,
        y: i32,
        rgba: u32,
        scale: i32,
        shadow: bool,
    },
    /// Draws 8×8 bitmap text on an opaque BGR background box (`0x00401290`).
    DrawTextOpaque {
        text: String,
        x: i32,
        y: i32,
        bg_bgr: u32,
        fg_bgr: u32,
        scale: i32,
    },
}

/// 32-byte GPU instanced quad payload matching `wgpu` / WebGL2 `VertexStepMode::Instance`.
///
/// Layout:
/// - `pos_size: [f32; 4]` (16 bytes): `(x, y, w, h)` in `794×550` virtual coordinates
/// - `uv_rect: [u16; 4]`  (8 bytes): `(u0, v0, u1, v1)` normalized `0..=65535` (`flip_x` swaps `u0`/`u1`)
/// - `tint_rgba: u32`     (4 bytes): RGBA8888 color modulation
/// - `layer_flags: u32`   (4 bytes): low 16 bits = `Texture2DArray` layer, high 16 bits = flags
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct GpuQuadInstance {
    pub pos_size: [f32; 4],
    pub uv_rect: [u16; 4],
    pub tint_rgba: u32,
    pub layer_flags: u32,
}

impl GpuQuadInstance {
    pub const BYTE_SIZE: usize = 32;

    /// Serializes this 32-byte instance in little-endian POD byte layout without `unsafe`.
    #[inline]
    pub fn to_le_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0..4].copy_from_slice(&self.pos_size[0].to_le_bytes());
        out[4..8].copy_from_slice(&self.pos_size[1].to_le_bytes());
        out[8..12].copy_from_slice(&self.pos_size[2].to_le_bytes());
        out[12..16].copy_from_slice(&self.pos_size[3].to_le_bytes());
        out[16..18].copy_from_slice(&self.uv_rect[0].to_le_bytes());
        out[18..20].copy_from_slice(&self.uv_rect[1].to_le_bytes());
        out[20..22].copy_from_slice(&self.uv_rect[2].to_le_bytes());
        out[22..24].copy_from_slice(&self.uv_rect[3].to_le_bytes());
        out[24..28].copy_from_slice(&self.tint_rgba.to_le_bytes());
        out[28..32].copy_from_slice(&self.layer_flags.to_le_bytes());
        out
    }

    /// Converts the 32-byte instance into `[f32; 8]` bit-equivalent floats for uniform/buffer upload.
    #[inline]
    pub fn to_f32_8(&self) -> [f32; 8] {
        let uv01 = u32::from(self.uv_rect[0]) | (u32::from(self.uv_rect[1]) << 16);
        let uv23 = u32::from(self.uv_rect[2]) | (u32::from(self.uv_rect[3]) << 16);
        [
            self.pos_size[0],
            self.pos_size[1],
            self.pos_size[2],
            self.pos_size[3],
            f32::from_bits(uv01),
            f32::from_bits(uv23),
            f32::from_bits(self.tint_rgba),
            f32::from_bits(self.layer_flags),
        ]
    }
}

/// Appends packed 32-byte little-endian instance records into `out` (zero `unsafe`).
pub fn encode_gpu_instances_bytes(instances: &[GpuQuadInstance], out: &mut Vec<u8>) {
    out.reserve(instances.len() * GpuQuadInstance::BYTE_SIZE);
    for inst in instances {
        out.extend_from_slice(&inst.to_le_bytes());
    }
}

/// Contiguous draw batch sharing one `BlendMode` for 1-draw-call instanced submission.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GpuDrawBatch {
    pub blend: BlendMode,
    pub instance_start: u32,
    pub instance_count: u32,
}

#[derive(Clone, Debug)]
struct Shelf {
    y: u32,
    h: u32,
    cursor_x: u32,
}

#[derive(Clone, Debug)]
struct AtlasPage {
    shelves: Vec<Shelf>,
    used_y: u32,
}

/// Summary statistics for `GpuAtlasPacker`.
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasPackStats {
    pub page_dim: u32,
    pub layers: usize,
    pub placed_tiles: usize,
    pub overflowed: usize,
    pub used_pixels: u64,
    pub total_atlas_pixels: u64,
    pub fill_pct: f64,
    pub vram_mib: f64,
}

/// `2048 × 2048 × N` RGBA8 `Texture2DArray` shelf-packer with:
/// - 1px anti-bleed edge extrusion gutter
/// - Tight non-transparent cell bbox trimming for sprite sheets
/// - Automatic `<= 1024px` horizontal & vertical tiling for ultra-wide backgrounds
///   (e.g. Kate Ver3 `5697×435` walls never overflow `2048×2048`!)
/// - Optional CPU-side RGBA8 layer backing buffers ready for `wgpu::Queue::write_texture`
///   or WebGL2 `texSubImage3D`.
pub struct GpuAtlasPacker {
    page_dim: u32,
    gutter: u32,
    max_tile_dim: u32,
    store_pixels: bool,
    pages: Vec<AtlasPage>,
    layer_rgba: Vec<Vec<u8>>,
    used_pixels: u64,
    placed_tiles: usize,
    overflowed: usize,
    white_texel: AtlasRegion,
    tiled_textures: HashMap<TextureId, Vec<PackedTile>>,
    trimmed_sheets: HashMap<TextureId, Vec<PackedCell>>,
}

impl Default for GpuAtlasPacker {
    fn default() -> Self {
        Self::new(2048, 1, 1024, true)
    }
}

impl GpuAtlasPacker {
    /// Creates a new `Texture2DArray` shelf packer.
    ///
    /// Default parameters: `page_dim = 2048`, `gutter = 1`, `max_tile_dim = 1024`.
    pub fn new(page_dim: u32, gutter: u32, max_tile_dim: u32, store_pixels: bool) -> Self {
        let mut packer = Self {
            page_dim: page_dim.max(64),
            gutter,
            max_tile_dim: max_tile_dim.clamp(64, page_dim.saturating_sub(gutter).max(64)),
            store_pixels,
            pages: Vec::new(),
            layer_rgba: Vec::new(),
            used_pixels: 0,
            placed_tiles: 0,
            overflowed: 0,
            white_texel: AtlasRegion::default(),
            tiled_textures: HashMap::new(),
            trimmed_sheets: HashMap::new(),
        };
        // Reserve a 2x2 opaque white patch at (layer=0, 0, 0) for FillRect / text quads.
        let white = RgbaImage::new_filled(2, 2, pack_rgba(255, 255, 255, 255));
        if let Some(tile) = packer.alloc_and_copy(&white, 0, 0, 2, 2) {
            packer.white_texel = tile.region;
        }
        packer
    }

    #[inline]
    pub fn page_dim(&self) -> u32 {
        self.page_dim
    }

    #[inline]
    pub fn layer_count(&self) -> usize {
        self.pages.len()
    }

    #[inline]
    pub fn white_texel(&self) -> AtlasRegion {
        self.white_texel
    }

    /// Returns the raw RGBA8 backing slice (`page_dim * page_dim * 4` bytes) for `layer`,
    /// if pixel backing is enabled.
    pub fn layer_rgba_bytes(&self, layer: usize) -> Option<&[u8]> {
        self.layer_rgba.get(layer).map(Vec::as_slice)
    }

    /// Returns current packing statistics.
    pub fn stats(&self) -> AtlasPackStats {
        let page_px = u64::from(self.page_dim) * u64::from(self.page_dim);
        let total_atlas_pixels = page_px * (self.pages.len() as u64);
        let fill_pct = if total_atlas_pixels > 0 {
            (self.used_pixels as f64 / total_atlas_pixels as f64) * 100.0
        } else {
            0.0
        };
        let vram_mib = (total_atlas_pixels as f64 * 4.0) / (1024.0 * 1024.0);
        AtlasPackStats {
            page_dim: self.page_dim,
            layers: self.pages.len(),
            placed_tiles: self.placed_tiles,
            overflowed: self.overflowed,
            used_pixels: self.used_pixels,
            total_atlas_pixels,
            fill_pct,
            vram_mib,
        }
    }

    #[inline]
    fn to_norm_u16(coord: u32, dim: u32) -> u16 {
        ((u64::from(coord) * 65535 + u64::from(dim) / 2) / u64::from(dim)).min(65535) as u16
    }

    fn alloc_rect(&mut self, w: u32, h: u32) -> Option<(u16, u16, u16)> {
        let pw = w + self.gutter;
        let ph = h + self.gutter;
        if pw > self.page_dim || ph > self.page_dim || w == 0 || h == 0 {
            self.overflowed += 1;
            return None;
        }

        // Best-fit existing shelf across layers (minimal vertical waste)
        let mut best: Option<(usize, usize, u32)> = None;
        for (pi, page) in self.pages.iter().enumerate() {
            for (si, sh) in page.shelves.iter().enumerate() {
                if sh.h >= ph && sh.cursor_x + pw <= self.page_dim {
                    let waste = sh.h - ph;
                    if best.is_none_or(|b| waste < b.2) {
                        best = Some((pi, si, waste));
                    }
                }
            }
        }

        let (layer, x, y) = if let Some((pi, si, _)) = best {
            let sh = &mut self.pages[pi].shelves[si];
            let x = sh.cursor_x;
            let y = sh.y;
            sh.cursor_x += pw;
            (pi, x, y)
        } else {
            // Try opening a new shelf on an existing page
            let mut opened = None;
            for (pi, page) in self.pages.iter_mut().enumerate() {
                if page.used_y + ph <= self.page_dim {
                    let y = page.used_y;
                    page.used_y += ph;
                    page.shelves.push(Shelf {
                        y,
                        h: ph,
                        cursor_x: pw,
                    });
                    opened = Some((pi, 0u32, y));
                    break;
                }
            }
            if let Some(pos) = opened {
                pos
            } else {
                let pi = self.pages.len();
                self.pages.push(AtlasPage {
                    shelves: vec![Shelf {
                        y: 0,
                        h: ph,
                        cursor_x: pw,
                    }],
                    used_y: ph,
                });
                if self.store_pixels {
                    let dim = self.page_dim as usize;
                    self.layer_rgba.push(vec![0u8; dim * dim * 4]);
                }
                (pi, 0u32, 0u32)
            }
        };

        self.used_pixels += u64::from(w) * u64::from(h);
        self.placed_tiles += 1;
        Some((layer as u16, x as u16, y as u16))
    }

    fn alloc_and_copy(
        &mut self,
        img: &RgbaImage,
        src_x: u32,
        src_y: u32,
        w: u32,
        h: u32,
    ) -> Option<PackedTile> {
        let (layer, ax, ay) = self.alloc_rect(w, h)?;
        if self.store_pixels {
            let dim = self.page_dim as usize;
            let dst_buf = &mut self.layer_rgba[layer as usize];
            let sw = img.width as usize;
            for row in 0..(h as usize) {
                let sy = src_y as usize + row;
                let dy = ay as usize + row;
                for col in 0..(w as usize) {
                    let px = img.pixels[sy * sw + src_x as usize + col];
                    let (r, g, b, a) = unpack_rgba(px);
                    let d = (dy * dim + ax as usize + col) * 4;
                    dst_buf[d] = r;
                    dst_buf[d + 1] = g;
                    dst_buf[d + 2] = b;
                    dst_buf[d + 3] = a;
                }
                // 1px right-edge extrusion to prevent bilinear bleed
                if self.gutter > 0 && (ax as usize + w as usize) < dim {
                    let px = img.pixels[sy * sw + src_x as usize + w as usize - 1];
                    let (r, g, b, a) = unpack_rgba(px);
                    let d = (dy * dim + ax as usize + w as usize) * 4;
                    dst_buf[d] = r;
                    dst_buf[d + 1] = g;
                    dst_buf[d + 2] = b;
                    dst_buf[d + 3] = a;
                }
            }
            // 1px bottom-edge extrusion
            if self.gutter > 0 && (ay as usize + h as usize) < dim {
                let sy = src_y as usize + h as usize - 1;
                let dy = ay as usize + h as usize;
                for col in 0..(w as usize) {
                    let px = img.pixels[sy * sw + src_x as usize + col];
                    let (r, g, b, a) = unpack_rgba(px);
                    let d = (dy * dim + ax as usize + col) * 4;
                    dst_buf[d] = r;
                    dst_buf[d + 1] = g;
                    dst_buf[d + 2] = b;
                    dst_buf[d + 3] = a;
                }
            }
        }
        let region = AtlasRegion {
            layer,
            u0: Self::to_norm_u16(u32::from(ax), self.page_dim),
            v0: Self::to_norm_u16(u32::from(ay), self.page_dim),
            u1: Self::to_norm_u16(u32::from(ax) + w, self.page_dim),
            v1: Self::to_norm_u16(u32::from(ay) + h, self.page_dim),
        };
        Some(PackedTile {
            src_x,
            src_y,
            w,
            h,
            layer,
            atlas_x: ax,
            atlas_y: ay,
            region,
        })
    }

    /// Packs a background/UI/arbitrary image, automatically splitting into `<= max_tile_dim`
    /// (`<= 1024px`) horizontal and vertical tiles so wide walls like Kate Ver3 `5697×435`
    /// pack cleanly into `2048×2048` layers with zero overflows.
    pub fn pack_tiled_image(&mut self, id: TextureId, img: &RgbaImage) -> &[PackedTile] {
        let mut tiles = Vec::new();
        let mut ty = 0u32;
        while ty < img.height {
            let sh = (img.height - ty).min(self.max_tile_dim);
            let mut tx = 0u32;
            while tx < img.width {
                let sw = (img.width - tx).min(self.max_tile_dim);
                if let Some(tile) = self.alloc_and_copy(img, tx, ty, sw, sh) {
                    tiles.push(tile);
                }
                tx += sw;
            }
            ty += sh;
        }
        self.tiled_textures.insert(id, tiles);
        &self.tiled_textures[&id]
    }

    /// Slices a sprite sheet into `(cell_w, cell_h)` grid cells (`1px` inner gutter),
    /// trims each cell's tight non-transparent bounding box, and shelf-packs all non-empty
    /// cells (height-sorted descending for optimal packing efficiency).
    pub fn pack_sprite_sheet(
        &mut self,
        id: TextureId,
        img: &RgbaImage,
        cell_w: u32,
        cell_h: u32,
    ) -> &[PackedCell] {
        if cell_w == 0 || cell_h == 0 {
            self.trimmed_sheets.insert(id, Vec::new());
            return &self.trimmed_sheets[&id];
        }
        let w = img.width as usize;
        let h = img.height as usize;
        let cw = cell_w as usize;
        let ch = cell_h as usize;
        let step_x = cw + 1;
        let step_y = ch + 1;
        let cols = (w + 1) / step_x;
        let rows = (h + 1) / step_y;

        struct TrimmedSpec {
            cell_index: u32,
            abs_x: u32,
            abs_y: u32,
            trim_x: u16,
            trim_y: u16,
            trim_w: u16,
            trim_h: u16,
        }

        let mut specs = Vec::new();
        let mut cell_index = 0u32;
        for r in 0..rows {
            let y0 = r * step_y;
            let y1 = (y0 + ch).min(h);
            for c in 0..cols {
                let x0 = c * step_x;
                let x1 = (x0 + cw).min(w);
                let mut min_x = x1;
                let mut min_y = y1;
                let mut max_x = x0;
                let mut max_y = y0;
                let mut any = false;
                for y in y0..y1 {
                    let row = &img.pixels[y * w..(y + 1) * w];
                    for (x, &px) in row.iter().enumerate().take(x1).skip(x0) {
                        if (px >> 24) != 0 {
                            if x < min_x {
                                min_x = x;
                            }
                            if x > max_x {
                                max_x = x;
                            }
                            if y < min_y {
                                min_y = y;
                            }
                            if y > max_y {
                                max_y = y;
                            }
                            any = true;
                        }
                    }
                }
                if any {
                    specs.push(TrimmedSpec {
                        cell_index,
                        abs_x: min_x as u32,
                        abs_y: min_y as u32,
                        trim_x: (min_x - x0) as u16,
                        trim_y: (min_y - y0) as u16,
                        trim_w: (max_x - min_x + 1) as u16,
                        trim_h: (max_y - min_y + 1) as u16,
                    });
                }
                cell_index += 1;
            }
        }

        // Height-sorted descending for tighter shelf packing
        specs.sort_unstable_by(|a, b| {
            b.trim_h
                .cmp(&a.trim_h)
                .then_with(|| b.trim_w.cmp(&a.trim_w))
        });

        let mut cells = Vec::with_capacity(specs.len());
        for sp in specs {
            let mut tiles = Vec::new();
            let mut ty = 0u32;
            while ty < u32::from(sp.trim_h) {
                let sh = (u32::from(sp.trim_h) - ty).min(self.max_tile_dim);
                let mut tx = 0u32;
                while tx < u32::from(sp.trim_w) {
                    let sw = (u32::from(sp.trim_w) - tx).min(self.max_tile_dim);
                    if let Some(tile) =
                        self.alloc_and_copy(img, sp.abs_x + tx, sp.abs_y + ty, sw, sh)
                    {
                        tiles.push(tile);
                    }
                    tx += sw;
                }
                ty += sh;
            }
            cells.push(PackedCell {
                cell_index: sp.cell_index,
                trim_x: sp.trim_x,
                trim_y: sp.trim_y,
                trim_w: sp.trim_w,
                trim_h: sp.trim_h,
                tiles,
            });
        }
        cells.sort_unstable_by_key(|c| c.cell_index);
        self.trimmed_sheets.insert(id, cells);
        &self.trimmed_sheets[&id]
    }

    pub fn tiled_texture(&self, id: TextureId) -> Option<&[PackedTile]> {
        self.tiled_textures.get(&id).map(Vec::as_slice)
    }

    pub fn trimmed_sheet(&self, id: TextureId) -> Option<&[PackedCell]> {
        self.trimmed_sheets.get(&id).map(Vec::as_slice)
    }

    pub fn clear(&mut self) {
        self.pages.clear();
        self.layer_rgba.clear();
        self.used_pixels = 0;
        self.placed_tiles = 0;
        self.overflowed = 0;
        self.tiled_textures.clear();
        self.trimmed_sheets.clear();
        let white = RgbaImage::new_filled(2, 2, pack_rgba(255, 255, 255, 255));
        if let Some(tile) = self.alloc_and_copy(&white, 0, 0, 2, 2) {
            self.white_texel = tile.region;
        }
    }
}

/// Converts a unified `&[RenderCommand]` frame stream into `32 B` `GpuQuadInstance` records
/// grouped into minimal `GpuDrawBatch` runs (typically 1 draw call for the entire frame).
pub struct GpuAtlasBatcher {
    pub instances: Vec<GpuQuadInstance>,
    pub batches: Vec<GpuDrawBatch>,
}

impl Default for GpuAtlasBatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuAtlasBatcher {
    pub fn new() -> Self {
        Self {
            instances: Vec::with_capacity(512),
            batches: Vec::with_capacity(8),
        }
    }

    #[inline]
    fn push_instance(
        &mut self,
        cur_blend: &mut Option<BlendMode>,
        batch_start: &mut u32,
        blend: BlendMode,
        inst: GpuQuadInstance,
    ) {
        if *cur_blend != Some(blend) {
            if let Some(prev) = *cur_blend {
                let end = self.instances.len() as u32;
                if end > *batch_start {
                    self.batches.push(GpuDrawBatch {
                        blend: prev,
                        instance_start: *batch_start,
                        instance_count: end - *batch_start,
                    });
                }
            }
            *cur_blend = Some(blend);
            *batch_start = self.instances.len() as u32;
        }
        self.instances.push(inst);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_white_rect(
        &mut self,
        cur_blend: &mut Option<BlendMode>,
        batch_start: &mut u32,
        white: AtlasRegion,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rgba: u32,
        blend: BlendMode,
    ) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.push_instance(
            cur_blend,
            batch_start,
            blend,
            GpuQuadInstance {
                pos_size: [x as f32, y as f32, w as f32, h as f32],
                uv_rect: [white.u0, white.v0, white.u1, white.v1],
                tint_rgba: rgba,
                layer_flags: u32::from(white.layer),
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_text_quads(
        &mut self,
        cur_blend: &mut Option<BlendMode>,
        batch_start: &mut u32,
        white: AtlasRegion,
        text: &str,
        x: i32,
        y: i32,
        rgba: u32,
        scale: i32,
    ) {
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
                let mut col = 0;
                while col < 8 {
                    if (bits & (0x80 >> col)) != 0 {
                        let start = col;
                        while col < 8 && (bits & (0x80 >> col)) != 0 {
                            col += 1;
                        }
                        self.emit_white_rect(
                            cur_blend,
                            batch_start,
                            white,
                            cur_x + start * s,
                            cur_y + (row as i32) * s,
                            (col - start) * s,
                            s,
                            rgba,
                            BlendMode::Alpha,
                        );
                    } else {
                        col += 1;
                    }
                }
            }
            cur_x += 8 * s;
        }
    }

    /// Encodes `cmds` into `self.instances` and `self.batches` using packed atlas regions.
    pub fn submit_frame(&mut self, cmds: &[RenderCommand], atlas: &GpuAtlasPacker) {
        self.instances.clear();
        self.batches.clear();
        let white = atlas.white_texel();
        let mut cur_blend: Option<BlendMode> = None;
        let mut batch_start = 0u32;

        for cmd in cmds {
            match cmd {
                RenderCommand::Clear { rgb24 } => {
                    self.emit_white_rect(
                        &mut cur_blend,
                        &mut batch_start,
                        white,
                        0,
                        0,
                        lf2_core::WINDOW_WIDTH,
                        lf2_core::WINDOW_HEIGHT,
                        pack_rgb24(*rgb24, 255),
                        BlendMode::Alpha,
                    );
                }
                RenderCommand::FillRect {
                    x,
                    y,
                    w,
                    h,
                    rgba,
                    blend,
                } => {
                    self.emit_white_rect(
                        &mut cur_blend,
                        &mut batch_start,
                        white,
                        *x,
                        *y,
                        *w,
                        *h,
                        *rgba,
                        *blend,
                    );
                }
                RenderCommand::StrokeRect {
                    x,
                    y,
                    w,
                    h,
                    rgba,
                    blend,
                } => {
                    if *w <= 0 || *h <= 0 {
                        continue;
                    }
                    self.emit_white_rect(
                        &mut cur_blend,
                        &mut batch_start,
                        white,
                        *x,
                        *y,
                        *w,
                        1,
                        *rgba,
                        *blend,
                    );
                    if *h > 1 {
                        self.emit_white_rect(
                            &mut cur_blend,
                            &mut batch_start,
                            white,
                            *x,
                            *y + *h - 1,
                            *w,
                            1,
                            *rgba,
                            *blend,
                        );
                    }
                    if *h > 2 {
                        self.emit_white_rect(
                            &mut cur_blend,
                            &mut batch_start,
                            white,
                            *x,
                            *y + 1,
                            1,
                            *h - 2,
                            *rgba,
                            *blend,
                        );
                        if *w > 1 {
                            self.emit_white_rect(
                                &mut cur_blend,
                                &mut batch_start,
                                white,
                                *x + *w - 1,
                                *y + 1,
                                1,
                                *h - 2,
                                *rgba,
                                *blend,
                            );
                        }
                    }
                }
                RenderCommand::DrawAtlasQuad {
                    x,
                    y,
                    w,
                    h,
                    region,
                    tint_rgba,
                    flip_x,
                    blend,
                } => {
                    let (u0, u1) = if *flip_x {
                        (region.u1, region.u0)
                    } else {
                        (region.u0, region.u1)
                    };
                    self.push_instance(
                        &mut cur_blend,
                        &mut batch_start,
                        *blend,
                        GpuQuadInstance {
                            pos_size: [f32::from(*x), f32::from(*y), f32::from(*w), f32::from(*h)],
                            uv_rect: [u0, region.v0, u1, region.v1],
                            tint_rgba: *tint_rgba,
                            layer_flags: u32::from(region.layer),
                        },
                    );
                }
                RenderCommand::BlitSprite {
                    texture,
                    src,
                    dst_x,
                    dst_y,
                    flip_x,
                    alpha,
                    blend,
                } => {
                    let Some(tiles) = atlas.tiled_texture(*texture) else {
                        continue;
                    };
                    let tint = pack_rgba(255, 255, 255, *alpha);
                    let dim = atlas.page_dim();
                    for tile in tiles {
                        let (sx, sy, sw, sh, dx, dy) = if let Some(sr) = *src {
                            let ix0 = sr.x.max(tile.src_x as i32);
                            let iy0 = sr.y.max(tile.src_y as i32);
                            let ix1 = (sr.x + sr.w).min((tile.src_x + tile.w) as i32);
                            let iy1 = (sr.y + sr.h).min((tile.src_y + tile.h) as i32);
                            if ix0 >= ix1 || iy0 >= iy1 {
                                continue;
                            }
                            let local_x = ix0 - sr.x;
                            let local_y = iy0 - sr.y;
                            let piece_w = ix1 - ix0;
                            let piece_h = iy1 - iy0;
                            let out_x = if *flip_x {
                                *dst_x + (sr.w - local_x - piece_w)
                            } else {
                                *dst_x + local_x
                            };
                            (
                                (ix0 - tile.src_x as i32) as u32,
                                (iy0 - tile.src_y as i32) as u32,
                                piece_w as u32,
                                piece_h as u32,
                                out_x,
                                *dst_y + local_y,
                            )
                        } else {
                            let out_x = *dst_x + tile.src_x as i32;
                            (0, 0, tile.w, tile.h, out_x, *dst_y + tile.src_y as i32)
                        };

                        let ax0 = u32::from(tile.atlas_x) + sx;
                        let ay0 = u32::from(tile.atlas_y) + sy;
                        let mut u0 = GpuAtlasPacker::to_norm_u16(ax0, dim);
                        let v0 = GpuAtlasPacker::to_norm_u16(ay0, dim);
                        let mut u1 = GpuAtlasPacker::to_norm_u16(ax0 + sw, dim);
                        let v1 = GpuAtlasPacker::to_norm_u16(ay0 + sh, dim);
                        if *flip_x {
                            std::mem::swap(&mut u0, &mut u1);
                        }
                        self.push_instance(
                            &mut cur_blend,
                            &mut batch_start,
                            *blend,
                            GpuQuadInstance {
                                pos_size: [dx as f32, dy as f32, sw as f32, sh as f32],
                                uv_rect: [u0, v0, u1, v1],
                                tint_rgba: tint,
                                layer_flags: u32::from(tile.layer),
                            },
                        );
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
                        self.emit_text_quads(
                            &mut cur_blend,
                            &mut batch_start,
                            white,
                            text,
                            *x + s,
                            *y + s,
                            pack_rgba(10, 10, 20, 255),
                            s,
                        );
                    }
                    self.emit_text_quads(
                        &mut cur_blend,
                        &mut batch_start,
                        white,
                        text,
                        *x,
                        *y,
                        *rgba,
                        s,
                    );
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
                    self.emit_white_rect(
                        &mut cur_blend,
                        &mut batch_start,
                        white,
                        *x,
                        *y,
                        (text.len() as i32) * 8 * s,
                        8 * s,
                        bg_rgba,
                        BlendMode::Alpha,
                    );
                    self.emit_text_quads(
                        &mut cur_blend,
                        &mut batch_start,
                        white,
                        text,
                        *x,
                        *y,
                        fg_rgba,
                        s,
                    );
                }
            }
        }

        if let Some(prev) = cur_blend {
            let end = self.instances.len() as u32;
            if end > batch_start {
                self.batches.push(GpuDrawBatch {
                    blend: prev,
                    instance_start: batch_start,
                    instance_count: end - batch_start,
                });
            }
        }
    }

    /// Encodes all queued instances as raw 32-byte little-endian bytes for GPU upload.
    pub fn to_instance_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.instances.len() * GpuQuadInstance::BYTE_SIZE);
        encode_gpu_instances_bytes(&self.instances, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_quad_instance_is_exact_32_bytes() {
        assert_eq!(std::mem::size_of::<GpuQuadInstance>(), 32);
        let inst = GpuQuadInstance {
            pos_size: [10.0, 20.0, 80.0, 80.0],
            uv_rect: [100, 200, 300, 400],
            tint_rgba: 0xFFFF_FFFF,
            layer_flags: 2,
        };
        let bytes = inst.to_le_bytes();
        assert_eq!(bytes.len(), 32);
        assert_eq!(inst.to_f32_8().len(), 8);
    }

    #[test]
    fn atlas_packer_tiles_5697x435_wall_without_overflow() {
        let wall = RgbaImage::new_filled(5697, 435, pack_rgba(80, 90, 110, 255));
        let mut atlas = GpuAtlasPacker::new(2048, 1, 1024, false);
        let tiles = atlas.pack_tiled_image(TextureId(1), &wall);
        // ceil(5697 / 1024) = 6 horizontal tiles, 1 vertical tile
        assert_eq!(tiles.len(), 6);
        assert_eq!(tiles.last().unwrap().w, 5697 - 5 * 1024);
        let stats = atlas.stats();
        assert_eq!(stats.overflowed, 0);
        assert!(stats.layers <= 2);

        let mut batcher = GpuAtlasBatcher::new();
        let cmds = [RenderCommand::BlitSprite {
            texture: TextureId(1),
            src: None,
            dst_x: 0,
            dst_y: 0,
            flip_x: false,
            alpha: 255,
            blend: BlendMode::Alpha,
        }];
        batcher.submit_frame(&cmds, &atlas);
        assert_eq!(batcher.batches.len(), 1);
        assert_eq!(batcher.instances.len(), 6);
        assert_eq!(batcher.to_instance_bytes().len(), 6 * 32);
    }

    #[test]
    fn atlas_packer_trims_sprite_cells_tightly() {
        // 2x1 sheet of 20x20 cells with 1px gutter (width=41, height=20)
        let mut sheet = RgbaImage::new_filled(41, 20, 0);
        // Cell 0: small 4x5 solid box at (6, 7)
        for y in 7..12 {
            for x in 6..10 {
                sheet.set_pixel(x, y, pack_rgba(255, 0, 0, 255));
            }
        }
        // Cell 1: completely transparent -> skipped!
        let mut atlas = GpuAtlasPacker::new(2048, 1, 1024, true);
        let cells = atlas.pack_sprite_sheet(TextureId(2), &sheet, 20, 20);
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].cell_index, 0);
        assert_eq!(cells[0].trim_x, 6);
        assert_eq!(cells[0].trim_y, 7);
        assert_eq!(cells[0].trim_w, 4);
        assert_eq!(cells[0].trim_h, 5);
        assert_eq!(atlas.stats().overflowed, 0);
    }
}
