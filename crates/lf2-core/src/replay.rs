//! Authentic LF2 v2.0 `.lfr` replay codec, 1,345-byte stream cipher, RFC 1950 zlib
//! (`flate2` pure-Rust `rust_backend`), `AUTHENTIC_V2_RAW` (`0x630E18`) block packer/unpacker,
//! and low-memory streaming `ReplayRecorder` / `ReplayPlayer`.

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::fmt;
use std::io::{Cursor, Read, Write};

pub const LF2_REPLAY_MAGIC: u32 = 0x4C46_3252; // "R2FL"

// Authentic LF2 v2.0 Full Block Replay Offsets & Limits (0x0043DB40 / 0x0043DC50 / 0x0041BC90)
pub const AUTHENTIC_LFR_BLOCK_SIZE: usize = 0x630E18; // 6,491,672 bytes uncompressed
pub const AUTHENTIC_LFR_HP_CHECKSUM_OFFSET: usize = 0x14B8;
pub const AUTHENTIC_LFR_FRAMES_OFFSET: usize = 0x2B38;
pub const AUTHENTIC_LFR_UNLOCK1_OFFSET: usize = 0x630BB8;
pub const AUTHENTIC_LFR_UNLOCK2_OFFSET: usize = 0x630BBC;
pub const AUTHENTIC_LFR_MAX_FRAMES: usize = 0x9E33F; // 647,999 frames
pub const AUTHENTIC_LFR_HP_INTERVAL: usize = 150;
pub const AUTHENTIC_LFR_HP_ENTRIES: usize =
    (AUTHENTIC_LFR_FRAMES_OFFSET - AUTHENTIC_LFR_HP_CHECKSUM_OFFSET) / 4; // 1,440 entries

/// Authentic LF2 v2.0 Secondary Obfuscation Cipher Key (0x0044D7A0), exactly 1,345 bytes.
pub const REPLAY_CIPHER_KEY: &[u8] = concat!(
    "1545661123545613454563115345689405689745604785048986746544565456136456245431",
    "2533445678979896784059687456091782394756456465544556446655457455664756448745",
    "2745645562344562436545143854546475674965478568456745653456544839758943486789",
    "4576845120873105456014566402435664056405766456778981904859018359719402875091",
    "2712309585959025903485028490134472190217021375815872018620461270456072816578",
    "6150742721078651876510768150401865107486150745189750163541864518675018675018",
    "6745018674745604785048986746544565456136456245431253344567897989678405968745",
    "6091782393095859590259034850284901344721902170213758158720186204612704560728",
    "1657861507427210786518762436545143854546475674965478568456745653456544839758",
    "9434867894576846134545631153456894056897456047850489867465445654561364562454",
    "3125334456789798967840596874560917823947564564655445564466554574556647564487",
    "4527456455623445624365451438545464756749654785684567456534565448397589434867",
    "8945768451208731054560145664024356640564057664567789819048590183597194028750",
    "9127123095859590259034850284901344721902170213758158720186204612704560728165",
    "7861507427210786518765107681504018651074861507451897501635418645186750186750",
    "1867450186747456047850489867465445654561364562454312533445678979896784059687",
    "4560917823930958595902590348502849013447219021702137581587201862046127045607",
    "28165786150742721078651876243654514385454647567496547"
)
.as_bytes();

/// Function-key bitflags inside `ReplayFrame10::func_flags`.
pub struct ReplayFuncBits;
impl ReplayFuncBits {
    pub const F3: u8 = 0x04;
    pub const F6: u8 = 0x10;
    pub const F7: u8 = 0x20;
    pub const F8: u8 = 0x40;
    pub const F9: u8 = 0x80;
}

/// Unlock bitflags inside `ReplayFrame10::unlock_flags`.
pub struct ReplayUnlockBits;
impl ReplayUnlockBits {
    pub const LF2NET: u8 = 0x01;
    pub const HEROFIGHTER: u8 = 0x02;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayError {
    TooShort,
    InvalidCompressedSize { declared: usize, available: usize },
    InvalidBlockSize { expected: usize, actual: usize },
    InvalidFormat,
    Io(String),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => write!(f, "replay buffer is too short"),
            Self::InvalidCompressedSize {
                declared,
                available,
            } => {
                write!(
                    f,
                    "invalid compressed size {declared} (available {available})"
                )
            }
            Self::InvalidBlockSize { expected, actual } => {
                write!(
                    f,
                    "invalid replay block size {actual} (expected {expected})"
                )
            }
            Self::InvalidFormat => write!(f, "unrecognized LF2 replay format"),
            Self::Io(msg) => write!(f, "replay codec I/O error: {msg}"),
        }
    }
}

impl std::error::Error for ReplayError {}

impl From<std::io::Error> for ReplayError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum ReplayFormat {
    #[default]
    Unknown,
    LegacyRaw,
    V2Compressed,
    AuthenticV2Raw,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ReplaySlot {
    pub character_id: i32,
    pub team: i32,
    pub is_cpu: u8,
}

/// Compact legacy/v2 replay header (88 bytes packed little-endian).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ReplayHeader {
    pub magic: u32,
    pub prng_seed: u32,
    pub game_mode: u8,
    pub stage_number: u8,
    pub difficulty: u8,
    pub player_count: u8,
    pub slots: [ReplaySlot; 8],
    pub total_frames: u32,
}

impl ReplayHeader {
    pub const PACKED_SIZE: usize = 4 + 4 + 4 + 8 * 9 + 4; // 88 bytes

    pub fn to_le_bytes(&self) -> [u8; Self::PACKED_SIZE] {
        let mut out = [0u8; Self::PACKED_SIZE];
        out[0..4].copy_from_slice(&self.magic.to_le_bytes());
        out[4..8].copy_from_slice(&self.prng_seed.to_le_bytes());
        out[8] = self.game_mode;
        out[9] = self.stage_number;
        out[10] = self.difficulty;
        out[11] = self.player_count;
        for (i, s) in self.slots.iter().enumerate() {
            let base = 12 + i * 9;
            out[base..base + 4].copy_from_slice(&s.character_id.to_le_bytes());
            out[base + 4..base + 8].copy_from_slice(&s.team.to_le_bytes());
            out[base + 8] = s.is_cpu;
        }
        out[84..88].copy_from_slice(&self.total_frames.to_le_bytes());
        out
    }

    pub fn from_le_bytes(src: &[u8]) -> Result<Self, ReplayError> {
        if src.len() < Self::PACKED_SIZE {
            return Err(ReplayError::TooShort);
        }
        let mut hdr = Self {
            magic: read_u32_le(src, 0),
            prng_seed: read_u32_le(src, 4),
            game_mode: src[8],
            stage_number: src[9],
            difficulty: src[10],
            player_count: src[11],
            slots: [ReplaySlot::default(); 8],
            total_frames: read_u32_le(src, 84),
        };
        for i in 0..8 {
            let base = 12 + i * 9;
            hdr.slots[i] = ReplaySlot {
                character_id: read_i32_le(src, base),
                team: read_i32_le(src, base + 4),
                is_cpu: src[base + 8],
            };
        }
        Ok(hdr)
    }
}

/// 9-byte legacy per-frame input record.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ReplayFrame9 {
    pub inputs: [u8; 8],
    pub control_flags: u8,
}

impl ReplayFrame9 {
    pub const PACKED_SIZE: usize = 9;

    pub fn to_bytes(&self) -> [u8; 9] {
        let mut out = [0u8; 9];
        out[0..8].copy_from_slice(&self.inputs);
        out[8] = self.control_flags;
        out
    }

    pub fn from_bytes(src: &[u8]) -> Self {
        let mut inputs = [0u8; 8];
        inputs.copy_from_slice(&src[0..8]);
        Self {
            inputs,
            control_flags: src[8],
        }
    }
}

/// Authentic 10-byte LF2 v2.0 frame record (`0x0043DB40` / `0x0043DC50`).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ReplayFrame10 {
    pub inputs: [u8; 8],
    pub func_flags: u8,
    pub unlock_flags: u8,
}

impl ReplayFrame10 {
    pub const PACKED_SIZE: usize = 10;

    pub fn to_bytes(&self) -> [u8; 10] {
        let mut out = [0u8; 10];
        out[0..8].copy_from_slice(&self.inputs);
        out[8] = self.func_flags;
        out[9] = self.unlock_flags;
        out
    }

    pub fn from_bytes(src: &[u8]) -> Self {
        let mut inputs = [0u8; 8];
        inputs.copy_from_slice(&src[0..8]);
        Self {
            inputs,
            func_flags: src[8],
            unlock_flags: src[9],
        }
    }
}

/// One of the 18 initial entity slots stored in an `AUTHENTIC_V2_RAW` replay header (`+0x1A8..+0x54F`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ReplayEntitySlot {
    pub exists: i32,
    pub team: i32,
    pub char_id: i32,
    pub blink_time: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub mp: i32,
    pub owner: i32,
    pub max_hp: i32,
    pub transformed_to_id: i32,
    pub player_index: i32,
    pub armor_multiplier: i32,
}

impl Default for ReplayEntitySlot {
    fn default() -> Self {
        Self {
            exists: 0,
            team: 0,
            char_id: 0,
            blink_time: 0,
            x: 0,
            y: 0,
            z: 0,
            mp: 0,
            owner: 0,
            max_hp: 0,
            transformed_to_id: -1,
            player_index: 0,
            armor_multiplier: 0,
        }
    }
}

/// Complete unpacked header/initial state for an `AUTHENTIC_V2_RAW` (`0x630E18`) replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayInitialState {
    pub difficulty: i32,
    pub stage_number: i32,
    pub unlock_chars: i32,
    pub unlock_fkeys: i32,
    pub game_mode: i32,
    pub bg_id: i32,
    pub data_crc: i32,
    pub version_code: i32,
    pub player_names: [String; 8],
    pub author_name: String,
    pub info_text: String,
    pub password_header: String,
    pub bgm_path: String,
    pub slots: [ReplayEntitySlot; 18],
    pub troop_active: [i32; 22],
    pub troop_max: [i32; 22],
    pub troop_reserve: [i32; 22],
    pub troop_cap: [i32; 22],
    pub prng_index: i32,
    pub prng_table_3001: [u8; 3001],
    pub stage_random_fighters: [i32; 10],
    pub stage_random_extra: i32,
    pub stage_seed: i32,
}

impl Default for ReplayInitialState {
    fn default() -> Self {
        let mut tbl = [0u8; 3001];
        tbl[1..].copy_from_slice(&crate::prng::RANDOM_TABLE);
        Self {
            difficulty: 1,
            stage_number: 0,
            unlock_chars: 0,
            unlock_fkeys: 0,
            game_mode: 0,
            bg_id: 0,
            data_crc: 0,
            version_code: 0,
            player_names: std::array::from_fn(|_| String::new()),
            author_name: String::new(),
            info_text: String::new(),
            password_header: String::new(),
            bgm_path: String::new(),
            slots: [ReplayEntitySlot::default(); 18],
            troop_active: [0; 22],
            troop_max: [0; 22],
            troop_reserve: [0; 22],
            troop_cap: [0; 22],
            prng_index: 0,
            prng_table_3001: tbl,
            stage_random_fighters: [0; 10],
            stage_random_extra: 0,
            stage_seed: 0,
        }
    }
}

/// Config backup/restore state embedded in trailing bytes `+0x630BB8..+0x630E18` (`0x0043DF00`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplayBackupState {
    pub difficulty: i32,
    pub player_names: [String; 8],
    pub profile_name: String,
    pub profile_info: String,
    pub profile_email: String,
    pub unlock_chars: i32,
    pub unlock_fkeys: i32,
}

impl ReplayBackupState {
    pub fn write_to_block(&self, block: &mut Vec<u8>) {
        if block.len() < AUTHENTIC_LFR_BLOCK_SIZE {
            block.resize(AUTHENTIC_LFR_BLOCK_SIZE, 0);
        }
        write_i32_le(block, 0, self.difficulty);
        write_i32_le(block, AUTHENTIC_LFR_UNLOCK1_OFFSET, self.unlock_chars);
        write_i32_le(block, AUTHENTIC_LFR_UNLOCK2_OFFSET, self.unlock_fkeys);
        for (i, name) in self.player_names.iter().enumerate() {
            write_cstr(block, 0x14C + i * 11, name, 11);
        }
        write_cstr(block, 0x630BC0, &self.profile_name, 100);
        write_cstr(block, 0x630C24, &self.profile_info, 400);
        write_cstr(block, 0x630DB4, &self.profile_email, 100);
    }

    pub fn restore_from_block(block: &[u8]) -> Result<Self, ReplayError> {
        if block.len() < AUTHENTIC_LFR_BLOCK_SIZE {
            return Err(ReplayError::InvalidBlockSize {
                expected: AUTHENTIC_LFR_BLOCK_SIZE,
                actual: block.len(),
            });
        }
        Ok(Self {
            difficulty: read_i32_le(block, 0),
            unlock_chars: read_i32_le(block, AUTHENTIC_LFR_UNLOCK1_OFFSET),
            unlock_fkeys: read_i32_le(block, AUTHENTIC_LFR_UNLOCK2_OFFSET),
            player_names: std::array::from_fn(|i| read_cstr(block, 0x14C + i * 11, 11)),
            profile_name: read_cstr(block, 0x630BC0, 100),
            profile_info: read_cstr(block, 0x630C24, 400),
            profile_email: read_cstr(block, 0x630DB4, 100),
        })
    }
}

/// Namespace facade grouping stateless `.lfr` codec operations.
pub struct ReplayCodec;

impl ReplayCodec {
    #[inline]
    pub fn cipher_encrypt(buf: &mut [u8]) {
        replay_cipher_encrypt(buf);
    }

    #[inline]
    pub fn cipher_decrypt(buf: &mut [u8]) {
        replay_cipher_decrypt(buf);
    }

    #[inline]
    pub fn compress(src: &[u8]) -> Result<Vec<u8>, ReplayError> {
        compress_replay_stream(src)
    }

    #[inline]
    pub fn decompress(src: &[u8]) -> Result<Vec<u8>, ReplayError> {
        decompress_replay_stream(src)
    }

    #[inline]
    pub fn encode_v2(raw_payload: &[u8]) -> Result<Vec<u8>, ReplayError> {
        encode_lfr_v2(raw_payload)
    }

    #[inline]
    pub fn decode_v2(file_bytes: &[u8]) -> Result<Vec<u8>, ReplayError> {
        decode_lfr_v2(file_bytes)
    }

    #[inline]
    pub fn pack_authentic_initial(state: &ReplayInitialState) -> Vec<u8> {
        pack_authentic_initial_state(state)
    }

    #[inline]
    pub fn unpack_authentic_initial(block: &[u8]) -> Result<ReplayInitialState, ReplayError> {
        unpack_authentic_initial_state(block)
    }
}

/// 1:1 parity with `replay_cipher_encrypt` (`0x0043DD60`).
pub fn replay_cipher_encrypt(buf: &mut [u8]) {
    let n = buf.len().min(REPLAY_CIPHER_KEY.len());
    for i in 0..n {
        buf[i] = buf[i].wrapping_add(REPLAY_CIPHER_KEY[i]).wrapping_sub(0x30);
    }
}

/// 1:1 parity with `replay_cipher_decrypt` (`0x0043E620`).
pub fn replay_cipher_decrypt(buf: &mut [u8]) {
    let n = buf.len().min(REPLAY_CIPHER_KEY.len());
    for i in 0..n {
        buf[i] = buf[i].wrapping_sub(REPLAY_CIPHER_KEY[i]).wrapping_add(0x30);
    }
}

/// Compresses a replay payload using RFC 1950 zlib (`flate2` pure-Rust `rust_backend`).
pub fn compress_replay_stream(src: &[u8]) -> Result<Vec<u8>, ReplayError> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(src)?;
    Ok(enc.finish()?)
}

/// Decompresses an RFC 1950 zlib replay stream (`flate2` pure-Rust `rust_backend`).
pub fn decompress_replay_stream(src: &[u8]) -> Result<Vec<u8>, ReplayError> {
    let mut dec = ZlibDecoder::new(src);
    let mut out = Vec::new();
    dec.read_to_end(&mut out)?;
    Ok(out)
}

/// Encodes a raw replay payload into the LF2 v2.0 `.lfr` wire format (`u32 LE len + cipher(zlib(payload))`).
pub fn encode_lfr_v2(raw_payload: &[u8]) -> Result<Vec<u8>, ReplayError> {
    let mut comp = compress_replay_stream(raw_payload)?;
    replay_cipher_encrypt(&mut comp);
    let mut out = Vec::with_capacity(4 + comp.len());
    out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
    out.extend_from_slice(&comp);
    Ok(out)
}

/// Decodes an LF2 v2.0 `.lfr` wire file back into its uncompressed payload.
pub fn decode_lfr_v2(file_bytes: &[u8]) -> Result<Vec<u8>, ReplayError> {
    if file_bytes.len() < 4 {
        return Err(ReplayError::TooShort);
    }
    let comp_sz = read_u32_le(file_bytes, 0) as usize;
    let available = file_bytes.len() - 4;
    if comp_sz == 0 || comp_sz > available {
        return Err(ReplayError::InvalidCompressedSize {
            declared: comp_sz,
            available,
        });
    }
    let mut comp = file_bytes[4..4 + comp_sz].to_vec();
    replay_cipher_decrypt(&mut comp);
    decompress_replay_stream(&comp)
}

/// Computes the 20-slot active object HP checksum used every 150 frames (`0x0041D65C`).
pub fn compute_active_hp_sum(exists: &[bool], hps: &[i32]) -> i32 {
    let n = exists.len().min(hps.len()).min(20);
    let mut sum = 0i32;
    for i in 0..n {
        if exists[i] {
            sum = sum.wrapping_add(hps[i]);
        }
    }
    sum
}

/// Packs initial state into the first `0x14B8` header bytes + trailing `0x630BB8..0x630E18` metadata.
fn pack_authentic_header_prefix(
    state: &ReplayInitialState,
) -> [u8; AUTHENTIC_LFR_HP_CHECKSUM_OFFSET] {
    let mut buf = [0u8; AUTHENTIC_LFR_HP_CHECKSUM_OFFSET];
    write_i32_le(&mut buf, 0, state.difficulty);
    write_i32_le(&mut buf, 4, state.stage_number);
    write_i32_le(&mut buf, 8, state.unlock_chars);
    write_i32_le(&mut buf, 12, state.unlock_fkeys);
    write_i32_le(&mut buf, 0x52 * 4, state.game_mode);

    for (slot, name) in state.player_names.iter().enumerate() {
        write_cstr(&mut buf, 0x14C + slot * 0x0B, name, 11);
    }
    write_i32_le(&mut buf, 0x69 * 4, state.bg_id);

    for (slot, s) in state.slots.iter().enumerate() {
        let base = 0x238 + slot * 4;
        write_i32_le(&mut buf, base, s.exists);
        write_i32_le(&mut buf, base - 0x90, s.team);
        write_i32_le(&mut buf, base - 0x48, s.char_id);
        write_i32_le(&mut buf, base + 0x48, s.blink_time);
        write_i32_le(&mut buf, base + 0x90, s.x);
        write_i32_le(&mut buf, base + 0xD8, s.y);
        write_i32_le(&mut buf, base + 0x120, s.z);
        write_i32_le(&mut buf, base + 0x168, s.mp);
        write_i32_le(&mut buf, base + 0x1B0, s.owner);
        write_i32_le(&mut buf, base + 0x1F8, s.max_hp);
        write_i32_le(&mut buf, base + 0x240, s.transformed_to_id);
        write_i32_le(&mut buf, base + 0x288, s.player_index);
        write_i32_le(&mut buf, base + 0x2D0, s.armor_multiplier);
    }

    write_cstr(&mut buf, 0x550, &state.bgm_path, 260);
    write_i32_le(&mut buf, 0x1D1 * 4, state.data_crc);
    write_i32_le(&mut buf, 0x1D2 * 4, state.version_code);

    for k in 0..22 {
        write_i32_le(&mut buf, (0x1D3 + k) * 4, state.troop_active[k]);
        write_i32_le(&mut buf, (0x1E9 + k) * 4, state.troop_max[k]);
        write_i32_le(&mut buf, (0x1FF + k) * 4, state.troop_reserve[k]);
        write_i32_le(&mut buf, (0x215 + k) * 4, state.troop_cap[k]);
    }

    write_i32_le(&mut buf, 0x231 * 4, state.prng_index);
    buf[0x8C8..0x8C8 + 3001].copy_from_slice(&state.prng_table_3001);

    for k in 0..10 {
        write_i32_le(&mut buf, (0x522 + k) * 4, state.stage_random_fighters[k]);
    }
    write_i32_le(&mut buf, 0x52C * 4, state.stage_random_extra);
    write_i32_le(&mut buf, 0x52D * 4, state.stage_seed);
    buf
}

fn pack_authentic_trailer(
    state: &ReplayInitialState,
) -> [u8; AUTHENTIC_LFR_BLOCK_SIZE - AUTHENTIC_LFR_UNLOCK1_OFFSET] {
    const TRAILER_LEN: usize = AUTHENTIC_LFR_BLOCK_SIZE - AUTHENTIC_LFR_UNLOCK1_OFFSET;
    let mut tail = [0u8; TRAILER_LEN];
    write_cstr(
        &mut tail,
        0x630BC0 - AUTHENTIC_LFR_UNLOCK1_OFFSET,
        &state.author_name,
        100,
    );
    write_cstr(
        &mut tail,
        0x630C24 - AUTHENTIC_LFR_UNLOCK1_OFFSET,
        &state.info_text,
        400,
    );
    write_cstr(
        &mut tail,
        0x630DB4 - AUTHENTIC_LFR_UNLOCK1_OFFSET,
        &state.password_header,
        100,
    );
    tail
}

/// Packs initial state into a full `0x630E18`-byte `AUTHENTIC_V2_RAW` replay block (`0x0043D2C0`).
pub fn pack_authentic_initial_state(state: &ReplayInitialState) -> Vec<u8> {
    let mut block = vec![0u8; AUTHENTIC_LFR_BLOCK_SIZE];
    let prefix = pack_authentic_header_prefix(state);
    block[..AUTHENTIC_LFR_HP_CHECKSUM_OFFSET].copy_from_slice(&prefix);
    let tail = pack_authentic_trailer(state);
    block[AUTHENTIC_LFR_UNLOCK1_OFFSET..].copy_from_slice(&tail);
    block
}

/// Unpacks an `AUTHENTIC_V2_RAW` prefix (at least `0x14B8` bytes, or full `0x630E18` block including trailer).
pub fn unpack_authentic_initial_state(block: &[u8]) -> Result<ReplayInitialState, ReplayError> {
    if block.len() < AUTHENTIC_LFR_HP_CHECKSUM_OFFSET {
        return Err(ReplayError::TooShort);
    }
    let mut st = ReplayInitialState {
        difficulty: read_i32_le(block, 0),
        stage_number: read_i32_le(block, 4),
        unlock_chars: read_i32_le(block, 8),
        unlock_fkeys: read_i32_le(block, 12),
        game_mode: read_i32_le(block, 0x52 * 4),
        bg_id: read_i32_le(block, 0x69 * 4),
        data_crc: read_i32_le(block, 0x1D1 * 4),
        version_code: read_i32_le(block, 0x1D2 * 4),
        player_names: std::array::from_fn(|slot| read_cstr(block, 0x14C + slot * 0x0B, 11)),
        bgm_path: read_cstr(block, 0x550, 260),
        prng_index: read_i32_le(block, 0x231 * 4),
        stage_random_extra: read_i32_le(block, 0x52C * 4),
        stage_seed: read_i32_le(block, 0x52D * 4),
        ..Default::default()
    };

    for slot in 0..18 {
        let base = 0x238 + slot * 4;
        st.slots[slot] = ReplayEntitySlot {
            exists: read_i32_le(block, base),
            team: read_i32_le(block, base - 0x90),
            char_id: read_i32_le(block, base - 0x48),
            blink_time: read_i32_le(block, base + 0x48),
            x: read_i32_le(block, base + 0x90),
            y: read_i32_le(block, base + 0xD8),
            z: read_i32_le(block, base + 0x120),
            mp: read_i32_le(block, base + 0x168),
            owner: read_i32_le(block, base + 0x1B0),
            max_hp: read_i32_le(block, base + 0x1F8),
            transformed_to_id: read_i32_le(block, base + 0x240),
            player_index: read_i32_le(block, base + 0x288),
            armor_multiplier: read_i32_le(block, base + 0x2D0),
        };
    }

    for k in 0..22 {
        st.troop_active[k] = read_i32_le(block, (0x1D3 + k) * 4);
        st.troop_max[k] = read_i32_le(block, (0x1E9 + k) * 4);
        st.troop_reserve[k] = read_i32_le(block, (0x1FF + k) * 4);
        st.troop_cap[k] = read_i32_le(block, (0x215 + k) * 4);
    }

    st.prng_table_3001
        .copy_from_slice(&block[0x8C8..0x8C8 + 3001]);

    for k in 0..10 {
        st.stage_random_fighters[k] = read_i32_le(block, (0x522 + k) * 4);
    }

    if block.len() >= AUTHENTIC_LFR_BLOCK_SIZE {
        st.author_name = read_cstr(block, 0x630BC0, 100);
        st.info_text = read_cstr(block, 0x630C24, 400);
        st.password_header = read_cstr(block, 0x630DB4, 100);
    }

    Ok(st)
}

/// Low-memory streaming `.lfr` recorder: stores only recorded frames in RAM instead of
/// pre-allocating a fixed 6.49 MiB buffer, and streams directly into `ZlibEncoder` on finish.
#[derive(Clone, Debug)]
pub struct ReplayRecorder {
    recording: bool,
    format: ReplayFormat,
    header: ReplayHeader,
    initial_state: ReplayInitialState,
    frames_9: Vec<ReplayFrame9>,
    frames_10: Vec<ReplayFrame10>,
    hp_checksums: Vec<i32>,
}

impl Default for ReplayRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayRecorder {
    pub fn new() -> Self {
        Self {
            recording: false,
            format: ReplayFormat::Unknown,
            header: ReplayHeader::default(),
            initial_state: ReplayInitialState::default(),
            frames_9: Vec::new(),
            frames_10: Vec::new(),
            hp_checksums: Vec::new(),
        }
    }

    /// Starts recording a compact `V2Compressed` or `LegacyRaw` replay.
    pub fn start_compact(&mut self, mut header: ReplayHeader, compress: bool) {
        header.magic = LF2_REPLAY_MAGIC;
        header.total_frames = 0;
        self.header = header;
        self.format = if compress {
            ReplayFormat::V2Compressed
        } else {
            ReplayFormat::LegacyRaw
        };
        self.frames_9.clear();
        self.frames_10.clear();
        self.hp_checksums.clear();
        self.recording = true;
    }

    /// Starts recording an authentic LF2 v2.0 `0x630E18` replay without pre-allocating 6.49 MiB.
    pub fn start_authentic(&mut self, state: ReplayInitialState) {
        self.initial_state = state;
        self.format = ReplayFormat::AuthenticV2Raw;
        self.frames_9.clear();
        self.frames_10.clear();
        self.hp_checksums.clear();
        self.recording = true;
    }

    pub fn record_frame_9(&mut self, inputs: [u8; 8], control_flags: u8) -> bool {
        if !self.recording {
            return false;
        }
        if self.format == ReplayFormat::AuthenticV2Raw {
            return self.record_frame_10(
                ReplayFrame10 {
                    inputs,
                    func_flags: control_flags,
                    unlock_flags: 0,
                },
                0,
            );
        }
        self.frames_9.push(ReplayFrame9 {
            inputs,
            control_flags,
        });
        true
    }

    /// Records a 10-byte frame and captures the 150-frame active-HP checksum (`0x0043DB40`).
    pub fn record_frame_10(&mut self, rec: ReplayFrame10, active_hp_sum: i32) -> bool {
        if !self.recording {
            return false;
        }
        if self.format != ReplayFormat::AuthenticV2Raw {
            self.frames_9.push(ReplayFrame9 {
                inputs: rec.inputs,
                control_flags: rec.func_flags,
            });
            return true;
        }
        let idx = self.frames_10.len();
        if idx >= AUTHENTIC_LFR_MAX_FRAMES {
            self.recording = false;
            return false;
        }
        if idx.is_multiple_of(AUTHENTIC_LFR_HP_INTERVAL) {
            let entry = idx / AUTHENTIC_LFR_HP_INTERVAL;
            if entry < AUTHENTIC_LFR_HP_ENTRIES {
                if self.hp_checksums.len() <= entry {
                    self.hp_checksums.resize(entry + 1, 0);
                }
                self.hp_checksums[entry] = active_hp_sum;
            }
        }
        self.frames_10.push(rec);
        true
    }

    pub fn cancel(&mut self) {
        self.recording = false;
        self.frames_9.clear();
        self.frames_10.clear();
        self.hp_checksums.clear();
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    pub fn format(&self) -> ReplayFormat {
        self.format
    }

    pub fn recorded_frames(&self) -> usize {
        if self.format == ReplayFormat::AuthenticV2Raw {
            self.frames_10.len()
        } else {
            self.frames_9.len()
        }
    }

    /// Finalizes the recording and returns the encoded `.lfr` bytes by streaming directly into zlib.
    pub fn finish_to_bytes(&mut self) -> Result<Vec<u8>, ReplayError> {
        if !self.recording {
            return Err(ReplayError::InvalidFormat);
        }
        self.recording = false;

        match self.format {
            ReplayFormat::AuthenticV2Raw => {
                let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
                let prefix = pack_authentic_header_prefix(&self.initial_state);
                enc.write_all(&prefix)?;

                // Write 150-frame HP checksum table (+0x14B8..+0x2B38)
                for i in 0..AUTHENTIC_LFR_HP_ENTRIES {
                    let v = self.hp_checksums.get(i).copied().unwrap_or(0);
                    enc.write_all(&v.to_le_bytes())?;
                }

                // Write recorded 10-byte frames
                for f in &self.frames_10 {
                    enc.write_all(&f.to_bytes())?;
                }

                // Stream zero padding up to +0x630BB8 without allocating a 6.49 MiB buffer
                let written = AUTHENTIC_LFR_FRAMES_OFFSET + self.frames_10.len() * 10;
                let mut remaining = AUTHENTIC_LFR_UNLOCK1_OFFSET.saturating_sub(written);
                let zeros = [0u8; 4096];
                while remaining > 0 {
                    let chunk = remaining.min(zeros.len());
                    enc.write_all(&zeros[..chunk])?;
                    remaining -= chunk;
                }

                // Write trailing backup strings (+0x630BB8..+0x630E18)
                let tail = pack_authentic_trailer(&self.initial_state);
                enc.write_all(&tail)?;

                let mut comp = enc.finish()?;
                replay_cipher_encrypt(&mut comp);
                let mut out = Vec::with_capacity(4 + comp.len());
                out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
                out.extend_from_slice(&comp);
                Ok(out)
            }
            ReplayFormat::V2Compressed => {
                self.header.total_frames = self.frames_9.len() as u32;
                let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
                enc.write_all(&self.header.to_le_bytes())?;
                for f in &self.frames_9 {
                    enc.write_all(&f.to_bytes())?;
                }
                let mut comp = enc.finish()?;
                replay_cipher_encrypt(&mut comp);
                let mut out = Vec::with_capacity(4 + comp.len());
                out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
                out.extend_from_slice(&comp);
                Ok(out)
            }
            ReplayFormat::LegacyRaw => {
                self.header.total_frames = self.frames_9.len() as u32;
                let mut out = Vec::with_capacity(
                    ReplayHeader::PACKED_SIZE + self.frames_9.len() * ReplayFrame9::PACKED_SIZE,
                );
                out.extend_from_slice(&self.header.to_le_bytes());
                for f in &self.frames_9 {
                    out.extend_from_slice(&f.to_bytes());
                }
                Ok(out)
            }
            ReplayFormat::Unknown => Err(ReplayError::InvalidFormat),
        }
    }
}

/// Low-memory streaming `.lfr` player: inflates `AUTHENTIC_V2_RAW` 10-byte frames on demand
/// using ~16 KiB of header/checksum state instead of holding a 6.49 MiB decompressed array.
pub struct ReplayPlayer {
    loaded: bool,
    format: ReplayFormat,
    header: ReplayHeader,
    initial_state: Option<ReplayInitialState>,
    hp_checksums: Vec<i32>,
    frames_9: Vec<ReplayFrame9>,
    authentic_stream: Option<ZlibDecoder<Cursor<Vec<u8>>>>,
    current_frame: usize,
}

impl Default for ReplayPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayPlayer {
    pub fn new() -> Self {
        Self {
            loaded: false,
            format: ReplayFormat::Unknown,
            header: ReplayHeader::default(),
            initial_state: None,
            hp_checksums: Vec::new(),
            frames_9: Vec::new(),
            authentic_stream: None,
            current_frame: 0,
        }
    }

    /// Opens any LF2 replay (`LegacyRaw`, `V2Compressed`, or streaming `AuthenticV2Raw`) from bytes.
    pub fn open_bytes(&mut self, file_bytes: &[u8]) -> Result<(), ReplayError> {
        self.close();
        if file_bytes.len() < 4 {
            return Err(ReplayError::TooShort);
        }
        let magic_or_size = read_u32_le(file_bytes, 0);

        if magic_or_size == LF2_REPLAY_MAGIC {
            let hdr = ReplayHeader::from_le_bytes(file_bytes)?;
            let expected = ReplayHeader::PACKED_SIZE + (hdr.total_frames as usize) * 9;
            if file_bytes.len() < expected {
                return Err(ReplayError::TooShort);
            }
            let mut frames = Vec::with_capacity(hdr.total_frames as usize);
            for i in 0..hdr.total_frames as usize {
                let off = ReplayHeader::PACKED_SIZE + i * 9;
                frames.push(ReplayFrame9::from_bytes(&file_bytes[off..off + 9]));
            }
            self.header = hdr;
            self.frames_9 = frames;
            self.format = ReplayFormat::LegacyRaw;
            self.loaded = true;
            return Ok(());
        }

        let comp_sz = magic_or_size as usize;
        let available = file_bytes.len() - 4;
        if comp_sz == 0 || comp_sz > available {
            return Err(ReplayError::InvalidCompressedSize {
                declared: comp_sz,
                available,
            });
        }
        let mut comp = file_bytes[4..4 + comp_sz].to_vec();
        replay_cipher_decrypt(&mut comp);

        // Peek the first 4 bytes via streaming ZlibDecoder to detect V2Compressed vs AuthenticV2Raw
        let mut dec = ZlibDecoder::new(Cursor::new(comp));
        let mut first4 = [0u8; 4];
        dec.read_exact(&mut first4)?;
        let first_magic = u32::from_le_bytes(first4);

        if first_magic == LF2_REPLAY_MAGIC {
            let mut rest = Vec::new();
            dec.read_to_end(&mut rest)?;
            let mut uncomp = Vec::with_capacity(4 + rest.len());
            uncomp.extend_from_slice(&first4);
            uncomp.extend_from_slice(&rest);
            let hdr = ReplayHeader::from_le_bytes(&uncomp)?;
            let mut frames = Vec::with_capacity(hdr.total_frames as usize);
            let avail_frames = (uncomp.len().saturating_sub(ReplayHeader::PACKED_SIZE)) / 9;
            let count = (hdr.total_frames as usize).min(avail_frames);
            for i in 0..count {
                let off = ReplayHeader::PACKED_SIZE + i * 9;
                frames.push(ReplayFrame9::from_bytes(&uncomp[off..off + 9]));
            }
            self.header = hdr;
            self.frames_9 = frames;
            self.format = ReplayFormat::V2Compressed;
            self.loaded = true;
            return Ok(());
        }

        // Streaming AuthenticV2Raw: read only the 0x2B38-byte header + HP checksum table now!
        let mut prefix = vec![0u8; AUTHENTIC_LFR_FRAMES_OFFSET];
        prefix[0..4].copy_from_slice(&first4);
        dec.read_exact(&mut prefix[4..])?;

        let init = unpack_authentic_initial_state(&prefix)?;
        let mut checksums = Vec::with_capacity(AUTHENTIC_LFR_HP_ENTRIES);
        for i in 0..AUTHENTIC_LFR_HP_ENTRIES {
            let off = AUTHENTIC_LFR_HP_CHECKSUM_OFFSET + i * 4;
            checksums.push(read_i32_le(&prefix, off));
        }

        self.header = ReplayHeader {
            magic: LF2_REPLAY_MAGIC,
            difficulty: init.difficulty as u8,
            game_mode: init.game_mode as u8,
            stage_number: init.stage_number as u8,
            prng_seed: init.prng_index as u32,
            ..Default::default()
        };
        self.initial_state = Some(init);
        self.hp_checksums = checksums;
        self.authentic_stream = Some(dec);
        self.format = ReplayFormat::AuthenticV2Raw;
        self.loaded = true;
        Ok(())
    }

    /// Reads the next 10-byte frame record and validates the 150-frame active-HP checksum (`0x0043DC50`).
    /// Returns `Some((frame, checksum_ok))` or `None` at EOF.
    pub fn read_frame_10(&mut self, current_hp_sum: i32) -> Option<(ReplayFrame10, bool)> {
        if !self.loaded {
            return None;
        }
        if self.format == ReplayFormat::AuthenticV2Raw {
            if self.current_frame >= AUTHENTIC_LFR_MAX_FRAMES {
                return None;
            }
            let stream = self.authentic_stream.as_mut()?;
            let mut raw = [0u8; 10];
            if stream.read_exact(&mut raw).is_err() {
                return None;
            }
            let checksum_ok = if self.current_frame.is_multiple_of(AUTHENTIC_LFR_HP_INTERVAL) {
                let entry = self.current_frame / AUTHENTIC_LFR_HP_INTERVAL;
                self.hp_checksums
                    .get(entry)
                    .map(|&expected| expected == current_hp_sum)
                    .unwrap_or(true)
            } else {
                true
            };
            self.current_frame += 1;
            return Some((ReplayFrame10::from_bytes(&raw), checksum_ok));
        }

        if self.current_frame >= self.frames_9.len() {
            return None;
        }
        let f = self.frames_9[self.current_frame];
        self.current_frame += 1;
        Some((
            ReplayFrame10 {
                inputs: f.inputs,
                func_flags: f.control_flags,
                unlock_flags: 0,
            },
            true,
        ))
    }

    /// Reads the next frame in 9-byte legacy form.
    pub fn read_frame_9(&mut self) -> Option<ReplayFrame9> {
        let (f10, _) = self.read_frame_10(0)?;
        Some(ReplayFrame9 {
            inputs: f10.inputs,
            control_flags: f10.func_flags,
        })
    }

    pub fn close(&mut self) {
        self.loaded = false;
        self.format = ReplayFormat::Unknown;
        self.header = ReplayHeader::default();
        self.initial_state = None;
        self.hp_checksums.clear();
        self.frames_9.clear();
        self.authentic_stream = None;
        self.current_frame = 0;
    }

    pub fn is_open(&self) -> bool {
        self.loaded
    }

    pub fn format(&self) -> ReplayFormat {
        self.format
    }

    pub fn header(&self) -> &ReplayHeader {
        &self.header
    }

    pub fn initial_state(&self) -> Option<&ReplayInitialState> {
        self.initial_state.as_ref()
    }

    pub fn hp_checksum(&self, frame_idx: usize) -> Option<i32> {
        if frame_idx.is_multiple_of(AUTHENTIC_LFR_HP_INTERVAL) {
            self.hp_checksums
                .get(frame_idx / AUTHENTIC_LFR_HP_INTERVAL)
                .copied()
        } else {
            None
        }
    }

    pub fn current_frame(&self) -> usize {
        self.current_frame
    }

    pub fn total_frames(&self) -> usize {
        if self.format == ReplayFormat::AuthenticV2Raw {
            AUTHENTIC_LFR_MAX_FRAMES
        } else {
            self.frames_9.len()
        }
    }

    pub fn is_finished(&self) -> bool {
        self.current_frame >= self.total_frames()
    }
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_i32_le(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn write_i32_le(buf: &mut [u8], off: usize, val: i32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_cstr(buf: &mut [u8], off: usize, s: &str, max_bytes: usize) {
    for b in &mut buf[off..off + max_bytes] {
        *b = 0;
    }
    let bytes = s.as_bytes();
    let n = bytes.len().min(max_bytes.saturating_sub(1));
    buf[off..off + n].copy_from_slice(&bytes[..n]);
}

fn read_cstr(buf: &[u8], off: usize, max_bytes: usize) -> String {
    let slice = &buf[off..off + max_bytes];
    let len = slice.iter().position(|&b| b == 0).unwrap_or(max_bytes);
    String::from_utf8_lossy(&slice[..len]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prng::Lf2Prng;

    #[test]
    fn replay_cipher_key_length_and_roundtrip() {
        assert_eq!(REPLAY_CIPHER_KEY.len(), 1345);
        let original: Vec<u8> = (0..2048).map(|i| (i * 37) as u8).collect();
        let mut buf = original.clone();
        replay_cipher_encrypt(&mut buf);
        assert_ne!(buf, original);
        // Bytes past 1345 are untouched
        assert_eq!(&buf[1345..], &original[1345..]);
        replay_cipher_decrypt(&mut buf);
        assert_eq!(buf, original);
    }

    #[test]
    fn streaming_authentic_v2_recorder_and_player_roundtrip() {
        let mut rng = Lf2Prng::new();
        rng.reseed(2026);
        let _ = rng.next(0, 100);
        let (prng_idx, prng_tbl) = rng.dump_lfr_state();

        let mut init = ReplayInitialState {
            difficulty: 2,
            stage_number: 10,
            game_mode: 1,
            bg_id: 4,
            data_crc: 123_456,
            author_name: "Antigravity".into(),
            info_text: "Pure Rust streaming LFR test".into(),
            bgm_path: "bgm/stage1.wma".into(),
            prng_index: prng_idx,
            prng_table_3001: prng_tbl,
            ..Default::default()
        };
        init.player_names[0] = "DavisP1".into();
        init.slots[0] = ReplayEntitySlot {
            exists: 1,
            team: 1,
            char_id: 11,
            blink_time: 75,
            x: 320,
            y: 0,
            z: 400,
            mp: 500,
            owner: 0,
            max_hp: 500,
            transformed_to_id: -1,
            player_index: 1,
            armor_multiplier: 100,
        };

        let mut rec = ReplayRecorder::new();
        rec.start_authentic(init.clone());
        for f in 0..305usize {
            let hp_sum = if f == 0 {
                1000
            } else if f == 150 {
                850
            } else {
                600
            };
            assert!(rec.record_frame_10(
                ReplayFrame10 {
                    inputs: [(f % 251) as u8, 1, 2, 3, 4, 5, 6, 7],
                    func_flags: if f == 10 { ReplayFuncBits::F6 } else { 0 },
                    unlock_flags: ReplayUnlockBits::LF2NET,
                },
                hp_sum,
            ));
        }
        let encoded = rec
            .finish_to_bytes()
            .expect("encode streaming authentic lfr");

        // Full decode must yield exact 0x630E18 bytes and exact metadata
        let full_raw = decode_lfr_v2(&encoded).expect("decode full lfr");
        assert_eq!(full_raw.len(), AUTHENTIC_LFR_BLOCK_SIZE);
        let unpacked = unpack_authentic_initial_state(&full_raw).expect("unpack full");
        assert_eq!(unpacked.author_name, "Antigravity");
        assert_eq!(unpacked.info_text, "Pure Rust streaming LFR test");
        assert_eq!(unpacked.slots[0], init.slots[0]);
        assert_eq!(unpacked.prng_table_3001, prng_tbl);

        // Streaming playback verifies frames & 150-frame HP checksums without 6.49 MiB buffer
        let mut player = ReplayPlayer::new();
        player.open_bytes(&encoded).expect("open streaming player");
        assert_eq!(player.format(), ReplayFormat::AuthenticV2Raw);
        assert_eq!(player.initial_state().unwrap().slots[0].char_id, 11);

        for f in 0..305usize {
            let hp_sum = if f == 0 {
                1000
            } else if f == 150 {
                850
            } else if f == 300 {
                599 // intentional mismatch on frame 300!
            } else {
                0
            };
            let (fr, ok) = player.read_frame_10(hp_sum).expect("frame present");
            assert_eq!(fr.inputs[0], (f % 251) as u8);
            assert_eq!(fr.unlock_flags, ReplayUnlockBits::LF2NET);
            if f == 300 {
                assert!(!ok, "checksum mismatch at frame 300 must be flagged");
            } else {
                assert!(ok, "checksum at frame {f} should match");
            }
        }
    }

    #[test]
    fn compact_v2_and_legacy_raw_roundtrip() {
        for compress in [false, true] {
            let mut rec = ReplayRecorder::new();
            let mut hdr = ReplayHeader {
                prng_seed: 77,
                game_mode: 0,
                ..Default::default()
            };
            hdr.slots[0] = ReplaySlot {
                character_id: 11,
                team: 1,
                is_cpu: 0,
            };
            rec.start_compact(hdr, compress);
            rec.record_frame_9([1, 2, 3, 4, 5, 6, 7, 8], ReplayFuncBits::F8);
            rec.record_frame_9([8, 7, 6, 5, 4, 3, 2, 1], 0);
            let bytes = rec.finish_to_bytes().unwrap();

            let mut player = ReplayPlayer::new();
            player.open_bytes(&bytes).unwrap();
            assert_eq!(
                player.format(),
                if compress {
                    ReplayFormat::V2Compressed
                } else {
                    ReplayFormat::LegacyRaw
                }
            );
            assert_eq!(player.total_frames(), 2);
            let f0 = player.read_frame_9().unwrap();
            assert_eq!(f0.inputs, [1, 2, 3, 4, 5, 6, 7, 8]);
            assert_eq!(f0.control_flags, ReplayFuncBits::F8);
            let f1 = player.read_frame_9().unwrap();
            assert_eq!(f1.inputs, [8, 7, 6, 5, 4, 3, 2, 1]);
            assert!(player.is_finished());
        }
    }

    #[test]
    fn active_hp_sum_only_counts_first_20_existing_slots() {
        let mut exists = [false; 25];
        let mut hps = [500i32; 25];
        exists[0] = true;
        exists[19] = true;
        exists[20] = true; // excluded!
        hps[19] = 350;
        assert_eq!(compute_active_hp_sum(&exists, &hps), 850);
    }
}
