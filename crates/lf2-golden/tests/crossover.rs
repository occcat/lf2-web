//! Fighters from one edition in a match of another. Whatever they do goes by the rules and the numbers
//! of the edition that they come from. The match itself goes by those of the edition being played.

use lf2_core::{
    Edition, FileIdx, Lf2Prng, ObjSlot, VirtualKey, VisualRng, GUEST_ID_SPAN, MAX_OBJECTS,
};
use lf2_data::AssetDb;
use lf2_gameplay::{
    ai_control_object, attack_process, clicks_to_input_state, does_attack_success,
    world_process_firzen_fusion, AiWorldParams, AudioEvent, FrameInput, InputState, ObjectPool,
    TournamentManager, TournamentMatchType, WorldState,
};
use lf2_golden::assets::{db_with_guests, guest_id, synthetic_db_with_guests};
use lf2_golden::battle::{Match, Scenario, AWAY_CLASSIC, AWAY_GAMES};
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};

/// Whose weapons fall from the sky.
const SKY: i32 = 99;

/// Takes away what has just fallen from the sky. That is up to the edition being played.
fn clear_sky(world: &mut WorldState) {
    for slot in 0..MAX_OBJECTS {
        let object = &mut world.pool.slots[slot];
        if world.pool.exists[slot] && object.owner == SKY {
            object.reset();
            world.pool.exists[slot] = false;
        }
    }
}

/// The objects of a match, all by the numbers that they have at home.
fn by_original_ids(world: &WorldState, db: &AssetDb) -> ObjectPool {
    let mut pool = world.pool.clone();
    for object in pool.slots.iter_mut() {
        let id = db.original_id(object.file_idx);
        object.file_idx = id.map_or(FileIdx::NONE, |id| FileIdx(id as u16));
        for id in [
            &mut object.uid,
            &mut object.transformed_to_id,
            &mut object.fusion_self_id,
            &mut object.fusion_partner_id,
        ] {
            *id %= GUEST_ID_SPAN as i32;
        }
    }
    pool
}

/// What was to be heard in the last frame, with the names that the sounds have at home.
fn heard<'a>(world: &WorldState, db: &'a AssetDb) -> Vec<(i32, u32, &'a str)> {
    let name = |id| {
        db.sound_path(id)
            .and_then(|path| path.rsplit(['/', '\\']).next())
    };
    let sounds = world.audio_events.iter().map(|event| match *event {
        AudioEvent::ItemSound { world_x, sound_id } => (world_x, 0, name(sound_id).unwrap_or("")),
        AudioEvent::FixedSound { world_x, fixed_id } => (world_x, fixed_id, "fixed"),
    });
    sounds.collect()
}

/// Plays a match between fighters of an edition there and as guests of another one, side by side.
fn play_away(scenario: &Scenario, at_home: &AssetDb, away: &AssetDb) -> Result<(), String> {
    let (home, host) = (at_home.edition, away.edition);
    let mut here = Match::new(scenario, at_home);
    let mut there = Match::between_guests(scenario, away, 0);
    while here.frame() < scenario.frames {
        for game in [&mut here, &mut there] {
            game.step();
            clear_sky(&mut game.world);
        }
        let same = here.world.rng == there.world.rng
            && heard(&here.world, at_home) == heard(&there.world, away)
            && here.world.world_events == there.world.world_events
            && here.world.pool.exists == there.world.pool.exists;
        let pool = &there.world.pool;
        let stranger = (0..MAX_OBJECTS).find(|&slot| {
            pool.exists[slot]
                && away
                    .file(pool.slots[slot].file_idx)
                    .is_some_and(|file| file.guest.is_none())
        });
        if let Some(slot) = stranger {
            return Err(format!(
                "{home:?} in {host:?}, {}, frame {}: {} of {host:?} has turned up",
                scenario.name,
                there.frame(),
                id_in(pool, away, slot)
            ));
        }
        // Whatever differs in between shows up later.
        if same && !here.frame().is_multiple_of(10) {
            continue;
        }
        let [want, got] =
            [(&here, at_home), (&there, away)].map(|(game, db)| by_original_ids(&game.world, db));
        let slot = (0..MAX_OBJECTS).find(|&slot| {
            want.exists[slot] != got.exists[slot] || want.slots[slot] != got.slots[slot]
        });
        if !same || slot.is_some() {
            return Err(format!(
                "{home:?} in {host:?}, {}, frame {}, slot {slot:?}",
                scenario.name,
                here.frame()
            ));
        }
    }
    Ok(())
}

/// Plays `scenarios` for every edition and every other one that it can be a guest of.
fn play_all_away(
    scenarios: &[Scenario],
    load: impl Fn(Edition, Option<Edition>) -> AssetDb + Sync,
) {
    let reports: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = Edition::ALL
            .into_iter()
            .flat_map(|home| Edition::ALL.map(|host| (home, host)))
            .filter(|(home, host)| home != host)
            .map(|(home, host)| {
                let load = &load;
                scope.spawn(move || {
                    let (at_home, mut away) = (load(home, None), load(host, Some(home)));
                    // The arena is up to the edition being played.
                    away.backgrounds.clone_from(&at_home.backgrounds);
                    let played = scenarios.iter();
                    let played = played.map(|scenario| play_away(scenario, &at_home, &away));
                    played.filter_map(Result::err).collect::<Vec<_>>()
                })
            })
            .collect();
        let reports = workers
            .into_iter()
            .map(|worker| worker.join().expect("a match"));
        reports.flatten().collect()
    });
    assert!(reports.is_empty(), "\n{}", reports.join("\n"));
}

#[test]
fn guests_fight_as_at_home() {
    play_all_away(AWAY_GAMES, |edition, guest| {
        synthetic_db_with_guests(edition, guest.as_slice())
    });
}

#[test]
#[ignore = "needs the real game data in dist/"]
fn real_guests_fight_as_at_home() {
    let dist = DistDir::locate();
    play_all_away(&[AWAY_CLASSIC], |edition, guest| {
        let [own, other] = [edition, guest.unwrap_or(edition)]
            .map(|edition| dist.load_vfs(edition, DATA_EXTENSIONS));
        db_with_guests(edition, &own, guest.map(|guest| (guest, &other)))
    });
}

/// Puts an object into the pool, at 400 of 2400 in the middle of the arena.
fn place(pool: &mut ObjectPool, db: &AssetDb, slot: usize, id: u32, team: u32, frame: u32) {
    let (file_idx, _) = db.file_by_id(id).expect("a known object");
    let object = &mut pool.slots[slot];
    object.reset();
    object.file_idx = file_idx;
    object.team = team;
    (object.x, object.x_position) = (400, 400.0);
    (object.z, object.z_position) = (400, 400.0);
    (object.frame_id1, object.frame_id2) = (frame, frame);
    (object.frame_id3, object.frame_id4) = (frame, frame);
    (object.attackable_distance, object.vulnerable_distance) = (1000, 1000);
    pool.exists[slot] = true;
}

fn id_in(pool: &ObjectPool, db: &AssetDb, slot: usize) -> u32 {
    db.file(pool.slots[slot].file_idx).expect("a file").id
}

/// Whoever comes out when two of them run into each other, `None` without a fusion.
fn fuse(db: &AssetDb, first: u32, second: u32) -> Option<u32> {
    const RUNNING: u32 = 9;
    let mut pool = ObjectPool::new();
    place(&mut pool, db, 0, first, 1, RUNNING);
    place(&mut pool, db, 1, second, 1, RUNNING);
    world_process_firzen_fusion(&mut pool, db, 1);
    (!pool.exists[1]).then(|| {
        let ids = [
            pool.slots[0].fusion_self_id,
            pool.slots[0].fusion_partner_id,
        ];
        assert_eq!(ids.map(|id| id as u32), [first, second]);
        id_in(&pool, db, 0)
    })
}

#[test]
fn partners_of_a_fusion_come_from_the_same_edition() {
    let db = synthetic_db_with_guests(Edition::Ntsd, &[Edition::Vanilla, Edition::Kate3]);
    let [vanilla, kate] = [0, 1].map(|guest| move |id| guest_id(guest, id));
    // Firen has another number in Kate's editions, and so has Firzen.
    assert_eq!(fuse(&db, vanilla(7), vanilla(8)), Some(vanilla(51)));
    assert_eq!(fuse(&db, kate(3), kate(8)), Some(kate(55)));
    assert_eq!(fuse(&db, kate(7), kate(8)), None);
    assert_eq!(fuse(&db, vanilla(7), kate(8)), None);
    assert_eq!(fuse(&db, kate(3), vanilla(8)), None);
    // In NTSD they are somebody else.
    assert_eq!(fuse(&db, 7, 8), None);
    assert_eq!(fuse(&db, vanilla(7), 8), None);
}

/// A flying ball of `attacker` meets one of `injured`. The numbers of both afterwards, and whether the
/// first one flies on.
fn collide(db: &AssetDb, attacker: u32, injured: u32) -> ([u32; 2], bool) {
    let mut pool = ObjectPool::new();
    place(&mut pool, db, 0, attacker, 1, 0);
    place(&mut pool, db, 1, injured, 2, 0);
    let (mut rng, mut visual, mut audio) = (Lf2Prng::new(), VisualRng::new(7), Vec::new());
    let (first, second) = (ObjSlot(0), ObjSlot(1));
    does_attack_success(&mut pool, db, &mut rng, first, second, 0);
    assert_eq!(
        pool.slots[0].successful_attacks, 1,
        "{attacker} hits {injured}"
    );
    attack_process(&mut pool, db, &mut rng, &mut visual, &mut audio, first, 0);
    (
        [0, 1].map(|slot| id_in(&pool, db, slot)),
        pool.slots[0].frame_id1 != 10,
    )
}

#[test]
fn a_freeze_ball_only_freezes_what_can_be_frozen_at_home() {
    const BALL: u32 = 200;
    const FROST: u32 = 209;
    let db = synthetic_db_with_guests(Edition::Kate3, &[Edition::Vanilla, Edition::Ntsd]);
    let [vanilla, ntsd] = [0, 1].map(|guest| move |id| guest_id(guest, id));
    assert_eq!(collide(&db, FROST, BALL), ([FROST; 2], true));
    // It becomes one of whoever froze it.
    assert_eq!(collide(&db, FROST, vanilla(BALL)), ([FROST; 2], true));
    assert_eq!(
        collide(&db, vanilla(FROST), BALL),
        ([vanilla(FROST); 2], true)
    );
    // The jutsu of NTSD are no such balls, and it has something else by the number of the freeze ball.
    assert_eq!(
        collide(&db, FROST, ntsd(BALL)),
        ([FROST, ntsd(BALL)], false)
    );
    assert_eq!(
        collide(&db, ntsd(FROST), BALL),
        ([ntsd(FROST), BALL], false)
    );
    assert_eq!(
        collide(&db, FROST, ntsd(FROST)),
        ([FROST, ntsd(FROST)], false)
    );
}

#[test]
fn only_weapons_of_the_edition_being_played_fall_from_the_sky() {
    /// The first slot that they take.
    const WEAPONS: usize = 50;
    let db = synthetic_db_with_guests(Edition::Kate3, &[Edition::Ntsd]);
    let mut world = WorldState::new(Edition::Kate3);
    world.set_background(&db.backgrounds[0], 0);
    // Two teams, or the round is over and F8 does nothing.
    for seat in 0..2 {
        assert!(world.spawn_fighter(&db, seat, guest_id(0, 11), seat as u32 + 1, 600, 400, true));
    }
    let mut fallen = [0; 2];
    for frame in 0..4000 {
        let fkeys = if frame % 100 < 2 {
            vec![VirtualKey::F8 as u8]
        } else {
            Vec::new()
        };
        world.step_frame(
            &db,
            &FrameInput {
                fkeys,
                ..FrameInput::default()
            },
        );
        for slot in WEAPONS..MAX_OBJECTS {
            let object = &world.pool.slots[slot];
            if world.pool.exists[slot] && object.y <= -499 {
                let file = db.file(object.file_idx).expect("a file");
                assert_eq!(file.guest, None, "number {}", file.id);
                fallen[usize::from(object.owner == SKY)] += 1;
            }
            // Leaves room for the next ones.
            if object.y > -400 {
                world.pool.exists[slot] = false;
            }
        }
    }
    assert!(fallen.iter().all(|&weapons| weapons > 10), "{fallen:?}");
}

/// A match in which `id` is on that frame and somebody of the same kind stands far off.
fn begin_on(db: &AssetDb, id: u32, frame: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.set_background(&db.backgrounds[0], 0);
    for (seat, x) in [(0, 600), (1, 2000)] {
        assert!(world.spawn_fighter(db, seat, id, seat as u32 + 1, x, 400, true));
    }
    let fighter = &mut world.pool.slots[0];
    (fighter.frame_id1, fighter.frame_id2) = (frame, frame);
    (fighter.frame_id3, fighter.frame_id4) = (frame, frame);
    world
}

#[test]
fn a_guest_turns_into_somebody_of_the_same_edition() {
    const FIGHTER: u32 = 11;
    const OTHER: u32 = 2;
    const TURNING: u32 = 300;
    // NTSD's kind of transformation and the original's.
    for rule in [4000, 8000] {
        let mut db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Ntsd]);
        for (from, to) in [(FIGHTER, OTHER), (guest_id(0, FIGHTER), guest_id(0, OTHER))] {
            let (index, _) = db.file_by_id(from).expect("a fighter");
            let frames = &mut db.files[index.as_usize()].frames;
            frames.get_mut(TURNING as usize).expect("a frame").state = rule + OTHER;
            let mut world = begin_on(&db, from, TURNING);
            world.step_frame(&db, &FrameInput::default());
            assert_eq!(id_in(&world.pool, &db, 0), to, "{rule}");
        }
    }
}

/// They do so in NTSD only.
#[test]
fn a_clone_falls_with_its_master_if_that_is_the_rule_at_home() {
    /// Brings two clones on with defend, down and jump.
    const FIGHTER: u32 = 11;
    for (host, home) in [
        (Edition::Vanilla, Edition::Ntsd),
        (Edition::Ntsd, Edition::Vanilla),
    ] {
        let db = synthetic_db_with_guests(host, &[home]);
        for (id, edition) in [(FIGHTER, host), (guest_id(0, FIGHTER), home)] {
            let mut world = begin_on(&db, id, 0);
            for tick in 0..12 {
                let mut input = FrameInput::default();
                input.slot_inputs[0] = Some(InputState {
                    defend: tick == 0,
                    down: tick == 1,
                    jump: tick == 2,
                    ..InputState::default()
                });
                world.step_frame(&db, &input);
            }
            let clones: Vec<usize> = (50..MAX_OBJECTS)
                .filter(|&slot| world.pool.exists[slot] && id_in(&world.pool, &db, slot) == id)
                .collect();
            assert_eq!(clones.len(), 2);
            let master = &mut world.pool.slots[0];
            (master.hp, master.dark_hp) = (0, 0);
            for _ in 0..5 {
                world.step_frame(&db, &FrameInput::default());
            }
            for slot in clones {
                let fallen = world.pool.slots[slot].hp == 0;
                assert_eq!(fallen, edition == Edition::Ntsd, "{edition:?} in {host:?}");
            }
        }
    }
}

/// Rudolf becomes whoever he throws, wherever they come from, and himself again.
#[test]
fn rudolf_copies_a_guest_and_turns_back() {
    const RUDOLF: u32 = 5;
    /// Throws whoever he holds and copies them.
    const COPY: u32 = 125;
    const CAUGHT: u32 = 130;
    for (host, home) in [
        (Edition::Vanilla, Edition::Ntsd),
        (Edition::Ntsd, Edition::Vanilla),
    ] {
        let db = synthetic_db_with_guests(host, &[home]);
        for [rudolf, victim] in [[RUDOLF, guest_id(0, 2)], [guest_id(0, RUDOLF), 2]] {
            let mut world = WorldState::new(host);
            world.set_background(&db.backgrounds[0], 0);
            for (seat, id) in [rudolf, victim].into_iter().enumerate() {
                let x = 600 + 20 * seat as i32;
                assert!(world.spawn_fighter(&db, seat, id, seat as u32 + 1, x, 400, true));
            }
            for (slot, frame) in [(0, COPY), (1, CAUGHT)] {
                let fighter = &mut world.pool.slots[slot];
                (fighter.frame_id1, fighter.frame_id2) = (frame, frame);
                (fighter.frame_id3, fighter.frame_id4) = (frame, frame);
            }
            world.pool.slots[0].cpoint_catcher = 1;
            world.pool.slots[1].cpoint_caught = 0;
            let mut ids = Vec::new();
            for tick in 0..60 {
                if tick == 50 {
                    // The keys of D+J+A, which turn him back.
                    let turned = &mut world.pool.slots[0];
                    (turned.y, turned.y_position, turned.click_dja) = (0, 0.0, 3);
                }
                let idle = [Some(InputState::default()); 8];
                world.step_frame(
                    &db,
                    &FrameInput {
                        slot_inputs: idle,
                        ..FrameInput::default()
                    },
                );
                ids.push(id_in(&world.pool, &db, 0));
            }
            ids.dedup();
            assert_eq!(ids, [victim, rudolf], "{host:?}");
        }
    }
}

/// What a wounded computer presses over some time, with an object of its team in the frame of a healing
/// ball close by.
fn play_beside(db: &AssetDb, computer: u32, ball: Option<u32>) -> Vec<InputState> {
    const COMPUTER: usize = 10;
    const HEALING: u32 = 50;
    let mut pool = ObjectPool::new();
    place(&mut pool, db, 0, 1, 1, 0);
    place(&mut pool, db, COMPUTER, computer, 2, 0);
    (pool.slots[0].x, pool.slots[0].x_position) = (1500, 1500.0);
    pool.slots[COMPUTER].hp = 100;
    if let Some(ball) = ball {
        place(&mut pool, db, 60, ball, 2, HEALING);
        (pool.slots[60].x, pool.slots[60].x_position) = (250, 250.0);
    }
    let (mut rng, params) = (Lf2Prng::new(), AiWorldParams::default());
    (0..200)
        .map(|_| {
            ai_control_object(&mut pool, db, &mut rng, ObjSlot(COMPUTER as u16), &params);
            clicks_to_input_state(&pool.slots[COMPUTER])
        })
        .collect()
}

#[test]
fn a_computer_does_not_take_a_jutsu_for_a_healing_ball() {
    const DAVIS: u32 = 11;
    const BALL: u32 = 200;
    let db = synthetic_db_with_guests(Edition::Kate3, &[Edition::Vanilla, Edition::Ntsd]);
    let [vanilla, ntsd] = [0, 1].map(|guest| move |id| guest_id(guest, id));
    for computer in [DAVIS, vanilla(DAVIS)] {
        let alone = play_beside(&db, computer, None);
        assert!(play_beside(&db, computer, Some(BALL)) != alone);
        assert!(play_beside(&db, computer, Some(vanilla(BALL))) != alone);
        assert!(play_beside(&db, computer, Some(ntsd(BALL))) == alone);
    }
}

/// Bosses win against computers without one. Who is a boss goes by the number at home.
#[test]
fn a_guest_can_be_a_boss_of_a_championship() {
    let mut championship = TournamentManager::default();
    championship.init(TournamentMatchType::OneOnOne, 8);
    let contestant = &mut championship.contestants[0];
    for (id, is_boss) in [(52, true), (11, false), (-1, false)] {
        contestant.set_character(id, "");
        assert_eq!(contestant.is_boss, is_boss, "{id}");
    }
    for (id, is_boss) in [(52, true), (11, false)] {
        contestant.set_character(guest_id(3, id) as i32, "");
        assert_eq!(contestant.is_boss, is_boss, "guest {id}");
    }
}
