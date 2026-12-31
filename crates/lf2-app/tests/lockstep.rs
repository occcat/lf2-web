//! An online room runs the same match on every client, one tick at a time.

use lf2_app::Lf2App;
use lf2_core::{Edition, VirtualKey, GUEST_ID_SPAN};
use lf2_data::{encrypt_dat, guest_path};
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use lf2_testkit::synthetic::synthetic_vfs;

const FIREN: u32 = 7;
const FREEZE: u32 = 8;
const DAVIS: u32 = 11;
const COMPUTER: u32 = 1 << 24;
/// A fighter of the first guest. The one of the second guest is twice that.
const GUEST: u32 = 1 << 25;

fn app() -> Lf2App {
    app_with_guests("")
}

/// The guests are the same small edition again, so everybody is there once more.
fn app_with_guests(guests: &str) -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    app.set_guests(guests);
    for guest in guests.split(',').filter_map(Edition::from_key) {
        for (path, bytes) in synthetic_vfs().iter() {
            app.vfs.write_file(&guest_path(guest, path), bytes);
        }
    }
    let stages: String = [0, 50]
        .map(|id| {
            format!("<stage> id: {id}\n<phase> bound: 1200\n  id: 5 hp: 100 times: 3 ratio: 1\n<phase_end>\n<stage_end>\n")
        })
        .concat();
    app.vfs
        .write_file("data/stage.dat", encrypt_dat(stages.as_bytes()));
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    app
}

/// Plays on, with keys that move the first player about and make them fight.
fn play_locally(app: &mut Lf2App, ticks: usize) {
    for tick in 0..ticks {
        for (key, period) in [(b'D', 40), (b'J', 6), (b'K', 14), (b'L', 22)] {
            if tick % period < period / 2 {
                app.send_vk_down(key);
            } else {
                app.send_vk_up(key);
            }
        }
        app.step_one_tick();
    }
    assert!(app.in_battle());
}

/// The buttons of a player at a tick. Both clients receive the same ones.
fn buttons(player: u32, tick: u32) -> u32 {
    let held = (tick / 8 + 3 * player).wrapping_mul(0x9E37_79B1) >> 25;
    held << 1
}

/// Runs a match on both clients and compares them before it starts and after every tick.
fn assert_in_step(clients: &mut [Lf2App; 2], mode: i32, map: i32, slots: [u32; 8]) {
    for (seat, app) in clients.iter_mut().enumerate() {
        assert!(app.online_begin(mode, map, 1, 0xF00D, seat as i32, slots));
    }
    for tick in 0..=600 {
        if tick > 0 {
            let actions = [buttons(0, tick), buttons(1, tick), 0, 0];
            let [a, b] = clients.each_mut().map(|app| app.online_step(tick, actions));
            assert_eq!(a, b, "mode {mode}, tick {tick}");
            if a != 1 {
                break;
            }
        }
        let [a, b] = clients.each_ref().map(|app| {
            let world = &app.world;
            (world.tick_count, world.state_hash64(), app.online_hash())
        });
        assert_eq!(a, b, "mode {mode}, tick {tick}");
    }
    assert!(clients[0].world.tick_count > 100);
}

/// Neither client may bring anything along that the other one does not have.
#[test]
fn a_match_is_the_same_whatever_the_players_did_before() {
    let mut clients = [app(), app()];
    let [versus, stage] = &mut clients;
    versus.set_random_seed(1);
    stage.set_random_seed(2);
    versus.quick_vs(FIREN as i32, FREEZE as i32, 0);
    play_locally(versus, 300);
    stage.quick_stage(DAVIS as i32, 100);
    stage.send_vk_down(VirtualKey::F8.as_u8());
    play_locally(stage, 500);
    // One goes back to the menu, the other one joins right out of the match.
    versus.return_to_menu();

    let team = |character: u32, team: u32| character | team << 16;
    let versus = [
        team(DAVIS, 1),
        team(FREEZE, 2),
        team(FIREN, 1) | COMPUTER,
        0,
        team(DAVIS, 2) | COMPUTER,
        0,
        0,
        0,
    ];
    let allies = [
        team(DAVIS, 1),
        team(FREEZE, 1),
        team(FIREN, 1) | COMPUTER,
        0,
        0,
        0,
        0,
        0,
    ];
    // Each match is also what the next one must not notice, but that is the same on both sides.
    for (mode, map, slots) in [(0, 0, versus), (1, 0, allies), (2, 50, allies)] {
        assert_in_step(&mut clients, mode, map, slots);
    }
}

/// The ids of those who are there, in the order of the slots.
fn ids(app: &Lf2App) -> Vec<u32> {
    let (db, pool) = (app.db.as_ref().unwrap(), &app.world.pool);
    let there = (0..pool.exists.len()).filter(|&slot| pool.exists[slot]);
    let files = there.map(|slot| db.file(pool.slots[slot].file_idx).unwrap());
    files.map(|file| file.id).collect()
}

/// The number at a seat is that of the edition that the fighter comes from.
#[test]
fn a_seat_says_which_edition_its_fighter_comes_from() {
    let mut clients = ["ntsd,ver3", "ntsd,ver3"].map(app_with_guests);
    let slots = [
        DAVIS | 1 << 16 | GUEST,
        DAVIS | 1 << 16,
        FREEZE | 1 << 16 | COMPUTER | (2 * GUEST),
        0,
        0,
        0,
        0,
        0,
    ];
    let expected = [GUEST_ID_SPAN + DAVIS, DAVIS, 2 * GUEST_ID_SPAN + FREEZE];
    // The stage and its enemies are those of the host.
    for (mode, map) in [(1, 0), (2, 50)] {
        assert_in_step(&mut clients, mode, map, slots);
        for app in &clients {
            assert_eq!(ids(app)[..3], expected);
            assert!(ids(app)[3..].iter().all(|&id| id < GUEST_ID_SPAN));
        }
    }
    let mut versus = slots;
    versus[1] = DAVIS | 2 << 16;
    assert_in_step(&mut clients, 0, 0, versus);

    // The seat only has a number for the guest, so the relay keeps those apart who count the same
    // guests another way around.
    let build = clients[0].online_build();
    assert_eq!(build, clients[1].online_build());
    assert_ne!(build, app_with_guests("ver3,ntsd").online_build());
    assert_ne!(build, app_with_guests("ntsd").online_build());
}

#[test]
fn a_match_with_an_unknown_fighter_does_not_begin() {
    let begins = |app: &mut Lf2App, fighter: u32| {
        let slots = [DAVIS | 1 << 16, fighter | 1 << 16, 0, 0, 0, 0, 0, 0];
        app.online_begin(1, 0, 1, 7, 0, slots)
    };
    let mut app = app_with_guests("ntsd");
    let unknown = [
        999,
        999 | GUEST,
        // There is no second guest, and nothing is known of the last four bits.
        DAVIS | (2 * GUEST),
        DAVIS | (7 * GUEST),
        DAVIS | 1 << 28,
        DAVIS | 1 << 31,
    ];
    for fighter in unknown {
        assert!(!begins(&mut app, fighter), "{fighter:#x}");
        assert!(!app.online.active && !app.in_battle());
    }
    assert!(begins(&mut app, DAVIS | GUEST));
    assert!(
        !begins(&mut self::app(), DAVIS | GUEST),
        "without the guest"
    );
}

/// Kate's people and those of NTSD go through stages together, on two computers. The stages are those
/// of one edition or of the other.
#[test]
#[ignore = "requires dist/"]
fn real_guests_and_hosts_play_stages_together() {
    let dist = DistDir::locate();
    std::thread::scope(|scope| {
        for (host, guest) in [
            (Edition::Kate3, Edition::Ntsd),
            (Edition::Ntsd, Edition::Kate3),
        ] {
            let dist = &dist;
            scope.spawn(move || {
                let mut clients = [(); 2].map(|()| {
                    let mut app = Lf2App::new(host, true);
                    dist.load_into(host, DATA_EXTENSIONS, &mut app.vfs);
                    dist.load_guest_into(guest, DATA_EXTENSIONS, &mut app.vfs);
                    app.set_guests(guest.as_str());
                    assert!(app.load_edition_internal(host, false) > 0);
                    app
                });
                let team = |fighter: u32| fighter | 1 << 16;
                let theirs: Vec<u32> = {
                    let roster = &clients[0].db.as_ref().unwrap().roster;
                    let guests = roster.iter().filter(|entry| entry.id != u32::MAX);
                    let ids = guests.filter_map(|entry| entry.id.checked_sub(GUEST_ID_SPAN));
                    ids.collect()
                };
                assert!(theirs.len() > 20);
                // Two of them at a time, next to one of the host and a computer, so that everybody
                // gets a turn.
                let maps = [(1, 0), (1, 10), (1, 20), (2, 50)];
                for (n, pair) in theirs.chunks(2).enumerate() {
                    let first = team(pair[0]) | GUEST;
                    let last = team(*pair.last().unwrap()) | GUEST | COMPUTER;
                    let (mode, map) = maps[n % maps.len()];
                    let slots = [first, team(6), last, 0, 0, 0, 0, 0];
                    assert_in_step(&mut clients, mode, map, slots);
                }
            });
        }
    });
}

/// Frames that wait for their time are the same frames. Each one can be compared, also when several
/// are played at once, and it does not matter that another client plays them as they arrive.
#[test]
fn a_match_that_is_played_evenly_stays_in_step() {
    let mut clients = [app(), app()];
    let slots = [DAVIS | 1 << 16, FREEZE | 2 << 16, 0, 0, 0, 0, 0, 0];
    for (seat, app) in clients.iter_mut().enumerate() {
        assert!(app.online_begin(0, 0, 1, 0xF00D, seat as i32, slots));
    }
    let [even, direct] = &mut clients;
    assert!(
        !even.online_receive(2, [0; 4], 0.0),
        "the first one is missing"
    );
    even.online_pace(true);
    let mut states = vec![(direct.world.state_hash64(), direct.online_hash())];
    let (mut played, mut most_at_once) = (0, 0);
    let mut play = |app: &mut Lf2App, states: &[(u64, u32)], now: f64| {
        let before = played;
        loop {
            match app.online_play(now) {
                0 => break,
                result => assert_eq!(result, 1),
            }
            played += 1;
            let state = (app.world.state_hash64(), app.online_hash());
            assert_eq!(state, states[played], "tick {played}");
        }
        most_at_once = most_at_once.max(played - before);
        app.tick_with_dt_ms(1.0);
        played
    };
    let (mut now, mut waited) = (0.0, false);
    for tick in 1..=600u32 {
        let actions = [buttons(0, tick), buttons(1, tick), 0, 0];
        assert_eq!(direct.online_step(tick, actions), 1);
        states.push((direct.world.state_hash64(), direct.online_hash()));

        // Every tenth frame is late, and once there is a break. What was sent meanwhile follows.
        let late = match tick {
            300 => 400.0,
            _ => f64::from(tick % 10 / 9) * 25.0,
        };
        let arrival = (f64::from(tick) * 33.0 + late).max(now);
        while now + 8.0 < arrival {
            now += 8.0;
            play(even, &states, now);
        }
        now = arrival;
        assert!(even.online_receive(tick, actions, now));
        assert!(!even.online_receive(tick, actions, now), "each frame once");
        // The host finds all that came after the break at once.
        if !(300..310).contains(&tick) {
            waited |= play(even, &states, now) < tick as usize;
        }
    }
    assert!(waited, "nothing was put off");
    // Without pacing the rest is due at once, for example in a page that gets hidden.
    even.online_pace(false);
    assert_eq!(play(even, &states, now), 600);
    assert!(most_at_once > 5, "the break left only two frames to wait");
}

/// The relay may be some frames ahead of the end of a match.
#[test]
fn nothing_is_played_after_the_result() {
    let mut app = app();
    let slots = [DAVIS | 1 << 16, FREEZE | 2 << 16, 0, 0, 0, 0, 0, 0];
    assert!(app.online_begin(0, 0, 1, 7, 0, slots));
    app.world.pool.slots[1].hp = 0;
    // A versus match ends when the host has not said for ten seconds what follows.
    let mut result = 1;
    for tick in 1..=2000 {
        while app.online.playout.newest().unwrap_or(tick - 1) < tick + 2 {
            let next = app.online.playout.newest().unwrap_or(tick - 1) + 1;
            assert!(app.online_receive(next, [0; 4], 0.0));
        }
        result = app.online_play(0.0);
        if result != 1 {
            break;
        }
    }
    assert_eq!((result, app.online.result), (2, 1), "the first team wins");
    let last = app.online.frame;
    assert_eq!(app.online_play(0.0), 0, "the frames behind it are gone");
    assert_eq!(app.online.frame, last);
}

/// The volume belongs to one computer. Its keys work during a match, and nobody else notices.
#[test]
fn volume_keys_change_this_computer_only() {
    let mut clients = [app(), app()];
    let slots = [DAVIS | 1 << 16, FREEZE | 2 << 16, 0, 0, 0, 0, 0, 0];
    for (seat, app) in clients.iter_mut().enumerate() {
        assert!(app.online_begin(0, 0, 1, 7, seat as i32, slots));
    }
    let mut tick = 0;
    let mut step = |clients: &mut [Lf2App; 2]| {
        tick += 1;
        for app in clients.iter_mut() {
            assert_eq!(app.online_step(tick, [0x10, 0x20, 0, 0]), 1);
        }
        assert_eq!(clients[0].online_hash(), clients[1].online_hash());
    };
    step(&mut clients);

    let tap = |app: &mut Lf2App, key: VirtualKey| {
        app.send_vk_down(key.as_u8());
        app.send_vk_up(key.as_u8());
    };
    clients[0].render();
    let plain = clients[0].sw.as_rgba_bytes().to_vec();
    tap(&mut clients[0], VirtualKey::F11);
    tap(&mut clients[0], VirtualKey::F11);
    tap(&mut clients[0], VirtualKey::F12);
    assert_eq!(clients[0].master_volume_pct(), 95);
    assert_eq!(clients[0].audio.bgm.volume(), 95);
    assert_eq!(clients[1].master_volume_pct(), 100);
    assert_eq!(clients[0].online_input(), 0, "not a button of the player");
    assert!(clients[0].needs_render());
    clients[0].render();
    assert_ne!(
        clients[0].sw.as_rgba_bytes(),
        plain,
        "the volume is on the screen"
    );
    step(&mut clients);

    // The keys that change a match stay off.
    let before = clients[0].world.state_hash64();
    for key in VirtualKey::F1.as_u8()..=VirtualKey::F9.as_u8() {
        clients[0].send_vk_down(key);
        clients[0].send_vk_up(key);
    }
    assert_eq!(clients[0].online_input(), 0);
    assert_eq!(clients[0].world.state_hash64(), before);
    step(&mut clients);

    // The display goes away on time, even if the room stands still.
    for _ in 0..90 {
        clients[0].tick_with_dt_ms(33.0);
    }
    assert!(clients[0].router.input.volume_display_timer > 0);
    for _ in 0..10 {
        clients[0].tick_with_dt_ms(33.0);
    }
    assert_eq!(clients[0].router.input.volume_display_timer, 0);
    step(&mut clients);
}
