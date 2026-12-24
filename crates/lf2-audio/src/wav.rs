//! Zero-dependency tolerant WAV decoder (16/18/40-byte `fmt `, 8-bit u8 & 16-bit i16 PCM,
//! mono & stereo, extra RIFF chunks & trailing garbage bytes), transparent 1st-order Delta-PCM
//! (`DP1\0`) + Zstd/zlib unwrapping, and arbitrary-ratio linear resampler to `44,100 Hz` stereo.

use lf2_data::{decompress_zlib, decompress_zstd, is_zlib, is_zstd};
use std::fmt;

/// Canonical LF2 output sample rate (`44.1 kHz` stereo).
pub const TARGET_SAMPLE_RATE: u32 = 44_100;

/// Magic prefix for 1st-order Delta-PCM wrapped WAV blobs (`DP1\0`).
pub const DP1_MAGIC: [u8; 4] = *b"DP1\0";

/// Standard PCM SubFormat GUID used in `WAVE_FORMAT_EXTENSIBLE` (`0xFFFE`).
const KSDATAFORMAT_SUBTYPE_PCM: [u8; 16] = [
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

/// Errors returned during WAV decompression or decoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WavError {
    InvalidHeader,
    MissingChunk(&'static str),
    TruncatedChunk(&'static str),
    UnsupportedFormat {
        tag: u16,
        channels: u16,
        bits_per_sample: u16,
    },
    Decompression(String),
}

impl fmt::Display for WavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHeader => write!(f, "not a RIFF/WAVE stream"),
            Self::MissingChunk(c) => write!(f, "missing WAV chunk: {c}"),
            Self::TruncatedChunk(c) => write!(f, "truncated WAV chunk: {c}"),
            Self::UnsupportedFormat {
                tag,
                channels,
                bits_per_sample,
            } => write!(
                f,
                "unsupported WAV format: tag={tag}, ch={channels}, bps={bits_per_sample}"
            ),
            Self::Decompression(msg) => write!(f, "WAV decompression failed: {msg}"),
        }
    }
}

impl std::error::Error for WavError {}

/// Decoded native-rate WAV samples (interleaved normalized `f32` in `[-1.0, 1.0)`).
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedWav {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub samples_f32: Vec<f32>,
}

/// Resampled `44,100 Hz` interleaved stereo sample buffer stored compactly as `i16`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResampledStereo {
    pub src_sample_rate: u32,
    pub src_channels: u16,
    pub src_bits: u16,
    /// Interleaved `[L0, R0, L1, R1, ...]` at `44,100 Hz`.
    pub stereo_i16: Vec<i16>,
}

impl ResampledStereo {
    #[inline]
    pub fn frame_count(&self) -> usize {
        self.stereo_i16.len() / 2
    }

    pub fn to_stereo_f32(&self) -> Vec<f32> {
        self.stereo_i16
            .iter()
            .map(|&s| f32::from(s) / 32768.0)
            .collect()
    }
}

fn try_decompress_once(raw: &[u8]) -> Result<Option<Vec<u8>>, WavError> {
    if is_zstd(raw) {
        let out = decompress_zstd(raw).map_err(|e| WavError::Decompression(e.to_string()))?;
        return Ok(Some(out));
    }
    if is_zlib(raw) {
        if let Ok(out) = decompress_zlib(raw) {
            return Ok(Some(out));
        }
    }
    Ok(None)
}

/// Applies lossless 1st-order delta encoding to the PCM `data` chunk of a RIFF/WAVE buffer
/// (leaves RIFF header verbatim; delta-codes 16-bit LE or 8-bit PCM samples).
pub fn encode_wav_delta_pcm(wav: &[u8]) -> Vec<u8> {
    let mut buf = wav.to_vec();
    if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WAVE" {
        let mut pos = 12usize;
        let mut bits = 16u16;
        while pos + 8 <= buf.len() {
            let cid = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
            let csz = u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]])
                as usize;
            let body_start = pos + 8;
            let body_end = body_start.saturating_add(csz).min(buf.len());
            if &cid == b"fmt " && body_end - body_start >= 16 {
                bits = u16::from_le_bytes([buf[body_start + 14], buf[body_start + 15]]);
            } else if &cid == b"data" {
                if bits == 16 {
                    let mut prev = 0i16;
                    let mut p = body_start;
                    while p + 1 < body_end {
                        let cur = i16::from_le_bytes([buf[p], buf[p + 1]]);
                        let diff = cur.wrapping_sub(prev);
                        prev = cur;
                        let b = diff.to_le_bytes();
                        buf[p] = b[0];
                        buf[p + 1] = b[1];
                        p += 2;
                    }
                } else if bits == 8 {
                    let mut prev = 0u8;
                    for b in &mut buf[body_start..body_end] {
                        let cur = *b;
                        *b = cur.wrapping_sub(prev);
                        prev = cur;
                    }
                }
                break;
            }
            if cid == [0, 0, 0, 0] && csz == 0 {
                break;
            }
            let next = body_start.saturating_add(csz).saturating_add(csz & 1);
            if next <= pos {
                break;
            }
            pos = next;
        }
    }
    buf
}

/// Reverses 1st-order delta encoding on the PCM `data` chunk of a RIFF/WAVE buffer.
pub fn decode_wav_delta_pcm(mut buf: Vec<u8>) -> Vec<u8> {
    if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WAVE" {
        let mut pos = 12usize;
        let mut bits = 16u16;
        while pos + 8 <= buf.len() {
            let cid = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
            let csz = u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]])
                as usize;
            let body_start = pos + 8;
            let body_end = body_start.saturating_add(csz).min(buf.len());
            if &cid == b"fmt " && body_end - body_start >= 16 {
                bits = u16::from_le_bytes([buf[body_start + 14], buf[body_start + 15]]);
            } else if &cid == b"data" {
                if bits == 16 {
                    let mut prev = 0i16;
                    let mut p = body_start;
                    while p + 1 < body_end {
                        let diff = i16::from_le_bytes([buf[p], buf[p + 1]]);
                        let cur = prev.wrapping_add(diff);
                        prev = cur;
                        let b = cur.to_le_bytes();
                        buf[p] = b[0];
                        buf[p + 1] = b[1];
                        p += 2;
                    }
                } else if bits == 8 {
                    let mut prev = 0u8;
                    for b in &mut buf[body_start..body_end] {
                        let cur = prev.wrapping_add(*b);
                        prev = cur;
                        *b = cur;
                    }
                }
                break;
            }
            if cid == [0, 0, 0, 0] && csz == 0 {
                break;
            }
            let next = body_start.saturating_add(csz).saturating_add(csz & 1);
            if next <= pos {
                break;
            }
            pos = next;
        }
    }
    buf
}

/// Wraps a WAV byte slice with the `DP1\0` magic + 1st-order Delta-PCM payload.
pub fn encode_dp1_wav(wav: &[u8]) -> Vec<u8> {
    let delta = encode_wav_delta_pcm(wav);
    let mut out = Vec::with_capacity(DP1_MAGIC.len() + delta.len());
    out.extend_from_slice(&DP1_MAGIC);
    out.extend_from_slice(&delta);
    out
}

/// Transparently unwraps Zstd, zlib, and `DP1\0` 1st-order Delta-PCM wrappers (in any order)
/// to yield plain RIFF/WAVE bytes.
pub fn unwrap_wav_blob(raw: &[u8]) -> Result<Vec<u8>, WavError> {
    let mut cur: Vec<u8> = match try_decompress_once(raw)? {
        Some(v) => v,
        None => raw.to_vec(),
    };

    if cur.len() >= 4 && cur[0..4] == DP1_MAGIC {
        let rest = &cur[4..];
        let unpacked = match try_decompress_once(rest)? {
            Some(v) => v,
            None => rest.to_vec(),
        };
        cur = decode_wav_delta_pcm(unpacked);
    }

    Ok(cur)
}

/// Decodes a RIFF/WAVE audio file (with transparent Zstd / zlib / `DP1\0` unwrapping).
///
/// Tolerantly handles 16-byte, 18-byte (`cbSize=0`, 73% of LF2 WAVs), and 40-byte `fmt ` chunks,
/// 8-bit unsigned and 16-bit signed PCM, mono/stereo, and arbitrary extra RIFF chunks
/// (`LIST`, `id3 `, `fact`, `DISP`, `bext`, `art\x01`, zero chunks, and trailing garbage).
pub fn decode_wav(raw: &[u8]) -> Result<DecodedWav, WavError> {
    let owned_unwrapped;
    let bytes: &[u8] = if is_zstd(raw) || is_zlib(raw) || (raw.len() >= 4 && raw[0..4] == DP1_MAGIC)
    {
        owned_unwrapped = unwrap_wav_blob(raw)?;
        &owned_unwrapped
    } else {
        raw
    };

    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::InvalidHeader);
    }

    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut pcm_data: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let cid = &bytes[pos..pos + 4];
        let csz = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(csz).min(bytes.len());

        if cid == b"fmt " {
            if body_end - body_start < 16 {
                return Err(WavError::TruncatedChunk("fmt "));
            }
            let mut tag = u16::from_le_bytes([bytes[body_start], bytes[body_start + 1]]);
            let ch = u16::from_le_bytes([bytes[body_start + 2], bytes[body_start + 3]]);
            let sr = u32::from_le_bytes([
                bytes[body_start + 4],
                bytes[body_start + 5],
                bytes[body_start + 6],
                bytes[body_start + 7],
            ]);
            let bps = u16::from_le_bytes([bytes[body_start + 14], bytes[body_start + 15]]);
            if tag == 0xFFFE
                && body_end - body_start >= 40
                && bytes[body_start + 24..body_start + 40] == KSDATAFORMAT_SUBTYPE_PCM
            {
                tag = 1;
            }
            if tag != 1 || (ch != 1 && ch != 2) || (bps != 8 && bps != 16) || sr == 0 {
                return Err(WavError::UnsupportedFormat {
                    tag,
                    channels: ch,
                    bits_per_sample: bps,
                });
            }
            fmt = Some((tag, ch, sr, bps));
        } else if cid == b"data" {
            pcm_data = Some(&bytes[body_start..body_end]);
        }

        if fmt.is_some() && pcm_data.is_some() {
            break;
        }
        if cid == [0, 0, 0, 0] && csz == 0 {
            break;
        }
        let next = body_start.saturating_add(csz).saturating_add(csz & 1);
        if next <= pos {
            break;
        }
        pos = next;
    }

    let (_, channels, sample_rate, bits_per_sample) = fmt.ok_or(WavError::MissingChunk("fmt "))?;
    let data = pcm_data.ok_or(WavError::MissingChunk("data"))?;

    let samples_f32: Vec<f32> = match bits_per_sample {
        8 => data
            .iter()
            .map(|&b| (f32::from(b) - 128.0) / 128.0)
            .collect(),
        16 => data
            .chunks_exact(2)
            .map(|c| f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0)
            .collect(),
        _ => unreachable!(),
    };

    Ok(DecodedWav {
        channels,
        sample_rate,
        bits_per_sample,
        samples_f32,
    })
}

/// Arbitrary-ratio linear resampler converting a decoded mono/stereo WAV to interleaved stereo
/// `f32` at `target_sr` (e.g. `44,100 Hz`).
pub fn resample_to_stereo_f32(w: &DecodedWav, target_sr: u32) -> Vec<f32> {
    let ch = usize::from(w.channels);
    if ch == 0 || w.sample_rate == 0 || target_sr == 0 {
        return Vec::new();
    }
    let in_frames = w.samples_f32.len() / ch;
    if in_frames == 0 {
        return Vec::new();
    }
    let ratio = f64::from(w.sample_rate) / f64::from(target_sr);
    let out_frames = ((in_frames as f64) / ratio).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_frames * 2);

    for i in 0..out_frames {
        let src_pos = (i as f64) * ratio;
        let idx = (src_pos as usize).min(in_frames - 1);
        let next = (idx + 1).min(in_frames - 1);
        let frac = (src_pos - idx as f64) as f32;
        if ch == 1 {
            let s0 = w.samples_f32[idx];
            let s1 = w.samples_f32[next];
            let s = s0 + (s1 - s0) * frac;
            out.push(s);
            out.push(s);
        } else {
            let l0 = w.samples_f32[idx * 2];
            let r0 = w.samples_f32[idx * 2 + 1];
            let l1 = w.samples_f32[next * 2];
            let r1 = w.samples_f32[next * 2 + 1];
            out.push(l0 + (l1 - l0) * frac);
            out.push(r0 + (r1 - r0) * frac);
        }
    }
    out
}

/// Arbitrary-ratio linear resampler converting a decoded mono/stereo WAV to interleaved stereo
/// `i16` at `target_sr` (`44,100 Hz`).
pub fn resample_to_stereo_i16(w: &DecodedWav, target_sr: u32) -> Vec<i16> {
    let f32s = resample_to_stereo_f32(w, target_sr);
    let mut out = Vec::with_capacity(f32s.len());
    for s in f32s {
        let scaled = (s * 32768.0).round().clamp(-32768.0, 32767.0) as i32;
        out.push(scaled as i16);
    }
    out
}

/// Decodes any raw/compressed/Delta-PCM WAV blob and resamples to `44,100 Hz` stereo `i16`.
pub fn decode_and_resample_44k(raw: &[u8]) -> Result<ResampledStereo, WavError> {
    let decoded = decode_wav(raw)?;
    let stereo_i16 = resample_to_stereo_i16(&decoded, TARGET_SAMPLE_RATE);
    Ok(ResampledStereo {
        src_sample_rate: decoded.sample_rate,
        src_channels: decoded.channels,
        src_bits: decoded.bits_per_sample,
        stereo_i16,
    })
}

/// Helper to construct a valid synthetic WAV buffer (useful for unit tests).
pub fn build_pcm_wav(
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    fmt_chunk_size: u32,
    pcm_bytes: &[u8],
    extra_chunks: &[(&[u8; 4], &[u8])],
) -> Vec<u8> {
    let fmt_len = fmt_chunk_size.max(16) as usize;
    let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
    let block_align = channels * (bits_per_sample / 8);

    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");
    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&(fmt_len as u32).to_le_bytes());
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&channels.to_le_bytes());
    body.extend_from_slice(&sample_rate.to_le_bytes());
    body.extend_from_slice(&byte_rate.to_le_bytes());
    body.extend_from_slice(&block_align.to_le_bytes());
    body.extend_from_slice(&bits_per_sample.to_le_bytes());
    if fmt_len > 16 {
        body.resize(body.len() + (fmt_len - 16), 0);
    }
    if fmt_len & 1 == 1 {
        body.push(0);
    }

    for (cid, payload) in extra_chunks {
        body.extend_from_slice(*cid);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() & 1 == 1 {
            body.push(0);
        }
    }

    body.extend_from_slice(b"data");
    body.extend_from_slice(&(pcm_bytes.len() as u32).to_le_bytes());
    body.extend_from_slice(pcm_bytes);
    if pcm_bytes.len() & 1 == 1 {
        body.push(0);
    }

    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_data::ZSTD_MAGIC;

    #[test]
    fn decodes_18b_fmt_nonstandard_rate_extra_chunks_and_dp1_zstd() {
        // 16-bit mono at non-standard 22255 Hz, 18-byte fmt chunk, LIST + fact + trailing junk
        let samples: Vec<i16> = (0..222)
            .map(|i| ((i as f32 * 0.25).sin() * 20000.0) as i16)
            .collect();
        let mut pcm = Vec::with_capacity(samples.len() * 2);
        for s in &samples {
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        let mut wav = build_pcm_wav(
            1,
            22255,
            16,
            18,
            &pcm,
            &[
                (b"LIST", b"INFO\x01\x02\x03"),
                (b"fact", &[0xDE, 0x00, 0x00, 0x00]),
            ],
        );
        // Append trailing zero/junk bytes
        wav.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xAA]);

        let dec = decode_wav(&wav).unwrap();
        assert_eq!(dec.channels, 1);
        assert_eq!(dec.sample_rate, 22255);
        assert_eq!(dec.bits_per_sample, 16);
        assert_eq!(dec.samples_f32.len(), 222);

        let stereo = resample_to_stereo_f32(&dec, TARGET_SAMPLE_RATE);
        // 222 frames @ 22255 Hz -> ~440 frames @ 44100 Hz -> 880 interleaved samples
        assert!((stereo.len() / 2) >= 438 && (stereo.len() / 2) <= 442);
        // Mono duplicates cleanly to both L and R
        assert_eq!(stereo[10], stereo[11]);

        // Test DP1\0 roundtrip (exact bit-for-bit WAV reconstruction)
        let dp1 = encode_dp1_wav(&wav);
        assert_eq!(&dp1[0..4], &DP1_MAGIC);
        let dec_dp1 = decode_wav(&dp1).unwrap();
        assert_eq!(dec_dp1, dec);

        // Test Zstd(DP1\0) raw-block wrapper on a compact 8-bit stereo WAV
        let wav8 = build_pcm_wav(2, 10989, 8, 18, &[128, 255, 0, 128, 192, 64], &[]);
        let dp1_8 = encode_dp1_wav(&wav8);
        let mut zstd_frame = Vec::new();
        zstd_frame.extend_from_slice(&ZSTD_MAGIC);
        zstd_frame.push(0x20);
        zstd_frame.push(dp1_8.len() as u8);
        let blk_hdr = ((dp1_8.len() as u32) << 3) | 1;
        zstd_frame.push((blk_hdr & 0xFF) as u8);
        zstd_frame.push(((blk_hdr >> 8) & 0xFF) as u8);
        zstd_frame.push(((blk_hdr >> 16) & 0xFF) as u8);
        zstd_frame.extend_from_slice(&dp1_8);

        let dec_zstd_dp1 = decode_wav(&zstd_frame).unwrap();
        let dec_plain_8 = decode_wav(&wav8).unwrap();
        assert_eq!(dec_zstd_dp1, dec_plain_8);
    }
}
