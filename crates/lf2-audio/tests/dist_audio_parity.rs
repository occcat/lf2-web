//! Local real-asset WAV decoding, 44.1 kHz stereo resampling, and `DP1\0` lossless
//! Delta-PCM round-trip parity tests against `dist/cas/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`

use lf2_audio::{decode_and_resample_44k, decode_wav, encode_dp1_wav, TARGET_SAMPLE_RATE};
use lf2_testkit::dist::DistDir;
use std::fs;

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_545_cas_wavs_resample_and_dp1_roundtrip() {
    let wavs = DistDir::locate().cas_files("wav");
    assert_eq!(wavs.len(), 545, "expected 545 .wav files in dist/cas/");

    let mut total_resampled_frames: u64 = 0;

    for path in &wavs {
        let raw = fs::read(path).expect("read .wav");
        let native = decode_wav(&raw)
            .unwrap_or_else(|e| panic!("WAV decode failed for {}: {e}", path.display()));
        let resampled = decode_and_resample_44k(&raw)
            .unwrap_or_else(|e| panic!("WAV resample failed for {}: {e}", path.display()));
        assert!(
            resampled.frame_count() > 0,
            "empty resampled WAV: {}",
            path.display()
        );
        assert_eq!(resampled.src_sample_rate, native.sample_rate);
        assert_eq!(resampled.src_channels, native.channels);
        total_resampled_frames += resampled.frame_count() as u64;

        // Verify lossless DP1\0 1st-order Delta-PCM round-trip on every single real WAV!
        let dp1 = encode_dp1_wav(&raw);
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
        total_resampled_frames > u64::from(TARGET_SAMPLE_RATE) * 100,
        "unexpectedly small total audio duration: {total_resampled_frames} frames"
    );
}
