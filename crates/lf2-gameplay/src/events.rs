//! Deterministic simulation events (`AudioEvent`), zero-cost `SimObserver`, input state,
//! and hit spark structs.

use lf2_core::ObjSlot;

/// Deterministic audio event emitted by simulation ticks (consumed by host/audio shell).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum AudioEvent {
    /// Item/character `.dat` sound (`0..511` indexed into `AssetDb::sound_paths`).
    ItemSound { world_x: i32, sound_id: i32 },
    /// Fixed battle sound (`0..17`, e.g. 0/2 punch, 1 defend, 6 ground thud, 7 dash, 11/12 bleed,
    /// 13 stick homerun, 14/15 ice, 16 fire, 17 armor clang).
    FixedSound { world_x: i32, fixed_id: u32 },
}

/// Zero-overhead simulation observer for QA instrumentation (5 hook nodes) and future scripting.
pub trait SimObserver {
    #[inline(always)]
    fn on_frame_enter(&mut self, _slot: ObjSlot, _frame: u32) {}

    #[inline(always)]
    fn on_opoint_spawn(&mut self, _owner: i32, _file_id: u32) {}

    /// Whether computer players press keys. Only the comparison with the original's battle loop,
    /// which runs without them, says no.
    #[inline(always)]
    fn computers_decide(&self) -> bool {
        true
    }
}

/// Default no-op observer compiled away completely via monomorphization.
#[derive(Copy, Clone, Debug, Default)]
pub struct NoopObserver;

impl SimObserver for NoopObserver {}

/// Hit spark particle emitted on impact (`object_t::spark_*[10]`).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct HitSpark {
    pub x: i32,
    pub y: i32,
    pub kind: i32,
}

/// Per-slot 7-button input snapshot matching LF2 bitpacking (`0x80..0x02`).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct InputState {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub attack: bool,
    pub jump: bool,
    pub defend: bool,
}

impl InputState {
    #[inline]
    pub const fn from_packed_byte(b: u8) -> Self {
        Self {
            up: (b & 0x80) != 0,
            down: (b & 0x40) != 0,
            left: (b & 0x20) != 0,
            right: (b & 0x10) != 0,
            attack: (b & 0x08) != 0,
            jump: (b & 0x04) != 0,
            defend: (b & 0x02) != 0,
        }
    }

    #[inline]
    pub const fn to_packed_byte(self) -> u8 {
        (if self.up { 0x80 } else { 0 })
            | (if self.down { 0x40 } else { 0 })
            | (if self.left { 0x20 } else { 0 })
            | (if self.right { 0x10 } else { 0 })
            | (if self.attack { 0x08 } else { 0 })
            | (if self.jump { 0x04 } else { 0 })
            | (if self.defend { 0x02 } else { 0 })
    }
}
