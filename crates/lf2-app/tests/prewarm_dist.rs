//! The prewarm set checked against the real editions: a battle that has loaded must not decode
//! anything any more, whatever the fighters do.
//!
//! Needs `dist/`; run with `cargo test -p lf2-app --release -- --ignored`.

use lf2_app::Lf2App;
use lf2_core::{CtrlAction, Edition};
use lf2_testkit::dist::DistDir;

const TICK_MS: f64 = 33.0;
const TICKS: usize = 900;

/// Taps player 1's special moves in turn and walks back and forth between them.
fn drive(app: &mut Lf2App, tick: usize) {
    use CtrlAction::{Attack, Defend, Down, Jump, Left, Right, Up};
    const MOVES: [[CtrlAction; 3]; 7] = [
        [Defend, Right, Attack],
        [Defend, Up, Attack],
        [Defend, Down, Attack],
        [Defend, Right, Jump],
        [Defend, Up, Jump],
        [Defend, Down, Jump],
        [Defend, Jump, Attack],
    ];
    let (round, step) = (tick / 40, tick % 40);
    let held = match step {
        0..=5 => Some(MOVES[round % MOVES.len()][step / 2]),
        12..=24 if round % 3 == 2 => Some(Left),
        12..=24 => Some(Right),
        28..=30 => Some(Attack),
        _ => None,
    };
    let keys = app.router.control_cfg.players[0].keys;
    for action in [Up, Down, Left, Right, Attack, Jump, Defend] {
        let key = keys[action as usize] as u8;
        if held.is_some_and(|h| h as usize == action as usize) {
            app.send_vk_down(key);
        } else {
            app.send_vk_up(key);
        }
    }
    if tick.is_multiple_of(30) {
        for slot in 0..2 {
            let fighter = &mut app.world.pool.slots[slot];
            (fighter.hp, fighter.dark_hp, fighter.mp) = (500, 500, 500);
        }
    }
}

/// Clears the running stage phase now and then so that every wave gets its turn.
fn advance_stage(app: &mut Lf2App) {
    for enemy in app.world.pool.slots.iter_mut().skip(20) {
        if enemy.team == 5 {
            (enemy.hp, enemy.reserve) = (0, 0);
        }
    }
    let goal = app.world.bg_width - 100;
    let player = &mut app.world.pool.slots[0];
    (player.x, player.x_position) = (goal, f64::from(goal));
}

fn decoded(app: &Lf2App) -> (u64, usize) {
    (app.renderer.cache.last_serial(), app.audio.loaded_count())
}

fn check(edition: Edition, battles: &[(&str, i32, i32, i32)]) {
    let mut app = Lf2App::new(edition, true);
    DistDir::locate().load_into(edition, &["bmp", "dat", "txt", "wav"], &mut app.vfs);
    assert!(app.load_edition_internal(edition, true) > 0);
    for (battle, &(mode, p1, p2, map)) in battles.iter().enumerate() {
        match mode {
            "stage" => app.quick_stage(p1, map),
            _ => app.quick_vs(p1, p2, map),
        }
        let name = format!("{edition:?} {mode} {p1} {p2} {map}");
        // Later battles may find everything decoded by the earlier ones.
        assert!(battle > 0 || app.is_prewarming(), "{name}");
        let mut late = Vec::new();
        let mut tick = 0;
        while tick < TICKS {
            if app.is_prewarming() {
                app.tick_with_dt_ms(TICK_MS);
                continue;
            }
            drive(&mut app, tick);
            if mode == "stage" && tick % 150 == 149 {
                advance_stage(&mut app);
            }
            let before = decoded(&app);
            app.tick_with_dt_ms(TICK_MS);
            // A stage chapter that just ended goes through Loading again.
            if !app.is_prewarming() && decoded(&app) != before {
                let textures = app.renderer.cache.ready_since(before.0);
                let paths = textures.iter().map(|(_, entry)| entry.path.clone());
                late.push((tick, paths.collect::<Vec<_>>()));
            }
            tick += 1;
        }
        assert!(
            late.is_empty(),
            "{name} decoded during the battle: {late:?}"
        );
        app.return_to_menu();
    }
}

#[test]
#[ignore = "requires dist/"]
fn vanilla_battles_decode_nothing() {
    let battles = [("vs", 11, 51, 2), ("vs", 50, 52, 7), ("stage", 11, 0, 0)];
    check(Edition::Vanilla, &battles);
}

#[test]
#[ignore = "requires dist/"]
fn kate_battles_decode_nothing() {
    check(Edition::Kate1, &[("vs", 7, 51, 2), ("stage", 7, 0, 0)]);
    check(Edition::Kate2, &[("vs", 34, 8, 2), ("stage", 7, 0, 146)]);
    check(Edition::Kate3, &[("vs", 34, 8, 2), ("stage", 7, 0, 150)]);
}

#[test]
#[ignore = "requires dist/"]
fn ntsd_battles_decode_nothing() {
    let battles = [
        ("vs", 2, 11, 14),
        ("vs", 9, 50, 5),
        ("vs", 52, 38, 14),
        ("stage", 2, 0, 0),
    ];
    check(Edition::Ntsd, &battles);
}
