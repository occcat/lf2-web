//! Local real-asset BMP decoding & GPU drawing parity tests against `dist/cas/`,
//! `dist/manifests/vanilla.json` (`data/ui/*.bmp`), or `resources/vanilla-ui/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`

use lf2_core::Edition;
use lf2_render::{
    decode_bmp, BlendMode, FrameComposer, ReferenceGpu, RenderCommand, RowSpanSprite,
    Software794x550Renderer, TextureCache,
};
use lf2_testkit::dist::DistDir;
use std::fs;
use std::path::PathBuf;

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_1345_cas_bmps_and_ultra_wide_walls() {
    let bmps = DistDir::locate().cas_files("bmp");
    assert_eq!(bmps.len(), 1345, "expected 1345 .bmp files in dist/cas/");

    let (mut composer, mut gpu) = (FrameComposer::default(), ReferenceGpu::default());
    let mut screen = Software794x550Renderer::new();
    let mut cache = TextureCache::new();
    let mut total_pixels: u64 = 0;
    let mut ultra_wide_walls = 0usize;

    for (idx, path) in bmps.iter().enumerate() {
        let raw = fs::read(path).expect("read .bmp");
        let img = decode_bmp(&raw, true)
            .unwrap_or_else(|e| panic!("BMP decode failed for {}: {e}", path.display()));
        assert!(img.width > 0 && img.height > 0);
        total_pixels += u64::from(img.width) * u64::from(img.height);

        // Walls wider than any GPU texture layer (e.g. Kate Ver3 5697x435 & 5000x368) are cut up.
        if img.width > 2048 || img.height > 2048 {
            ultra_wide_walls += 1;
            let texture = cache.insert_image(&path.to_string_lossy(), img.clone(), true);
            for camera in (0..img.width as i32).step_by(700) {
                let commands = [RenderCommand::BlitSprite {
                    texture,
                    src: None,
                    dst_x: -camera,
                    dst_y: 0,
                    flip_x: false,
                    alpha: 255,
                    blend: BlendMode::Alpha,
                }];
                screen.clear_rgb24(0);
                screen.execute_commands(&commands, &cache);
                let drawn = gpu.render(&mut composer, &commands, &cache);
                assert!(drawn.expect("fits") == screen.as_rgba_bytes(), "{camera}");
            }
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
