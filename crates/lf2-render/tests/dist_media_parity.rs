//! Local real-asset BMP decoding & GPU atlas tiling parity tests against `dist/cas/`,
//! `dist/manifests/vanilla.json` (`data/ui/*.bmp`), or `resources/vanilla-ui/` (READ-ONLY).
//!
//! Run via: `cargo test --workspace --release -- --ignored`

use lf2_render::{decode_bmp, GpuAtlasPacker, RowSpanSprite, TextureId};
use std::fs;
use std::path::PathBuf;

fn locate_repo_root() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LF2_DIST_DIR") {
        let p = PathBuf::from(env_dir);
        if let Some(parent) = p.parent() {
            return parent.to_path_buf();
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        if ancestor.join("dist").join("cas").is_dir() {
            return ancestor.to_path_buf();
        }
    }
    panic!("Could not locate repo root containing dist/cas/ (set LF2_DIST_DIR to override)");
}

#[test]
#[ignore = "requires local dist/cas/ real game assets"]
fn parity_all_1345_cas_bmps_and_ultra_wide_wall_tiling() {
    let cas_dir = locate_repo_root().join("dist").join("cas");
    let mut bmps: Vec<PathBuf> = fs::read_dir(&cas_dir)
        .expect("read dist/cas")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("bmp"))
        })
        .collect();
    bmps.sort();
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
    let root = locate_repo_root();
    let vanilla_ui_dir = root.join("resources").join("vanilla-ui");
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
        // Fallback: collect all data/ui/*.bmp entries directly from dist/manifests/vanilla.json
        let dist_dir = root.join("dist");
        let text = fs::read_to_string(dist_dir.join("manifests").join("vanilla.json"))
            .expect("read dist/manifests/vanilla.json");
        let files_pos = text.find("\"files\"").expect("find files key");
        let bytes = &text.as_bytes()[files_pos..];
        let mut i = 0usize;
        let mut cur_key: Option<String> = None;
        let mut paths = Vec::new();
        while i < bytes.len() {
            if bytes[i] == b'"' {
                i += 1;
                let mut s = String::new();
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 1;
                    }
                    s.push(bytes[i] as char);
                    i += 1;
                }
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b':' {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if i < bytes.len() && bytes[i] == b'{' {
                        if s != "files" {
                            cur_key = Some(s);
                        }
                    } else if s == "url" && i < bytes.len() && bytes[i] == b'"' {
                        i += 1;
                        let mut url = String::new();
                        while i < bytes.len() && bytes[i] != b'"' {
                            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                                i += 1;
                            }
                            url.push(bytes[i] as char);
                            i += 1;
                        }
                        i += 1;
                        if let Some(ref k) = cur_key {
                            let lower = k.to_ascii_lowercase();
                            if lower.starts_with("data/ui/") && lower.ends_with(".bmp") {
                                paths.push(dist_dir.join(&url));
                            }
                        }
                    }
                }
            } else {
                i += 1;
            }
        }
        paths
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
