//! Real 5-edition `dist/` QA harness integration test (`qa_init`, `qa_skill`, `qa_visual_select`,
//! `qa_stage_start`/`qa_stage_advance`, and `794x550` 24bpp BMP screenshot verification).
//!
//! Run via: `cargo test -p lf2-wasm --features qa --release -- --ignored`

use lf2_core::Edition;
use lf2_wasm::{QaHost, QaSkillArgs};
use std::fs;
use std::path::{Path, PathBuf};

fn locate_dist_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LF2_DIST_DIR") {
        let p = PathBuf::from(env_dir);
        if p.join("cas").is_dir() && p.join("manifests").is_dir() {
            return p;
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        let candidate = ancestor.join("dist");
        if candidate.join("cas").is_dir() && candidate.join("manifests").is_dir() {
            return candidate;
        }
    }
    panic!("Could not locate dist/ directory with cas/ and manifests/");
}

fn load_manifest_into_host(dist_dir: &Path, ed: Edition, host: &mut QaHost, include_bmp: bool) {
    let manifest_path = dist_dir
        .join("manifests")
        .join(format!("{}.json", ed.as_str()));
    let text = fs::read_to_string(&manifest_path).expect("read manifest");
    let files_pos = text.find("\"files\"").expect("find files key");
    let bytes = &text.as_bytes()[files_pos..];

    let mut i = 0usize;
    let mut current_key: Option<String> = None;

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
                        current_key = Some(s);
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
                    if let Some(ref logical) = current_key {
                        let lower = logical.to_ascii_lowercase();
                        let want = lower.ends_with(".dat")
                            || lower.ends_with(".txt")
                            || (include_bmp && lower.ends_with(".bmp"));
                        if want {
                            let raw = fs::read(dist_dir.join(&url)).expect("read cas");
                            host.vfs.write_file(logical, raw);
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn real_vanilla_qa_skill_visual_and_stage_smoke() {
    let dist_dir = locate_dist_dir();
    let mut host = QaHost::new();
    load_manifest_into_host(&dist_dir, Edition::Vanilla, &mut host, true);
    let loaded = host.qa_init(0);
    assert!(
        loaded > 40,
        "Vanilla should load >40 .dat files, got {loaded}"
    );

    // 1. Davis (11) standing punch ('J') + visual BMP capture
    host.qa_visual_select("60,65");
    let res = host.qa_skill(&QaSkillArgs {
        id: 11,
        kind: 0,
        from: 11,
        trigger: -1,
        partner: -1,
        source: 0,
        facing: 0,
        y: 0,
        grip: 0,
        target_y: 0,
        target_z: 0,
        can_hit: 0,
        moving: 0,
        friendly: 0,
        sequence: "J",
        held: 1,
        distance: 45,
        seed: 0,
        limit: 90,
        edge_x: 0,
        target_id: 1,
        target_frame: 0,
    });
    assert!(
        !res.contains("\"error\":"),
        "unexpected qa_skill error: {res}"
    );
    assert!(res.contains("\"invalid\":-1"), "invalid frame: {res}");
    assert!(res.contains("\"lost\":0"), "participant lost: {res}");
    assert!(
        !res.contains("\"damage\":0"),
        "Davis punch must deal damage: {res}"
    );

    let vis = host.qa_visual_result();
    assert!(
        vis.contains("/frame-0.bmp"),
        "visual capture must produce BMPs: {vis}"
    );
    let bmp0 = host
        .vfs
        .read_file("/frame-0.bmp")
        .expect("read /frame-0.bmp");
    assert_eq!(&bmp0[0..2], b"BM");
    assert!(bmp0.len() > 1_300_000, "794x550 24bpp BMP > 1.3 MB");
    // Verify real rendered pixels (non-black pixels and >16 distinct colors across BG + sprite + HUD)
    let pixel_offset = u32::from_le_bytes([bmp0[10], bmp0[11], bmp0[12], bmp0[13]]) as usize;
    let mut non_black = 0usize;
    let mut distinct_colors = std::collections::HashSet::new();
    for chunk in bmp0[pixel_offset..].chunks_exact(3).step_by(37) {
        let rgb = ((chunk[2] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[0] as u32);
        if rgb != 0 {
            non_black += 1;
        }
        distinct_colors.insert(rgb);
    }
    assert!(
        non_black > 500 && distinct_colors.len() > 16,
        "rendered BMP should contain rich BG/sprite/HUD pixels (non_black={non_black}, colors={})",
        distinct_colors.len()
    );

    // 2. Vanilla Rudolf (5) Copy into Deep (1) (kind=3) + Deep D>A ("LDJ")
    host.qa_visual_select("");
    let rudolf_copy = host.qa_skill(&QaSkillArgs {
        id: 1,
        kind: 3,
        from: 5,
        trigger: -1,
        partner: -1,
        source: 0,
        facing: 0,
        y: 0,
        grip: 0,
        target_y: 0,
        target_z: 0,
        can_hit: 0,
        moving: 0,
        friendly: 0,
        sequence: "LDJ",
        held: 1,
        distance: 100,
        seed: 0,
        limit: 120,
        edge_x: 0,
        target_id: 1,
        target_frame: 0,
    });
    assert!(
        !rudolf_copy.contains("\"error\":"),
        "rudolf copy error: {rudolf_copy}"
    );
    assert!(
        rudolf_copy.contains("\"invalid\":-1"),
        "rudolf copy invalid frame: {rudolf_copy}"
    );
    assert!(
        rudolf_copy.contains("\"lost\":0"),
        "rudolf copy participant lost: {rudolf_copy}"
    );
    assert!(
        rudolf_copy.contains("\"final\":1"),
        "rudolf copy must keep Deep (id=1): {rudolf_copy}"
    );
    assert!(
        rudolf_copy.contains("\"spawned\":[213]") || !rudolf_copy.contains("\"damage\":0"),
        "rudolf-copied Deep D>A should spawn Energy Blast / deal damage: {rudolf_copy}"
    );

    // 3. Vanilla Dennis (9) D>A facing symmetry ("LDJ" facing=0 vs "LAJ" facing=1)
    let mut dennis_dmg = Vec::new();
    for (facing, seq) in [(0, "LDJ"), (1, "LAJ")] {
        let out = host.qa_skill(&QaSkillArgs {
            id: 9,
            kind: 0,
            from: 9,
            trigger: -1,
            partner: -1,
            source: 0,
            facing,
            y: 0,
            grip: 0,
            target_y: 0,
            target_z: 0,
            can_hit: 0,
            moving: 0,
            friendly: 0,
            sequence: seq,
            held: 1,
            distance: 120,
            seed: 0,
            limit: 120,
            edge_x: 0,
            target_id: 1,
            target_frame: 0,
        });
        assert!(!out.contains("\"error\":"), "dennis facing={facing}: {out}");
        assert!(
            out.contains("\"invalid\":-1"),
            "dennis facing={facing}: {out}"
        );
        assert!(out.contains("\"lost\":0"), "dennis facing={facing}: {out}");
        assert!(
            !out.contains("\"damage\":0"),
            "dennis D>A must hit (facing={facing}): {out}"
        );
        assert!(
            out.contains("\"spawned\":[205]"),
            "dennis D>A must spawn ball 205: {out}"
        );
        let dmg_start = out.find("\"damage\":").unwrap() + 9;
        let dmg_end = out[dmg_start..].find(',').unwrap() + dmg_start;
        let dmg: i32 = out[dmg_start..dmg_end].parse().unwrap();
        dennis_dmg.push(dmg);
    }
    assert_eq!(
        dennis_dmg[0], dennis_dmg[1],
        "facing=0 and facing=1 must deal symmetric damage"
    );

    // 4. Vanilla Stage 1-1 assisted CPU smoke (60 ticks)
    assert!(host.qa_stage_phase_count(0) > 0);
    assert_eq!(host.qa_stage_start(52, 0, 1, 1, 1, 1, 0), 1);
    let st = host.qa_stage_advance(60, 0);
    assert!(st.contains("\"ticks\":60"), "expected 60 stage ticks: {st}");
    assert!(st.contains("\"f6\":1"), "assisted stage must tap F6: {st}");
}

#[test]
#[ignore = "requires local dist/manifests/ real game assets"]
fn real_five_edition_qa_stage_and_state_json_parity() {
    let dist_dir = locate_dist_dir();
    let editions = [
        (Edition::Vanilla, 11),
        (Edition::Kate1, 11),
        (Edition::Kate2, 11),
        (Edition::Kate3, 11),
        (Edition::Ntsd, 1),
    ];

    for (ed, hero_id) in editions {
        let mut host = QaHost::new();
        load_manifest_into_host(&dist_dir, ed, &mut host, false);
        let loaded = host.qa_init(ed as i32);
        assert!(
            loaded >= 20,
            "{ed:?} should load >=20 .dat files, got {loaded}"
        );
        let phases = host.qa_stage_phase_count(0);
        assert!(phases > 0, "{ed:?} stage 0 must have phases, got {phases}");
        assert_eq!(
            host.qa_stage_start(hero_id, 0, 1, 1, 1, 0, 0),
            1,
            "{ed:?} stage 0 failed to start"
        );
        let st = host.qa_stage_advance(45, 0);
        assert!(
            st.contains("\"ticks\":45"),
            "{ed:?} stage advance expected 45 ticks: {st}"
        );
        assert!(
            st.contains("\"phase\":"),
            "{ed:?} stage advance missing phase key: {st}"
        );
        let web_json = host.build_state_json();
        assert!(
            web_json.contains("\"inBattle\":true"),
            "{ed:?} web state json should report inBattle:true: {web_json}"
        );
    }
}
