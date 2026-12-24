//! Runs every synthetic suite and compares it with `golden/<suite>.txt`.
//!
//! `LF2_BLESS=1` rewrites the files instead. `LF2_GOLDEN_DUMP=<dir>` additionally saves the frames
//! of the rendering scenes as bitmaps, for looking at what changed.

mod common;

use lf2_golden::{frames, run_suite, SUITES};
use lf2_render::{FrameComposer, ReferenceGpu, Software794x550Renderer};

fn check(suite: &str) {
    let actual = run_suite(suite).expect("known suite");
    common::check_or_bless(suite, "", &actual);
}

#[test]
fn vanilla_matches_golden() {
    check("vanilla");
}

#[test]
fn ver1_matches_golden() {
    check("ver1");
}

#[test]
fn ver2_matches_golden() {
    check("ver2");
}

#[test]
fn ver3_matches_golden() {
    check("ver3");
}

#[test]
fn ntsd_matches_golden() {
    check("ntsd");
}

#[test]
fn lua_matches_golden() {
    check("lua");
}

#[test]
fn frames_match_golden() {
    if let Some(dir) = std::env::var_os("LF2_GOLDEN_DUMP") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("create the dump directory");
        frames::render_all(|scene, frame, framebuffer| {
            let bmp = framebuffer.encode_bmp_24bpp().expect("encode the frame");
            let path = dir.join(format!("{}-{frame}.bmp", scene.name));
            std::fs::write(path, bmp).expect("write the frame");
        });
    }
    check("frames");
}

/// The same scenes, drawn from the data that the GPU shaders read.
#[test]
fn a_gpu_draws_every_frame_like_the_software_rasterizer() {
    let assets = frames::StudioAssets::default();
    for scene in frames::SCENES {
        let mut studio = frames::Studio::new(&assets);
        let (mut composer, mut gpu) = (FrameComposer::default(), ReferenceGpu::default());
        for frame in 0..scene.frames {
            studio.draw(scene, frame);
            let commands = studio.commands();
            let mut software = Software794x550Renderer::new();
            software.execute_commands(&commands, studio.cache());
            let drawn = gpu.render(&mut composer, &commands, studio.cache());
            assert!(
                drawn.expect(scene.name) == software.as_rgba_bytes(),
                "{} frame {frame} differs",
                scene.name
            );
        }
    }
}

/// The Node script runs whatever suites have a golden file, so the two lists must agree.
#[test]
fn every_golden_file_belongs_to_a_suite() {
    let mut files: Vec<String> = std::fs::read_dir(common::golden_dir())
        .expect("read golden/")
        .map(|entry| entry.expect("read golden/").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    files.sort();
    let mut expected: Vec<String> = SUITES
        .iter()
        .chain(&["real-assets"])
        .map(|suite| format!("{suite}.txt"))
        .collect();
    expected.sort();
    assert_eq!(files, expected);
}
