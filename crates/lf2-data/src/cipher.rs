//! LF2 `.dat` 37-byte cipher (`0x004148a0` / `0x004146b0`) with transparent pure-Rust
//! Zstd (`ruzstd`, magic `0xFD2FB528`) and RFC 1950 zlib (`flate2` `rust_backend`) decoding.

use crate::DataError;
use flate2::read::ZlibDecoder;
use ruzstd::decoding::StreamingDecoder;
use std::io::Read;

/// Authentic 37-byte LF2 `.dat` cipher key.
pub const DAT_CIPHER_KEY: &[u8] = b"SiuHungIsAGoodBearBecauseHeIsVeryGood";
/// Number of header bytes skipped before ciphertext starts (`123 % 37 == 12`).
pub const DAT_HEADER_SIZE: usize = 123;
/// Zstandard frame magic bytes (`0xFD2FB528` little-endian).
pub const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// 1:1 parity with `cipher_t::decrypt` (`0x004148a0`).
pub fn decrypt_dat(data: &[u8]) -> Vec<u8> {
    if data.len() <= DAT_HEADER_SIZE {
        return Vec::new();
    }
    let key_len = DAT_CIPHER_KEY.len();
    let mut key_idx = DAT_HEADER_SIZE % key_len; // 12
    let mut out = Vec::with_capacity(data.len() - DAT_HEADER_SIZE);
    for &b in &data[DAT_HEADER_SIZE..] {
        out.push(b.wrapping_sub(DAT_CIPHER_KEY[key_idx]));
        key_idx += 1;
        if key_idx == key_len {
            key_idx = 0;
        }
    }
    out
}

/// 1:1 parity with `cipher_t::encrypt` (`0x004146b0`).
pub fn encrypt_dat(plaintext: &[u8]) -> Vec<u8> {
    let key_len = DAT_CIPHER_KEY.len();
    let mut out = Vec::with_capacity(DAT_HEADER_SIZE + plaintext.len());
    let mut key_idx = 0usize;
    for i in 0..DAT_HEADER_SIZE {
        let hdr_plain = b'A' + ((i % 0x19) as u8);
        out.push(hdr_plain.wrapping_add(DAT_CIPHER_KEY[key_idx]));
        key_idx += 1;
        if key_idx == key_len {
            key_idx = 0;
        }
    }
    for &b in plaintext {
        out.push(b.wrapping_add(DAT_CIPHER_KEY[key_idx]));
        key_idx += 1;
        if key_idx == key_len {
            key_idx = 0;
        }
    }
    out
}

/// Returns true if `data` starts with the Zstandard frame magic `0xFD2FB528`.
#[inline]
pub fn is_zstd(data: &[u8]) -> bool {
    data.len() >= 4 && data[0..4] == ZSTD_MAGIC
}

/// Returns true if `data` starts with a syntactically valid RFC 1950 zlib header.
#[inline]
pub fn is_zlib(data: &[u8]) -> bool {
    if data.len() < 2 {
        return false;
    }
    let cmf = data[0];
    let flg = data[1];
    let cm = cmf & 0x0F;
    let cinfo = cmf >> 4;
    cm == 8 && cinfo <= 7 && ((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31)
}

/// Decompresses a Zstandard stream using 100% pure-Rust `ruzstd`.
pub fn decompress_zstd(data: &[u8]) -> Result<Vec<u8>, DataError> {
    let mut decoder = StreamingDecoder::new(data)
        .map_err(|e| DataError::Decompression(format!("zstd header error: {e}")))?;
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| DataError::Decompression(format!("zstd read error: {e}")))?;
    Ok(out)
}

/// Decompresses an RFC 1950 zlib stream using 100% pure-Rust `flate2` (`rust_backend`).
pub fn decompress_zlib(data: &[u8]) -> Result<Vec<u8>, DataError> {
    let mut decoder = ZlibDecoder::new(data);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| DataError::Decompression(format!("zlib read error: {e}")))?;
    Ok(out)
}

/// Heuristic check for plaintext LF2 data/manifest/bg/stage content (distinguishes unencrypted
/// `.dat` or `plain+zstd` blobs from 123B-header encrypted `.dat` blobs).
fn looks_like_plaintext_dat(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let sample = &bytes[..bytes.len().min(512)];
    let markers: [&[u8]; 9] = [
        b"<bmp_begin>",
        b"<frame>",
        b"<stage>",
        b"<object>",
        b"<background>",
        b"name:",
        b"width:",
        b"layer:",
        b"zboundary:",
    ];
    if markers
        .iter()
        .any(|m| sample.windows(m.len()).any(|w| w == *m))
    {
        return true;
    }
    let printable = sample
        .iter()
        .filter(|&&b| b == b'\t' || b == b'\n' || b == b'\r' || (0x20..=0x7E).contains(&b))
        .count();
    printable * 10 >= sample.len() * 9
}

/// Transparently decodes a `.dat` (or `.txt`) blob:
/// 1. If compressed with Zstd (`0xFD2FB528`), decompresses via pure-Rust `ruzstd`.
/// 2. Else if wrapped in RFC 1950 zlib and valid, decompresses via pure-Rust `flate2`.
/// 3. If `is_encrypted_ext` and the resulting bytes are 123B-header encrypted ciphertext,
///    decrypts with the 37-byte LF2 stream cipher; otherwise returns plaintext as-is.
pub fn decode_dat_blob(raw: &[u8], is_encrypted_ext: bool) -> Result<Vec<u8>, DataError> {
    let unpacked = if is_zstd(raw) {
        decompress_zstd(raw)?
    } else if is_zlib(raw) {
        match decompress_zlib(raw) {
            Ok(v) => v,
            Err(_) => raw.to_vec(),
        }
    } else {
        raw.to_vec()
    };

    if is_encrypted_ext && unpacked.len() > DAT_HEADER_SIZE && !looks_like_plaintext_dat(&unpacked)
    {
        Ok(decrypt_dat(&unpacked))
    } else {
        Ok(unpacked)
    }
}

/// Transparently decodes a plaintext asset (`data.txt`, etc.) that may be Zstd- or zlib-compressed.
pub fn decode_plaintext_or_compressed(raw: &[u8]) -> Result<Vec<u8>, DataError> {
    decode_dat_blob(raw, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn cipher_roundtrip_all_256_bytes_and_short_inputs() {
        let all_bytes: Vec<u8> = (0..=255u8).cycle().take(1024).collect();
        let enc = encrypt_dat(&all_bytes);
        assert_eq!(enc.len(), DAT_HEADER_SIZE + all_bytes.len());
        assert_eq!(decrypt_dat(&enc), all_bytes);
        assert_eq!(decrypt_dat(&[0u8; DAT_HEADER_SIZE]), Vec::<u8>::new());
        assert_eq!(decrypt_dat(&encrypt_dat(b"")), Vec::<u8>::new());
    }

    #[test]
    fn transparent_zlib_and_zstd_decoding() {
        let plain =
            b"<bmp_begin>\nname: Davis\n<bmp_end>\n<frame> 0 standing\n pic: 0\n<frame_end>\n";

        // 1. Standard encrypted .dat
        let enc = encrypt_dat(plain);
        assert_eq!(decode_dat_blob(&enc, true).unwrap(), plain);

        // 2. Zlib-wrapped plaintext
        let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
        zenc.write_all(plain).unwrap();
        let zbytes = zenc.finish().unwrap();
        assert!(is_zlib(&zbytes));
        assert_eq!(decode_dat_blob(&zbytes, true).unwrap(), plain);

        // 3. Zlib-wrapped encrypted .dat
        let mut zenc2 = ZlibEncoder::new(Vec::new(), Compression::default());
        zenc2.write_all(&enc).unwrap();
        let zbytes2 = zenc2.finish().unwrap();
        assert_eq!(decode_dat_blob(&zbytes2, true).unwrap(), plain);

        // 4. Minimal valid raw-block Zstd frame (magic + FHD single-segment 1-byte FCS + raw block)
        // Payload: "name: Zstd\n" (11 bytes)
        let zstd_payload = b"name: Zstd\n";
        let mut zstd_frame = Vec::new();
        zstd_frame.extend_from_slice(&ZSTD_MAGIC);
        zstd_frame.push(0x20); // FHD: Single_Segment_Flag=1, FCS_Field_Size=0 (1 byte)
        zstd_frame.push(zstd_payload.len() as u8);
        // Block_Header (3 bytes LE): Last_Block=1, Block_Type=0 (Raw), Block_Size=11 => (11 << 3) | 1 = 89 = 0x59
        let blk_hdr: u32 = ((zstd_payload.len() as u32) << 3) | 1;
        zstd_frame.push((blk_hdr & 0xFF) as u8);
        zstd_frame.push(((blk_hdr >> 8) & 0xFF) as u8);
        zstd_frame.push(((blk_hdr >> 16) & 0xFF) as u8);
        zstd_frame.extend_from_slice(zstd_payload);

        assert!(is_zstd(&zstd_frame));
        assert_eq!(decode_dat_blob(&zstd_frame, true).unwrap(), zstd_payload);
    }
}
