//! Local real-asset BMP decoding & GPU atlas tiling parity tests against `dist/cas/`,
//! `dist/manifests/vanilla.json` (`data/ui/*.bmp`), or `resources/vanilla-ui/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`

use lf2_core::Edition;
use lf2_render::{decode_bmp, GpuAtlasPacker, RowSpanSprite, TextureId};
use lf2_testkit::dist::DistDir;
use std::fs;
use std::path::PathBuf;

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_1345_cas_bmps_and_ultra_wide_wall_tiling() {
    let bmps = DistDir::locate().cas_files("bmp");
    assert_eq!(bmps.len(), 1345, "expected 1345 .bmp files in dist/cas/");

    let mut atlas = GpuAtlasPacker::new(2048, 1, 1024, false);
    let mut total_pixels: u64 = 0;
    let mut ultra_wide_walls = 0usize;
    let mut next_tex_id = 1u32;

    for (idx, path) in bmps.iter().enumerate() {
        let raw = fs::read(path).expect("read .bmp");
        let img = decode_bmp(&raw, true)
            .unwrap_or_else(|e| panic!("BMP decode failed for {}: {e}", path.display()));
        assert!(img.width > 0 && img.height > 0);
        total_pixels += u64::from(img.width) * u64::from(img.height);

        // Verify ultra-wide walls (e.g. Kate Ver3 5697x435 & 5000x368) tile cleanly into 2048x2048!
        if img.width > 2048 || img.height > 2048 {
            ultra_wide_walls += 1;
            let tiles = atlas.pack_tiled_image(TextureId(next_tex_id), &img);
            assert!(!tiles.is_empty());
            next_tex_id += 1;
        }
        // Sample RowSpanSprite compilation on every 16th sheet
        if idx % 16 == 0 {
            let rs = RowSpanSprite::from_image(&img);
            assert_eq!(rs.width, img.width);
            assert_eq!(rs.height, img.height);
        }
    }

    assert!(total_pixels > 100_000_000);
    assert!(
        ultra_wide_walls >= 2,
        "expected >=2 ultra-wide >2048px BMPs (including Kate Ver3 walls), got {ultra_wide_walls}"
    );
    let stats = atlas.stats();
    assert_eq!(
        stats.overflowed, 0,
        "tiled 2048x2048 atlas must have 0 overflows across all ultra-wide walls"
    );
}

#[test]
#[ignore = "requires local dist/manifests/vanilla.json or resources/vanilla-ui/ RLE8 UI bitmaps"]
fn parity_all_64_ui_rle8_bmps() {
    let dist = DistDir::locate();
    // Prefer the original bitmaps next to dist/ and fall back to the packed copies.
    let vanilla_ui_dir = dist.root().with_file_name("resources").join("vanilla-ui");
    let mut bmps: Vec<PathBuf> = if vanilla_ui_dir.is_dir() {
        fs::read_dir(&vanilla_ui_dir)
            .expect("read resources/vanilla-ui")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("bmp"))
            })
            .collect()
    } else {
        dist.manifest(Edition::Vanilla)
            .entries
            .iter()
            .filter(|e| {
                let path = e.logical_path.to_ascii_lowercase();
                path.starts_with("data/ui/") && path.ends_with(".bmp")
            })
            .map(|e| dist.root().join(&e.url))
            .collect()
    };
    bmps.sort();
    assert_eq!(bmps.len(), 64, "expected 64 UI RLE8 .bmp files");

    for path in &bmps {
        let raw = fs::read(path).expect("read UI .bmp");
        let img = decode_bmp(&raw, false)
            .unwrap_or_else(|e| panic!("UI RLE8 BMP decode failed for {}: {e}", path.display()));
        assert!(img.width > 0 && img.height > 0);
        assert_eq!(
            img.pixels.len(),
            (img.width as usize) * (img.height as usize)
        );
    }
}
