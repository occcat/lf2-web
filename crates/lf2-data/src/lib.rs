#![forbid(unsafe_code)]

//! LF2 pure-Rust data layer: 37-byte stream cipher + transparent Zstd (`ruzstd`) / zlib (`flate2`)
//! decoding, `data.txt` manifest loader, fault-tolerant `.dat` parser with `SparseFrameTable`,
//! `bg.dat` parallax loader, 5-edition `stage.dat -> StageCatalog` compiler, `EditionRuleset` with
//! 14 composable capability traits, and immutable `AssetDb`.

pub mod asset_db;
pub mod background;
pub mod cipher;
pub mod dat_loader;
mod data_patches;
pub mod data_txt;
pub mod lua_bridge;
pub mod prewarm;
pub mod ruleset;
pub mod stage_dat;

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataError {
    NotFound(String),
    Decompression(String),
    Parse(String),
    /// A guest edition cannot take part.
    Guest(String),
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(p) => write!(f, "asset not found in VFS: {p}"),
            Self::Decompression(msg) => write!(f, "asset decompression failed: {msg}"),
            Self::Parse(msg) => write!(f, "asset parse failed: {msg}"),
            Self::Guest(msg) => write!(f, "guest edition refused: {msg}"),
        }
    }
}

impl std::error::Error for DataError {}

pub use asset_db::{guest_path, home_path, AssetDb, RosterEntry};
pub use background::{convert_rect16_to_rgb24, default_arena_99, BackgroundDef, BgLayer};
pub use cipher::{
    decode_dat_blob, decode_plaintext_or_compressed, decompress_zlib, decompress_zstd, decrypt_dat,
    encrypt_dat, is_zlib, is_zstd, DAT_CIPHER_KEY, DAT_HEADER_SIZE, ZSTD_MAGIC,
};
pub use dat_loader::{
    parse_dat_content, parse_dat_content_with_sounds, repair_missing_skill_links, Bdy, Bpoint,
    Cpoint, FileDef, FrameDef, Itr, Opoint, SoundPathCache, SparseFrameTable, SpriteSheetDesc,
    Wpoint, CPOINT_THROWVX_SENTINEL,
};
pub use data_txt::{BackgroundEntry, DataTxt, DefaultArenaInfo, ObjectEntry};
pub use lua_bridge::{entity_script_to_file_def, stage_ir_to_lua_source, stage_script_to_stage_ir};
pub use prewarm::{phase_spawns, stage_chain, PrewarmSeeds, PrewarmSet};
pub use ruleset::{
    AiArchetype, AiProfile, ArmorPiercingSpec, ClonePolicy, ConsumableDrinkSpec, EditionRuleset,
    EnergyConvertibleSpec, FileTraits, HomingProfile, HomingSteeringMode, MpRegenProfile,
    PartnerFusionSpec, RosterAndModeMeta, ShatterDebrisSpec, SuperArmorSpec, TransformPolicy,
    WeaponPhysicsSpec, WeaponPickupMode,
};
pub use stage_dat::{
    parse_stage_dat, parse_stage_dat_bytes, EnemySpawnIr, PhaseIr, StageCatalog, StageIr,
};
