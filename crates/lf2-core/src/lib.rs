#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! Core deterministic primitives, constants, PRNG, VFS, control config, and `.lfr` replay codec
//! for the 100% pure-Rust LF2 engine.

pub mod constants;
pub mod control;
pub mod geometry;
pub mod hash;
pub mod object_key;
pub mod prng;
pub mod replay;
pub mod vfs;

pub use constants::*;
pub use control::{ControlConfig, ControlParseError, PlayerControl};
pub use geometry::{clamp_spark_coord, is_itr_bdy_overlap, Aabb64};
pub use hash::{accumulate_token_crc, fnv1a64, Fnv1a64};
pub use object_key::{ObjectKey, ObjectKeyError};
pub use prng::{lf2_abs, Lf2Prng, VisualRng, RANDOM_TABLE, RANDOM_TABLE_LEN};
pub use replay::{
    compress_replay_stream, compute_active_hp_sum, decode_lfr_v2, decompress_replay_stream,
    encode_lfr_v2, pack_authentic_initial_state, replay_cipher_decrypt, replay_cipher_encrypt,
    unpack_authentic_initial_state, ReplayBackupState, ReplayCodec, ReplayEntitySlot, ReplayError,
    ReplayFormat, ReplayFrame10, ReplayFrame9, ReplayFuncBits, ReplayHeader, ReplayInitialState,
    ReplayPlayer, ReplayRecorder, ReplaySlot, ReplayUnlockBits, AUTHENTIC_LFR_BLOCK_SIZE,
    AUTHENTIC_LFR_FRAMES_OFFSET, AUTHENTIC_LFR_HP_CHECKSUM_OFFSET, AUTHENTIC_LFR_HP_INTERVAL,
    AUTHENTIC_LFR_MAX_FRAMES, AUTHENTIC_LFR_UNLOCK1_OFFSET, AUTHENTIC_LFR_UNLOCK2_OFFSET,
    LF2_REPLAY_MAGIC, REPLAY_CIPHER_KEY,
};
pub use vfs::{normalize_posix_path, to_lower_posix_path, MemoryVfs};
