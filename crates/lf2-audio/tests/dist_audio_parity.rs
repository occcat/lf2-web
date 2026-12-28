//! Local real-asset WAV decoding and `DP1\0` lossless Delta-PCM round-trip parity tests against `dist/cas/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`

use lf2_audio::{decode_wav, encode_dp1_wav, unwrap_wav_blob, TARGET_SAMPLE_RATE};
use lf2_testkit::dist::DistDir;
use std::fs;

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_545_cas_wavs_decode_and_dp1_roundtrip() {
    let wavs = DistDir::locate().cas_files("wav");
    assert_eq!(wavs.len(), 545, "expected 545 .wav files in dist/cas/");

    let mut total_frames: u64 = 0;

    for path in &wavs {
        let raw = fs::read(path).expect("read .wav");
        let native = decode_wav(&raw)
            .unwrap_or_else(|e| panic!("WAV decode failed for {}: {e}", path.display()));
        assert!(native.frame_count() > 0, "empty WAV: {}", path.display());
        total_frames += native.frame_count() as u64;

        // Verify lossless DP1\0 1st-order Delta-PCM round-trip on every single real WAV!
        let dp1 = encode_dp1_wav(&unwrap_wav_blob(&raw).expect("unwrap .wav"));
        let roundtrip = decode_wav(&dp1)
            .unwrap_or_else(|e| panic!("DP1 decode failed for {}: {e}", path.display()));
        assert_eq!(
            roundtrip,
            native,
            "DP1 lossless round-trip mismatch on {}",
            path.display()
        );
    }

    assert!(
        total_frames > u64::from(TARGET_SAMPLE_RATE) * 100,
        "unexpectedly small total audio duration: {total_frames} frames"
    );
}
