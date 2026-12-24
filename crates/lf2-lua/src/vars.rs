//! Rollback-safe fixed-size POD blackboards owned by Rust simulation state.
//!
//! Because Lua closures run inside a frozen read-only `_ENV` and store all
//! mutable gameplay state in [`EntityVars`] (`72 B`) and [`StageVars`] (`64 B`),
//! rolling back 8 frames of simulation only copies POD structs with `0 µs` Lua
//! VM/GC cloning overhead.

use core::fmt;

/// Maximum number of named slots in [`EntityVars`].
pub const ENTITY_VARS_CAPACITY: usize = 8;

/// Maximum number of general named slots in [`StageVars`] (in addition to
/// dedicated `_seq_pc` and `_seq_wait` sequence state machine counters).
pub const STAGE_VARS_CAPACITY: usize = 6;

const KIND_EMPTY: u8 = 0;
const KIND_INT: u8 = 1;
const KIND_FLOAT: u8 = 2;
const KIND_BOOL: u8 = 3;

/// Bitflag on [`StageVars::flags`] indicating the compiled cutscene sequence
/// has completed all steps.
pub const STAGE_FLAG_SEQ_FINISHED: u16 = 1 << 0;

/// Bitflag on [`StageVars::flags`] indicating player input is currently locked
/// by a cutscene sequence step.
pub const STAGE_FLAG_INPUT_LOCKED: u16 = 1 << 1;

/// Supported POD value types stored in [`EntityVars`] and [`StageVars`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VarValue {
    Int(i32),
    Float(f32),
    Bool(bool),
}

impl VarValue {
    /// Returns the `i32` payload if this value is [`VarValue::Int`].
    #[inline]
    pub const fn as_int(self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(v),
            _ => None,
        }
    }

    /// Returns the `f32` payload if this value is [`VarValue::Float`], or
    /// widens [`VarValue::Int`] to `f32`.
    #[inline]
    pub const fn as_float(self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(v),
            Self::Int(v) => Some(v as f32),
            _ => None,
        }
    }

    /// Returns the `bool` payload if this value is [`VarValue::Bool`].
    #[inline]
    pub const fn as_bool(self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }

    #[inline]
    fn encode(self) -> (u8, u32) {
        match self {
            Self::Int(v) => (KIND_INT, v as u32),
            Self::Float(v) => {
                // Canonicalize -0.0 and NaN payloads for strict cross-platform determinism.
                let canonical = if v == 0.0 {
                    0.0f32
                } else if v.is_nan() {
                    f32::NAN
                } else {
                    v
                };
                (KIND_FLOAT, canonical.to_bits())
            }
            Self::Bool(b) => (KIND_BOOL, u32::from(b)),
        }
    }

    #[inline]
    fn decode(kind: u8, raw: u32) -> Option<Self> {
        match kind {
            KIND_INT => Some(Self::Int(raw as i32)),
            KIND_FLOAT => Some(Self::Float(f32::from_bits(raw))),
            KIND_BOOL => Some(Self::Bool(raw != 0)),
            _ => None,
        }
    }
}

/// Errors returned when mutating a fixed-size POD blackboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VarError {
    /// All key slots in the POD blackboard are currently occupied.
    CapacityExceeded { capacity: usize, key: String },
    /// Attempted to write a non-POD value (e.g. string/table/function) or wrong type to a reserved key.
    InvalidType { key: String, detail: &'static str },
}

impl fmt::Display for VarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CapacityExceeded { capacity, key } => {
                write!(
                    f,
                    "POD blackboard capacity ({capacity}) exceeded for key '{key}'"
                )
            }
            Self::InvalidType { key, detail } => {
                write!(f, "invalid POD variable type for key '{key}': {detail}")
            }
        }
    }
}

impl std::error::Error for VarError {}

/// Deterministic 32-bit FNV-1a key hash (always non-zero so `0` unambiguously means empty).
#[inline]
pub const fn hash_var_key(key: &str) -> u32 {
    let bytes = key.as_bytes();
    let mut h: u32 = 0x811C_9DC5;
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u32;
        h = h.wrapping_mul(0x0100_0193);
        i += 1;
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// Rollback-safe per-entity Lua blackboard (`72 B`, `Copy`, zero heap allocations).
///
/// Supports up to [`ENTITY_VARS_CAPACITY`] (8) key-indexed `i32` / `f32` / `bool`
/// variables accessible from Lua hooks via `self.vars.<key>`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntityVars {
    pub keys: [u32; ENTITY_VARS_CAPACITY],
    pub vals: [u32; ENTITY_VARS_CAPACITY],
    pub kinds: [u8; ENTITY_VARS_CAPACITY],
}

const _: () = assert!(core::mem::size_of::<EntityVars>() == 72);

impl Default for EntityVars {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl EntityVars {
    /// Creates an empty zeroed `EntityVars` blackboard.
    #[inline]
    pub const fn new() -> Self {
        Self {
            keys: [0; ENTITY_VARS_CAPACITY],
            vals: [0; ENTITY_VARS_CAPACITY],
            kinds: [KIND_EMPTY; ENTITY_VARS_CAPACITY],
        }
    }

    /// Clears all stored variables.
    #[inline]
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Looks up a variable by key name.
    #[inline]
    pub fn get(&self, key: &str) -> Option<VarValue> {
        let kh = hash_var_key(key);
        for i in 0..ENTITY_VARS_CAPACITY {
            if self.kinds[i] != KIND_EMPTY && self.keys[i] == kh {
                return VarValue::decode(self.kinds[i], self.vals[i]);
            }
        }
        None
    }

    /// Inserts or updates a variable by key name.
    pub fn set(&mut self, key: &str, value: VarValue) -> Result<(), VarError> {
        let kh = hash_var_key(key);
        let (kind, raw) = value.encode();
        let mut free_idx = None;
        for i in 0..ENTITY_VARS_CAPACITY {
            if self.kinds[i] != KIND_EMPTY && self.keys[i] == kh {
                self.vals[i] = raw;
                self.kinds[i] = kind;
                return Ok(());
            }
            if self.kinds[i] == KIND_EMPTY && free_idx.is_none() {
                free_idx = Some(i);
            }
        }
        if let Some(idx) = free_idx {
            self.keys[idx] = kh;
            self.vals[idx] = raw;
            self.kinds[idx] = kind;
            Ok(())
        } else {
            Err(VarError::CapacityExceeded {
                capacity: ENTITY_VARS_CAPACITY,
                key: key.to_owned(),
            })
        }
    }

    /// Removes a variable by key name (equivalent to `self.vars.<key> = nil`).
    #[inline]
    pub fn remove(&mut self, key: &str) {
        let kh = hash_var_key(key);
        for i in 0..ENTITY_VARS_CAPACITY {
            if self.kinds[i] != KIND_EMPTY && self.keys[i] == kh {
                self.keys[i] = 0;
                self.vals[i] = 0;
                self.kinds[i] = KIND_EMPTY;
                return;
            }
        }
    }

    /// Convenience helper for integer values.
    #[inline]
    pub fn get_int(&self, key: &str) -> Option<i32> {
        self.get(key).and_then(VarValue::as_int)
    }

    /// Convenience helper for float values.
    #[inline]
    pub fn get_float(&self, key: &str) -> Option<f32> {
        self.get(key).and_then(VarValue::as_float)
    }

    /// Convenience helper for boolean values.
    #[inline]
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(VarValue::as_bool)
    }

    /// Number of occupied slots.
    #[inline]
    pub fn len(&self) -> usize {
        self.kinds.iter().filter(|&&k| k != KIND_EMPTY).count()
    }

    /// Returns `true` if no slots are occupied.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Deterministic 64-bit FNV-1a checksum across all POD bytes (for rollback desync detection).
    #[inline]
    pub fn state_hash64(&self) -> u64 {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for i in 0..ENTITY_VARS_CAPACITY {
            h ^= ((self.keys[i] as u64) << 32) | (self.vals[i] as u64);
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
            h ^= self.kinds[i] as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        h
    }
}

/// Rollback-safe per-stage Lua blackboard (`64 B`, `Copy`, zero heap allocations).
///
/// Reserves dedicated integer registers (`seq_pc` / `seq_wait`, exposed to Lua
/// as `_seq_pc` / `_seq_wait`) for compiled `lf2.stage.sequence` timelines plus
/// [`STAGE_VARS_CAPACITY`] (6) key-indexed `i32` / `f32` / `bool` slots.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageVars {
    pub seq_pc: i32,
    pub seq_wait: i32,
    pub keys: [u32; STAGE_VARS_CAPACITY],
    pub vals: [u32; STAGE_VARS_CAPACITY],
    pub kinds: [u8; STAGE_VARS_CAPACITY],
    pub flags: u16,
}

const _: () = assert!(core::mem::size_of::<StageVars>() == 64);

impl Default for StageVars {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl StageVars {
    /// Creates an empty zeroed `StageVars` blackboard.
    #[inline]
    pub const fn new() -> Self {
        Self {
            seq_pc: 0,
            seq_wait: 0,
            keys: [0; STAGE_VARS_CAPACITY],
            vals: [0; STAGE_VARS_CAPACITY],
            kinds: [KIND_EMPTY; STAGE_VARS_CAPACITY],
            flags: 0,
        }
    }

    /// Resets sequence registers and all custom stage variables.
    #[inline]
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Resets only the compiled `lf2.stage.sequence` state machine registers.
    #[inline]
    pub fn reset_sequence(&mut self) {
        self.seq_pc = 0;
        self.seq_wait = 0;
        self.flags &= !(STAGE_FLAG_SEQ_FINISHED | STAGE_FLAG_INPUT_LOCKED);
    }

    /// Looks up a stage variable (`_seq_pc`, `_seq_wait`, or any named slot).
    #[inline]
    pub fn get(&self, key: &str) -> Option<VarValue> {
        match key {
            "_seq_pc" => return Some(VarValue::Int(self.seq_pc)),
            "_seq_wait" => return Some(VarValue::Int(self.seq_wait)),
            _ => {}
        }
        let kh = hash_var_key(key);
        for i in 0..STAGE_VARS_CAPACITY {
            if self.kinds[i] != KIND_EMPTY && self.keys[i] == kh {
                return VarValue::decode(self.kinds[i], self.vals[i]);
            }
        }
        None
    }

    /// Inserts or updates a stage variable (`_seq_pc`, `_seq_wait`, or any named slot).
    pub fn set(&mut self, key: &str, value: VarValue) -> Result<(), VarError> {
        match key {
            "_seq_pc" => {
                return match value {
                    VarValue::Int(v) => {
                        self.seq_pc = v;
                        Ok(())
                    }
                    _ => Err(VarError::InvalidType {
                        key: key.to_owned(),
                        detail: "_seq_pc must be an integer",
                    }),
                };
            }
            "_seq_wait" => {
                return match value {
                    VarValue::Int(v) => {
                        self.seq_wait = v;
                        Ok(())
                    }
                    _ => Err(VarError::InvalidType {
                        key: key.to_owned(),
                        detail: "_seq_wait must be an integer",
                    }),
                };
            }
            _ => {}
        }

        let kh = hash_var_key(key);
        let (kind, raw) = value.encode();
        let mut free_idx = None;
        for i in 0..STAGE_VARS_CAPACITY {
            if self.kinds[i] != KIND_EMPTY && self.keys[i] == kh {
                self.vals[i] = raw;
                self.kinds[i] = kind;
                return Ok(());
            }
            if self.kinds[i] == KIND_EMPTY && free_idx.is_none() {
                free_idx = Some(i);
            }
        }
        if let Some(idx) = free_idx {
            self.keys[idx] = kh;
            self.vals[idx] = raw;
            self.kinds[idx] = kind;
            Ok(())
        } else {
            Err(VarError::CapacityExceeded {
                capacity: STAGE_VARS_CAPACITY,
                key: key.to_owned(),
            })
        }
    }

    /// Removes a named stage variable (`_seq_pc` / `_seq_wait` reset to `0`).
    #[inline]
    pub fn remove(&mut self, key: &str) {
        match key {
            "_seq_pc" => {
                self.seq_pc = 0;
                return;
            }
            "_seq_wait" => {
                self.seq_wait = 0;
                return;
            }
            _ => {}
        }
        let kh = hash_var_key(key);
        for i in 0..STAGE_VARS_CAPACITY {
            if self.kinds[i] != KIND_EMPTY && self.keys[i] == kh {
                self.keys[i] = 0;
                self.vals[i] = 0;
                self.kinds[i] = KIND_EMPTY;
                return;
            }
        }
    }

    /// Convenience helper for integer values.
    #[inline]
    pub fn get_int(&self, key: &str) -> Option<i32> {
        self.get(key).and_then(VarValue::as_int)
    }

    /// Convenience helper for boolean values.
    #[inline]
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(VarValue::as_bool)
    }

    /// Returns `true` if the compiled cutscene sequence finished all steps.
    #[inline]
    pub const fn is_sequence_finished(&self) -> bool {
        (self.flags & STAGE_FLAG_SEQ_FINISHED) != 0
    }

    /// Deterministic 64-bit FNV-1a checksum across all POD bytes.
    #[inline]
    pub fn state_hash64(&self) -> u64 {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        h ^= ((self.seq_pc as u32 as u64) << 32) | (self.seq_wait as u32 as u64);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
        h ^= self.flags as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
        for i in 0..STAGE_VARS_CAPACITY {
            h ^= ((self.keys[i] as u64) << 32) | (self.vals[i] as u64);
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
            h ^= self.kinds[i] as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        h
    }
}
