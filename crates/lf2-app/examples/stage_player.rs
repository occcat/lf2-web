//! Plays stages of the port for `tools/original_parity/play.cjs`, one line on stdin per tick.
//!
//! `start <edition> <stage> <character> <seed> <difficulty> <phase, or -> [<other characters>...]`
//! begins a match, `<mask>` plays a tick with these keys of the first player held (from bit 0: up,
//! down, left, right, attack, jump, defend). Every line is answered with one line that shows the
//! state, see `show`.

use lf2_app::{Lf2App, KEY_DOWN, KEY_UP};
use lf2_core::{CtrlAction, Edition, MAX_OBJECTS};
use lf2_testkit::dist::DistDir;
use std::io::{BufRead, Write};

const KEYS: [CtrlAction; 7] = [
    CtrlAction::Up,
    CtrlAction::Down,
    CtrlAction::Left,
    CtrlAction::Right,
    CtrlAction::Attack,
    CtrlAction::Jump,
    CtrlAction::Defend,
];

/// `[tick, stage, phase, exit, cleared, round, bound, draws, objects]` as JSON. `FIELDS` in
/// `play.cjs` names the numbers of an object.
fn show(app: &Lf2App, tick: u32) -> String {
    let world = &app.world;
    let db = app.db.as_ref().unwrap();
    let stage = &world.stage_runtime;
    let objects = (0..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]);
    let objects = objects.filter_map(|slot| {
        let o = &world.pool.slots[slot];
        let file = db.file(o.file_idx)?;
        let frame = file.frames.get(o.frame_id1 as usize);
        let numbers = [
            slot as i32,
            file.id as i32,
            file.obj_type as i32,
            o.team as i32,
            o.x,
            o.y,
            o.z,
            o.frame_id1 as i32,
            i32::from(o.facing != 0),
            frame.map_or(-1, |f| f.state as i32),
            o.hp,
            o.mp,
            o.weapon_type,
        ];
        Some(format!("{numbers:?}"))
    });
    format!(
        "[{tick},{},{},{},{},{},{},{},[{}]]",
        stage.current_stage_id,
        stage.current_phase as i32,
        i32::from(world.stage_exit_open),
        i32::from(stage.cleared),
        world.round_counter,
        world.stage_player_x_bound,
        world.rng.index_j(),
        objects.collect::<Vec<_>>().join(","),
    )
}

struct Player {
    app: Lf2App,
    loaded: Option<Edition>,
}

impl Player {
    fn start(&mut self, words: &[&str]) {
        let edition = *Edition::ALL
            .iter()
            .find(|e| e.as_str() == words[0])
            .expect("edition");
        if self.loaded != Some(edition) {
            self.app = Lf2App::new(edition, true);
            DistDir::locate().load_into(edition, &["dat", "txt"], &mut self.app.vfs);
            assert!(self.app.load_edition_internal(edition, false) > 0);
            self.loaded = Some(edition);
        }
        let number = |word: &str| word.parse::<i32>().expect("a number");
        let [stage, character, seed, difficulty] = [1, 2, 3, 4].map(|n| number(words[n]));
        let app = &mut self.app;
        app.reset_input();
        app.world.stage_runtime.reset_hero_bag();
        app.world.rng.reset();
        let table = *app.world.rng.table();
        let seed = seed as u32;
        app.router.char_select.difficulty = difficulty;
        app.world.difficulty = difficulty;
        app.quick_stage(character, stage + 100);
        assert!(app.in_battle(), "stage {stage} did not begin");
        // After the match began, so that the original can start with the same draws.
        let (i, j) = (seed.wrapping_mul(83), seed.wrapping_mul(211));
        app.world.rng.load_table(&table, i, j);
        if words[5] != "-" {
            app.world.stage_runtime.current_phase = (number(words[5]) - 1) as _;
            app.world.stage_runtime.phase_spawned = true;
        }
        // More players, who do nothing.
        for (n, id) in words[6..].iter().enumerate() {
            let mut o = app.world.pool.slots[0];
            let file = app.db.as_ref().unwrap().file_idx_by_id(number(id) as u32);
            o.file_idx = file.expect("character");
            (o.x, o.z) = (75 + 10 * n as i32, 410 + 20 * n as i32);
            (o.x_position, o.z_position) = (f64::from(o.x), f64::from(o.z));
            o.owner = (n + 1) as _;
            app.world.pool.slots[n + 1] = o;
            app.world.pool.exists[n + 1] = true;
        }
    }

    fn step(&mut self, mask: u32) {
        let router = &mut self.app.router;
        for (bit, action) in KEYS.into_iter().enumerate() {
            let key = router.control_cfg.players[0].keys[action as usize] as usize;
            let held = mask >> bit & 1 == 1;
            router.input.key_states[key] = if held { KEY_DOWN } else { KEY_UP };
        }
        self.app.step_one_tick();
    }
}

fn main() {
    let app = Lf2App::new(Edition::Vanilla, true);
    let mut player = Player { app, loaded: None };
    let mut tick = 0;
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let words: Vec<&str> = line.split_whitespace().collect();
        if words[0] == "start" {
            player.start(&words[1..]);
            tick = 0;
        } else {
            player.step(words[0].parse().expect("a key mask"));
            tick += 1;
        }
        writeln!(out, "{}", show(&player.app, tick)).unwrap();
        out.flush().unwrap();
    }
}
