//! What a move costs while it lasts. The original asks for one thing only, whether MP is unlimited
//! (F6, `0x0044D034` in `0x0040D960`), so the end of a round changes nothing.

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb, FileDef};
use lf2_gameplay::{FrameInput, InputState, WorldState};
use lf2_testkit::dist::DistDir;
use std::collections::BTreeSet;

const START: u32 = 254;
/// Costs 5 MP each time it is entered. The key against the direction of the run ends it.
const RUN: u32 = 255;
const STOP: u32 = 70;
/// Costs 5 MP too, but whoever has none turns around (`TURN`) and is back at once.
const CIRCLE: u32 = 320;
const TURN: u32 = 319;
/// The attack key leads here from both runs, for free.
const OUT: u32 = 310;
/// Where a strike sends its victim. The next frame takes 500 MP, and that is all.
const STRUCK: u32 = 390;
/// Moves whose second frame costs 500, though more follows, and 45 with nothing to follow.
const BURST: u32 = 295;
const SHIVER: u32 = 200;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let frame = |id: u32, state: u32, wait: u32, next: i32, extra: &str| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} <frame_end>\n"
        )
    };
    let frames = [
        frame(0, 0, 3, 0, ""),
        frame(START, 3, 0, RUN as i32, ""),
        frame(
            RUN,
            3,
            0,
            RUN as i32,
            &format!("mp: -5 hit_d: {STOP} hit_a: {OUT}"),
        ),
        frame(STOP, 3, 90, 999, ""),
        frame(
            CIRCLE,
            3,
            0,
            CIRCLE as i32,
            &format!("mp: -5 hit_d: {TURN} hit_a: {OUT}"),
        ),
        frame(TURN, 3, 0, -(CIRCLE as i32), ""),
        frame(OUT, 3, 90, 999, ""),
        frame(STRUCK, 15, 0, STRUCK as i32 + 1, ""),
        frame(STRUCK + 1, 15, 2, 999, "mp: -500"),
        frame(BURST, 15, 0, BURST as i32 + 1, ""),
        frame(BURST + 1, 15, 2, BURST as i32 + 2, "mp: -500"),
        frame(BURST + 2, 15, 90, 999, ""),
        frame(SHIVER, 15, 0, SHIVER as i32 + 1, ""),
        frame(SHIVER + 1, 15, 2, 999, "mp: -45"),
    ]
    .concat();
    let dat = format!("<bmp_begin>\nname: Fighter\n<bmp_end>\n{frames}");
    vfs.write_file("data/fighter.dat", encrypt_dat(dat.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn runner(db: &AssetDb) -> WorldState {
    fighter(db, 1, START)
}

fn fighter(db: &AssetDb, id: u32, frame: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, id, 1, 600, 400, true));
    world.pool.slots[0].frame_id1 = frame;
    world
}

/// MP spent in four ticks of the run and the frame it leads to.
fn run(unlimited_mp: bool, round_counter: i32, turn_back: bool) -> (u32, u32) {
    let db = synthetic_db();
    let mut world = runner(&db);
    world.unlimited_mp = unlimited_mp;
    let mut input = FrameInput::default();
    input.slot_inputs[0] = Some(InputState {
        left: turn_back,
        ..Default::default()
    });
    for _ in 0..4 {
        world.round_counter = round_counter;
        world.step_frame(&db, &input);
    }
    let fighter = &world.pool.slots[0];
    (fighter.mp_used, fighter.frame_id1)
}

#[test]
fn a_run_costs_mp_until_f6_makes_it_free() {
    let paid = run(false, 0, false);
    assert!(paid.0 >= 15 && paid.1 == RUN, "{paid:?}");
    assert_eq!(run(false, 20, false), paid, "after the round");
    assert_eq!(run(true, 0, false), (0, RUN), "unlimited MP");
}

#[test]
fn the_key_backwards_ends_a_run_that_costs_mp() {
    assert_eq!(run(false, 0, true).1, STOP);
    assert_eq!(run(false, 20, true).1, STOP, "after the round");
    assert_eq!(run(true, 0, true).1, RUN, "unlimited MP");
}

/// The original compares with the cost as the data write it, -5, and so lets the MP go below zero.
#[test]
fn a_run_goes_on_until_it_owes_more_than_a_step_costs() {
    let db = synthetic_db();
    let mut world = runner(&db);
    // MP does not come back while someone is hidden, which keeps the sums plain.
    world.pool.slots[0].mp = 8;
    world.pool.slots[0].blink_time = -1000;
    let steps: Vec<_> = std::iter::repeat_with(|| {
        world.step_frame(&db, &FrameInput::default());
        (world.pool.slots[0].mp, world.pool.slots[0].frame_id1)
    })
    .take(4)
    .collect();
    assert_eq!(steps, [(3, RUN), (-2, RUN), (-7, RUN), (-7, STOP)]);
}

/// The MP somebody has left, and has spent, who starts with `mp` and is put into `frame` again and
/// again.
fn left_after(frame: u32, mp: i32, times: usize) -> Vec<(i32, u32)> {
    let db = synthetic_db();
    let mut world = fighter(&db, 1, frame);
    world.pool.slots[0].mp = mp;
    // Again no MP comes back.
    world.pool.slots[0].blink_time = -1000;
    let mut one = || {
        world.pool.slots[0].frame_id1 = frame;
        world.pool.slots[0].wait_counter = 0;
        for _ in 0..3 {
            world.step_frame(&db, &FrameInput::default());
        }
        let struck = &world.pool.slots[0];
        assert_eq!(struck.frame_id1, frame + 1, "it holds them all the same");
        (struck.mp, struck.mp_used)
    };
    (0..times).map(|_| one()).collect()
}

/// NTSD's Neji (18) takes 500 MP with one strike. In the original his victims owe up to 1000 and can
/// do no special move for a minute or more. Here they lose what they have.
#[test]
fn a_strike_takes_the_mp_somebody_has_and_no_more() {
    assert_eq!(left_after(STRUCK, 500, 1), [(0, 500)]);
    assert_eq!(left_after(STRUCK, 200, 3), [(0, 200); 3], "no debt adds up");
    assert_eq!(left_after(STRUCK, 0, 1), [(0, 0)]);
    let owed = left_after(STRUCK, -40, 2);
    assert_eq!(owed, [(-40, 0); 2], "nor does one from before grow");
}

#[test]
fn every_other_frame_still_costs_what_somebody_has_not_got() {
    let burst = [(-300, 500), (-800, 1000)];
    assert_eq!(left_after(BURST, 200, 2), burst);
    let shiver = [(-15, 45), (-60, 90)];
    assert_eq!(left_after(SHIVER, 30, 2), shiver);
}

/// Somebody in `frame` with `mp`, who presses attack over and over, or nothing. The frames seen in
/// the next 200 ticks.
fn frames_seen(frame: u32, mp: i32, presses: bool) -> Vec<u32> {
    frames_seen_of(&synthetic_db(), 1, frame, mp, presses)
}

fn frames_seen_of(db: &AssetDb, id: u32, frame: u32, mp: i32, presses: bool) -> Vec<u32> {
    let mut world = fighter(db, id, frame);
    world.pool.slots[0].mp = mp;
    (0..200)
        .map(|tick| {
            let mut input = FrameInput::default();
            input.slot_inputs[0] = Some(InputState {
                attack: presses && tick % 4 < 2,
                ..Default::default()
            });
            world.step_frame(db, &input);
            world.pool.slots[0].frame_id1
        })
        .collect()
}

/// In the original no key works while MP is owed, not even for a frame that costs nothing.
#[test]
fn whoever_owes_mp_cannot_leave_a_run_with_a_key() {
    assert!(frames_seen(RUN, 100, true).contains(&OUT));
    let seen = frames_seen(RUN, -3, true);
    assert!(!seen.contains(&OUT) && seen.contains(&STOP), "{seen:?}");
}

/// NTSD's Kiba (12) would run as a dog for the rest of the match. The original lets him.
#[test]
fn a_run_that_leads_back_into_itself_can_be_left_while_mp_is_owed() {
    let seen = frames_seen(CIRCLE, 0, false);
    assert!(
        seen.iter().all(|frame| [CIRCLE, TURN].contains(frame)),
        "nothing else ends it: {seen:?}"
    );
    assert!(frames_seen(CIRCLE, 0, true).contains(&OUT));
    assert!(frames_seen(CIRCLE, -10, true).contains(&OUT));
}

/// Whether a way leads back to `start` for somebody who cannot pay for it, before the move is over.
/// Where another frame on the way costs MP, paying for it and not paying both count.
fn comes_back_without_mp(file: &FileDef, start: u32) -> bool {
    let get = |id: u32| file.frames.get(id as usize);
    let cannot_pay = |id: u32| get(id).filter(|f| f.mp < 0).map(|f| f.hit_d);
    let mut seen = BTreeSet::new();
    let mut ahead: Vec<u32> = cannot_pay(start).into_iter().collect();
    while let Some(id) = ahead.pop() {
        if id == start {
            return true;
        }
        // Whoever stands or walks is free again.
        if let Some(frame) = get(id).filter(|f| f.state > 1 && seen.insert(id)) {
            let next = frame.next.unsigned_abs();
            ahead.push(next);
            ahead.extend(cannot_pay(next));
        }
    }
    false
}

/// Run via: `cargo test -p lf2-gameplay --release --test mp_cost -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn only_kiba_runs_in_circles_without_mp() {
    let dist = DistDir::locate();
    let mut found = Vec::new();
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        for file in &db.files {
            let back = (0..400).filter(|&frame| comes_back_without_mp(file, frame));
            found.extend(back.map(|frame| (edition, file.id, frame)));
        }
    }
    let run = (320..=325).chain(344..=346);
    assert_eq!(
        found,
        run.map(|frame| (Edition::Ntsd, 12, frame))
            .collect::<Vec<_>>()
    );
    // Each of these leads whoever cannot pay to one of two frames. From 334 on the way back costs MP
    // in every frame, so they stand up right away. From 319 they never do.
    let db = dist.load_edition_db(Edition::Ntsd);
    let kiba = db.file_by_id(12).unwrap().1;
    for (_, id, frame) in found {
        let out = kiba.frames.get(frame as usize).unwrap().hit_d;
        assert_eq!(out, if frame <= 325 { 319 } else { 334 }, "{frame}");
        let stays = !frames_seen_of(&db, id, out, -50, false).contains(&0);
        assert_eq!(stays, out == 319, "{frame}");
        // The attack key leads to a bite, and jumping from there out of the run.
        assert!(!stays || frames_seen_of(&db, id, out, -50, true).contains(&310));
    }
}

/// Everybody led into each of their frames that cost MP, once with a full bar and once with nothing.
/// Only in NTSD, and only where Neji's strike sends them (391), do they pay what they have and owe
/// nothing. Run like the one above.
#[test]
#[ignore = "needs the real game data in dist/"]
fn only_a_strike_in_ntsd_leaves_no_debt() {
    let dist = DistDir::locate();
    let (mut spared, mut owing, mut expected) = (Vec::new(), 0, Vec::new());
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        for file in db.files.iter().filter(|file| file.obj_type == 0) {
            let get = |id: u32| file.frames.get(id as usize);
            let costs = |id: &u32| get(*id).is_some_and(|frame| frame.mp < 0);
            for costly in (0..400).filter(costs) {
                let leads = |id: &u32| get(*id).is_some_and(|f| f.next.unsigned_abs() == costly);
                let left_of = |mp: i32| {
                    (0..400).filter(leads).find_map(|before| {
                        let mut world = fighter(&db, file.id, before);
                        world.pool.slots[0].mp = mp;
                        world.pool.slots[0].blink_time = -1000;
                        (0..60).find_map(|_| {
                            world.step_frame(&db, &FrameInput::default());
                            let one = &world.pool.slots[0];
                            (one.frame_id1 == costly).then_some(one.mp)
                        })
                    })
                };
                // Some frames are also entered in ways that cost nothing.
                if left_of(500).is_some_and(|left| left < 500) {
                    match left_of(0) {
                        Some(0) => spared.push((edition, file.id, costly)),
                        _ => owing += 1,
                    }
                }
            }
            // Neji himself is taken for held while he is struck, and drops out of it.
            if edition == Edition::Ntsd && get(391).is_some_and(|f| f.mp == -500) && file.id != 18 {
                expected.push((edition, file.id, 391));
            }
        }
    }
    assert_eq!(spared, expected);
    assert!(expected.len() > 30 && owing > 500, "{owing}");
}

/// By keys alone: Neji (18) walks up to somebody who stands there and strikes three times, with
/// defend, forward and jump. Run like the one above.
#[test]
#[ignore = "needs the real game data in dist/"]
fn a_player_who_strikes_again_and_again_leaves_no_debt() {
    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    let mut world = fighter(&db, 18, 0);
    assert!(world.spawn_fighter(&db, 1, 1, 2, 660, 400, true));
    let (mut strikes, mut lowest, mut since, mut was) = (0, 500, 99, 0);
    for _ in 0..1200 {
        let (neji, victim) = (world.pool.slots[0], world.pool.slots[1]);
        let to_the_right = victim.x > neji.x;
        let faces = (neji.facing == FACING_RIGHT) == to_the_right;
        let close = victim.x.abs_diff(neji.x) <= 60;
        let mut keys = InputState::default();
        if since > 12 && (9..=11).contains(&neji.frame_id1) {
            // The key against the direction ends a run.
            keys.left = neji.facing == FACING_RIGHT;
            keys.right = !keys.left;
        } else if since > 12 && neji.frame_id1 < 9 && victim.frame_id1 < 4 {
            if close && faces && neji.frame_id1 < 4 {
                since = 0;
            } else if !close || !faces {
                (keys.right, keys.left) = (to_the_right, !to_the_right);
            }
        }
        if since <= 12 {
            keys.defend = since < 2;
            let forward = (2..4).contains(&since);
            keys.right = forward && neji.facing == FACING_RIGHT;
            keys.left = forward && neji.facing != FACING_RIGHT;
            keys.jump = (4..6).contains(&since);
        }
        since += 1;
        let mut input = FrameInput::default();
        (input.slot_inputs[0], input.slot_inputs[1]) = (Some(keys), Some(InputState::default()));
        world.step_frame(&db, &input);
        let victim = &world.pool.slots[1];
        strikes += u32::from(victim.frame_id1 == 391 && was != 391);
        (was, lowest) = (victim.frame_id1, lowest.min(victim.mp));
    }
    assert!(strikes >= 3, "{strikes}");
    assert_eq!(lowest, 0);
}

/// By keys alone: defend, down and attack make Kiba (12) run as a dog, a bite just before the MP is
/// spent leads into the circle. Run like the one above.
#[test]
#[ignore = "needs the real game data in dist/"]
fn a_player_can_stop_kiba_while_he_owes_mp() {
    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    let circling = |frame: &u32| [319, 320].contains(frame);
    let step = |world: &mut WorldState, kiba: InputState, opponent: InputState| {
        let mut input = FrameInput::default();
        (input.slot_inputs[0], input.slot_inputs[1]) = (Some(kiba), Some(opponent));
        world.step_frame(&db, &input);
    };
    let idle = InputState::default;
    let run = |jumps: bool| {
        let mut world = fighter(&db, 12, 0);
        assert!(world.spawn_fighter(&db, 1, 1, 2, 60, 400, true));
        // As at the start of a match. He waits until it is enough for the run and a bite.
        world.pool.slots[0].mp = 200;
        while world.pool.slots[0].mp < 222 {
            step(&mut world, idle(), idle());
        }
        let frames: Vec<u32> = (0..500)
            .map(|tick| {
                let keys = InputState {
                    defend: (0..2).contains(&tick),
                    down: (1..3).contains(&tick),
                    attack: (2..4).contains(&tick) || (156..158).contains(&tick),
                    jump: jumps && (231..260).contains(&tick) && (tick - 231) % 12 < 2,
                    ..Default::default()
                };
                step(&mut world, keys, idle());
                world.pool.slots[0].frame_id1
            })
            .collect();
        (world, frames)
    };

    let (world, frames) = run(false);
    assert!(world.pool.slots[0].mp < 0, "{:?}", &frames[150..]);
    assert!(frames[200..].iter().all(circling), "{:?}", &frames[150..]);

    let (mut world, frames) = run(true);
    assert!(circling(&frames[230]));
    assert!(frames[499] < 4, "he stands: {:?}", &frames[230..]);
    // And whoever stands can be hit.
    let kiba = &world.pool.slots[0];
    let (hp, x, z) = (kiba.hp, kiba.x - 40, kiba.z);
    let opponent = &mut world.pool.slots[1];
    (opponent.x, opponent.z, opponent.facing) = (x, z, FACING_RIGHT);
    (opponent.x_position, opponent.z_position) = (f64::from(x), f64::from(z));
    for tick in 0..60 {
        let attack = tick % 6 < 2;
        step(&mut world, idle(), InputState { attack, ..idle() });
    }
    assert!(world.pool.slots[0].hp < hp);
}
