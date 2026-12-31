//! What an attack does to somebody from another edition, whose frames mean something else by the same
//! numbers. It does what it does at home, in a frame of the victim, and nobody ends up in a frame that
//! they do not have.

use lf2_core::{Edition, Lf2Prng, ObjSlot, VisualRng, EFFECT_FREEZE, EFFECT_ICE, MAX_OBJECTS};
use lf2_data::AssetDb;
use lf2_gameplay::{
    attack_process, does_attack_success, FrameInput, InputState, Object, WorldState,
};
use lf2_golden::assets::{
    db_with_guests, guest_id, synthetic_db_with_guests, BURNING_GRAB, DEADLY_GRAB, DRAINING_GRAB,
    HIDDEN_GRAB,
};
use lf2_golden::pad::Pad;
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use std::sync::OnceLock;

const FREEZE: u32 = 8;
const DAVIS: u32 = 11;
/// Freeze's uppercut, which turns people into ice.
const FREEZING_BLOW: u32 = 240;
/// An uppercut of somebody who only hits.
const PLAIN_BLOW: u32 = 241;
/// Holds somebody in frame 130 and up.
const PLAIN_GRAB: u32 = 9;

const ATTACKING: u32 = 3;
const HELD: u32 = 10;
const INJURED: u32 = 11;
const FALLING: u32 = 12;
const BURNING: u32 = 18;

fn state(db: &AssetDb, object: &Object) -> u32 {
    let file = db.file(object.file_idx).expect("a file");
    let frame = file.frames.get(object.frame_id1 as usize);
    let frame = frame.unwrap_or_else(|| panic!("{} has no {}", file.id, object.frame_id1));
    frame.state
}

fn set_frame(object: &mut Object, frame: u32) {
    (object.frame_id1, object.frame_id2) = (frame, frame);
    (object.frame_id3, object.frame_id4) = (frame, frame);
    object.wait_counter = 0;
}

/// Player 1 is on that frame, and player 2 of the other team stands right in front.
fn face_off(db: &AssetDb, attacker: u32, frame: u32, victim: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, attacker, 1, 600, 400, true));
    assert!(world.spawn_fighter(db, 1, victim, 2, 640, 400, true));
    for fighter in &mut world.pool.slots[..2] {
        fighter.blink_time = 0;
        fighter.mp = 400;
    }
    world.pool.slots[1].facing = 1;
    set_frame(&mut world.pool.slots[0], frame);
    world
}

fn step(world: &mut WorldState, db: &AssetDb, keys: [InputState; 2]) {
    let mut input = FrameInput::default();
    for (seat, keys) in keys.into_iter().enumerate() {
        input.slot_inputs[seat] = Some(keys);
    }
    world.step_frame(db, &input);
}

fn wait(world: &mut WorldState, db: &AssetDb, ticks: usize) {
    for _ in 0..ticks {
        step(world, db, Default::default());
    }
}

/// The same after the first tick, in which the attack lands. The attacker does no more than that.
fn strike(db: &AssetDb, attacker: u32, frame: u32, victim: u32) -> WorldState {
    let mut world = face_off(db, attacker, frame, victim);
    wait(&mut world, db, 1);
    set_frame(&mut world.pool.slots[0], 0);
    world
}

/// All editions with the others as guests, played by the rules of two that differ the most.
fn all_together() -> &'static [AssetDb] {
    static DBS: OnceLock<Vec<AssetDb>> = OnceLock::new();
    DBS.get_or_init(|| {
        let load = |host| {
            let guests = Edition::ALL.into_iter().filter(|&guest| guest != host);
            synthetic_db_with_guests(host, &guests.collect::<Vec<_>>())
        };
        [Edition::Vanilla, Edition::Ntsd].map(load).into()
    })
}

/// The number that `original` of an edition has in a match.
fn number(db: &AssetDb, edition: Edition, original: u32) -> u32 {
    match db.guests.iter().position(|guest| guest.edition == edition) {
        Some(guest) => guest_id(guest as u8, original),
        None => original,
    }
}

/// Every pair of different editions, the one of the attacker and the one of the victim.
fn for_each_pair(check: impl Fn(&AssetDb, [Edition; 2], &str)) {
    for db in all_together() {
        for by in Edition::ALL {
            for victim in Edition::ALL.into_iter().filter(|&victim| victim != by) {
                let about = format!("{victim:?} hit by {by:?} in {:?}", db.edition);
                check(db, [by, victim], &about);
            }
        }
    }
}

/// Everybody is back on their feet and can act. They stand, walk or run.
fn assert_free(world: &WorldState, db: &AssetDb, about: &str) {
    for slot in 0..2 {
        assert!(world.pool.exists[slot], "{about}: player {slot} is gone");
        let state = state(db, &world.pool.slots[slot]);
        assert!(state < 3, "{about}: player {slot} is in state {state}");
    }
}

/// How somebody of the edition grabs people while running.
fn running_grab(edition: Edition) -> u32 {
    if edition.is_ntsd() {
        HIDDEN_GRAB
    } else {
        PLAIN_GRAB
    }
}

#[test]
fn a_grab_holds_people_in_their_own_frames() {
    /// Hits whoever is held, and throws them.
    const HOLDING_BLOW: u32 = 122;
    const THROW: u32 = 232;
    for_each_pair(|db, [by, victim], about| {
        let [attacker, victim] = [number(db, by, FREEZE), number(db, victim, DAVIS)];
        let mut world = face_off(db, attacker, running_grab(by), victim);
        wait(&mut world, db, 1);
        for tick in 0..20 {
            let [catcher, held] = [0, 1].map(|slot| &world.pool.slots[slot]);
            assert_eq!(catcher.cpoint_catcher, 1, "{about}, tick {tick}");
            assert_eq!(held.cpoint_caught, 0, "{about}, tick {tick}");
            assert_eq!(state(db, held), HELD, "{about}, tick {tick}");
            if tick == 10 && !by.is_ntsd() {
                set_frame(&mut world.pool.slots[0], HOLDING_BLOW);
            }
            wait(&mut world, db, 1);
        }
        assert!(world.pool.slots[1].hp < 500, "{about}");
        assert_eq!(world.pool.slots[1].mp_used, 0, "{about}");
        // Those of NTSD let go by themselves after a while.
        if !by.is_ntsd() {
            set_frame(&mut world.pool.slots[0], THROW);
        }
        for _ in 0..200 {
            wait(&mut world, db, 1);
            state(db, &world.pool.slots[1]);
        }
        assert_free(&world, db, about);
    });
}

/// Where somebody stands who is held goes by the middle of the frame that they are in.
#[test]
fn a_grab_puts_people_where_their_own_frame_says() {
    let place = |shift: i32| {
        let mut db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Kate3]);
        // The attacker's own frame of that number has nothing to do with it.
        for (id, shift) in [(FREEZE, 100), (guest_id(0, DAVIS), shift)] {
            let (index, _) = db.file_by_id(id).expect("a fighter");
            let frames = &mut db.files[index.as_usize()].frames;
            frames.get_mut(130).expect("a frame").centerx += shift;
        }
        let mut world = face_off(&db, FREEZE, PLAIN_GRAB, guest_id(0, DAVIS));
        world.pool.slots[0].x_velocity = 0.0;
        let mut rng = Lf2Prng::new();
        let (first, second) = (ObjSlot(0), ObjSlot(1));
        let (mut visual, mut audio) = (VisualRng::new(7), Vec::new());
        let pool = &mut world.pool;
        does_attack_success(pool, &db, &mut rng, first, second, 0);
        attack_process(pool, &db, &mut rng, &mut visual, &mut audio, first, 0);
        assert_eq!(pool.slots[1].cpoint_caught, 0);
        [0, 1].map(|slot| pool.slots[slot].x)
    };
    let [there, moved] = [0, 20].map(place);
    // Each of them makes up for half of it.
    assert_eq!([there[0] + 10, there[1] - 10], moved);
}

/// Like Deidara on his bird in NTSD, who has the frames but cannot be held in them.
#[test]
fn a_grab_without_a_frame_to_hold_somebody_in_is_a_mere_hit() {
    for [by, victim] in [
        [Edition::Vanilla, Edition::Ntsd],
        [Edition::Ntsd, Edition::Vanilla],
        [Edition::Kate3, Edition::Ntsd],
    ] {
        let mut db = synthetic_db_with_guests(by, &[victim]);
        let (index, _) = db.file_by_id(guest_id(0, DAVIS)).expect("a fighter");
        for frame in 130..=144 {
            let frame = db.files[index.as_usize()].frames.get_mut(frame);
            frame.expect("a frame").cpoint.kind = 0;
        }
        let about = format!("{victim:?} hit by {by:?}");
        let mut world = strike(&db, FREEZE, running_grab(by), guest_id(0, DAVIS));
        assert_eq!(world.pool.slots[0].cpoint_catcher, -1, "{about}");
        assert_eq!(world.pool.slots[1].cpoint_caught, -1, "{about}");
        assert_eq!(state(&db, &world.pool.slots[1]), INJURED, "{about}");
        wait(&mut world, &db, 60);
        assert_free(&world, &db, &about);
        // The frames are there, or the same thing would happen within an edition.
        let ids = [FREEZE, DAVIS].map(|id| number(&db, by, id));
        let mut world = face_off(&db, ids[0], running_grab(by), ids[1]);
        wait(&mut world, &db, 1);
        assert_eq!(world.pool.slots[1].cpoint_caught, 0, "{by:?}");
    }
}

/// Somebody who is held stays as they are when the catcher goes on to a frame that says nothing to them.
#[test]
fn whoever_is_held_stays_in_their_own_frames() {
    const UNKNOWN: i32 = 399;
    let mut db = synthetic_db_with_guests(Edition::Ntsd, &[Edition::Vanilla]);
    let (index, _) = db.file_by_id(guest_id(0, FREEZE)).expect("a fighter");
    let frames = &mut db.files[index.as_usize()].frames;
    // Holds somebody, hits them with attack, and throws them.
    for (frame, throwvx) in [(120, 0), (121, 0), (122, 0), (232, 0), (233, 10)] {
        let frame = frames.get_mut(frame).expect("a frame");
        assert_eq!(frame.cpoint.throwvx.max(0), throwvx);
        frame.cpoint.vaction = UNKNOWN;
    }
    // Some of these are no frames of holding. Then the victim is only moved on by the key itself.
    frames.get_mut(122).expect("a frame").state = ATTACKING;
    let mut world = face_off(&db, guest_id(0, FREEZE), PLAIN_GRAB, DAVIS);
    let mut hits = 0;
    for tick in 0..23 {
        let keys = InputState {
            attack: tick == 20,
            ..InputState::default()
        };
        step(&mut world, &db, [keys, InputState::default()]);
        assert_eq!(world.pool.slots[1].frame_id1, 130, "tick {tick}");
        hits += u32::from(world.pool.slots[0].frame_id1 == 122);
    }
    assert!(hits > 0);
    set_frame(&mut world.pool.slots[0], 233);
    let mut states = Vec::new();
    for _ in 0..200 {
        wait(&mut world, &db, 1);
        states.push(state(&db, &world.pool.slots[1]));
    }
    assert!(states.contains(&FALLING));
    assert_free(&world, &db, "thrown");
}

#[test]
fn a_strike_of_ntsd_takes_the_mp_of_everybody() {
    for_each_pair(|db, [by, victim], about| {
        if !by.is_ntsd() {
            return;
        }
        let ids = [by, victim].map(|edition| number(db, edition, DAVIS));
        let mut world = strike(db, ids[0], DRAINING_GRAB, ids[1]);
        let injured = &world.pool.slots[1];
        assert_eq!(state(db, injured), INJURED, "{about}");
        // A little comes back on every third tick.
        assert!((0..5).contains(&injured.mp), "{about}: {}", injured.mp);
        assert_eq!(injured.mp_used, 400, "{about}");
        wait(&mut world, db, 60);
        assert_free(&world, db, about);
    });
}

/// Those without a player, like the enemies of a stage. A player goes on, as at home.
#[test]
fn a_grab_of_ntsd_makes_people_disappear() {
    for_each_pair(|db, [by, victim], about| {
        if !by.is_ntsd() {
            return;
        }
        let ids = [by, victim].map(|edition| number(db, edition, DAVIS));
        let mut world = strike(db, ids[0], DEADLY_GRAB, ids[1]);
        wait(&mut world, db, 60);
        assert_free(&world, db, about);

        const ENEMY: usize = 30;
        let mut world = face_off(db, ids[0], DEADLY_GRAB, ids[1]);
        world.pool.slots[ENEMY] = world.pool.slots[1];
        world.pool.exists[ENEMY] = true;
        let player = &mut world.pool.slots[1];
        (player.x, player.x_position) = (1500, 1500.0);
        wait(&mut world, db, 1);
        assert!(!world.pool.exists[ENEMY], "{about}");
        wait(&mut world, db, 60);
        assert_free(&world, db, about);
    });
}

#[test]
fn the_fire_of_kates_editions_burns_everybody() {
    for_each_pair(|db, [by, victim], about| {
        if !by.is_kate() {
            return;
        }
        let ids = [by, victim].map(|edition| number(db, edition, DAVIS));
        let mut world = strike(db, ids[0], BURNING_GRAB, ids[1]);
        let injured = &world.pool.slots[1];
        assert_eq!(state(db, injured), BURNING, "{about}");
        let own = if victim.is_kate() { 393 } else { 203 };
        assert_eq!(injured.frame_id1, own, "{about}");
        wait(&mut world, db, 200);
        assert_free(&world, db, about);
    });
}

/// How long somebody is helpless after a freezing blow, while they press attack all the time.
fn frozen_for(db: &AssetDb, attacker: u32, victim: u32) -> usize {
    let mut world = strike(db, attacker, FREEZING_BLOW, victim);
    let attack = |tick: usize| InputState {
        attack: tick.is_multiple_of(4),
        ..InputState::default()
    };
    let mut ticks = 1;
    // Out of the ice they fall.
    while state(db, &world.pool.slots[1]) != FALLING {
        assert!(ticks < 200, "it takes too long");
        step(&mut world, db, [InputState::default(), attack(ticks)]);
        ticks += 1;
        let state = state(db, &world.pool.slots[1]);
        assert_ne!(state, ATTACKING, "somebody frozen attacks");
    }
    assert!(world.pool.slots[1].is_invincible(), "right after the ice");
    wait(&mut world, db, 100);
    assert_free(&world, db, "after the ice");
    ticks
}

/// Fighters of NTSD have no frames for ice, and stay in it as long as the others do in the original.
#[test]
fn ice_holds_the_fighters_of_ntsd() {
    for_each_pair(|db, [by, victim], about| {
        if by.is_ntsd() {
            return;
        }
        let ids = [number(db, by, FREEZE), number(db, victim, DAVIS)];
        let ticks = frozen_for(db, ids[0], ids[1]);
        // The ice of the synthetic fighters lasts half as long as that of the original.
        let expected = if victim.is_ntsd() { 99 } else { 54 };
        assert_eq!(ticks, expected, "{about}");
    });
}

/// In NTSD the same blow takes some MP instead, from everybody.
#[test]
fn the_ice_of_ntsd_only_takes_mp() {
    for_each_pair(|db, [by, victim], about| {
        if !by.is_ntsd() {
            return;
        }
        let ids = [number(db, by, FREEZE), number(db, victim, DAVIS)];
        let mut world = strike(db, ids[0], FREEZING_BLOW, ids[1]);
        let injured = &world.pool.slots[1];
        assert_eq!(state(db, injured), INJURED, "{about}");
        assert_eq!(injured.mp_used, 45, "{about}");
        wait(&mut world, db, 90);
        assert_free(&world, db, about);
    });
}

fn vanilla_with_ntsd() -> AssetDb {
    synthetic_db_with_guests(Edition::Vanilla, &[Edition::Ntsd])
}

/// Somebody of NTSD on the ground, frozen by somebody of the original who stands in front again.
fn frozen_ninja(db: &AssetDb) -> WorldState {
    let mut world = strike(db, FREEZE, FREEZING_BLOW, guest_id(0, DAVIS));
    wait(&mut world, db, 40);
    let ninja = world.pool.slots[1];
    assert_eq!((ninja.y, ninja.x_velocity, ninja.frame_id1), (0, 0.0, 220));
    let freeze = &mut world.pool.slots[0];
    freeze.x = ninja.x - 40;
    freeze.x_position = f64::from(freeze.x);
    world
}

/// Puts a stick into the hand of player 1.
fn give_stick(world: &mut WorldState, db: &AssetDb) {
    const STICK: u32 = 100;
    const SLOT: usize = 60;
    let (file_idx, _) = db.file_by_id(STICK).expect("a stick");
    let holder = &mut world.pool.slots[0];
    (holder.weapon_type, holder.weapon_id) = (1, SLOT as i32);
    let team = holder.team;
    let stick = &mut world.pool.slots[SLOT];
    stick.reset();
    (stick.file_idx, stick.weapon_hp, stick.team) = (file_idx, 100, team);
    (stick.weapon_type, stick.holder_id) = (-1, 0);
    world.pool.exists[SLOT] = true;
}

#[test]
fn a_blow_breaks_the_ice() {
    /// A light blow, which only staggers somebody who is not frozen.
    const PUNCH: u32 = 61;
    const SWING: u32 = 20;
    let db = vanilla_with_ntsd();
    let shards = |world: &WorldState| {
        let objects = world.pool.slots[50..].iter().zip(&world.pool.exists[50..]);
        let broken = |object: &Object| db.original_id(object.file_idx) == Some(999);
        let objects = objects.filter(|(object, exists)| **exists && broken(object));
        objects.count()
    };
    // Somebody of the own team can help like this too, with bare hands or with a stick.
    for (team, frame) in [(1, PUNCH), (2, PUNCH), (1, SWING), (2, SWING)] {
        let mut world = frozen_ninja(&db);
        assert_eq!(shards(&world), 0);
        world.pool.slots[1].team = team;
        if frame == SWING {
            give_stick(&mut world, &db);
        }
        set_frame(&mut world.pool.slots[0], frame);
        wait(&mut world, &db, 1);
        let about = format!("team {team}, frame {frame}");
        assert_eq!(state(&db, &world.pool.slots[1]), FALLING, "{about}");
        assert!(shards(&world) > 5, "{about}");
        wait(&mut world, &db, 100);
        assert_free(&world, &db, "freed");
    }
    // Not so without the ice.
    let ninja = strike(&db, FREEZE, PUNCH, guest_id(0, DAVIS)).pool.slots[1];
    assert_eq!(state(&db, &ninja), INJURED);
}

#[test]
fn nobody_is_frozen_twice() {
    let db = vanilla_with_ntsd();
    let mut world = frozen_ninja(&db);
    set_frame(&mut world.pool.slots[0], FREEZING_BLOW);
    wait(&mut world, &db, 1);
    assert_eq!(state(&db, &world.pool.slots[1]), FALLING);
}

/// The kind of ice that leaves frozen people alone does so with everybody.
#[test]
fn an_ice_column_passes_by_whoever_is_frozen() {
    let mut db = vanilla_with_ntsd();
    let (index, _) = db.file_by_id(FREEZE).expect("a fighter");
    for itr in &mut db.files[index.as_usize()].frames.itrs {
        if itr.effect == EFFECT_ICE {
            itr.effect = EFFECT_FREEZE;
        }
    }
    let mut world = frozen_ninja(&db);
    let hp = world.pool.slots[1].hp;
    set_frame(&mut world.pool.slots[0], FREEZING_BLOW);
    wait(&mut world, &db, 10);
    assert_eq!(world.pool.slots[1].frame_id1, 220);
    assert!(world.pool.slots[1].hp >= hp);
}

/// A stagger is a stagger, whoever it comes from.
#[test]
fn a_plain_blow_is_the_same_for_everybody() {
    for_each_pair(|db, [by, victim], about| {
        let ids = [by, victim].map(|edition| number(db, edition, DAVIS));
        let mut world = strike(db, ids[0], PLAIN_BLOW, ids[1]);
        let injured = &world.pool.slots[1];
        assert_eq!(state(db, injured), FALLING, "{about}");
        assert_eq!((injured.hp, injured.mp_used), (460, 0), "{about}");
        wait(&mut world, db, 150);
        assert_free(&world, db, about);
    });
}

/// Everybody of two editions in turn, four of each at a time.
#[test]
#[ignore = "needs the real game data in dist/"]
fn real_fighters_stay_in_their_own_frames() {
    let dist = DistDir::locate();
    let files = Edition::ALL.map(|edition| (edition, dist.load_vfs(edition, DATA_EXTENSIONS)));
    let reports: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = (files.iter())
            .flat_map(|host| files.iter().map(move |guest| (host, guest)))
            .filter(|(host, guest)| host.0 != guest.0)
            .map(|((host, own), (guest, other))| {
                scope.spawn(move || {
                    let db = db_with_guests(*host, own, [(*guest, other)]);
                    let (grabs, strays) = play_everybody(&db);
                    (format!("{guest:?} in {host:?}"), grabs, strays)
                })
            })
            .collect();
        let reports = workers.into_iter();
        reports
            .map(|worker| worker.join().expect("a match"))
            .collect()
    });
    for (about, grabs, strays) in reports {
        assert!(strays.is_empty(), "{about}:\n{}", strays.join("\n"));
        assert!(
            grabs > 0,
            "{about}: nobody of the other edition is ever held"
        );
    }
}

/// How many ticks somebody has been held by another edition, and who ended up where they should not.
fn play_everybody(db: &AssetDb) -> (u32, Vec<String>) {
    const FIGHTER: u32 = 0;
    let of = |guest: bool| {
        let fighters = db.files.iter().filter(|file| file.obj_type == FIGHTER);
        let fighters = fighters.filter(|file| file.guest.is_some() == guest);
        fighters.map(|file| file.id).collect::<Vec<_>>()
    };
    let sides = [of(false), of(true)];
    let (mut grabs, mut strays) = (0, Vec::new());
    for round in 0..sides[0].len().max(sides[1].len()).div_ceil(4) {
        let mut world = WorldState::new(db.edition);
        world.set_background(&db.backgrounds[0], 0);
        let mut pads: [Pad; 4] = std::array::from_fn(|seat| Pad::new((round * 8 + seat) as u64));
        for seat in 0..8 {
            let fighters = &sides[seat % 2];
            let id = fighters[(round * 4 + seat / 2) % fighters.len()];
            let (team, x) = (seat as u32 % 2 + 1, 600 + 60 * seat as i32);
            assert!(world.spawn_fighter(db, seat, id, team, x, 400, seat < 4));
        }
        for _ in 0..1500 {
            let mut input = FrameInput::default();
            for (seat, pad) in pads.iter_mut().enumerate() {
                let buttons = pad.next_buttons();
                input.slot_inputs[seat] = Some(InputState::from_packed_byte(buttons));
            }
            world.step_frame(db, &input);
            for slot in (0..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]) {
                let object = &world.pool.slots[slot];
                let Some(file) = db.file(object.file_idx) else {
                    continue;
                };
                let catcher = usize::try_from(object.cpoint_caught).ok();
                let catcher = catcher.and_then(|slot| db.file(world.pool.slots[slot].file_idx));
                if file.obj_type != FIGHTER {
                    continue;
                }
                let frame = object.frame_id1;
                let held = catcher.is_some_and(|catcher| catcher.guest != file.guest);
                grabs += u32::from(held);
                if !file.frames.is_present(frame as i32) {
                    strays.push(format!("{} on {frame}, held: {held}", file.id));
                }
            }
        }
    }
    strays.sort();
    strays.dedup();
    (grabs, strays)
}
