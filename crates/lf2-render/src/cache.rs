//! VFS-backed texture & sprite cache (`0x0043ee50` / `0x0043ef50`) with runtime-toggleable
//! `smooth_sprite_edges` that clears only the sprite variant cache while preserving ordinary
//! UI and background textures.

use crate::bmp::{decode_bmp, RgbaImage};
use crate::command::TextureId;
use crate::sprite::{smooth_sprite_edges, RowSpanSprite};
use lf2_core::{to_lower_posix_path, MemoryVfs};
use lf2_data::{BackgroundDef, FileDef};
use std::collections::HashMap;

/// Stored decoded texture data backing a `TextureId`.
#[derive(Clone, Debug)]
pub struct TextureEntry {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub color_key: bool,
    /// Every pixel of `image` has full alpha, so the software rasterizer may copy whole rows.
    pub opaque: bool,
    pub image: RgbaImage,
    /// Compiled non-transparent row-span buffer for fast software sprite blitting.
    pub row_span: Option<RowSpanSprite>,
    serial: u64,
}

impl TextureEntry {
    /// Tells apart textures that had the same [`TextureId`] at different times.
    pub fn serial(&self) -> u64 {
        self.serial
    }
}

#[derive(Clone, Debug)]
struct SpriteVariant {
    cell_w: i32,
    cell_h: i32,
    id: TextureId,
}

/// Manages ordinary (UI/BG/portrait) textures and per-cell-size smoothed sprite sheets.
#[derive(Clone, Debug)]
pub struct TextureCache {
    entries: Vec<Option<TextureEntry>>,
    ordinary: HashMap<String, TextureId>,
    sprites: HashMap<String, Vec<SpriteVariant>>,
    path_cache: HashMap<String, String>,
    sprite_smoothing: bool,
    ordinary_revision: u64,
    last_serial: u64,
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
            path_cache: HashMap::new(),
            sprite_smoothing: true,
            ordinary_revision: 0,
            last_serial: 0,
        }
    }

    /// Toggles diagonal sprite edge smoothing (`_lf2_web_set_sprite_smoothing`).
    ///
    /// When changed, clears only cached sprite sheet variants and path aliases so sprite
    /// sheets lazily rebuild, while keeping ordinary UI/BG textures untouched.
    pub fn set_sprite_smoothing(&mut self, enabled: bool) {
        if enabled == self.sprite_smoothing {
            return;
        }
        self.sprite_smoothing = enabled;
        for variants in self.sprites.values() {
            for v in variants {
                if let Some(slot) = self.entries.get_mut(v.id.0 as usize) {
                    *slot = None;
                }
            }
        }
        self.sprites.clear();
        self.path_cache.clear();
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

    /// Clears all cached ordinary textures, sprite variants, and path aliases.
    pub fn clear_textures(&mut self) {
        self.ordinary_revision += 1;
        self.entries.clear();
        self.ordinary.clear();
        self.sprites.clear();
        self.path_cache.clear();
    }

    /// Resolves a texture path against `MemoryVfs` using authentic LF2 lookup order:
    /// 1. Direct normalized path
    /// 2. `data/ui/<path>.bmp`
    /// 3. `data/ui/<path>`
    ///
    /// All lookups are case-insensitive POSIX normalized.
    pub fn resolve_path(&self, vfs: &MemoryVfs, path: &str) -> String {
        if let Some(cached) = self.path_cache.get(path) {
            return cached.clone();
        }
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

    fn alloc_entry(&mut self, mut entry: TextureEntry) -> TextureId {
        self.last_serial += 1;
        entry.serial = self.last_serial;
        let id = TextureId(self.entries.len() as u32);
        self.entries.push(Some(entry));
        id
    }

    fn create_entry(
        &self,
        vfs: &MemoryVfs,
        norm: &str,
        color_key: bool,
        cell_w: i32,
        cell_h: i32,
    ) -> Option<TextureEntry> {
        let raw = vfs.read_file(norm)?;
        let mut image = decode_bmp(raw, color_key).ok()?;
        if color_key && cell_w > 0 && cell_h > 0 {
            smooth_sprite_edges(&mut image, cell_w as u32, cell_h as u32);
        }
        let row_span = if color_key {
            Some(RowSpanSprite::from_image(&image))
        } else {
            None
        };
        Some(TextureEntry {
            path: norm.to_string(),
            width: image.width,
            height: image.height,
            color_key,
            opaque: image.is_opaque(),
            image,
            row_span,
            serial: 0,
        })
    }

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
        let norm = self.resolve_path(vfs, path);
        if let Some(&id) = self.ordinary.get(&norm) {
            self.path_cache.entry(path.to_string()).or_insert(norm);
            return Some(id);
        }
        let entry = self.create_entry(vfs, &norm, color_key, 0, 0)?;
        let id = self.alloc_entry(entry);
        self.ordinary_revision += 1;
        self.ordinary.insert(norm.clone(), id);
        self.path_cache.insert(path.to_string(), norm);
        Some(id)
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
        let norm = self.resolve_path(vfs, &desc.path);
        let cell_w = if self.sprite_smoothing { desc.w } else { 0 };
        let cell_h = if self.sprite_smoothing { desc.h } else { 0 };

        if let Some(variants) = self.sprites.get(&norm) {
            for v in variants {
                if v.cell_w == cell_w && v.cell_h == cell_h {
                    self.path_cache.entry(desc.path.clone()).or_insert(norm);
                    return Some(v.id);
                }
            }
        }

        let entry = self.create_entry(vfs, &norm, true, cell_w, cell_h)?;
        let id = self.alloc_entry(entry);
        self.sprites
            .entry(norm.clone())
            .or_default()
            .push(SpriteVariant { cell_w, cell_h, id });
        self.path_cache.insert(desc.path.clone(), norm);
        Some(id)
    }

    /// Inserts a pre-decoded `RgbaImage` directly into the ordinary texture cache.
    pub fn insert_image(&mut self, path: &str, image: RgbaImage, color_key: bool) -> TextureId {
        let norm = to_lower_posix_path(path);
        let row_span = if color_key {
            Some(RowSpanSprite::from_image(&image))
        } else {
            None
        };
        let entry = TextureEntry {
            path: norm.clone(),
            width: image.width,
            height: image.height,
            color_key,
            opaque: image.is_opaque(),
            image,
            row_span,
            serial: 0,
        };
        let id = self.alloc_entry(entry);
        self.ordinary_revision += 1;
        self.ordinary.insert(norm.clone(), id);
        self.path_cache.insert(path.to_string(), norm);
        id
    }

    /// Returns a loaded `TextureId` if cached (ordinary textures take priority over sprite variants).
    pub fn get_texture(&self, vfs: &MemoryVfs, path: &str) -> Option<TextureId> {
        if path.is_empty() {
            return None;
        }
        let norm = self.resolve_path(vfs, path);
        if let Some(&id) = self.ordinary.get(&norm) {
            return Some(id);
        }
        self.sprites
            .get(&norm)
            .and_then(|v| v.first().map(|sv| sv.id))
    }

    /// Releases both ordinary and sprite texture variants cached for `path` (`0x0043ef50`).
    pub fn release_texture(&mut self, vfs: &MemoryVfs, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let norm = self.resolve_path(vfs, path);
        let mut released = false;
        if let Some(id) = self.ordinary.remove(&norm) {
            self.ordinary_revision += 1;
            if let Some(slot) = self.entries.get_mut(id.0 as usize) {
                *slot = None;
            }
            released = true;
        }
        if let Some(variants) = self.sprites.remove(&norm) {
            for v in variants {
                if let Some(slot) = self.entries.get_mut(v.id.0 as usize) {
                    *slot = None;
                }
            }
            released = true;
        }
        if released {
            self.path_cache.clear();
        }
        released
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
}
