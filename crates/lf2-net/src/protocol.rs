//! Exact 48-byte unreliable redundant input datagram codec (`InputDatagram`)
//! carrying 8 frames × 4 players of bitpacked inputs to survive 7 consecutive
//! lost packets (87.5% burst loss) with zero retransmission stalls. After longer
//! bursts the session waits and sends the missing ticks again (see `session`).

use crate::sim::MAX_ROLLBACK_FRAMES;

/// Exact wire size of [`InputDatagram`] in bytes.
pub const DATAGRAM_BYTES: usize = 48;

/// Flag indicating `state_hash32` contains a valid folded checksum for `ack_tick`.
pub const FLAG_HAS_CHECKSUM: u8 = 1 << 4;

/// Flag selecting high player bank (`players 4..8`) in 5–8 player matches
/// (`0` = players `0..4`, `1` = players `4..8`).
pub const FLAG_BANK_HI: u8 = 1 << 5;

/// Optional keepalive / RTT probe flag.
pub const FLAG_PING: u8 = 1 << 6;

/// Wire layout (`48 B` little-endian, zero fragmentation inside 1200 B MTU):
/// - `[0]`     `magic_ver`    : `u8` ([`InputDatagram::MAGIC_VER`])
/// - `[1]`     `flags`        : `u8` (`bit0..3` sender_id, `bit4` has_checksum, `bit5` bank_hi, `bit6` ping)
/// - `[2..4]`  `seq`          : `u16` monotonic datagram sequence counter
/// - `[4..8]`  `current_tick` : `u32` tick of `inputs[0]` (`inputs[i]` is `current_tick - i`)
///   and the newest tick of the sender, unless it is sending again what got lost earlier
/// - `[8..12]` `ack_tick`     : `u32` highest contiguous tick received from remote peer
/// - `[12..44]``inputs`       : `[u32; 8]` last 8 frames × 4P bitpacked inputs (1 B/player)
/// - `[44..48]``state_hash32` : `u32` folded 64-bit deterministic state hash at `ack_tick`, or what
///   the sender plays by ([`crate::GameIdentity`]) while it has no such hash, which is the case
///   until it has taken over the first input of the receiver
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputDatagram {
    pub magic_ver: u8,
    pub flags: u8,
    pub seq: u16,
    pub current_tick: u32,
    pub ack_tick: u32,
    pub inputs: [u32; MAX_ROLLBACK_FRAMES],
    pub state_hash32: u32,
}

impl InputDatagram {
    /// Protocol magic & version byte. Raise it whenever this layout changes. `0x52` and `0x53` are
    /// not available: relay control and lobby datagrams start with them.
    ///
    /// There is no need to when the rules of the game change, because players also compare
    /// [`crate::GameIdentity`]. That is so since `0x55`; `0x51` and `0x54` stand for the rules of
    /// their time as well.
    pub const MAGIC_VER: u8 = 0x55;

    /// Version byte of an input datagram, whichever version of the game sent it.
    #[inline]
    pub fn version(buf: &[u8]) -> Option<u8> {
        (buf.len() >= DATAGRAM_BYTES && matches!(buf[0], 0x51 | 0x54..=0x5F)).then(|| buf[0])
    }

    /// Builds a flags byte combining `sender_id` (`0..=15`) with capability bits.
    #[inline]
    pub const fn make_flags(sender_id: u8, has_checksum: bool, bank_hi: bool, ping: bool) -> u8 {
        (sender_id & 0x0F)
            | if has_checksum { FLAG_HAS_CHECKSUM } else { 0 }
            | if bank_hi { FLAG_BANK_HI } else { 0 }
            | if ping { FLAG_PING } else { 0 }
    }

    /// Sender identifier encoded in `flags & 0x0F`.
    #[inline]
    pub const fn sender_id(&self) -> u8 {
        self.flags & 0x0F
    }

    /// Returns `true` if `state_hash32` carries a valid checkpoint hash for `ack_tick`. Otherwise
    /// it says what the sender plays by.
    #[inline]
    pub const fn has_checksum(&self) -> bool {
        (self.flags & FLAG_HAS_CHECKSUM) != 0
    }

    /// Returns `true` if `inputs` encode player slots `4..8` instead of `0..4`.
    #[inline]
    pub const fn is_bank_hi(&self) -> bool {
        (self.flags & FLAG_BANK_HI) != 0
    }

    /// Serializes this datagram into an exact 48-byte little-endian wire buffer.
    #[inline]
    pub fn encode(&self, out: &mut [u8; DATAGRAM_BYTES]) {
        out[0] = self.magic_ver;
        out[1] = self.flags;
        out[2..4].copy_from_slice(&self.seq.to_le_bytes());
        out[4..8].copy_from_slice(&self.current_tick.to_le_bytes());
        out[8..12].copy_from_slice(&self.ack_tick.to_le_bytes());
        for i in 0..MAX_ROLLBACK_FRAMES {
            let off = 12 + i * 4;
            out[off..off + 4].copy_from_slice(&self.inputs[i].to_le_bytes());
        }
        out[44..48].copy_from_slice(&self.state_hash32.to_le_bytes());
    }

    /// Encodes and returns a stack-allocated 48-byte array.
    #[inline]
    pub fn to_bytes(&self) -> [u8; DATAGRAM_BYTES] {
        let mut out = [0u8; DATAGRAM_BYTES];
        self.encode(&mut out);
        out
    }

    /// Decodes a 48-byte wire buffer into an [`InputDatagram`].
    #[inline]
    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < DATAGRAM_BYTES || buf[0] != Self::MAGIC_VER {
            return None;
        }
        let mut inputs = [0u32; MAX_ROLLBACK_FRAMES];
        for (i, slot) in inputs.iter_mut().enumerate() {
            let off = 12 + i * 4;
            *slot = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
        }
        Some(Self {
            magic_ver: buf[0],
            flags: buf[1],
            seq: u16::from_le_bytes([buf[2], buf[3]]),
            current_tick: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
            ack_tick: u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]),
            inputs,
            state_hash32: u32::from_le_bytes([buf[44], buf[45], buf[46], buf[47]]),
        })
    }
}

/// Packs 4 players' 8-bit input bitmasks into one `u32`.
#[inline(always)]
pub const fn pack_4p_inputs(p: [u8; 4]) -> u32 {
    (p[0] as u32) | ((p[1] as u32) << 8) | ((p[2] as u32) << 16) | ((p[3] as u32) << 24)
}

/// Extracts player `player_idx & 3`'s 8-bit input bitmask from a packed 4P `u32`.
#[inline(always)]
pub const fn unpack_player_input(packed: u32, player_idx: usize) -> u8 {
    ((packed >> ((player_idx & 3) * 8)) & 0xFF) as u8
}
