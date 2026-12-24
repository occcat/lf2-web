//! Prepares frames for a GPU that draws exactly the pixels of the software rasterizer.
//!
//! Fixed-function blending rounds differently from card to card, and overlapping sprites add those
//! differences up. The GPU therefore does not blend quads one after another. A single full-screen
//! pass computes every pixel: the picture is divided into tiles, each tile lists the quads touching
//! it in drawing order, and the shader applies them with the integer arithmetic of
//! [`crate::software`].
//!
//! [`FrameComposer`] turns [`RenderCommand`]s into that data and decides which parts of which
//! textures are in GPU memory. The two shaders ([`COMPOSE_GLSL`], [`COMPOSE_WGSL`]) read it.
//!
//! * **Atlas**: [`ATLAS_LAYERS`] layers of [`LAYER_SIZE`]² RGBA8 texels, divided into pages of
//!   [`PAGE_SIZE`]² texels. Textures are cut into pages and only pages that a frame draws are
//!   uploaded. When the atlas is full, the pages not drawn for the longest time make room.
//!   The first page holds the font, 16 glyphs per row.
//! * **Quads**: four words each, [`QUADS_PER_ROW`] per texture row. From the lowest bit:
//!   1. `x:10 y:10 mirrored:1 blend:2 kind:2 scale:7`
//!   2. `width:10 height:10`
//!   3. sprite: `x:11 y:11 layer:10` in the atlas; glyph: `x:10 y:10 index:8`, the hidden
//!      columns and rows of a cell cut off by the screen edge
//!   4. RGBA colour; only the alpha is used for sprites
//! * **Words**: one per tile, `first:20 count:12`, then the quad indices of all tiles, two per word.
//!   `first` counts indices from the start of the words.

use crate::bmp::{pack_rgb24, pack_rgba, RgbaImage};
use crate::cache::{TextureCache, TextureEntry};
use crate::command::{BlendMode, RenderCommand, TextureId};
use crate::font8x10::{glyph_index, FONT_8X10, GLYPH_ROWS};
use crate::software::{glyph_cells, outline, pack_bgr, visible_rect, VisibleBlit, TEXT_SHADOW};
use crate::sprite::Rect;
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
use std::ops::Range;

/// Fragment shader for WebGL2, followed by a NUL byte.
pub const COMPOSE_GLSL: &str = concat!(include_str!("compose.glsl"), "\0");
/// Vertex and fragment shader for `wgpu`.
pub const COMPOSE_WGSL: &str = include_str!("compose.wgsl");

/// Changes with the data layout, so that hosts built for another one do not use it.
pub const COMPOSE_ABI: u32 = 1;
pub const LAYER_SIZE: u32 = 2048;
/// 64 MiB. Over 1000 pages, while crowded battles draw about 300 in one frame.
pub const ATLAS_LAYERS: u32 = 4;
pub const PAGE_SIZE: u32 = 128;
pub const QUADS_PER_ROW: usize = 256;
pub const WORDS_PER_ROW: usize = 1024;
/// Height of a texture that holds any number of quads or words.
pub const MAX_QUAD_ROWS: u32 = 256;
pub const MAX_WORD_ROWS: u32 = 512;

const WIDTH: usize = WINDOW_WIDTH as usize;
const HEIGHT: usize = WINDOW_HEIGHT as usize;
const TILE_SIZE: usize = 32;
const TILES_X: usize = WIDTH.div_ceil(TILE_SIZE);
const TILES_Y: usize = HEIGHT.div_ceil(TILE_SIZE);
const PAGES_PER_ROW: usize = (LAYER_SIZE / PAGE_SIZE) as usize;
const PAGES_PER_LAYER: usize = PAGES_PER_ROW * PAGES_PER_ROW;
const FONT_PAGE: usize = 0;
const MAX_QUADS_PER_TILE: usize = 0xFFF;
const MAX_INDICES: usize = 0xF_FFFF;
const MAX_TEXT_SCALE: i32 = 0x7F;

const SOLID: u32 = 0;
const SPRITE: u32 = 1;
const GLYPH: u32 = 2;

pub type Quad = [u32; 4];

/// Where a page of texels belongs in the atlas.
#[derive(Debug)]
pub struct PageUpload<'a> {
    pub layer: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// `w * h` RGBA8 texels.
    pub texels: &'a [u32],
}

/// What a page of the atlas holds.
#[derive(Copy, Clone, Debug)]
struct Slot {
    texture: TextureId,
    /// [`TextureEntry::serial`]; ids are reused after the cache was cleared.
    serial: u64,
    /// Column and row of the page inside the texture.
    page: (u32, u32),
    last_used: u64,
    /// The texels still have to be copied to the GPU.
    pending: bool,
}

/// Slots of the pages of one texture, `0` where a page is not in the atlas.
#[derive(Clone, Debug, Default)]
struct PageTable {
    serial: u64,
    columns: usize,
    slots: Vec<u16>,
}

#[derive(Clone, Debug)]
struct PageCache {
    layers: usize,
    slots: Vec<Option<Slot>>,
    /// Indexed by [`TextureId`].
    tables: Vec<PageTable>,
    pending: Vec<u16>,
    font_pending: bool,
    /// Counts frames for "not drawn for the longest time".
    clock: u64,
    evicted: u64,
}

impl PageCache {
    fn new(layers: u32) -> Self {
        Self {
            layers: layers as usize,
            slots: vec![None; layers as usize * PAGES_PER_LAYER],
            tables: Vec::new(),
            pending: Vec::new(),
            font_pending: true,
            clock: 0,
            evicted: 0,
        }
    }

    /// Layer, column and row of a slot's first texel. Neighbouring slots are on different layers, so
    /// that even a small picture such as the self test uses all of them.
    fn position(&self, slot: usize) -> (u32, u32, u32) {
        let (layer, page) = (slot % self.layers, slot / self.layers);
        let (row, column) = (page / PAGES_PER_ROW, page % PAGES_PER_ROW);
        (
            layer as u32,
            column as u32 * PAGE_SIZE,
            row as u32 * PAGE_SIZE,
        )
    }

    /// The atlas page showing page `(column, row)` of a texture, which becomes pending if it was
    /// not there. `None` if this frame needs more pages than there are.
    fn locate(&mut self, id: TextureId, entry: &TextureEntry, page: (u32, u32)) -> Option<usize> {
        let index = id.0 as usize;
        if self.tables.len() <= index {
            self.tables.resize_with(index + 1, PageTable::default);
        }
        let table = &mut self.tables[index];
        if table.serial != entry.serial() || table.slots.is_empty() {
            let pages = |size: u32| size.div_ceil(PAGE_SIZE) as usize;
            table.serial = entry.serial();
            table.columns = pages(entry.width);
            table.slots.clear();
            table
                .slots
                .resize(pages(entry.width) * pages(entry.height), 0);
        }
        let at = page.1 as usize * table.columns + page.0 as usize;
        let known = usize::from(table.slots[at]);
        if let Some(slot) = self.slots[known].as_mut().filter(|_| known != 0) {
            slot.last_used = self.clock;
            return Some(known);
        }

        let free = self.free_slot()?;
        self.tables[index].slots[at] = free as u16;
        self.slots[free] = Some(Slot {
            texture: id,
            serial: entry.serial(),
            page,
            last_used: self.clock,
            pending: true,
        });
        self.pending.push(free as u16);
        Some(free)
    }

    fn free_slot(&mut self) -> Option<usize> {
        let age = |slot: &Option<Slot>| slot.map_or(0, |s| s.last_used + 1);
        let (oldest, slot) = (0..)
            .zip(&self.slots)
            .skip(FONT_PAGE + 1)
            .min_by_key(|(_, slot)| age(slot))?;
        if let Some(slot) = *slot {
            if slot.last_used == self.clock {
                return None;
            }
            self.evicted += 1;
            let table = &mut self.tables[slot.texture.0 as usize];
            if table.serial == slot.serial {
                let at = slot.page.1 as usize * table.columns + slot.page.0 as usize;
                table.slots[at] = 0;
            }
            if slot.pending {
                self.pending.retain(|&p| usize::from(p) != oldest);
            }
            self.slots[oldest] = None;
        }
        Some(oldest)
    }
}

/// What the atlas is doing, for diagnostics.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposeStats {
    /// Quads in the last frame.
    pub quads: usize,
    /// Atlas pages that hold something, and how many there are.
    pub pages: usize,
    pub capacity: usize,
    /// Pages drawn by the last frame.
    pub pages_in_frame: usize,
    /// Pages replaced since the start.
    pub evicted: u64,
}

/// Translates the commands of one picture at a time into the data the shaders read.
#[derive(Clone, Debug)]
pub struct FrameComposer {
    quads: Vec<Quad>,
    quad_count: usize,
    /// Quad indices per tile.
    tiles: Vec<Vec<u16>>,
    words: Vec<u32>,
    pages: PageCache,
    /// Why the current frame cannot be composed.
    problem: Option<&'static str>,
    scratch: Vec<u32>,
}

impl Default for FrameComposer {
    fn default() -> Self {
        Self::new(ATLAS_LAYERS)
    }
}

impl FrameComposer {
    pub fn new(layers: u32) -> Self {
        Self {
            quads: Vec::new(),
            quad_count: 0,
            tiles: vec![Vec::new(); TILES_X * TILES_Y],
            words: Vec::new(),
            pages: PageCache::new(layers),
            problem: None,
            scratch: Vec::new(),
        }
    }

    /// Prepares a whole picture, starting from black. Fails if it needs more than the layout or the
    /// atlas can hold. Then [`Self::quads`] and [`Self::words`] are meaningless.
    pub fn compose(
        &mut self,
        commands: &[RenderCommand],
        cache: &TextureCache,
    ) -> Result<(), &'static str> {
        self.pages.clock += 1;
        self.quads.clear();
        self.tiles.iter_mut().for_each(Vec::clear);
        self.problem = None;
        for command in commands {
            self.execute(command, cache);
        }
        self.finish()
    }

    /// Joins the tile lists and pads everything to whole texture rows.
    fn finish(&mut self) -> Result<(), &'static str> {
        let indices: usize = self.tiles.iter().map(Vec::len).sum();
        let lists = self.tiles.len() * 2;
        if lists + indices > MAX_INDICES || self.tiles.iter().any(|t| t.len() > MAX_QUADS_PER_TILE)
        {
            self.problem = Some("too many overlapping sprites");
        }
        if let Some(problem) = self.problem {
            return Err(problem);
        }
        self.words.clear();
        let mut first = lists;
        for tile in &self.tiles {
            self.words.push(first as u32 | (tile.len() as u32) << 20);
            first += tile.len();
        }
        let mut half = None;
        for &index in self.tiles.iter().flatten() {
            match half.take() {
                None => half = Some(u32::from(index)),
                Some(low) => self.words.push(low | u32::from(index) << 16),
            }
        }
        self.words.extend(half);
        let words = self.words.len().next_multiple_of(WORDS_PER_ROW);
        self.words.resize(words, 0);
        self.quad_count = self.quads.len();
        let quads = self.quad_count.max(1).next_multiple_of(QUADS_PER_ROW);
        self.quads.resize(quads, [0; 4]);
        Ok(())
    }

    /// Quads of the picture, in rows of [`QUADS_PER_ROW`].
    pub fn quads(&self) -> &[Quad] {
        &self.quads
    }

    /// Tile lists of the picture, in rows of [`WORDS_PER_ROW`].
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    /// Texels that have to be in the atlas before the picture is drawn. Call until it
    /// returns `None`. Pages nobody asked for stay due, so skipping a frame loses nothing.
    pub fn next_page(&mut self, cache: &TextureCache) -> Option<PageUpload<'_>> {
        if std::mem::take(&mut self.pages.font_pending) {
            draw_font(&mut self.scratch);
            let (layer, x, y) = self.pages.position(FONT_PAGE);
            return Some(PageUpload {
                layer,
                x,
                y,
                w: PAGE_SIZE,
                h: PAGE_SIZE,
                texels: &self.scratch,
            });
        }
        while let Some(index) = self.pages.pending.pop() {
            let index = usize::from(index);
            let Some(slot) = self.pages.slots[index].as_mut() else {
                continue;
            };
            slot.pending = false;
            // A texture that is gone by now is not drawn any more either.
            let entry = cache.get(slot.texture);
            let Some(entry) = entry.filter(|e| e.serial() == slot.serial) else {
                continue;
            };
            let part = |page: u32, size: u32| {
                let start = page * PAGE_SIZE;
                start as usize..size.min(start + PAGE_SIZE) as usize
            };
            let columns = part(slot.page.0, entry.width);
            let rows = part(slot.page.1, entry.height);
            let (w, h) = (columns.len() as u32, rows.len() as u32);
            copy_texels(entry, columns, rows, &mut self.scratch);
            let (layer, x, y) = self.pages.position(index);
            return Some(PageUpload {
                layer,
                x,
                y,
                w,
                h,
                texels: &self.scratch,
            });
        }
        None
    }

    /// The GPU lost the atlas: everything has to be uploaded again.
    pub fn forget_pages(&mut self) {
        self.pages = PageCache::new(self.pages.layers as u32);
    }

    pub fn stats(&self) -> ComposeStats {
        let slots = || self.pages.slots.iter().flatten();
        let current = |slot: &&Slot| slot.last_used == self.pages.clock;
        ComposeStats {
            quads: self.quad_count,
            pages: slots().count(),
            capacity: self.pages.slots.len() - 1,
            pages_in_frame: slots().filter(current).count(),
            evicted: self.pages.evicted,
        }
    }

    fn execute(&mut self, command: &RenderCommand, cache: &TextureCache) {
        match command {
            RenderCommand::Clear { rgb24 } => {
                let all = (0, 0, WIDTH as i32, HEIGHT as i32);
                self.fill(all, pack_rgb24(*rgb24, 255), BlendMode::Opaque);
            }
            RenderCommand::FillRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            } => self.fill((*x, *y, *w, *h), *rgba, *blend),
            RenderCommand::StrokeRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            } => {
                for part in outline(*x, *y, *w, *h) {
                    self.fill(part, *rgba, *blend);
                }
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
                if let Some(entry) = cache.get(*texture) {
                    self.blit(
                        *texture,
                        entry,
                        *src,
                        (*dst_x, *dst_y),
                        *flip_x,
                        *alpha,
                        *blend,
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
                    self.text(text, *x + s, *y + s, TEXT_SHADOW, s);
                }
                self.text(text, *x, *y, *rgba, s);
            }
            RenderCommand::DrawTextOpaque {
                text,
                x,
                y,
                bg_bgr,
                fg_bgr,
                scale,
            } => {
                let s = (*scale).max(1);
                let cells = (*x, *y, text.len() as i32 * 8 * s, GLYPH_ROWS as i32 * s);
                self.fill(cells, pack_bgr(*bg_bgr), BlendMode::Opaque);
                self.text(text, *x, *y, pack_bgr(*fg_bgr), s);
            }
        }
    }

    fn fill(&mut self, rect: (i32, i32, i32, i32), rgba: u32, blend: BlendMode) {
        let alpha = rgba >> 24;
        if alpha == 0 && blend != BlendMode::Opaque {
            return;
        }
        let Some((columns, rows)) = visible_rect(rect, WIDTH as u32, HEIGHT as u32) else {
            return;
        };
        let covers = match blend {
            BlendMode::Opaque => true,
            BlendMode::Alpha => alpha == 255,
            BlendMode::Additive => false,
        };
        self.push(columns, rows, SOLID, blend, [0, 0, rgba], covers);
    }

    fn text(&mut self, text: &str, x: i32, y: i32, rgba: u32, scale: i32) {
        if scale > MAX_TEXT_SCALE {
            self.problem = Some("text is too large");
            return;
        }
        if rgba >> 24 == 0 {
            return;
        }
        for (ch, x, y) in glyph_cells(text, x, y, scale) {
            if ch == b' ' {
                continue;
            }
            let cell = (x, y, 8 * scale, GLYPH_ROWS as i32 * scale);
            let Some((columns, rows)) = visible_rect(cell, WIDTH as u32, HEIGHT as u32) else {
                continue;
            };
            let hidden_x = (columns.start as i32 - x) as u32;
            let hidden_y = (rows.start as i32 - y) as u32;
            let source = hidden_x | hidden_y << 10 | (glyph_index(ch) as u32) << 20;
            let extra = [(scale as u32) << 25, source, rgba];
            self.push(columns, rows, GLYPH, BlendMode::Alpha, extra, false);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn blit(
        &mut self,
        id: TextureId,
        entry: &TextureEntry,
        src: Option<Rect>,
        (dst_x, dst_y): (i32, i32),
        flip_x: bool,
        alpha: u8,
        blend: BlendMode,
    ) {
        if alpha == 0 && blend != BlendMode::Opaque {
            return;
        }
        let (width, height) = (WIDTH as u32, HEIGHT as u32);
        let visible = VisibleBlit::new(entry, src, dst_x, dst_y, flip_x, blend, width, height);
        let Some(visible) = visible else {
            return;
        };
        let covers = match blend {
            BlendMode::Opaque => true,
            BlendMode::Alpha => alpha == 255 && entry.opaque,
            BlendMode::Additive => false,
        };
        let VisibleBlit {
            columns,
            rows,
            texels_x,
            texels_y,
        } = visible;
        for (row, part_y) in page_parts(&texels_y) {
            let top = rows.start + part_y.start - texels_y.start;
            for (column, part_x) in page_parts(&texels_x) {
                let left = if flip_x {
                    columns.start + texels_x.end - part_x.end
                } else {
                    columns.start + part_x.start - texels_x.start
                };
                let Some(slot) = self.pages.locate(id, entry, (column, row)) else {
                    self.problem = Some("too many textures on screen");
                    return;
                };
                let (layer, x, y) = self.pages.position(slot);
                let inside = |texel: usize| (texel % PAGE_SIZE as usize) as u32;
                let source =
                    (x + inside(part_x.start)) | (y + inside(part_y.start)) << 11 | layer << 22;
                let extra = [u32::from(flip_x) << 20, source, u32::from(alpha) << 24];
                let (across, down) = (left..left + part_x.len(), top..top + part_y.len());
                self.push(across, down, SPRITE, blend, extra, covers);
            }
        }
    }

    /// Adds a quad to the tiles it touches. `extra` is added to the first word and becomes the last
    /// two. `covers` promises that nothing below the quad stays visible.
    fn push(
        &mut self,
        columns: Range<usize>,
        rows: Range<usize>,
        kind: u32,
        blend: BlendMode,
        extra: [u32; 3],
        covers: bool,
    ) {
        let Ok(index) = u16::try_from(self.quads.len()) else {
            self.problem = Some("too many sprites");
            return;
        };
        let blend = match blend {
            BlendMode::Alpha => 0,
            BlendMode::Opaque => 1,
            BlendMode::Additive => 2,
        };
        let position = columns.start as u32 | (rows.start as u32) << 10;
        self.quads.push([
            position | blend << 21 | kind << 23 | extra[0],
            columns.len() as u32 | (rows.len() as u32) << 10,
            extra[1],
            extra[2],
        ]);
        for tile_y in rows.start / TILE_SIZE..rows.end.div_ceil(TILE_SIZE) {
            let tile_rows = tile_y * TILE_SIZE..((tile_y + 1) * TILE_SIZE).min(HEIGHT);
            let covers = covers && rows.start <= tile_rows.start && tile_rows.end <= rows.end;
            for tile_x in columns.start / TILE_SIZE..columns.end.div_ceil(TILE_SIZE) {
                let left = tile_x * TILE_SIZE;
                let right = (left + TILE_SIZE).min(WIDTH);
                let tile = &mut self.tiles[tile_y * TILES_X + tile_x];
                if covers && columns.start <= left && right <= columns.end {
                    tile.clear();
                }
                tile.push(index);
            }
        }
    }
}

/// Splits a range of texels at the page borders.
fn page_parts(texels: &Range<usize>) -> impl Iterator<Item = (u32, Range<usize>)> {
    let Range { start, end } = *texels;
    let size = PAGE_SIZE as usize;
    (start / size..end.div_ceil(size)).map(move |page| {
        (
            page as u32,
            start.max(page * size)..end.min((page + 1) * size),
        )
    })
}

/// Copies part of a texture into `out`, replacing what was there.
fn copy_texels(
    entry: &TextureEntry,
    columns: Range<usize>,
    rows: Range<usize>,
    out: &mut Vec<u32>,
) {
    out.clear();
    if let Some(image) = &entry.image {
        for y in rows {
            let row = y * entry.width as usize;
            out.extend(&image.pixels[row + columns.start..row + columns.end]);
        }
        return;
    }
    // Color-keyed textures keep only their opaque runs.
    out.resize(columns.len() * rows.len(), 0);
    let Some(sprite) = &entry.row_span else {
        return;
    };
    for (y, line) in rows.zip(out.chunks_exact_mut(columns.len().max(1))) {
        // Pictures with every other pixel transparent have thousands of runs per row, so do not walk
        // over those of the pages to the left, and copy single texels without calling `memcpy`.
        let spans = sprite.row_spans(y);
        let skipped = spans.partition_point(|s| usize::from(s.x_offset + s.len) <= columns.start);
        for span in &spans[skipped..] {
            let span_start = usize::from(span.x_offset);
            if span_start >= columns.end {
                break;
            }
            let start = span_start.max(columns.start);
            let end = (span_start + usize::from(span.len)).min(columns.end);
            let first = span.texel_start as usize + start - span_start;
            if end - start == 1 {
                line[start - columns.start] = sprite.texels[first];
            } else {
                line[start - columns.start..end - columns.start]
                    .copy_from_slice(&sprite.texels[first..first + end - start]);
            }
        }
    }
}

/// Draws all glyphs, 16 per row.
fn draw_font(out: &mut Vec<u32>) {
    out.clear();
    for y in 0..PAGE_SIZE as usize {
        for x in 0..PAGE_SIZE as usize {
            let glyph = FONT_8X10.get(y / GLYPH_ROWS * 16 + x / 8);
            let set = glyph.is_some_and(|rows| rows[y % GLYPH_ROWS] & (0x80 >> (x % 8)) != 0);
            out.push(if set { u32::MAX } else { 0 });
        }
    }
}

/// A crowded picture that uses every command, blend mode and texel kind, for comparing a GPU with
/// the software rasterizer before trusting it.
pub fn self_test_scene() -> (TextureCache, Vec<RenderCommand>) {
    let mut state = 0x2F6E_2B1Du32;
    let mut random = move |limit: u32| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) % limit
    };
    let mut cache = TextureCache::new();
    let mut textures = Vec::new();
    for (name, w, h, keyed) in [
        ("sheet", 300, 170, true),
        ("wall", 400, 60, false),
        ("glow", 90, 90, true),
    ] {
        let mut image = RgbaImage::new_filled(w, h, 0);
        for y in 0..h {
            for x in 0..w {
                // Blobs of opaque texels with translucent and transparent ones in between.
                let alpha = match (x / 7 + y / 5) % 4 {
                    _ if !keyed => 255,
                    0 => 0,
                    1 => random(256) as u8,
                    _ => 255,
                };
                let [r, g, b, _] = random(1 << 24).to_le_bytes();
                if alpha > 0 {
                    image.set_pixel(x, y, pack_rgba(r, g, b, alpha));
                }
            }
        }
        textures.push(cache.insert_image(name, image, keyed));
    }

    let mut commands = vec![RenderCommand::Clear { rgb24: 0x0018_3050 }];
    for i in 0..260 {
        let (x, y) = (random(900) as i32 - 60, random(640) as i32 - 50);
        let (w, h) = (random(200) as i32 + 1, random(120) as i32 + 1);
        let rgba = random(1 << 24) | random(256) << 24;
        let blend = match random(5) {
            0 => BlendMode::Opaque,
            1 => BlendMode::Additive,
            _ => BlendMode::Alpha,
        };
        commands.push(match i % 13 {
            0 => RenderCommand::FillRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            },
            1 => RenderCommand::StrokeRect {
                x,
                y,
                w,
                h,
                rgba,
                blend,
            },
            2 => RenderCommand::DrawText {
                text: "Lf2 #0123\nWgpq~?".into(),
                x,
                y,
                rgba,
                scale: random(3) as i32 + 1,
                shadow: random(2) == 0,
            },
            3 => RenderCommand::DrawTextOpaque {
                text: "GO ->".into(),
                x,
                y,
                bg_bgr: random(1 << 24),
                fg_bgr: random(1 << 24),
                scale: random(2) as i32 + 1,
            },
            _ => RenderCommand::BlitSprite {
                texture: textures[random(3) as usize],
                src: (random(8) != 0).then(|| {
                    let (left, top) = (random(280) as i32 - 10, random(150) as i32 - 10);
                    Rect::new(left, top, w, h)
                }),
                dst_x: x,
                dst_y: y,
                flip_x: random(2) == 0,
                alpha: if random(2) == 0 {
                    255
                } else {
                    rgba.to_le_bytes()[3]
                },
                blend,
            },
        });
    }
    (cache, commands)
}
