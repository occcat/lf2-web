//! Four-layer streaming security sandbox & pure-Rust decoding pipeline:
//! 1. Strict lowercase POSIX VFS path sanitizer (`sanitize_vfs_path`).
//! 2. Pre-decompression SHA-256 verification (`verify_sha256`).
//! 3. Anti-zip-bomb `Read::take(raw_bytes_cap + 1)` decompression (`ruzstd` / `flate2`)
//!    + lossless 1st-order Delta-PCM WAV reconstruction.
//! 4. Untrusted remote Lua script validation via capability-less `lf2-lua::LuaSandbox`.

use std::io::{Cursor, Read};

use flate2::read::ZlibDecoder;
use lf2_lua::{HookArgs, HookKind, LuaSandbox, SandboxConfig, SimWorldBridge};
use ruzstd::decoding::StreamingDecoder;
use sha2::{Digest, Sha256};

use crate::error::StreamError;
use crate::manifest::{AssetCodec, PackEntry};

/// Standard RFC 8878 Zstd frame magic bytes (`0xFD2FB528` LE).
pub const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// Normalizes an LF2 VFS path (`\` -> `/`, ASCII lowercase) and rejects:
/// - empty paths
/// - NUL (`\0`) or ASCII control characters (`< 0x20`)
/// - absolute POSIX paths (`/etc/passwd`)
/// - Windows drive letters or colons (`C:\...`, `foo:bar`)
/// - `.` and `..` path traversal segments
pub fn sanitize_vfs_path(raw: &str) -> Result<String, StreamError> {
    if raw.is_empty() {
        return Err(StreamError::InvalidPath("empty path".into()));
    }
    if raw.bytes().any(|b| b == 0 || b < 0x20) {
        return Err(StreamError::InvalidPath(format!(
            "control or NUL byte in path {raw:?}"
        )));
    }
    let replaced = raw.replace('\\', "/");
    if replaced.starts_with('/') {
        return Err(StreamError::InvalidPath(format!(
            "absolute path rejected: {raw:?}"
        )));
    }
    if replaced.len() >= 2 && replaced.as_bytes()[1] == b':' {
        return Err(StreamError::InvalidPath(format!(
            "Windows drive prefix rejected: {raw:?}"
        )));
    }
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return Err(StreamError::InvalidPath(format!(
                "path traversal segment {seg:?} in {raw:?}"
            )));
        }
        if seg.contains(':') {
            return Err(StreamError::InvalidPath(format!(
                "colon rejected in segment {seg:?}"
            )));
        }
        parts.push(seg.to_ascii_lowercase());
    }
    if parts.is_empty() {
        return Err(StreamError::InvalidPath(format!(
            "empty normalized path from {raw:?}"
        )));
    }
    Ok(parts.join("/"))
}

/// Computes lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// Verifies that `bytes` matches `expected_hex` (case-insensitive) BEFORE decompression.
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), StreamError> {
    let actual = sha256_hex(bytes);
    if actual != expected_hex.to_ascii_lowercase() {
        return Err(StreamError::Sha256Mismatch {
            expected: expected_hex.to_owned(),
            actual,
        });
    }
    Ok(())
}

/// Pure-Rust `ruzstd` streaming decompression guarded by `Read::take(raw_bytes_cap + 1)`.
///
/// Immediately aborts at `raw_bytes_cap + 1` bytes so a tiny malicious Zstd zip
/// bomb cannot exhaust host RAM or Wasm linear memory.
pub fn decompress_zstd_capped(
    compressed: &[u8],
    raw_bytes_cap: usize,
) -> Result<Vec<u8>, StreamError> {
    let dec = StreamingDecoder::new(Cursor::new(compressed))
        .map_err(|e| StreamError::Codec(format!("ruzstd init failed: {e}")))?;
    let mut limited = dec.take(raw_bytes_cap.saturating_add(1) as u64);
    let mut out = Vec::with_capacity(raw_bytes_cap.min(256 * 1024));
    limited
        .read_to_end(&mut out)
        .map_err(|e| StreamError::Codec(format!("ruzstd decode failed: {e}")))?;
    if out.len() > raw_bytes_cap {
        return Err(StreamError::DecompressCapExceeded {
            cap: raw_bytes_cap,
            read_bytes: out.len(),
        });
    }
    Ok(out)
}

/// Pure-Rust `flate2` (`rust_backend`) Zlib decompression guarded by `Read::take(raw_bytes_cap + 1)`.
pub fn decompress_zlib_capped(
    compressed: &[u8],
    raw_bytes_cap: usize,
) -> Result<Vec<u8>, StreamError> {
    let dec = ZlibDecoder::new(Cursor::new(compressed));
    let mut limited = dec.take(raw_bytes_cap.saturating_add(1) as u64);
    let mut out = Vec::with_capacity(raw_bytes_cap.min(256 * 1024));
    limited
        .read_to_end(&mut out)
        .map_err(|e| StreamError::Codec(format!("zlib decode failed: {e}")))?;
    if out.len() > raw_bytes_cap {
        return Err(StreamError::DecompressCapExceeded {
            cap: raw_bytes_cap,
            read_bytes: out.len(),
        });
    }
    Ok(out)
}

/// Lossless 1st-order Delta-PCM forward transform for WAV containers.
///
/// Preserves RIFF/WAVE and `fmt ` headers verbatim and applies 1st-order
/// wrapping sample differencing to the `data` chunk (8-bit or 16-bit PCM) so
/// Zstd achieves tighter lossless audio compression.
pub fn encode_wav_delta_pcm(wav: &[u8]) -> Vec<u8> {
    let mut buf = wav.to_vec();
    transform_wav_pcm(&mut buf, true);
    buf
}

/// Lossless 1st-order Delta-PCM inverse transform reconstructing exact original WAV bytes.
pub fn decode_wav_delta_pcm(mut buf: Vec<u8>) -> Vec<u8> {
    transform_wav_pcm(&mut buf, false);
    buf
}

fn transform_wav_pcm(buf: &mut [u8], encode: bool) {
    if buf.len() < 44 || &buf[0..4] != b"RIFF" || &buf[8..12] != b"WAVE" {
        return;
    }
    let mut off = 12usize;
    let mut bits = 16u16;
    while off + 8 <= buf.len() {
        let id = [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]];
        let size =
            u32::from_le_bytes([buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]]) as usize;
        off += 8;
        let end = off.saturating_add(size).min(buf.len());
        if &id == b"fmt " && end - off >= 16 {
            bits = u16::from_le_bytes([buf[off + 14], buf[off + 15]]);
        } else if &id == b"data" {
            if bits == 16 {
                let mut prev = 0i16;
                let mut p = off;
                while p + 1 < end {
                    let v = i16::from_le_bytes([buf[p], buf[p + 1]]);
                    let out = if encode {
                        let d = v.wrapping_sub(prev);
                        prev = v;
                        d
                    } else {
                        let cur = prev.wrapping_add(v);
                        prev = cur;
                        cur
                    };
                    let b = out.to_le_bytes();
                    buf[p] = b[0];
                    buf[p + 1] = b[1];
                    p += 2;
                }
            } else if bits == 8 {
                let mut prev = 0u8;
                for byte in &mut buf[off..end] {
                    let v = *byte;
                    if encode {
                        *byte = v.wrapping_sub(prev);
                        prev = v;
                    } else {
                        let cur = prev.wrapping_add(v);
                        *byte = cur;
                        prev = cur;
                    }
                }
            }
            break;
        }
        off = end.saturating_add(size & 1);
    }
}

/// Validates an untrusted remote Lua script inside a fresh capability-less
/// `lf2-lua::LuaSandbox` (empty-proxy frozen `_ENV`/`lf2`, 10k hook fuel,
/// 512 KiB GC memory cap), and dry-runs any registered `on_tick` hook against
/// a harmless dummy bridge to catch runtime fuel/memory/sandbox attacks before mount.
pub fn validate_untrusted_lua(
    logical_path: &str,
    lua_source: &str,
) -> Result<Vec<String>, StreamError> {
    let mut sb = LuaSandbox::new(SandboxConfig::default());
    let registered = sb
        .load_script(logical_path, lua_source)
        .map_err(|e| StreamError::LuaSandboxViolation(e.to_string()))?;

    // Smoke-test registered entity `on_tick` hooks under strict 10k fuel / 512 KiB guard.
    let entity_ids: Vec<String> = sb
        .registry()
        .entities()
        .filter(|e| e.has_hook(HookKind::OnTick))
        .map(|e| e.id.clone())
        .collect();

    if !entity_ids.is_empty() {
        let mut dummy = ValidationDummyBridge::default();
        for eid in entity_ids {
            dummy.entity.entity_id = eid.clone();
            sb.call_entity_hook(&eid, HookKind::OnTick, 0, HookArgs::Tick, &mut dummy)
                .map_err(|e| StreamError::LuaSandboxViolation(e.to_string()))?;
        }
    }

    Ok(registered)
}

/// Decodes and verifies a single [`PackEntry`] through all four security guards:
/// 1. Path sanitization
/// 2. Pre-decompression SHA-256 verification
/// 3. Byte-capped pure-Rust decompression (+ Delta-PCM WAV reconstruction)
/// 4. Untrusted Lua sandbox validation (when `entry.codec == AssetCodec::Lua`)
pub fn verify_and_decode_blob(
    entry: &PackEntry,
    wire_bytes: &[u8],
) -> Result<(String, Vec<u8>), StreamError> {
    let norm_path = sanitize_vfs_path(&entry.logical_path)?;
    verify_sha256(wire_bytes, &entry.sha256)?;

    let decoded = match entry.codec {
        AssetCodec::Raw => {
            if wire_bytes.len() > entry.raw_bytes_cap {
                return Err(StreamError::DecompressCapExceeded {
                    cap: entry.raw_bytes_cap,
                    read_bytes: wire_bytes.len(),
                });
            }
            wire_bytes.to_vec()
        }
        AssetCodec::Zstd | AssetCodec::ZstdBmp | AssetCodec::PlainZstdDat => {
            decompress_zstd_capped(wire_bytes, entry.raw_bytes_cap)?
        }
        AssetCodec::DpcmZstdWav => {
            let delta_wav = decompress_zstd_capped(wire_bytes, entry.raw_bytes_cap)?;
            decode_wav_delta_pcm(delta_wav)
        }
        AssetCodec::Zlib => decompress_zlib_capped(wire_bytes, entry.raw_bytes_cap)?,
        AssetCodec::Lua => {
            let raw = if wire_bytes.len() >= 4 && wire_bytes[..4] == ZSTD_MAGIC {
                decompress_zstd_capped(wire_bytes, entry.raw_bytes_cap)?
            } else {
                if wire_bytes.len() > entry.raw_bytes_cap {
                    return Err(StreamError::DecompressCapExceeded {
                        cap: entry.raw_bytes_cap,
                        read_bytes: wire_bytes.len(),
                    });
                }
                wire_bytes.to_vec()
            };
            let src = std::str::from_utf8(&raw)
                .map_err(|e| StreamError::Codec(format!("Lua script is not valid UTF-8: {e}")))?;
            let _ = validate_untrusted_lua(&norm_path, src)?;
            raw
        }
    };

    Ok((norm_path, decoded))
}

/// Pure-Rust Zstd compression helper (uses `ruzstd::encoding::compress_to_vec`, zero C deps).
pub fn compress_zstd_pure(raw: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(
        Cursor::new(raw),
        ruzstd::encoding::CompressionLevel::Fastest,
    )
}

/// Minimal harmless [`SimWorldBridge`] used during untrusted Lua hook dry-run validation.
#[derive(Default)]
struct ValidationDummyBridge {
    entity: lf2_lua::EntitySnapshot,
    stage_vars: lf2_lua::StageVars,
}

impl SimWorldBridge for ValidationDummyBridge {
    fn tick(&self) -> u32 {
        1
    }
    fn stage_id(&self) -> &str {
        "validate"
    }
    fn stage_phase(&self) -> u32 {
        0
    }
    fn deterministic_rng(&mut self, _tag: u32, range: u32) -> u32 {
        if range <= 1 {
            0
        } else {
            1 % range
        }
    }
    fn entity_get(&self, slot: u16) -> Option<lf2_lua::EntitySnapshot> {
        if slot == 0 {
            Some(self.entity.clone())
        } else {
            None
        }
    }
    fn entity_set_pos(&mut self, slot: u16, x: f64, y: f64, z: f64) {
        if slot == 0 {
            self.entity.x = x;
            self.entity.y = y;
            self.entity.z = z;
        }
    }
    fn entity_set_vel(&mut self, slot: u16, vx: f64, vy: f64, vz: f64) {
        if slot == 0 {
            self.entity.vx = vx;
            self.entity.vy = vy;
            self.entity.vz = vz;
        }
    }
    fn entity_set_facing(&mut self, slot: u16, facing: u8) {
        if slot == 0 {
            self.entity.facing = facing;
        }
    }
    fn entity_set_hp(&mut self, slot: u16, hp: i32) {
        if slot == 0 {
            self.entity.hp = hp;
        }
    }
    fn entity_set_mp(&mut self, slot: u16, mp: i32) {
        if slot == 0 {
            self.entity.mp = mp;
        }
    }
    fn entity_set_frame(&mut self, slot: u16, frame: u32) {
        if slot == 0 {
            self.entity.frame = frame;
        }
    }
    fn entity_vars(&self, slot: u16) -> Option<lf2_lua::EntityVars> {
        if slot == 0 {
            Some(self.entity.vars)
        } else {
            None
        }
    }
    fn entity_vars_mut(&mut self, slot: u16) -> Option<&mut lf2_lua::EntityVars> {
        if slot == 0 {
            Some(&mut self.entity.vars)
        } else {
            None
        }
    }
    fn stage_vars(&self) -> &lf2_lua::StageVars {
        &self.stage_vars
    }
    fn stage_vars_mut(&mut self) -> &mut lf2_lua::StageVars {
        &mut self.stage_vars
    }
    fn find_tagged(&self, _tag: &str) -> Option<u16> {
        None
    }
    fn find_nearest_enemy(&self, _from_slot: u16, _max_dist: f64) -> Option<u16> {
        None
    }
    fn spawn_entity(&mut self, _spec: &lf2_lua::StageSpawnSpec) -> Option<u16> {
        None
    }
    fn spawn_projectile(
        &mut self,
        _owner_slot: u16,
        _projectile_id: &str,
        _x: f64,
        _y: f64,
        _z: f64,
        _vx: f64,
        _vz: f64,
    ) -> Option<u16> {
        None
    }
    fn spawn_effect(&mut self, _name: &str, _x: f64, _y: f64, _z: f64) {}
    fn play_sfx(&mut self, _slot: u16, _sfx_path: &str) {}
    fn play_bgm(&mut self, _bgm_path: &str) {}
    fn camera_lock(&mut self, _min_x: i32, _max_x: i32) {}
    fn camera_unlock(&mut self) {}
    fn camera_shake(&mut self, _amplitude: i32, _duration: u32) {}
    fn set_input_locked(&mut self, _locked: bool) {}
    fn show_dialogue(&mut self, _speaker: &str, _portrait: &str, _text: &str, _ticks: u32) {}
    fn advance_stage_phase(&mut self) {}
}
