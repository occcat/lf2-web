//! Deterministic hashing (FNV-1a 64-bit) and LF2 `data_crc` signed-byte token checksum.

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

/// Streaming 64-bit FNV-1a hasher (bit-identical across aarch64, x86_64, and wasm32).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct Fnv1a64(u64);

impl Default for Fnv1a64 {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl Fnv1a64 {
    #[inline]
    pub const fn new() -> Self {
        Self(FNV1A_OFFSET_BASIS)
    }

    #[inline]
    pub fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(FNV1A_PRIME);
        }
    }

    #[inline]
    pub fn write_u32(&mut self, v: u32) {
        self.write(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_i32(&mut self, v: i32) {
        self.write(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_f64(&mut self, v: f64) {
        self.write(&v.to_bits().to_le_bytes());
    }

    #[inline]
    pub const fn finish(&self) -> u64 {
        self.0
    }

    /// Both halves of the hash folded into one.
    #[inline]
    pub const fn finish32(&self) -> u32 {
        (self.0 ^ (self.0 >> 32)) as u32
    }
}

/// Computes the 64-bit FNV-1a hash of a byte slice.
#[inline]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h = Fnv1a64::new();
    h.write(bytes);
    h.finish()
}

/// Accumulates an LF2 `DAT_0044f620` signed-byte token checksum (`data_crc`).
///
/// Parity: `0x004124EA` / `0x0040C1DA` / `dat_loader.cpp`:
/// `crc += (int32_t)(int8_t)tok[u] * (int32_t)u`.
#[inline]
pub fn accumulate_token_crc(tok: &[u8], crc: &mut i32) {
    for (u, &b) in tok.iter().enumerate() {
        let signed_byte = i32::from(b as i8);
        *crc = crc.wrapping_add(signed_byte.wrapping_mul(u as i32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a64_known_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn token_crc_uses_signed_char() {
        let mut crc = 0i32;
        accumulate_token_crc(&[0x41, 0xFF], &mut crc);
        // u=0: 65*0 = 0; u=1: (-1)*1 = -1
        assert_eq!(crc, -1);
    }
}
