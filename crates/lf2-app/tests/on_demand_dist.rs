//! Real matches on a slow connection: the page loads what holds the match up, and little else.
//!
//! Needs `dist/`; run with `cargo test -p lf2-app --release -- --ignored`.

use lf2_app::asset_query::AssetLayers;
use lf2_app::Lf2App;
use lf2_core::{to_lower_posix_path, CtrlAction, Edition};
use lf2_testkit::dist::DistDir;
use serde_json::Value;
use std::collections::BTreeMap;

const TICK_MS: f64 = 33.0;
const TICKS: usize = 1500;
/// A file that is needed right away takes this many frames.
const DELAY: usize = 5;

struct Match {
    app: Lf2App,
    server: BTreeMap<String, Vec<u8>>,
    /// How often the match stood still for files, and how many it waited for.
    waits: Vec<usize>,
}

impl Match {
    fn new(edition: Edition, server: &BTreeMap<String, Vec<u8>>, layers: &AssetLayers) -> Self {
        let mut app = Lf2App::new(edition, true);
        for (path, bytes) in server.iter().filter(|(path, _)| !layers.is_on_demand(path)) {
            app.vfs.write_file(path, bytes.clone());
        }
        assert!(app.load_edition_internal(edition, true) > 0);
        let names: Vec<&str> = server.keys().map(String::as_str).collect();
        assert!(app.expect_files(&names.join("\n")) > 300);
        Self {
            app,
            server: server.clone(),
            waits: Vec::new(),
        }
    }

    fn deliver(&mut self, paths: &[String]) {
        for path in paths {
            self.app.vfs.write_file(path, self.server[path].clone());
        }
    }

    /// Goes through the Loading scene like the page: only the files that are missing.
    fn load(&mut self) {
        let mut frames = 0;
        if self.app.waits_for_files() {
            self.waits.push(self.app.missing_files().count());
        }
        while self.app.is_prewarming() {
            frames += 1;
            assert!(frames < 5000, "loading never ends");
            if frames % DELAY == 0 {
                let missing: Vec<String> = self.app.missing_files().map(str::to_string).collect();
                self.deliver(&missing);
            }
            self.app.tick_with_dt_ms(TICK_MS);
        }
    }

    /// One file of those that come later.
    fn load_ahead(&mut self) {
        let wanted: Value = serde_json::from_str(&self.app.wanted_files_json()).unwrap();
        if let Some(path) = wanted["next"][0]["paths"][0].as_str() {
            self.deliver(&[path.to_string()]);
        }
    }
}

fn play(app: &mut Lf2App, tick: usize, is_stage: bool) {
    let keys = app.router.control_cfg.players[0].keys;
    for (action, at) in [(CtrlAction::Attack, 0), (CtrlAction::Jump, 7)] {
        let key = keys[action as usize] as u8;
        match tick % 15 {
            n if n == at => app.send_vk_down(key),
            n if n == at + 2 => app.send_vk_up(key),
            _ => {}
        }
    }
    let goal = app.world.bg_width;
    let player = &mut app.world.pool.slots[0];
    (player.hp, player.dark_hp, player.mp) = (500, 500, 500);
    if is_stage && tick % 40 == 39 {
        (player.x, player.x_position) = (goal, f64::from(goal));
        for enemy in app.world.pool.slots.iter_mut().skip(20) {
            if enemy.team == 5 {
                (enemy.hp, enemy.reserve) = (0, 0);
            }
        }
    }
}

/// Plays the same match twice, once with every file from the beginning.
fn compare(edition: Edition, battles: &[(bool, i32, i32)]) {
    let dist = DistDir::locate();
    let manifest = dist.manifest(edition);
    let entries = manifest.entries.iter();
    let server: BTreeMap<String, Vec<u8>> = entries
        .filter(|e| {
            [".bmp", ".dat", ".txt", ".wav"]
                .iter()
                .any(|x| e.logical_path.ends_with(x))
        })
        .map(|e| (to_lower_posix_path(&e.logical_path), dist.read(e)))
        .collect();
    let layers = AssetLayers::compute(&dist.load_edition_db(edition));
    let mut full = Lf2App::new(edition, true);
    for (path, bytes) in &server {
        full.vfs.write_file(path, bytes.clone());
    }
    assert!(full.load_edition_internal(edition, true) > 0);
    full.set_prewarm_enabled(false);

    let mut slow = Match::new(edition, &server, &layers);
    for &(is_stage, p1, other) in battles {
        for app in [&mut slow.app, &mut full] {
            if is_stage {
                app.quick_stage(p1, other);
            } else {
                app.quick_vs(p1, other, 2);
            }
        }
        let mut stages = Vec::new();
        for tick in 0..TICKS {
            play(&mut slow.app, tick, is_stage);
            // The frame that ends the Loading scene also runs a tick.
            if slow.app.is_prewarming() {
                slow.load();
            } else {
                slow.app.tick_with_dt_ms(TICK_MS);
            }
            play(&mut full, tick, is_stage);
            full.tick_with_dt_ms(TICK_MS);
            if tick % 20 == 0 {
                slow.load_ahead();
            }
            let (a, b) = (slow.app.world.state_hash64(), full.world.state_hash64());
            assert_eq!(a, b, "{edition:?} {p1} {other} tick {tick}");
            let stage = slow.app.world.stage_runtime.current_stage_id;
            if stages.last() != Some(&stage) {
                stages.push(stage);
            }
        }
        println!(
            "{edition:?} {p1} {other}: stages {stages:?}, waited for {:?} files",
            slow.waits
        );
        assert!(!slow.waits.is_empty(), "nothing was missing");
        assert!(!is_stage || stages.len() > 1, "never got to the next stage");
        slow.waits.clear();
        slow.app.return_to_menu();
        full.return_to_menu();
    }
}

#[test]
#[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
fn vanilla_is_the_same_on_a_slow_connection() {
    compare(Edition::Vanilla, &[(false, 11, 8), (true, 11, 100)]);
}

#[test]
#[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
fn kate_is_the_same_on_a_slow_connection() {
    compare(Edition::Kate1, &[(true, 7, 100)]);
    compare(Edition::Kate2, &[(false, 34, 8), (true, 7, 110)]);
    // Its first chapters take minutes before they lead anywhere.
    compare(Edition::Kate3, &[(true, 1, 130)]);
}

#[test]
#[ignore = "needs local dist/ with all five editions (or LF2_DIST_DIR)"]
fn ntsd_is_the_same_on_a_slow_connection() {
    compare(Edition::Ntsd, &[(false, 2, 11), (true, 2, 100)]);
}
