//! Local real-asset WAV decoding, 44.1 kHz stereo resampling, and `DP1\0` lossless
//! Delta-PCM round-trip parity tests against `dist/cas/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`

use lf2_audio::{decode_and_resample_44k, decode_wav, encode_dp1_wav, TARGET_SAMPLE_RATE};
use std::fs;
use std::path::PathBuf;

fn locate_cas_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LF2_DIST_DIR") {
        let p = PathBuf::from(env_dir).join("cas");
        if p.is_dir() {
            return p;
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        let candidate = ancestor.join("dist").join("cas");
        if candidate.is_dir() {
            return candidate;
        }
    }
    panic!("Could not locate dist/cas/ directory (set LF2_DIST_DIR to override)");
}

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_545_cas_wavs_resample_and_dp1_roundtrip() {
    let cas_dir = locate_cas_dir();
    let mut wavs: Vec<PathBuf> = fs::read_dir(&cas_dir)
        .expect("read dist/cas")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
        })
        .collect();
    wavs.sort();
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
