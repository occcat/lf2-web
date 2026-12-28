//! VFS-backed texture & sprite cache (`0x0043ee50` / `0x0043ef50`) with runtime-toggleable
//! `smooth_sprite_edges` that only affects the sprite variant cache while preserving ordinary
//! UI and background textures.
//!
//! Drawing asks for textures by name on every call. A name is resolved against the VFS once and
//! then maps straight to its [`TextureId`]. Anything not loaded yet is decoded on the spot; to
//! avoid that during play, callers queue what they expect to need ([`TextureCache::request_sheet`],
//! [`TextureCache::request_texture`]) and decode it in slices with
//! [`TextureCache::build_requested`].
//!
//! Files that arrive during play cannot be queued in time. Those named with
//! [`TextureCache::set_sliced`] are not decoded on the spot either: drawing moves them to the front
//! of the queue and leaves them out until they are ready.

use crate::bmp::RgbaImage;
use crate::command::TextureId;
use crate::sprite::RowSpanSprite;
use crate::texture_build::{bmp_dimensions, TextureBuild, TexturePixels};
use lf2_core::{to_lower_posix_path, MemoryVfs};
use lf2_data::{BackgroundDef, FileDef, SpriteSheetDesc};
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};

/// Default for [`TextureCache::set_memory_cap`].
///
/// Measured over all stage chapters and hundreds of line-ups of the five editions, a battle needs
/// at most 136 MB (an NTSD stage) and a typical match 6 to 25 MB. The cap fits the largest battle
/// plus what a few earlier matches left behind, so a rematch or a change of fighters stays quick.
/// A battle that does need more still gets it: only textures it does not use are evicted.
pub const DEFAULT_TEXTURE_MEMORY_CAP: usize = 192 * 1024 * 1024;

/// Stored decoded texture data backing a `TextureId`.
#[derive(Clone, Debug)]
pub struct TextureEntry {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub color_key: bool,
    /// Every pixel has full alpha, so the software rasterizer may copy whole rows.
    pub opaque: bool,
    /// Full picture of a texture without colour key. Colour-keyed ones only keep `row_span`,
    /// which [`Self::to_image`] can expand again.
    pub image: Option<RgbaImage>,
    /// Compiled non-transparent row-span buffer for fast software sprite blitting.
    pub row_span: Option<RowSpanSprite>,
    serial: u64,
    last_used: u64,
    pinned: bool,
}

impl TextureEntry {
    /// Tells apart textures that had the same [`TextureId`] at different times.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// The pixel at `(x, y)`, which has to lie inside the texture.
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        match (&self.image, &self.row_span) {
            (Some(image), _) => image.get_pixel(x, y),
            (None, Some(spans)) => spans.pixel(x, y),
            (None, None) => 0,
        }
    }

    /// The full RGBA picture, rebuilt from the spans if only those are kept.
    pub fn to_image(&self) -> Cow<'_, RgbaImage> {
        match (&self.image, &self.row_span) {
            (Some(image), _) => Cow::Borrowed(image),
            (None, Some(spans)) => Cow::Owned(spans.to_image()),
            (None, None) => Cow::Owned(RgbaImage::new_filled(self.width, self.height, 0)),
        }
    }

    /// Heap bytes held by the pixels.
    pub fn memory_bytes(&self) -> usize {
        let image = self.image.as_ref().map_or(0, |i| i.pixels.len() * 4);
        image
            + self
                .row_span
                .as_ref()
                .map_or(0, RowSpanSprite::memory_bytes)
    }
}

/// Snapshot of what the cache holds.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TextureMemory {
    pub textures: usize,
    pub bytes: usize,
    /// Part of `bytes` the current battle asked for; never evicted.
    pub pinned_bytes: usize,
    pub cap_bytes: usize,
    /// Textures evicted since the cache was created.
    pub evicted: u64,
}

/// Cell size used for edge smoothing, `None` for an unsmoothed sheet.
type Cell = Option<(u32, u32)>;

#[derive(Clone, Debug)]
struct SpriteVariant {
    cell: Cell,
    id: TextureId,
}

/// A sheet slot of an object file, resolved to its texture.
#[derive(Clone, Debug)]
struct SheetHandle {
    path: String,
    size: (i32, i32),
    /// `None` when the sheet cannot be loaded from the current VFS contents.
    id: Option<TextureId>,
}

impl SheetHandle {
    fn is_for(&self, desc: &SpriteSheetDesc) -> bool {
        self.path == desc.path && self.size == (desc.w, desc.h)
    }
}

/// `(FileDef::id, sheet index)`.
type SheetKey = (u32, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RequestKind {
    Sheet { key: SheetKey, size: (i32, i32) },
    Texture { color_key: bool },
}

#[derive(Clone, Debug)]
struct Request {
    path: String,
    kind: RequestKind,
    pixels: u64,
    pinned: bool,
}

/// Where the bytes of a file are and how many. The VFS never moves the contents of a file, and a
/// new version of one is in place before the old one goes, so this only changes with the file.
type SourceId = (usize, usize);

fn source_id(raw: &[u8]) -> SourceId {
    (raw.as_ptr() as usize, raw.len())
}

/// The request being decoded, together with the file its first part was decoded from.
#[derive(Clone, Debug)]
struct ActiveBuild {
    norm: String,
    cell: Cell,
    source: SourceId,
    build: TextureBuild,
}

/// Manages ordinary (UI/BG/portrait) textures and per-cell-size smoothed sprite sheets.
#[derive(Clone, Debug)]
pub struct TextureCache {
    entries: Vec<Option<TextureEntry>>,
    /// Ordinary textures and sprite variants by resolved VFS path.
    ordinary: HashMap<String, TextureId>,
    sprites: HashMap<String, Vec<SpriteVariant>>,
    /// Handles by the name the draw code uses. `None` remembers that loading failed.
    names: HashMap<String, Option<TextureId>>,
    sheets: HashMap<SheetKey, SheetHandle>,
    /// VFS state the failed lookups in `names` and `sheets` were made against.
    vfs_revision: u64,
    sprite_smoothing: bool,
    ordinary_revision: u64,

    requests: VecDeque<Request>,
    /// Belongs to the first request.
    active: Option<ActiveBuild>,
    /// Files that are only decoded through `requests`.
    sliced: HashSet<String>,

    /// Counts frames for "least recently used".
    clock: u64,
    last_serial: u64,
    bytes: usize,
    memory_cap: usize,
    evicted: u64,
    /// Set when something changed that could make an eviction necessary or possible.
    check_memory: bool,
}

impl Default for TextureCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TextureCache {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            ordinary: HashMap::new(),
            sprites: HashMap::new(),
            names: HashMap::new(),
            sheets: HashMap::new(),
            vfs_revision: 0,
            sprite_smoothing: true,
            ordinary_revision: 0,
            requests: VecDeque::new(),
            active: None,
            sliced: HashSet::new(),
            clock: 0,
            last_serial: 0,
            bytes: 0,
            memory_cap: DEFAULT_TEXTURE_MEMORY_CAP,
            evicted: 0,
            check_memory: false,
        }
    }

    /// Toggles diagonal sprite edge smoothing (`_lf2_web_set_sprite_smoothing`).
    ///
    /// When changed, drops all sprite sheet variants so that sheets rebuild on their next use,
    /// while keeping ordinary UI/BG textures untouched.
    pub fn set_sprite_smoothing(&mut self, enabled: bool) {
        if enabled == self.sprite_smoothing {
            return;
        }
        self.sprite_smoothing = enabled;
        self.active = None;
        self.sheets.clear();
        for variant in std::mem::take(&mut self.sprites).into_values().flatten() {
            self.free(variant.id);
        }
    }

    /// Like [`Self::set_sprite_smoothing`], but sheets already in use stay on screen until
    /// [`Self::build_requested`] has rebuilt them, most recently drawn first.
    pub fn switch_sprite_smoothing(&mut self, enabled: bool) {
        if enabled == self.sprite_smoothing {
            return;
        }
        self.sprite_smoothing = enabled;
        self.active = None;
        let mut in_use: Vec<_> = self
            .sheets
            .iter()
            .filter_map(|(&key, handle)| {
                let entry = self.get(handle.id?)?;
                let pixels = u64::from(entry.width) * u64::from(entry.height);
                let request = Request {
                    path: handle.path.clone(),
                    kind: RequestKind::Sheet {
                        key,
                        size: handle.size,
                    },
                    pixels,
                    pinned: entry.pinned,
                };
                Some((Reverse(entry.last_used), key, request))
            })
            .collect();
        in_use.sort_by_key(|&(used, key, _)| (used, key));
        self.requests
            .extend(in_use.into_iter().map(|(_, _, request)| request));
    }

    #[inline]
    pub fn is_sprite_smoothing_enabled(&self) -> bool {
        self.sprite_smoothing
    }

    /// Changes whenever an ordinary (UI/BG) texture is added, replaced, or released, so values
    /// derived from their pixels know when to be recomputed.
    #[inline]
    pub fn ordinary_revision(&self) -> u64 {
        self.ordinary_revision
    }

    /// Clears all cached ordinary textures, sprite variants, handles and pending requests.
    pub fn clear_textures(&mut self) {
        self.ordinary_revision += 1;
        self.entries.clear();
        self.bytes = 0;
        self.ordinary.clear();
        self.sprites.clear();
        self.names.clear();
        self.sheets.clear();
        self.cancel_requests();
    }

    /// Resolves a texture path against `MemoryVfs` using authentic LF2 lookup order:
    /// 1. Direct normalized path
    /// 2. `data/ui/<path>.bmp`
    /// 3. `data/ui/<path>`
    ///
    /// All lookups are case-insensitive POSIX normalized. Names already in use keep the file they
    /// were resolved to.
    pub fn resolve_path(&self, vfs: &MemoryVfs, path: &str) -> String {
        let sheets = self.sheets.values();
        let sheet_id = || sheets.filter(|h| h.path == path).find_map(|h| h.id);
        let known = self.names.get(path).copied().flatten().or_else(sheet_id);
        if let Some(entry) = known.and_then(|id| self.get(id)) {
            return entry.path.clone();
        }
        resolve_in_vfs(vfs, path)
    }

    // ---------------------------------------------------------------------
    // Lookups used while drawing
    // ---------------------------------------------------------------------

    /// Loads or retrieves an ordinary (UI, BG, portrait, shadow) texture (`0x0043ee50`).
    pub fn load_texture(
        &mut self,
        vfs: &MemoryVfs,
        path: &str,
        color_key: bool,
    ) -> Option<TextureId> {
        if path.is_empty() {
            return None;
        }
        self.forget_failures_of_older(vfs);
        if let Some(&handle) = self.names.get(path) {
            return handle.inspect(|&id| self.touch(id));
        }
        let norm = resolve_in_vfs(vfs, path);
        let id = match self.ordinary.get(&norm) {
            Some(&id) => Some(id),
            None if self.is_sliced(vfs, &norm) => {
                self.request_next(vfs, path, RequestKind::Texture { color_key });
                return None;
            }
            None => {
                let pixels = decode_now(vfs, &norm, color_key, None);
                pixels.map(|p| self.insert_ordinary(norm, color_key, p))
            }
        };
        self.names.insert(path.to_string(), id);
        id.inspect(|&id| self.touch(id))
    }

    /// Loads or retrieves a character/object sprite sheet texture with optional edge smoothing.
    pub fn load_sprite_texture(
        &mut self,
        vfs: &MemoryVfs,
        file: &FileDef,
        sheet: usize,
    ) -> Option<TextureId> {
        let desc = file.sheets.get(sheet)?;
        if desc.path.is_empty() {
            return None;
        }
        self.forget_failures_of_older(vfs);
        let key = (file.id, sheet);
        if let Some(handle) = self.sheets.get(&key).filter(|h| h.is_for(desc)) {
            return handle.id.inspect(|&id| self.touch(id));
        }
        let norm = self.resolve_path(vfs, &desc.path);
        let size = (desc.w, desc.h);
        let cell = self.cell_for(size);
        let ready = self.sprite_variant(&norm, cell);
        if ready.is_none() && self.is_sliced(vfs, &norm) {
            self.request_next(vfs, &desc.path, RequestKind::Sheet { key, size });
            return None;
        }
        let id = ready.or_else(|| {
            let pixels = decode_now(vfs, &norm, true, cell)?;
            Some(self.insert_variant(norm, cell, pixels))
        });
        let handle = SheetHandle {
            path: desc.path.clone(),
            size,
            id,
        };
        self.sheets.insert(key, handle);
        id.inspect(|&id| self.touch(id))
    }

    /// Inserts a pre-decoded `RgbaImage` directly into the ordinary texture cache.
    pub fn insert_image(&mut self, path: &str, image: RgbaImage, color_key: bool) -> TextureId {
        let pixels = if color_key {
            TexturePixels::Spans(RowSpanSprite::from_image(&image))
        } else {
            TexturePixels::Full(image)
        };
        let id = self.insert_ordinary(to_lower_posix_path(path), color_key, pixels);
        self.names.insert(path.to_string(), Some(id));
        id
    }

    /// Returns a loaded `TextureId` if cached (ordinary textures take priority over sprite variants).
    pub fn get_texture(&self, vfs: &MemoryVfs, path: &str) -> Option<TextureId> {
        if path.is_empty() {
            return None;
        }
        let norm = self.resolve_path(vfs, path);
        let ordinary = self.ordinary.get(&norm).copied();
        ordinary.or_else(|| self.sprites.get(&norm)?.first().map(|v| v.id))
    }

    /// Releases both ordinary and sprite texture variants cached for `path` (`0x0043ef50`).
    pub fn release_texture(&mut self, vfs: &MemoryVfs, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let norm = self.resolve_path(vfs, path);
        if self.active.as_ref().is_some_and(|a| a.norm == norm) {
            self.active = None;
        }
        let ordinary = self.ordinary.get(&norm).copied();
        let variants = self.sprites.get(&norm).into_iter().flatten();
        let ids: Vec<TextureId> = ordinary.into_iter().chain(variants.map(|v| v.id)).collect();
        for &id in &ids {
            self.release_id(id);
        }
        !ids.is_empty()
    }

    /// Preloads all non-rect background layers (`0x0040c030`).
    pub fn load_background_surfaces(
        &mut self,
        vfs: &MemoryVfs,
        bg: &BackgroundDef,
    ) -> Vec<Option<TextureId>> {
        bg.layers
            .iter()
            .map(|layer| {
                if layer.is_rect || layer.path.is_empty() {
                    None
                } else {
                    self.load_texture(vfs, &layer.path, layer.transparency != 0)
                }
            })
            .collect()
    }

    /// Releases all non-rect background layer textures (`0x0040c0e0`).
    pub fn free_background_surfaces(&mut self, vfs: &MemoryVfs, bg: &BackgroundDef) {
        for layer in &bg.layers {
            if !layer.is_rect && !layer.path.is_empty() {
                self.release_texture(vfs, &layer.path);
            }
        }
    }

    #[inline]
    pub fn get(&self, id: TextureId) -> Option<&TextureEntry> {
        self.entries.get(id.0 as usize).and_then(Option::as_ref)
    }

    #[inline]
    pub fn texture_dims(&self, id: TextureId) -> Option<(u32, u32)> {
        self.get(id).map(|e| (e.width, e.height))
    }

    pub fn loaded_count(&self) -> usize {
        self.entries.iter().filter(|e| e.is_some()).count()
    }

    // ---------------------------------------------------------------------
    // Building ahead of use
    // ---------------------------------------------------------------------

    /// Queues a sprite sheet the current battle may draw and protects it from eviction.
    pub fn request_sheet(&mut self, vfs: &MemoryVfs, file: &FileDef, sheet: usize) {
        let Some(desc) = file.sheets.get(sheet).filter(|d| !d.path.is_empty()) else {
            return;
        };
        self.forget_failures_of_older(vfs);
        let key = (file.id, sheet);
        if let Some(handle) = self.sheets.get(&key).filter(|h| h.is_for(desc)) {
            if let Some(id) = handle.id {
                self.pin(id);
            }
            return;
        }
        let size = (desc.w, desc.h);
        self.request(vfs, &desc.path, RequestKind::Sheet { key, size });
    }

    /// Queues an ordinary texture the current battle may draw and protects it from eviction.
    pub fn request_texture(&mut self, vfs: &MemoryVfs, path: &str, color_key: bool) {
        if path.is_empty() {
            return;
        }
        self.forget_failures_of_older(vfs);
        match self.names.get(path) {
            Some(&Some(id)) => self.pin(id),
            Some(None) => {}
            None => self.request(vfs, path, RequestKind::Texture { color_key }),
        }
    }

    /// Names files that may arrive while they are on screen. Drawing one that is there but not
    /// decoded yet shows nothing and puts it next in line for [`Self::build_requested`].
    pub fn set_sliced(&mut self, files: HashSet<String>) {
        self.sliced = files;
    }

    fn is_sliced(&self, vfs: &MemoryVfs, norm: &str) -> bool {
        self.sliced.contains(norm) && vfs.exists(norm)
    }

    /// Queues something that is on screen right now. What has been started is finished first, so
    /// that several of them do not keep each other from getting done.
    fn request_next(&mut self, vfs: &MemoryVfs, path: &str, kind: RequestKind) {
        let next = usize::from(self.active.is_some());
        let queued = |r: &Request| r.path == path && r.kind == kind;
        let at = self.requests.iter().position(queued).unwrap_or_else(|| {
            self.request(vfs, path, kind);
            self.requests.len() - 1
        });
        if at > next {
            let request = self.requests.remove(at);
            request
                .into_iter()
                .for_each(|r| self.requests.insert(next, r));
        }
    }

    /// Moves the requests for the files that `is_urgent` picks to the front. They keep their order.
    pub fn request_first(&mut self, is_urgent: impl Fn(&str) -> bool) {
        let started = usize::from(self.active.is_some()).min(self.requests.len());
        let waiting = self.requests.split_off(started);
        let (urgent, others): (Vec<_>, Vec<_>) =
            waiting.into_iter().partition(|r| is_urgent(&r.path));
        self.requests.extend(urgent.into_iter().chain(others));
    }

    /// The files still to be decoded, as the data spells them.
    pub fn requested_paths(&self) -> impl Iterator<Item = &str> {
        self.requests.iter().map(|r| r.path.as_str())
    }

    fn request(&mut self, vfs: &MemoryVfs, path: &str, kind: RequestKind) {
        let raw = vfs.read_file(&resolve_in_vfs(vfs, path));
        let (w, h) = raw.and_then(bmp_dimensions).unwrap_or((0, 0));
        self.requests.push_back(Request {
            path: path.to_string(),
            kind,
            pixels: (w * h) as u64,
            pinned: true,
        });
    }

    /// Works through the requests until about `budget` pixels are decoded. A negative rest is
    /// how far the last slice went over.
    pub fn build_requested(&mut self, vfs: &MemoryVfs, budget: &mut i64) {
        while *budget > 0 {
            let Some(request) = self.requests.pop_front() else {
                return;
            };
            if !self.advance(vfs, &request, budget) {
                self.requests.push_front(request);
            }
        }
    }

    /// Forgets all requests. What they were for decodes on first use instead, including sheets
    /// that still show the previous smoothing setting.
    pub fn cancel_requests(&mut self) {
        self.requests.clear();
        self.active = None;
        let variants = self.sprites.values().flatten();
        let cells: HashMap<TextureId, Cell> = variants.map(|v| (v.id, v.cell)).collect();
        let outdated = self.sheets.values().filter_map(|handle| {
            let id = handle.id?;
            (cells.get(&id) != Some(&self.cell_for(handle.size))).then_some(id)
        });
        for id in outdated.collect::<Vec<_>>() {
            self.release_id(id);
        }
    }

    #[inline]
    pub fn has_requests(&self) -> bool {
        !self.requests.is_empty()
    }

    /// Pixels still to be decoded for the pending requests.
    pub fn requested_pixels(&self) -> u64 {
        self.requests.iter().map(|r| r.pixels).sum()
    }

    /// The file being decoded, for display.
    pub fn requested_path(&self) -> Option<&str> {
        self.requested_paths().next()
    }

    /// Returns `true` once `request` needs no more work.
    fn advance(&mut self, vfs: &MemoryVfs, request: &Request, budget: &mut i64) -> bool {
        self.forget_failures_of_older(vfs);
        let norm = self.resolve_path(vfs, &request.path);
        let (color_key, cell) = match request.kind {
            RequestKind::Sheet { size, .. } => (true, self.cell_for(size)),
            RequestKind::Texture { color_key } => (color_key, None),
        };
        // Drawing may have needed it in the meantime.
        let mut id = match request.kind {
            RequestKind::Sheet { .. } => self.sprite_variant(&norm, cell),
            RequestKind::Texture { .. } => self.ordinary.get(&norm).copied(),
        };
        if id.is_none() {
            let raw = vfs.read_file(&norm).unwrap_or_default();
            // Other files may arrive meanwhile. They must not make this one start over.
            let source = source_id(raw);
            let mut active = self
                .active
                .take()
                .filter(|a| a.norm == norm && a.cell == cell && a.source == source)
                .unwrap_or_else(|| ActiveBuild {
                    build: TextureBuild::new(raw, color_key, cell),
                    norm: norm.clone(),
                    cell,
                    source,
                });
            match active.build.step(raw, budget) {
                Ok(false) => {
                    self.active = Some(active);
                    return false;
                }
                Ok(true) => {
                    let pixels = active.build.finish();
                    id = Some(match request.kind {
                        RequestKind::Sheet { .. } => {
                            self.insert_variant(norm.clone(), cell, pixels)
                        }
                        RequestKind::Texture { .. } => {
                            self.insert_ordinary(norm.clone(), color_key, pixels)
                        }
                    });
                }
                Err(_) => {}
            }
        }
        self.publish(request, &norm, id);
        true
    }

    /// Makes a finished request visible to the draw code.
    fn publish(&mut self, request: &Request, norm: &str, id: Option<TextureId>) {
        match request.kind {
            RequestKind::Texture { .. } => {
                self.names.insert(request.path.clone(), id);
            }
            RequestKind::Sheet { key, size } => {
                let failed_rebuild = id.is_none() && self.sheets.contains_key(&key);
                if !failed_rebuild {
                    let path = request.path.clone();
                    self.sheets.insert(key, SheetHandle { path, size, id });
                    self.free_unused_variants(norm);
                }
            }
        }
        if let Some(id) = id.filter(|_| request.pinned) {
            self.pin(id);
        }
    }

    /// Frees variants of a sheet that no handle shows any more.
    fn free_unused_variants(&mut self, norm: &str) {
        let shown: Vec<TextureId> = self.sheets.values().filter_map(|h| h.id).collect();
        let Some(variants) = self.sprites.get(norm) else {
            return;
        };
        let unused = variants
            .iter()
            .map(|v| v.id)
            .filter(|id| !shown.contains(id));
        for id in unused.collect::<Vec<_>>() {
            self.release_id(id);
        }
    }

    // ---------------------------------------------------------------------
    // Memory
    // ---------------------------------------------------------------------

    /// Limits the pixel memory. Over the limit, [`Self::begin_frame`] evicts the textures that
    /// have not been drawn for the longest time, except those the current battle requested.
    pub fn set_memory_cap(&mut self, bytes: usize) {
        self.memory_cap = bytes;
        self.check_memory = true;
    }

    pub fn memory(&self) -> TextureMemory {
        let pinned = self.entries.iter().flatten().filter(|e| e.pinned);
        TextureMemory {
            textures: self.loaded_count(),
            bytes: self.bytes,
            pinned_bytes: pinned.map(TextureEntry::memory_bytes).sum(),
            cap_bytes: self.memory_cap,
            evicted: self.evicted,
        }
    }

    /// Lifts the protection of everything requested so far, e.g. because a new battle begins.
    pub fn unpin_all(&mut self) {
        for entry in self.entries.iter_mut().flatten() {
            entry.pinned = false;
        }
        self.check_memory = true;
    }

    /// Call before recording a frame. Evicts here and only here, because recorded commands refer
    /// to textures by id until they are drawn.
    pub fn begin_frame(&mut self) {
        self.clock += 1;
        if !std::mem::take(&mut self.check_memory) || self.bytes <= self.memory_cap {
            return;
        }
        let shown_last_frame = self.clock - 1;
        let mut candidates: Vec<(u64, TextureId)> = (0u32..)
            .zip(&self.entries)
            .filter_map(|(i, slot)| {
                let entry = slot.as_ref()?;
                let idle = !entry.pinned && entry.last_used < shown_last_frame;
                idle.then_some((entry.last_used, TextureId(i)))
            })
            .collect();
        candidates.sort_unstable_by_key(|&(used, id)| (used, id.0));
        for (_, id) in candidates {
            if self.bytes <= self.memory_cap {
                break;
            }
            self.release_id(id);
            self.evicted += 1;
        }
        // Textures on screen right now may become evictable later.
        self.check_memory = self.bytes > self.memory_cap;
    }

    // ---------------------------------------------------------------------
    // Outlet for backends that mirror the cache
    // ---------------------------------------------------------------------

    /// Textures that became ready after `serial`, oldest first. A GPU backend uploads them in one
    /// batch and passes [`Self::last_serial`] the next time. Ids can be reused after
    /// [`Self::clear_textures`]; the newer serial tells that the pixels are different. Uploaded
    /// textures for which [`Self::get`] returns `None` were released.
    pub fn ready_since(&self, serial: u64) -> Vec<(TextureId, &TextureEntry)> {
        let mut ready: Vec<_> = (0u32..)
            .zip(&self.entries)
            .filter_map(|(i, slot)| Some((TextureId(i), slot.as_ref()?)))
            .filter(|(_, entry)| entry.serial > serial)
            .collect();
        ready.sort_unstable_by_key(|(_, entry)| entry.serial);
        ready
    }

    /// Serial of the texture that became ready last.
    #[inline]
    pub fn last_serial(&self) -> u64 {
        self.last_serial
    }

    // ---------------------------------------------------------------------
    // Internals
    // ---------------------------------------------------------------------

    fn cell_for(&self, (w, h): (i32, i32)) -> Cell {
        (self.sprite_smoothing && w > 0 && h > 0).then_some((w as u32, h as u32))
    }

    fn sprite_variant(&self, norm: &str, cell: Cell) -> Option<TextureId> {
        let variants = self.sprites.get(norm)?;
        variants.iter().find(|v| v.cell == cell).map(|v| v.id)
    }

    fn touch(&mut self, id: TextureId) {
        if let Some(Some(entry)) = self.entries.get_mut(id.0 as usize) {
            entry.last_used = self.clock;
        }
    }

    fn pin(&mut self, id: TextureId) {
        if let Some(Some(entry)) = self.entries.get_mut(id.0 as usize) {
            entry.pinned = true;
        }
    }

    /// A file missing earlier may exist now that the VFS changed.
    fn forget_failures_of_older(&mut self, vfs: &MemoryVfs) {
        if self.vfs_revision != vfs.revision() {
            self.vfs_revision = vfs.revision();
            self.names.retain(|_, id| id.is_some());
            self.sheets.retain(|_, handle| handle.id.is_some());
        }
    }

    fn insert_ordinary(&mut self, norm: String, color_key: bool, px: TexturePixels) -> TextureId {
        let id = self.alloc_entry(&norm, color_key, px);
        self.ordinary_revision += 1;
        if let Some(old) = self.ordinary.insert(norm, id) {
            self.free(old);
            self.names.retain(|_, handle| *handle != Some(old));
        }
        id
    }

    fn insert_variant(&mut self, norm: String, cell: Cell, px: TexturePixels) -> TextureId {
        let id = self.alloc_entry(&norm, true, px);
        let variants = self.sprites.entry(norm).or_default();
        variants.push(SpriteVariant { cell, id });
        id
    }

    fn alloc_entry(&mut self, path: &str, color_key: bool, pixels: TexturePixels) -> TextureId {
        let opaque = match &pixels {
            TexturePixels::Full(image) => image.is_opaque(),
            TexturePixels::Spans(spans) => spans.covers_everything(),
        };
        let (image, row_span) = match pixels {
            TexturePixels::Full(image) => (Some(image), None),
            TexturePixels::Spans(spans) => (None, Some(spans)),
        };
        let image_size = image.as_ref().map(|i| (i.width, i.height));
        let span_size = row_span.as_ref().map(|s| (s.width, s.height));
        let (width, height) = image_size.or(span_size).unwrap_or_default();
        self.last_serial += 1;
        let entry = TextureEntry {
            path: path.to_string(),
            width,
            height,
            color_key,
            opaque,
            image,
            row_span,
            serial: self.last_serial,
            last_used: self.clock,
            pinned: false,
        };
        self.bytes += entry.memory_bytes();
        self.check_memory = true;
        let id = TextureId(self.entries.len() as u32);
        self.entries.push(Some(entry));
        id
    }

    fn free(&mut self, id: TextureId) {
        let slot = self.entries.get_mut(id.0 as usize);
        if let Some(entry) = slot.and_then(Option::take) {
            self.bytes -= entry.memory_bytes();
        }
    }

    /// Frees a texture together with every handle that leads to it.
    fn release_id(&mut self, id: TextureId) {
        self.free(id);
        self.names.retain(|_, handle| *handle != Some(id));
        self.sheets.retain(|_, handle| handle.id != Some(id));
        let ordinary = self.ordinary.len();
        self.ordinary.retain(|_, texture| *texture != id);
        if self.ordinary.len() != ordinary {
            self.ordinary_revision += 1;
        }
        self.sprites.retain(|_, variants| {
            variants.retain(|v| v.id != id);
            !variants.is_empty()
        });
    }
}

fn resolve_in_vfs(vfs: &MemoryVfs, path: &str) -> String {
    let direct = to_lower_posix_path(path);
    if !direct.is_empty() && vfs.exists(&direct) {
        return direct;
    }
    let ui_bmp = to_lower_posix_path(&format!("data/ui/{path}.bmp"));
    if vfs.exists(&ui_bmp) {
        return ui_bmp;
    }
    let ui_direct = to_lower_posix_path(&format!("data/ui/{path}"));
    if vfs.exists(&ui_direct) {
        return ui_direct;
    }
    direct
}

fn decode_now(vfs: &MemoryVfs, norm: &str, color_key: bool, cell: Cell) -> Option<TexturePixels> {
    let raw = vfs.read_file(norm)?;
    let mut build = TextureBuild::new(raw, color_key, cell);
    let done = build.step(raw, &mut { i64::MAX }).ok()?;
    done.then(|| build.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmp::encode_bmp_24bpp_dims;
    use lf2_core::TYPE_CHARACTER;

    /// A picture with a diagonal edge, so that smoothing changes it.
    fn bmp(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut rgba = Vec::new();
        for i in 0..w * h {
            let visible = i % w > i / w % 16;
            let [r, g, b] = if visible { rgb } else { [0; 3] };
            rgba.extend([r, g, b, 255]);
        }
        encode_bmp_24bpp_dims(w, h, &rgba).unwrap()
    }

    fn fighter(id: u32, sheets: &[&str]) -> FileDef {
        let mut file = FileDef::new(id, TYPE_CHARACTER);
        let sheet = |path: &&str| SpriteSheetDesc {
            start_idx: 0,
            end_idx: 9,
            w: 15,
            h: 15,
            row: 4,
            col: 4,
            path: (*path).into(),
        };
        file.sheets = sheets.iter().map(sheet).collect();
        file
    }

    fn vfs() -> MemoryVfs {
        let mut vfs = MemoryVfs::new();
        for (path, rgb) in [("a.bmp", [200, 10, 10]), ("b.bmp", [10, 200, 10])] {
            vfs.write_file(path, bmp(64, 2048, rgb));
        }
        vfs.write_file("data/ui/BAR.bmp", bmp(64, 32, [9, 9, 200]));
        vfs
    }

    fn build_all(cache: &mut TextureCache, vfs: &MemoryVfs) {
        while cache.has_requests() {
            cache.build_requested(vfs, &mut 1);
        }
    }

    fn pixels(cache: &TextureCache, id: TextureId) -> RgbaImage {
        cache.get(id).unwrap().to_image().into_owned()
    }

    #[test]
    fn requested_textures_match_the_ones_decoded_on_first_use() {
        let (vfs, file) = (vfs(), fighter(1, &["a.bmp", "b.bmp"]));
        let (mut lazy, mut early) = (TextureCache::new(), TextureCache::new());
        for sheet in 0..3 {
            early.request_sheet(&vfs, &file, sheet);
        }
        early.request_texture(&vfs, "BAR", true);
        early.request_texture(&vfs, "nowhere", true);
        assert_eq!(early.requested_pixels(), 2 * 64 * 2048 + 64 * 32);
        assert_eq!(early.requested_path(), Some("a.bmp"));
        let mut slices = 0;
        while early.has_requests() {
            early.build_requested(&vfs, &mut 1);
            slices += 1;
        }
        assert!(slices > 4, "large sheets take several slices, not {slices}");

        let loaded = early.last_serial();
        for sheet in 0..2 {
            let a = lazy.load_sprite_texture(&vfs, &file, sheet).unwrap();
            let b = early.load_sprite_texture(&vfs, &file, sheet).unwrap();
            assert!(pixels(&lazy, a) == pixels(&early, b));
        }
        let a = lazy.load_texture(&vfs, "BAR", true).unwrap();
        let b = early.load_texture(&vfs, "BAR", true).unwrap();
        assert!(pixels(&lazy, a) == pixels(&early, b));
        assert_eq!(early.load_texture(&vfs, "nowhere", true), None);
        assert_eq!(early.last_serial(), loaded, "nothing was decoded twice");
    }

    #[test]
    fn drawing_can_overtake_a_half_built_request() {
        let (vfs, file) = (vfs(), fighter(1, &["a.bmp"]));
        let mut cache = TextureCache::new();
        cache.request_sheet(&vfs, &file, 0);
        cache.build_requested(&vfs, &mut 1);
        assert!(cache.has_requests());
        let id = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        build_all(&mut cache, &vfs);
        assert_eq!(cache.load_sprite_texture(&vfs, &file, 0), Some(id));
        assert_eq!(cache.loaded_count(), 1);
    }

    #[test]
    fn colour_keyed_textures_keep_only_their_spans() {
        let (vfs, file) = (vfs(), fighter(1, &["a.bmp"]));
        let mut cache = TextureCache::new();
        let sheet = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        let bar = cache.load_texture(&vfs, "BAR", false).unwrap();
        let (sheet, bar) = (cache.get(sheet).unwrap(), cache.get(bar).unwrap());
        assert!(sheet.image.is_none() && sheet.row_span.is_some());
        assert!(bar.image.is_some() && bar.row_span.is_none());
        let bytes = sheet.memory_bytes() + bar.memory_bytes();
        assert_eq!(cache.memory().bytes, bytes);
        cache.clear_textures();
        assert_eq!(cache.memory().bytes, 0);
    }

    #[test]
    fn failed_lookups_are_retried_once_the_vfs_changes() {
        let (mut vfs, file) = (MemoryVfs::new(), fighter(1, &["a.bmp"]));
        let mut cache = TextureCache::new();
        assert_eq!(cache.load_texture(&vfs, "BAR", true), None);
        assert_eq!(cache.load_sprite_texture(&vfs, &file, 0), None);
        vfs.write_file("data/ui/BAR.bmp", bmp(16, 16, [1, 2, 3]));
        vfs.write_file("a.bmp", bmp(16, 16, [1, 2, 3]));
        assert!(cache.load_texture(&vfs, "BAR", true).is_some());
        assert!(cache.load_sprite_texture(&vfs, &file, 0).is_some());
    }

    #[test]
    fn files_that_arrive_do_not_make_a_half_built_request_start_over() {
        let slices = |arrivals: bool| {
            let (mut vfs, file) = (MemoryVfs::new(), fighter(1, &["a.bmp"]));
            vfs.write_file("a.bmp", bmp(64, 16384, [200, 10, 10]));
            let mut cache = TextureCache::new();
            cache.request_sheet(&vfs, &file, 0);
            let mut slices = 0;
            while cache.has_requests() {
                cache.build_requested(&vfs, &mut 1);
                slices += 1;
                if arrivals {
                    vfs.write_file(&format!("other{slices}.bmp"), vec![0; 64]);
                }
                assert!(slices < 1000, "never done");
            }
            slices
        };
        assert!(slices(false) > 4);
        assert_eq!(slices(true), slices(false));
    }

    #[test]
    fn a_file_replaced_while_it_is_decoded_shows_the_new_picture() {
        let (mut vfs, file) = (vfs(), fighter(1, &["a.bmp"]));
        let mut cache = TextureCache::new();
        cache.request_sheet(&vfs, &file, 0);
        cache.build_requested(&vfs, &mut 1);
        assert!(cache.has_requests());
        vfs.write_file("a.bmp", bmp(64, 2048, [10, 10, 200]));
        build_all(&mut cache, &vfs);
        let id = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        let mut other = TextureCache::new();
        let want = other.load_sprite_texture(&vfs, &file, 0).unwrap();
        assert!(pixels(&cache, id) == pixels(&other, want));
    }

    #[test]
    fn a_picture_that_arrives_on_screen_is_decoded_in_slices() {
        let mut vfs = vfs();
        let mut cache = TextureCache::new();
        let sheets = ["sprite/late_a.bmp", "sprite/late_b.bmp"];
        cache.set_sliced(sheets.map(String::from).into());
        let file = fighter(1, &sheets);
        // Not there yet: nothing to do and nothing queued.
        assert_eq!(cache.load_sprite_texture(&vfs, &file, 0), None);
        assert!(!cache.has_requests());

        cache.request_texture(&vfs, "sprite/a.bmp", true);
        for sheet in sheets {
            vfs.write_file(sheet, bmp(64, 16384, [9, 80, 7]));
        }
        let draw =
            |cache: &mut TextureCache| [0, 1].map(|n| cache.load_sprite_texture(&vfs, &file, n));
        let mut slices = 0;
        while draw(&mut cache).contains(&None) {
            // Asking for both in every frame must not make them take turns starting over.
            cache.build_requested(&vfs, &mut { 256 * 1024 });
            slices += 1;
            assert!(slices < 100, "never ready");
        }
        assert!(slices > 4, "all at once");
        build_all(&mut cache, &vfs);
        let late = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        let mut plain = TextureCache::new();
        let at_once = plain.load_sprite_texture(&vfs, &file, 0).unwrap();
        assert!(pixels(&cache, late) == pixels(&plain, at_once));

        // The same for pictures that are not sheets.
        cache.set_sliced(["bg/late.bmp".to_string()].into());
        vfs.write_file("bg/late.bmp", bmp(64, 64, [1, 2, 3]));
        assert_eq!(cache.load_texture(&vfs, "BG\\late.bmp", false), None);
        assert_eq!(
            cache.requested_paths().collect::<Vec<_>>(),
            ["BG\\late.bmp"]
        );
        build_all(&mut cache, &vfs);
        assert!(cache.load_texture(&vfs, "BG\\late.bmp", false).is_some());
    }

    #[test]
    fn urgent_requests_go_first_but_do_not_interrupt_the_running_one() {
        let mut vfs = MemoryVfs::new();
        for name in ["a", "b", "c", "d"] {
            vfs.write_file(&format!("{name}.bmp"), bmp(64, 4096, [5, 5, 5]));
        }
        let mut cache = TextureCache::new();
        for name in ["a", "b", "c", "d"] {
            cache.request_texture(&vfs, &format!("{name}.bmp"), true);
        }
        cache.request_first(|path| path == "c.bmp");
        let order = |cache: &TextureCache| cache.requested_paths().collect::<String>();
        assert_eq!(order(&cache), "c.bmpa.bmpb.bmpd.bmp");
        cache.build_requested(&vfs, &mut 1);
        cache.request_first(|path| path == "d.bmp" || path == "b.bmp");
        assert_eq!(order(&cache), "c.bmpb.bmpd.bmpa.bmp");
    }

    #[test]
    fn a_changed_sheet_description_is_not_served_from_the_old_handle() {
        let (vfs, mut file) = (vfs(), fighter(1, &["a.bmp"]));
        let mut cache = TextureCache::new();
        let a = cache.load_sprite_texture(&vfs, &file, 0);
        file.sheets[0].path = "b.bmp".into();
        let b = cache.load_sprite_texture(&vfs, &file, 0);
        assert!(b.is_some() && a != b);
    }

    #[test]
    fn switching_smoothing_shows_the_old_sheet_until_the_new_one_is_ready() {
        let (vfs, file) = (vfs(), fighter(1, &["a.bmp", "b.bmp"]));
        let twin = fighter(2, &["a.bmp"]);
        let mut cache = TextureCache::new();
        let old = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        assert_eq!(cache.load_sprite_texture(&vfs, &twin, 0), Some(old));
        cache.begin_frame();
        let recent = cache.load_sprite_texture(&vfs, &file, 1).unwrap();
        let smooth = pixels(&cache, old);

        cache.switch_sprite_smoothing(false);
        assert_eq!(cache.requested_path(), Some("b.bmp"), "last drawn first");
        assert_eq!(cache.load_sprite_texture(&vfs, &file, 0), Some(old));
        assert_eq!(cache.load_sprite_texture(&vfs, &file, 1), Some(recent));
        build_all(&mut cache, &vfs);

        let new = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        assert_eq!(cache.load_sprite_texture(&vfs, &twin, 0), Some(new));
        assert_eq!(cache.loaded_count(), 2, "the smoothed variants are gone");
        let mut plain = TextureCache::new();
        plain.set_sprite_smoothing(false);
        let want = plain.load_sprite_texture(&vfs, &file, 0).unwrap();
        assert!(pixels(&cache, new) == pixels(&plain, want));

        // Turning it back on halfway through ends with the original pixels.
        cache.switch_sprite_smoothing(true);
        cache.build_requested(&vfs, &mut 1);
        cache.switch_sprite_smoothing(false);
        cache.switch_sprite_smoothing(true);
        build_all(&mut cache, &vfs);
        let back = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        assert!(pixels(&cache, back) == smooth);
        assert_eq!(cache.loaded_count(), 2);
    }

    #[test]
    fn a_new_battle_does_not_keep_sheets_with_the_previous_smoothing() {
        let (vfs, file) = (vfs(), fighter(1, &["a.bmp"]));
        let mut cache = TextureCache::new();
        cache.load_sprite_texture(&vfs, &file, 0);
        cache.switch_sprite_smoothing(false);
        cache.cancel_requests();
        cache.request_sheet(&vfs, &file, 0);
        build_all(&mut cache, &vfs);
        let id = cache.load_sprite_texture(&vfs, &file, 0).unwrap();
        let mut plain = TextureCache::new();
        plain.set_sprite_smoothing(false);
        let want = plain.load_sprite_texture(&vfs, &file, 0).unwrap();
        assert!(pixels(&cache, id) == pixels(&plain, want));
        assert_eq!(cache.loaded_count(), 1);
    }

    #[test]
    fn eviction_takes_the_longest_unused_and_spares_the_current_battle() {
        let mut vfs = MemoryVfs::new();
        for name in ["old", "older", "pinned", "shown"] {
            vfs.write_file(&format!("{name}.bmp"), bmp(32, 32, [7, 7, 7]));
        }
        let mut cache = TextureCache::new();
        cache.request_texture(&vfs, "pinned.bmp", false);
        build_all(&mut cache, &vfs);
        cache.begin_frame();
        cache.load_texture(&vfs, "older.bmp", false);
        cache.begin_frame();
        cache.load_texture(&vfs, "old.bmp", false);
        cache.begin_frame();
        let shown = cache.load_texture(&vfs, "shown.bmp", false);
        let revision = cache.ordinary_revision();

        cache.set_memory_cap(3 * 32 * 32 * 4);
        cache.begin_frame();
        assert_eq!(cache.get_texture(&vfs, "older.bmp"), None);
        assert!(cache.get_texture(&vfs, "old.bmp").is_some());
        assert_ne!(cache.ordinary_revision(), revision);

        cache.load_texture(&vfs, "shown.bmp", false);
        cache.set_memory_cap(0);
        cache.begin_frame();
        assert_eq!(cache.get_texture(&vfs, "old.bmp"), None);
        assert_eq!(cache.get_texture(&vfs, "shown.bmp"), shown, "on screen");
        assert!(cache.get_texture(&vfs, "pinned.bmp").is_some());
        let memory = cache.memory();
        assert_eq!((memory.textures, memory.evicted), (2, 2));
        assert_eq!(memory.pinned_bytes, 32 * 32 * 4);

        // The next battle lifts the protection; evicted textures come back on demand.
        cache.unpin_all();
        cache.begin_frame();
        cache.begin_frame();
        assert_eq!(cache.loaded_count(), 0);
        assert!(cache.load_texture(&vfs, "old.bmp", false).is_some());
    }

    #[test]
    fn a_backend_sees_each_new_texture_once() {
        let (vfs, file) = (vfs(), fighter(1, &["a.bmp", "b.bmp"]));
        let mut cache = TextureCache::new();
        assert!(cache.ready_since(0).is_empty());
        cache.request_sheet(&vfs, &file, 0);
        cache.request_sheet(&vfs, &file, 1);
        build_all(&mut cache, &vfs);
        let batch = cache.ready_since(0);
        let paths: Vec<&str> = batch.iter().map(|(_, e)| e.path.as_str()).collect();
        assert_eq!(paths, ["a.bmp", "b.bmp"]);
        let seen = cache.last_serial();
        assert!(cache.ready_since(seen).is_empty());
        // Ids start over after a clear, serials do not.
        cache.clear_textures();
        let id = cache.load_texture(&vfs, "BAR", true).unwrap();
        assert_eq!(id, TextureId(0));
        assert_eq!(cache.ready_since(seen).len(), 1);
    }
}
