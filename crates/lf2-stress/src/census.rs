//! Decode cost of every image and sound, measured one by one.
//!
//! Shows how expensive the hitches in a run can get, and what decoding a fighter's files up front
//! would add to the loading screen.

use crate::drive::timed;
use crate::{Result, MATCH_EXTENSIONS};
use lf2_audio::{decode_wav, unwrap_wav_blob};
use lf2_core::{Edition, MemoryVfs};
use lf2_data::AssetDb;
use lf2_render::{decode_bmp, smooth_sprite_edges, RowSpanSprite, TextureCache};
use lf2_testkit::dist::{edition_db_from_vfs, DistDir};
use serde_json::{json, Value};
use std::fs;
use std::hint::black_box;
use std::path::Path;

/// Each file is decoded this many times and the median is kept.
const ROUNDS: usize = 5;

pub fn write(dist: &DistDir, out: &Path) -> Result<()> {
    let mut lines = String::new();
    for edition in Edition::ALL {
        let vfs = dist.load_vfs(edition, MATCH_EXTENSIONS);
        let db = edition_db_from_vfs(edition, &vfs);
        for entry in measure(&db, &vfs) {
            lines.push_str(&entry.to_string());
            lines.push('\n');
        }
    }
    fs::write(out, lines)?;
    Ok(())
}

fn median(mut rounds: Vec<f64>) -> f64 {
    rounds.sort_by(f64::total_cmp);
    rounds[rounds.len() / 2]
}

/// Median time of a decoder, or `None` when it does not find its file.
fn decode_time(mut decode: impl FnMut() -> bool) -> Option<f64> {
    let mut rounds = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let (us, loaded) = timed(&mut decode);
        if !loaded {
            return None;
        }
        rounds.push(us);
    }
    Some(median(rounds))
}

/// The steps behind loading one sprite sheet.
fn sheet_steps(raw: &[u8], cell_w: i32, cell_h: i32) -> Value {
    let mut steps: [Vec<f64>; 3] = Default::default();
    for _ in 0..ROUNDS {
        let (unpack, image) = timed(|| decode_bmp(raw, true));
        let Ok(mut image) = image else {
            return Value::Null;
        };
        let (smooth, ()) =
            timed(|| smooth_sprite_edges(&mut image, cell_w.max(1) as u32, cell_h.max(1) as u32));
        let (spans, _) = timed(|| black_box(RowSpanSprite::from_image(&image)));
        for (step, us) in steps.iter_mut().zip([unpack, smooth, spans]) {
            step.push(us);
        }
    }
    let [unpack, smooth, spans] = steps.map(median);
    json!({"unpack": unpack, "smooth": smooth, "spans": spans})
}

/// The length of a sound or picture without its compression. Reports made from packed and from plain
/// assets can only be compared by this one.
fn unpacked_len(raw: &[u8]) -> usize {
    // Pictures are wrapped like sounds, except that nothing is left to undo after unpacking.
    unwrap_wav_blob(raw).map_or(raw.len(), |plain| plain.len())
}

fn measure(db: &AssetDb, vfs: &MemoryVfs) -> Vec<Value> {
    let mut out = Vec::new();
    let mut push = |kind: &str, owner: String, path: &str, us: f64, steps: Value| {
        let raw = vfs.read_file(path).unwrap_or_default();
        out.push(json!({
            "edition": db.edition.as_str(), "kind": kind, "owner": owner, "path": path,
            "bytes": unpacked_len(raw), "packed": raw.len(), "us": us, "steps": steps,
        }));
    };
    for file in &db.files {
        for (index, sheet) in file.sheets.iter().enumerate() {
            let decode = || {
                let mut cache = TextureCache::new();
                black_box(cache.load_sprite_texture(vfs, file, index)).is_some()
            };
            if let Some(us) = decode_time(decode) {
                let raw = vfs.read_file(&sheet.path).unwrap_or(&[]);
                let steps = sheet_steps(raw, sheet.w, sheet.h);
                push("sprite", file.id.to_string(), &sheet.path, us, steps);
            }
        }
    }
    for background in &db.backgrounds {
        for layer in background.layers.iter().filter(|layer| !layer.is_rect) {
            let decode = || {
                let mut cache = TextureCache::new();
                black_box(cache.load_texture(vfs, &layer.path, layer.transparency != 0)).is_some()
            };
            if let Some(us) = decode_time(decode) {
                let owner = background.id.to_string();
                push("background", owner, &layer.path, us, Value::Null);
            }
        }
    }
    for path in &db.sound_paths {
        let decode = || {
            vfs.read_file(path)
                .is_some_and(|raw| black_box(decode_wav(raw)).is_ok())
        };
        if let Some(us) = decode_time(decode) {
            push("sound", String::new(), path, us, Value::Null);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_audio::{build_pcm_wav, encode_dp1_wav};
    use lf2_render::encode_bmp_24bpp_dims;
    use lf2_testkit::synthetic::{synthetic_vfs, zstd_frame};

    #[test]
    fn files_that_do_not_exist_are_left_out() {
        let vfs = synthetic_vfs();
        let db = edition_db_from_vfs(Edition::Vanilla, &vfs);
        assert_eq!(measure(&db, &vfs), Vec::<Value>::new());
    }

    #[test]
    fn sheet_steps_need_a_readable_image() {
        let bmp = encode_bmp_24bpp_dims(8, 8, &[200; 8 * 8 * 4]).unwrap();
        let steps = sheet_steps(&bmp, 4, 4);
        for step in ["unpack", "smooth", "spans"] {
            assert!(steps[step].as_f64().unwrap() >= 0.0);
        }
        assert_eq!(sheet_steps(b"not an image", 4, 4), Value::Null);
    }

    #[test]
    fn packed_and_plain_files_are_listed_with_the_same_size() {
        let picture = encode_bmp_24bpp_dims(64, 64, &[0; 64 * 64 * 4]).unwrap();
        let sound = build_pcm_wav(1, 22050, 16, 16, &[0; 4096], &[]);
        for (plain, packed) in [
            (&picture, zstd_frame(&picture)),
            (&sound, zstd_frame(&encode_dp1_wav(&sound))),
        ] {
            assert!(packed.len() < plain.len());
            assert_eq!(unpacked_len(&packed), plain.len());
            assert_eq!(unpacked_len(plain), plain.len());
        }
    }

    #[test]
    fn median_ignores_a_single_slow_round() {
        let mut round = 0;
        let us = decode_time(|| {
            round += 1;
            if round == 1 {
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            true
        });
        assert!(us.unwrap() < 30_000.0);
        assert_eq!(decode_time(|| false), None);
    }
}
