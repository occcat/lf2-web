//! What an attack does to somebody from another edition, whose frames mean something else by the same
//! numbers. It does what it does at home, in a frame of the victim, and nobody ends up in a frame that
//! they do not have.

use lf2_core::{
    Edition, Lf2Prng, ObjSlot, VisualRng, EFFECT_FREEZE, EFFECT_ICE, GUEST_ID_SPAN, MAX_OBJECTS,
    TYPE_ATTACK,
};
use lf2_data::{AssetDb, Itr};
use lf2_gameplay::{
    attack_process, does_attack_success, is_broadphase_overlap, sweep_broadphase_pairs, FrameInput,
    InputState, Object, WorldState,
};
use lf2_golden::assets::{
    db_with_guests, guest_id, synthetic_db_with_guests, BURNING_GRAB, DEADLY_GRAB, DRAINING_GRAB,
    FAR_BLOW, FAR_GRAB, FAR_WALL, HIDDEN_GRAB,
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
/// A light blow, which only staggers somebody who is not frozen.
const PUNCH: u32 = 61;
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

/// What somebody presses in turn, for three ticks each. The bits are those of [`InputState`].
fn everything_to_press() -> Vec<Vec<u8>> {
    let [up, down, left, right] = [0x80, 0x40, 0x20, 0x10];
    let [attack, jump, defend] = [8, 4, 2];
    let mut all = Vec::new();
    for key in [attack, jump, defend, up, down, left, right] {
        all.push(vec![key, 0]);
    }
    for way in [up, down, left, right] {
        all.push(vec![way | attack, 0]);
        all.push(vec![defend, way, attack, 0]);
        all.push(vec![defend, way, jump, 0]);
    }
    all.push(vec![defend, jump, attack, 0]);
    all
}

/// Every tick of player 2 until they come out of the ice, while they press that. The last one is the
/// first of the fall.
fn in_the_ice(db: &AssetDb, mut world: WorldState, keys: &[u8]) -> Vec<Object> {
    let mut seen: Vec<Object> = Vec::new();
    while seen.last().is_none_or(|ninja| ninja.wait_counter < 0) {
        assert!(seen.len() < 200, "it takes too long");
        let pressed = InputState::from_packed_byte(keys[seen.len() / 3 % keys.len()]);
        step(&mut world, db, [NO_KEYS, pressed]);
        seen.push(world.pool.slots[1]);
    }
    seen
}

/// Where somebody is and what they do, without what their keys leave behind.
fn posture(object: &Object) -> impl PartialEq + std::fmt::Debug {
    let place = [object.x_position, object.y_position, object.z_position];
    let life = [object.hp, object.mp, object.wait_counter, object.shaking];
    (object.frame_id1, object.facing, place, life)
}

/// Compares everything that somebody can press with doing nothing, which `quiet` has seen.
fn assert_helpless(db: &AssetDb, world: &WorldState, quiet: &[Object], about: &str) {
    for keys in everything_to_press() {
        let seen = in_the_ice(db, world.clone(), &keys);
        for (tick, (ninja, quiet)) in seen.iter().zip(quiet).enumerate() {
            let about = format!("{about} presses {keys:x?}, tick {tick}");
            assert_eq!(posture(ninja), posture(quiet), "{about}");
        }
        assert_eq!(seen.len(), quiet.len(), "{about} presses {keys:x?}");
    }
}

/// A stagger is what the ice of a ninja looks like. Many of them have a way out of it by a key, and some
/// are thrown about by it. Neither works in the ice, whose own frames do nothing in the other editions.
#[test]
fn nothing_in_the_frame_of_a_stagger_helps_against_the_ice() {
    let mut db = vanilla_with_ntsd();
    let ninja = guest_id(0, DAVIS);
    let freeze = |db: &AssetDb| strike(db, FREEZE, FREEZING_BLOW, ninja);
    let quiet = in_the_ice(&db, freeze(&db), &[0]);
    assert_eq!(quiet.len(), 98);
    let index = db.file_idx_by_id(ninja).expect("a fighter").as_usize();
    let frame = db.files[index].frames.get_mut(220).expect("a stagger");
    (frame.hit_a, frame.hit_d, frame.hit_j) = (60, 110, 210);
    (frame.hit_fa, frame.hit_fj, frame.hit_ja) = (235, 255, 300);
    (frame.hit_ua, frame.hit_uj) = (240, 265);
    (frame.hit_da, frame.hit_dj) = (250, 270);
    (frame.dvx, frame.dvy, frame.dvz) = (55, -5, 5);
    assert_helpless(&db, &freeze(&db), &quiet, "a ninja");
    // The same keys do lead out of a stagger.
    let mut world = strike(&db, DAVIS, PUNCH, ninja);
    assert_eq!(world.pool.slots[1].frame_id1, 220);
    let jump = InputState {
        jump: true,
        ..NO_KEYS
    };
    for _ in 0..4 {
        step(&mut world, &db, [NO_KEYS, jump]);
    }
    assert!((210..=212).contains(&world.pool.slots[1].frame_id1));
}

/// What a blow has done to player 2 in the tick that just ended.
fn outcome(world: &WorldState) -> &'static str {
    let victim = &world.pool.slots[1];
    match victim.frame_id1 {
        200 => "is frozen",
        220 if victim.wait_counter < 0 => "is frozen",
        220..=229 => "staggers",
        180..=191 => "falls",
        frame => panic!("nothing happens in {frame}"),
    }
}

/// A second blow does the same to a ninja in the ice as to a fighter of the original. While the ice still
/// forms it is a blow like any other, and more ice is only ice. Later it breaks the ice, until that breaks
/// by itself.
#[test]
fn a_second_blow_finds_the_same_ice_on_everybody() {
    let mut db = vanilla_with_ntsd();
    let own = db.file_idx_by_id(DAVIS).expect("a fighter").as_usize();
    // As long as in the original.
    db.files[own].frames.get_mut(201).expect("ice").wait = 90;
    let hit = |id: u32, from: u32, blow: u32, fall: Option<i32>, late: usize| {
        let mut world = face_off(&db, FREEZE, FREEZING_BLOW, id);
        assert!(world.spawn_fighter(&db, 2, FREEZE, 1, 680, 400, true));
        world.pool.slots[2].facing = 1;
        set_frame(&mut world.pool.slots[1], from);
        for _ in 0..late {
            wait(&mut world, &db, 1);
            set_frame(&mut world.pool.slots[0], 0);
        }
        let victim = &mut world.pool.slots[1];
        victim.fall = fall.unwrap_or(victim.fall);
        let (x, hp) = (victim.x, victim.hp);
        place(&mut world.pool.slots[2], x + 40);
        set_frame(&mut world.pool.slots[2], blow);
        wait(&mut world, &db, 1);
        let victim = &world.pool.slots[1];
        if victim.hp < hp {
            (outcome(&world), hp - victim.hp, victim.blink_time)
        } else {
            ("is not hit", 0, victim.blink_time)
        }
    };
    let mut seen = Vec::new();
    for blow in [FREEZING_BLOW, PUNCH] {
        for from in [0, 220] {
            for fall in [None, Some(-10)] {
                // They fall in the last two ticks.
                for late in 0..101 {
                    let [own, ninja] = [DAVIS, guest_id(0, DAVIS)]
                        .map(|victim| hit(victim, from, blow, fall, late));
                    let about = format!("{blow} from {from} after {late} ticks, {fall:?}");
                    assert_eq!(ninja, own, "{about}");
                    seen.push(own.0);
                }
            }
        }
    }
    for expected in ["is frozen", "staggers", "falls", "is not hit"] {
        assert!(seen.contains(&expected), "nobody {expected}");
    }
}

/// Somebody who is held keeps the counter of the ice they were taken out of. It must not freeze them
/// again when a third one hits them.
#[test]
fn nobody_goes_back_into_the_ice_they_were_taken_out_of() {
    let mut db = vanilla_with_ntsd();
    let ninja = db.file_idx_by_id(guest_id(0, DAVIS)).expect("a fighter");
    let frames = &mut db.files[ninja.as_usize()].frames;
    // Others can hit somebody who is held. In the real frames for being thrown about, from 133 up,
    // that makes them stagger.
    let body = frames.get(0).expect("a stand").bdy_range.clone();
    for frame in 130..=144 {
        let held = frames.get_mut(frame).expect("held");
        held.bdy_range = body.clone();
        held.cpoint.injury_or_front = 0;
    }
    let punched = |forget: bool| {
        let mut world = frozen_ninja(&db);
        set_frame(&mut world.pool.slots[0], PLAIN_GRAB);
        wait(&mut world, &db, 6);
        let ninja = &mut world.pool.slots[1];
        assert_eq!(state(&db, ninja), HELD);
        assert!(ninja.wait_counter < -30, "{}", ninja.wait_counter);
        if forget {
            ninja.wait_counter = 0;
        }
        ninja.fall = -10;
        let x = ninja.x + 40;
        assert!(world.spawn_fighter(&db, 2, DAVIS, 1, x, 400, true));
        world.pool.slots[2].facing = 1;
        set_frame(&mut world.pool.slots[2], PUNCH);
        let mut frames = Vec::new();
        for _ in 0..60 {
            wait(&mut world, &db, 1);
            frames.push(world.pool.slots[1].frame_id1);
        }
        assert_eq!(frames[0], 220, "the punch has to land");
        frames
    };
    assert_eq!(punched(false), punched(true));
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

/// Whether an attack of player 1 gets at player 2. The tests before it have to say the same.
fn reaches(db: &AssetDb, world: &mut WorldState) -> bool {
    let pool = &mut world.pool;
    let players = [ObjSlot(0), ObjSlot(1)];
    let mut found = Vec::new();
    sweep_broadphase_pairs(pool, db, &mut found);
    let near = is_broadphase_overlap(pool, db, players[0], players[1]);
    assert_eq!(found.contains(&(players[0], players[1])), near);
    does_attack_success(pool, db, &mut Lf2Prng::new(), players[0], players[1], 0);
    let hits = std::mem::take(&mut pool.slots[0].successful_attacks);
    assert!(hits == 0 || near, "nobody would have looked");
    hits > 0
}

#[test]
fn an_attack_of_ntsd_for_hidden_bodies_reaches_everybody() {
    for db in all_together() {
        for by in Edition::ALL {
            for victim in Edition::ALL {
                let about = format!("{victim:?} hit by {by:?} in {:?}", db.edition);
                let ids = [by, victim].map(|edition| number(db, edition, DAVIS));
                // At home only the fighters of NTSD have such a body, which anybody may hit.
                let expected = by.is_ntsd() || victim.is_ntsd();
                for frame in [FAR_GRAB, FAR_BLOW, FAR_WALL] {
                    let mut world = face_off(db, ids[0], frame, ids[1]);
                    assert_eq!(reaches(db, &mut world), expected, "{about}, {frame}");
                }
                let mut world = strike(db, ids[0], FAR_BLOW, ids[1]);
                assert_eq!(world.pool.slots[1].hp < 500, expected, "{about}");
                wait(&mut world, db, 150);
                assert_free(&world, db, &about);
                let mut world = face_off(db, ids[0], FAR_GRAB, ids[1]);
                wait(&mut world, db, 5);
                let held = &world.pool.slots[1];
                assert_eq!(held.cpoint_caught == 0, expected, "{about}");
                assert_eq!(state(db, held) == HELD, expected, "{about}");
            }
        }
    }
}

#[test]
fn a_hidden_body_comes_and_goes_with_what_somebody_does() {
    // Standing, walking, running, an attack, a jump, a dash, a guard and drinking.
    const WITH: [u32; 8] = [0, 5, 9, 60, 212, 213, 110, DRINKING];
    const DRINKING: u32 = 55;
    // A broken guard, being hurt, falling, lying and on fire.
    const WITHOUT: [u32; 5] = [112, 220, 180, 230, 203];
    for db in all_together() {
        for victim in Edition::ALL {
            let ids = [Edition::Ntsd, victim].map(|edition| number(db, edition, DAVIS));
            let about = format!("{victim:?} in {:?}", db.edition);
            for (frames, expected) in [(&WITH[..], true), (&WITHOUT[..], false)] {
                for &frame in frames {
                    // There is nothing to drink in NTSD.
                    if frame == DRINKING && victim.is_ntsd() {
                        continue;
                    }
                    for facing in [0, 1] {
                        let mut world = face_off(db, ids[0], FAR_BLOW, ids[1]);
                        set_frame(&mut world.pool.slots[1], frame);
                        world.pool.slots[1].facing = facing;
                        let about = format!("{about} on {frame}, facing {facing}");
                        assert_eq!(reaches(db, &mut world), expected, "{about}");
                        // It goes along with them, so a jump takes it out of reach.
                        (world.pool.slots[1].x, world.pool.slots[1].y) = (640, -70);
                        assert!(!reaches(db, &mut world), "{about}");
                    }
                }
            }
        }
    }
}

/// Somebody who is held can be hit unless the one who holds them says otherwise.
#[test]
fn whoever_is_held_has_a_hidden_body() {
    const CAUGHT: usize = 130;
    let mut db = synthetic_db_with_guests(Edition::Ntsd, &[Edition::Kate3]);
    let victim = guest_id(0, DAVIS);
    let (index, _) = db.file_by_id(victim).expect("a fighter");
    let frames = &mut db.files[index.as_usize()].frames;
    let body = frames.bdys(0).to_vec();
    let caught = frames.get(CAUGHT).expect("a frame").clone();
    frames.upsert_frame(CAUGHT, caught, &[], &body);
    let mut world = face_off(&db, DAVIS, FAR_BLOW, victim);
    set_frame(&mut world.pool.slots[1], CAUGHT as u32);
    assert!(reaches(&db, &mut world));
}

#[test]
fn whoever_hides_has_no_hidden_body() {
    for (host, guest) in [
        (Edition::Ntsd, Edition::Kate3),
        (Edition::Kate3, Edition::Ntsd),
    ] {
        let mut db = synthetic_db_with_guests(host, &[guest]);
        let ids = [Edition::Ntsd, Edition::Kate3].map(|edition| number(&db, edition, DAVIS));
        let (index, _) = db.file_by_id(ids[1]).expect("a fighter");
        // Kate moves the body out of the picture or leaves it out.
        for (hides, reached) in [(None, true), (Some(true), false), (Some(false), false)] {
            let frames = &mut db.files[index.as_usize()].frames;
            let frame = frames.get(0).expect("a frame").clone();
            let mut bodies = frame.bdys(frames).to_vec();
            match hides {
                Some(true) => bodies[0].y = -100,
                Some(false) => bodies.clear(),
                None => {}
            }
            frames.upsert_frame(0, frame, &[], &bodies);
            let mut world = face_off(&db, ids[0], FAR_BLOW, ids[1]);
            assert_eq!(reaches(&db, &mut world), reached, "{host:?}, {hides:?}");
        }
    }
}

/// Only fighters from the other editions get one. Those of NTSD have what their files say.
#[test]
fn nobody_else_gets_a_hidden_body() {
    for db in all_together() {
        let ids = [Edition::Ntsd, Edition::Kate3].map(|edition| number(db, edition, DAVIS));
        // The files of NTSD leave it out here.
        for (victim, expected) in [(ids[0], false), (ids[1], true)] {
            let mut world = face_off(db, ids[0], FAR_BLOW, victim);
            set_frame(&mut world.pool.slots[1], FAR_GRAB);
            assert_eq!(reaches(db, &mut world), expected, "{:?}", db.edition);
        }
    }
    let mut db = synthetic_db_with_guests(Edition::Ntsd, &[Edition::Kate3]);
    let victim = guest_id(0, DAVIS);
    let (index, _) = db.file_by_id(victim).expect("a fighter");
    db.files[index.as_usize()].obj_type = TYPE_ATTACK;
    let mut world = face_off(&db, DAVIS, FAR_BLOW, victim);
    assert!(!reaches(&db, &mut world));
}

/// It is where the fighter is, wherever the picture has its center, and it is of the same kind as the
/// body that they have.
#[test]
fn a_hidden_body_is_like_the_one_of_the_frame() {
    const HOSTAGE: u32 = 1230;
    const ENEMIES: u32 = 5;
    const STAGE: u32 = 1;
    let mut db = synthetic_db_with_guests(Edition::Ntsd, &[Edition::Kate3]);
    let victim = guest_id(0, DAVIS);
    let (index, _) = db.file_by_id(victim).expect("a fighter");
    let frames = &mut db.files[index.as_usize()].frames;
    let mut frame = frames.get(0).expect("a frame").clone();
    let mut bodies = frame.bdys(frames).to_vec();
    (frame.centerx, frame.centery) = (frame.centerx + 300, frame.centery + 300);
    frames.upsert_frame(0, frame.clone(), &[], &bodies);
    for facing in [0, 1] {
        let mut world = face_off(&db, DAVIS, FAR_BLOW, victim);
        world.pool.slots[1].facing = facing;
        assert!(reaches(&db, &mut world), "facing {facing}");
    }
    // In the stages nobody hurts a hostage by accident.
    for (kind, hits) in [(0, 1), (HOSTAGE, 0)] {
        bodies[0].kind = kind;
        let frames = &mut db.files[index.as_usize()].frames;
        frames.upsert_frame(0, frame.clone(), &[], &bodies);
        let pool = &mut face_off(&db, DAVIS, FAR_BLOW, victim).pool;
        pool.slots[0].team = ENEMIES;
        let players = [ObjSlot(0), ObjSlot(1)];
        does_attack_success(
            pool,
            &db,
            &mut Lf2Prng::new(),
            players[0],
            players[1],
            STAGE,
        );
        assert_eq!(pool.slots[0].successful_attacks, hits, "kind {kind}");
    }
}

#[test]
fn a_crowd_with_hidden_bodies_meets_as_every_two_of_them() {
    const CROWD: usize = 40;
    for db in all_together() {
        let mut rng = Lf2Prng::new();
        let mut pairs = 0;
        for _ in 0..50 {
            let mut world = WorldState::new(db.edition);
            for slot in 0..CROWD {
                let edition = Edition::ALL[rng.next(1, 5) as usize];
                let object = &mut world.pool.slots[slot];
                object.reset();
                let id = number(db, edition, DAVIS);
                object.file_idx = db.file_idx_by_id(id).expect("a fighter");
                (object.x, object.y) = (rng.next(1, 900), -rng.next(1, 90));
                object.facing = rng.next(1, 2) as u8;
                let frames = [0, 9, 220, PLAIN_BLOW, FAR_GRAB, FAR_BLOW];
                set_frame(object, frames[rng.next(1, 6) as usize]);
                world.pool.exists[slot] = true;
            }
            let mut expected = Vec::new();
            for first in 0..CROWD {
                for second in first + 1..CROWD {
                    let [first, second] = [first, second].map(|slot| ObjSlot(slot as u16));
                    let both = [(first, second), (second, first)].into_iter();
                    expected.extend(
                        both.filter(|&(by, to)| is_broadphase_overlap(&world.pool, db, by, to)),
                    );
                }
            }
            let mut found = Vec::new();
            sweep_broadphase_pairs(&mut world.pool, db, &mut found);
            assert_eq!(found, expected);
            pairs += found.len();
        }
        assert!(pairs > 1000, "{pairs}");
    }
}

/// An attack that reaches both bodies of somebody does so once.
#[test]
fn both_bodies_of_somebody_are_hit_once() {
    let mut db = synthetic_db_with_guests(Edition::Ntsd, &[Edition::Kate3]);
    let victim = guest_id(0, DAVIS);
    let (index, _) = db.file_by_id(DAVIS).expect("a fighter");
    let frames = &mut db.files[index.as_usize()].frames;
    let frame = frames.get(FAR_BLOW as usize).expect("a frame").clone();
    let far = frame.itrs(frames)[0].clone();
    let near = Itr {
        y: 12,
        ..far.clone()
    };
    frames.upsert_frame(FAR_BLOW as usize, frame, &[near, far], &[]);
    let mut world = face_off(&db, DAVIS, FAR_BLOW, victim);
    let mut found = Vec::new();
    sweep_broadphase_pairs(&mut world.pool, &db, &mut found);
    assert_eq!(found, [(ObjSlot(0), ObjSlot(1))]);
    let world = strike(&db, DAVIS, FAR_BLOW, victim);
    assert_eq!(world.pool.slots[1].hp, 460);
}

const LEFT: InputState = InputState {
    left: true,
    ..NO_KEYS
};

const NO_KEYS: InputState = InputState {
    up: false,
    down: false,
    left: false,
    right: false,
    attack: false,
    jump: false,
    defend: false,
};

#[test]
fn a_wall_of_ntsd_stops_everybody() {
    for db in all_together() {
        let walk = |by: Edition, victim: Edition| {
            let ids = [by, victim].map(|edition| number(db, edition, DAVIS));
            let mut world = face_off(db, ids[0], FAR_WALL, ids[1]);
            for _ in 0..60 {
                step(&mut world, db, [NO_KEYS, LEFT]);
            }
            world.pool.slots[1].x
        };
        let stopped = walk(Edition::Ntsd, Edition::Ntsd);
        assert!(stopped > 600, "{stopped}");
        for victim in Edition::ALL
            .into_iter()
            .filter(|edition| !edition.is_ntsd())
        {
            let about = format!("{victim:?} in {:?}", db.edition);
            assert_eq!(walk(Edition::Ntsd, victim), stopped, "{about}");
            // Nobody else has such walls.
            assert!(walk(Edition::Kate1, victim) < 550, "{about}");
        }
    }
}

/// The trees of NTSD take hold of people and let them jump through, on frames that nobody else has.
#[test]
fn a_grab_that_somebody_cannot_go_along_with_passes_by() {
    /// Where the grab begins for whoever does it, and the jump.
    const CATCHING: usize = 120;
    const TREE_JUMP: i32 = 17;
    for victim in Edition::ALL {
        let guests: &[_] = if victim.is_ntsd() { &[] } else { &[victim] };
        let mut db = synthetic_db_with_guests(Edition::Ntsd, guests);
        let (index, _) = db.file_by_id(DAVIS).expect("a fighter");
        let frames = &mut db.files[index.as_usize()].frames;
        frames.get_mut(CATCHING).expect("a frame").cpoint.vaction = TREE_JUMP;
        let mut world = face_off(&db, DAVIS, FAR_GRAB, number(&db, victim, DAVIS));
        assert!(reaches(&db, &mut world), "{victim:?}");
        wait(&mut world, &db, 1);
        let [tree, other] = [0, 1].map(|slot| &world.pool.slots[slot]);
        if victim.is_ntsd() {
            assert_eq!((tree.cpoint_catcher, other.cpoint_caught), (1, 0));
            continue;
        }
        assert_eq!((tree.cpoint_catcher, tree.shaking), (-1, 0), "{victim:?}");
        assert_eq!((other.cpoint_caught, other.shaking), (-1, 0), "{victim:?}");
        assert_eq!((other.hp, state(&db, other)), (500, 0), "{victim:?}");
    }
}

/// Moves that only reach for hidden bodies, and where they begin: the fighter, the frame and the way
/// to the victim.
const HIDDEN_MOVES: &[(&str, u32, u32, i32)] = &[
    ("Sakura's grab after a blow", 1, 306, 30),
    ("Sakura's grab while running", 1, 85, 40),
    ("Naruto's rasengan", 2, 256, 140),
    ("Naruto's rendan", 2, 295, 60),
    ("Shino's grab after a blow", 5, 318, 30),
    ("Neji's grab after a blow", 18, 155, 30),
    ("Neji's hakke", 18, 360, 60),
    ("Jiraiya's rasengan", 21, 235, 60),
    ("Shikamaru's shadow", 22, 240, 60),
    ("Kakuzu's hearts", 57, 385, 80),
];

/// The same for objects.
const HIDDEN_OBJECTS: &[(&str, u32, u32, i32)] = &[
    ("black fire", 205, 84, 0),
    ("a trap of wood", 205, 117, 40),
    ("sand", 205, 193, 40),
    ("a snake", 205, 315, 40),
    ("a rat of ink", 207, 115, 40),
    ("a flame", 211, 1, 40),
    ("a crow", 220, 31, 40),
    ("Manda", 223, 8, 40),
    ("a worm of clay", 407, 60, 40),
    ("a spider", 438, 53, 0),
    ("a ball of the four tails", 446, 31, 40),
    ("the creature of air", 450, 50, 40),
    ("the creature of thunder", 451, 67, -120),
    ("the creature of fire", 452, 85, 0),
    ("the creature of earth", 453, 11, 40),
    ("a paralysing shadow", 462, 5, 40),
    ("a trap of wire", 462, 205, 0),
    ("falling feathers", 462, 255, 40),
    ("Kakuzu's arm", 499, 0, 40),
    ("needles of ice", 516, 53, 40),
    ("a field of ice", 516, 80, 40),
];

/// Lets go of an object of team 1 that far before player 2. Player 1 is far away.
fn send(db: &AssetDb, id: u32, frame: u32, way: i32, victim: u32) -> WorldState {
    const SLOT: usize = 60;
    let mut world = face_off(db, 2, 0, victim);
    place(&mut world.pool.slots[0], 1500);
    let object = &mut world.pool.slots[SLOT];
    object.reset();
    object.file_idx = db.file_idx_by_id(id).expect("an object");
    (object.team, object.hp) = (1, 500);
    (object.z, object.z_position) = (400, 400.0);
    place(object, 640 - way);
    set_frame(object, frame);
    world.pool.exists[SLOT] = true;
    world
}

fn place(object: &mut Object, x: i32) {
    (object.x, object.x_position) = (x, f64::from(x));
}

/// NTSD with everybody else as a guest, from the real files.
fn real_ntsd_with_guests() -> AssetDb {
    let dist = DistDir::locate();
    let load = |edition| dist.load_vfs(edition, DATA_EXTENSIONS);
    let guests = Edition::ALL.into_iter().filter(|guest| !guest.is_ntsd());
    let files: Vec<_> = guests.map(|guest| (guest, load(guest))).collect();
    let guests = files.iter().map(|(guest, files)| (*guest, files));
    db_with_guests(Edition::Ntsd, &load(Edition::Ntsd), guests)
}

/// A move does the same to a guest as to somebody of NTSD: they lose as much and are held as long.
#[test]
#[ignore = "needs the real game data in dist/"]
fn real_moves_for_hidden_bodies_work_on_everybody() {
    /// Longer than anybody is held.
    const TICKS: usize = 260;
    /// Naruto, who is as heavy as Davis.
    const NINJA: u32 = 2;
    let db = real_ntsd_with_guests();
    let watch = |mut world: WorldState, ticks: usize| {
        let mut held = 0;
        for _ in 0..ticks {
            wait(&mut world, &db, 1);
            held += u32::from(state(&db, &world.pool.slots[1]) == HELD);
        }
        (500 - world.pool.slots[1].hp, held)
    };
    let mut wrong = Vec::new();
    let mut compare = |about: &str, holds: bool, play: &dyn Fn(u32) -> (i32, u32)| {
        let at_home = play(NINJA);
        // A shadow holds without hurting anybody.
        let works = if holds { at_home.1 } else { at_home.0 as u32 };
        assert!(works > 0, "{about} does nothing in NTSD: {at_home:?}");
        for guest in Edition::ALL.into_iter().filter(|guest| !guest.is_ntsd()) {
            let away = play(number(&db, guest, DAVIS));
            if away != at_home {
                wrong.push(format!("{about}: {guest:?} {away:?}, not {at_home:?}"));
            }
        }
    };
    for &(about, fighter, frame, way) in HIDDEN_MOVES {
        compare(about, true, &|victim| {
            let mut world = face_off(&db, fighter, frame, victim);
            place(&mut world.pool.slots[0], 640 - way);
            world.pool.slots[0].facing = 0;
            watch(world, TICKS)
        });
    }
    for &(about, id, frame, way) in HIDDEN_OBJECTS {
        compare(about, false, &|victim| {
            let (hurt, held) = watch(send(&db, id, frame, way, victim), 100);
            // Either is an effect.
            (hurt + held as i32, held)
        });
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A cage has walls for hidden bodies alone. A tree would take hold of guests again and again.
#[test]
#[ignore = "needs the real game data in dist/"]
fn real_walls_stop_everybody_and_trees_let_go() {
    const CAGE: (u32, u32) = (441, 145);
    const TREE: (u32, u32) = (417, 90);
    const RIGHT: InputState = InputState {
        right: true,
        ..NO_KEYS
    };
    let db = real_ntsd_with_guests();
    for edition in Edition::ALL {
        let victim = number(&db, edition, if edition.is_ntsd() { 2 } else { DAVIS });
        let walk = |mut world: WorldState| {
            for _ in 0..60 {
                step(&mut world, &db, [NO_KEYS, RIGHT]);
            }
            world.pool.slots[1].x - 640
        };
        let mut open = face_off(&db, 2, 0, victim);
        place(&mut open.pool.slots[0], 1500);
        let (open, caged) = (walk(open), walk(send(&db, CAGE.0, CAGE.1, -60, victim)));
        assert!(open > 150 && caged < 60, "{edition:?}: {open}, {caged}");
        if edition.is_ntsd() {
            continue;
        }
        for way in (-120..=120).step_by(20) {
            let mut world = send(&db, TREE.0, TREE.1, way, victim);
            for tick in 0..300 {
                wait(&mut world, &db, 1);
                let state = state(&db, &world.pool.slots[1]);
                assert_eq!(state, 0, "{edition:?}, {way} before a tree, tick {tick}");
            }
        }
    }
}

/// The real frames for a stagger let most fighters of NTSD out by jumping, some by defending or by an
/// attack, and throw one of them through the air. The ice holds all of them for as long as the original
/// holds its own.
#[test]
#[ignore = "needs the real game data in dist/"]
fn real_ninjas_cannot_leave_the_ice() {
    const FREEZE_BALL: u32 = 209;
    const ICE_TICKS: usize = 96;
    let dist = DistDir::locate();
    let load = |edition| (edition, dist.load_vfs(edition, DATA_EXTENSIONS));
    let (ntsd, vanilla, kate) = (
        load(Edition::Ntsd),
        load(Edition::Vanilla),
        load(Edition::Kate3),
    );
    std::thread::scope(|scope| {
        for (host, guest) in [(&vanilla, &ntsd), (&kate, &ntsd), (&ntsd, &kate)] {
            scope.spawn(move || {
                let db = db_with_guests(host.0, &host.1, [(guest.0, &guest.1)]);
                let ninjas = db
                    .roster
                    .iter()
                    .filter_map(|entry| db.file_idx_by_id(entry.id));
                let ninjas = ninjas.filter(|&index| db.home_edition(index).is_ntsd());
                let ids: Vec<u32> = ninjas.map(|index| db.files[index.as_usize()].id).collect();
                let by = if host.0.is_ntsd() { guest.0 } else { host.0 };
                let ball = number(&db, by, FREEZE_BALL);
                let mut never = Vec::new();
                for &id in &ids {
                    let about = format!("{id} in {:?}", host.0);
                    // No ball gets through to number 52 as he stands.
                    let world = [0, 222].into_iter().find_map(|from| {
                        let mut world = send(&db, ball, 0, 60, id);
                        set_frame(&mut world.pool.slots[1], from);
                        let hit = (0..40).any(|_| {
                            wait(&mut world, &db, 1);
                            let ninja = &world.pool.slots[1];
                            (ninja.frame_id1, ninja.wait_counter) == (220, -96)
                        });
                        hit.then_some(world)
                    });
                    let Some(world) = world else {
                        never.push(id % GUEST_ID_SPAN);
                        continue;
                    };
                    let quiet = in_the_ice(&db, world.clone(), &[0]);
                    let frozen = quiet.iter().filter(|ninja| ninja.wait_counter > -96);
                    let frozen: Vec<&Object> = frozen.collect();
                    assert_eq!(frozen.len(), ICE_TICKS, "{about}");
                    let is_near = |ninja: &Object| (ninja.x - 640).abs() < 40 && ninja.y > -10;
                    assert!(quiet.iter().all(is_near), "{about} is thrown about");
                    assert_helpless(&db, &world, &quiet, &about);
                }
                println!("{:?}: {} fighters", host.0, ids.len());
                // Deidara's bird is the only one with frames for ice.
                assert_eq!(never, [58], "in {:?}", host.0);
            });
        }
    });
}
