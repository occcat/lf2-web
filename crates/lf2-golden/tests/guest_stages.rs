//! Guests who play the stages and the survival mode of the edition that is being played. Stages, enemies,
//! allies and whatever falls from the sky all belong to that edition. A match goes on as with its own
//! fighters, and it can be rolled back at any time.

use lf2_core::{
    Edition, Lf2Prng, ObjSlot, VirtualKey, CRIMINAL_DAT, FACING_RIGHT, MAX_OBJECTS, STAGE_HERO_IDS,
    STAGE_META_BANDIT_HUNTER_ID, STAGE_META_HERO_ID, STAGE_META_MARK_BANDIT_HUNTER_ID,
    TYPE_CHARACTER,
};
use lf2_data::AssetDb;
use lf2_gameplay::{
    ai_control_object, clicks_to_input_state, starting_slot, AiWorldParams, FrameInput, InputState,
    ObjectPool, StageActiveQueueSlot, StageRuntime, StageSpawnEnv, StageUnitSpawnState, WorldEvent,
    WorldRollbackSim, WorldState,
};
use lf2_golden::assets::{db_with_guests, guest_id, synthetic_db_with_guests};
use lf2_golden::digest::{describe_differences, identical, Digest, Hasher, Sink};
use lf2_golden::pad::Pad;
use lf2_net::{RollbackSim, MAX_ROLLBACK_FRAMES};
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Original numbers of four fighters whom every edition has. The first two are played by humans.
const TEAM: [u32; 4] = [11, 2, 9, 1];
const HUMANS: usize = 2;
/// The second player falls again and again and has to wait for others to go on.
const UNLUCKY: usize = 1;
const FIRST_ENEMY: usize = 20;
const SURVIVAL: u32 = 50;
const LYING: u32 = 230;
/// If nobody comes on for so long, a match has come to a stop. Computers who miss the exit take 900.
const PATIENCE: u32 = 4000;
/// Whoever is so far below zero was struck by a blow that is meant to end the match.
const STRUCK_DOWN: i32 = -10_000;

fn is_character(db: &AssetDb, pool: &ObjectPool, slot: usize) -> bool {
    let file = db.file(pool.slots[slot].file_idx);
    pool.exists[slot] && file.is_some_and(|file| file.obj_type == TYPE_CHARACTER)
}

/// The enemies who are on the field.
fn enemies<'a>(db: &'a AssetDb, pool: &'a ObjectPool) -> impl Iterator<Item = usize> + 'a {
    (FIRST_ENEMY..MAX_OBJECTS)
        .filter(|&slot| is_character(db, pool, slot) && pool.slots[slot].team == 5)
}

/// Lies on the ground without any HP left.
fn beat(pool: &mut ObjectPool, slot: usize) {
    let object = &mut pool.slots[slot];
    object.hp = 0;
    (object.frame_id1, object.frame_id2) = (LYING, LYING);
    (object.frame_id3, object.frame_id4) = (LYING, LYING);
    object.wait_counter = 0;
}

/// A match in which the enemies, but not the players, are beaten sooner or later. All that happens
/// follows from the state, so a copy goes the same way.
///
/// The players only fight for show. How they get past a stage is not what counts here, so they do not
/// have to know the traps and riddles of each one.
#[derive(Clone)]
struct Campaign {
    db: Arc<AssetDb>,
    world: WorldState,
    pads: [Pad; HUMANS],
    /// The enemies on the field fall every so many ticks. Every other time all else that is hostile
    /// goes as well, such as traps and scenery that somebody would have to break.
    fight: u32,
    /// Everybody but the unlucky one is healed in time.
    healed: bool,
    tick: u32,
    trace: Hasher,
}

impl Campaign {
    /// `editions` are those of the four fighters, by their place in [`AssetDb::guests`].
    fn start(db: &Arc<AssetDb>, editions: [u8; 4], stage: u32, fight: u32) -> Self {
        let mut world = WorldState::new(db.edition);
        let bg_index = (stage / 10) as usize + 1;
        if let Some(bg) = db.backgrounds.get(bg_index) {
            world.set_background(bg, bg_index);
        }
        for (seat, (original, guest)) in TEAM.into_iter().zip(editions).enumerate() {
            let (id, x) = (guest_id(guest, original), 200 + 40 * seat as i32);
            assert!(world.spawn_fighter(db, seat, id, 1, x, 400, seat < HUMANS));
        }
        world.start_stage(stage);
        Self {
            db: Arc::clone(db),
            world,
            pads: [Pad::new(1), Pad::new(2)],
            fight,
            healed: true,
            tick: 0,
            trace: Hasher::default(),
        }
    }

    fn fighters() -> [usize; 4] {
        std::array::from_fn(|seat| starting_slot(seat, seat < HUMANS))
    }

    /// The stage and the phase, or the wave in survival mode.
    fn place(&self) -> Option<(u32, u32)> {
        let stage = &self.world.stage_runtime;
        let part = if self.world.is_survival_stage {
            self.world.survival_runtime.current_wave
        } else {
            stage.current_phase
        };
        stage
            .phase_spawned
            .then_some((stage.current_stage_id, part))
    }

    /// How many units of the phase have come on.
    fn arrivals(&self) -> i32 {
        let queue = self.world.stage_runtime.active_queue.iter();
        queue.map(|entry| entry.unit_state.spawned_count).sum()
    }

    /// The match is lost and the scores have been read.
    fn is_over(&self) -> bool {
        let mut events = self.world.world_events.iter();
        events.any(|event| matches!(event, WorldEvent::ReturnToMenu))
    }

    fn all_stand(&self) -> bool {
        let slots = &self.world.pool.slots;
        Self::fighters().iter().all(|&slot| slots[slot].hp > 0)
    }

    fn step(&mut self) {
        let (world, db) = (&mut self.world, &*self.db);
        if self.tick % self.fight == self.fight - 1 {
            for slot in enemies(db, &world.pool).collect::<Vec<_>>() {
                if world.pool.slots[slot].hp > 0 {
                    beat(&mut world.pool, slot);
                }
            }
            beat(&mut world.pool, UNLUCKY);
            if self.tick / self.fight % 2 == 1 {
                for slot in FIRST_ENEMY..MAX_OBJECTS {
                    world.pool.exists[slot] &= world.pool.slots[slot].team != 5;
                }
            }
        }
        for slot in Self::fighters() {
            let fighter = &mut world.pool.slots[slot];
            if self.healed && slot != UNLUCKY && (STRUCK_DOWN..150).contains(&fighter.hp) {
                (fighter.hp, fighter.dark_hp) = (fighter.max_hp, fighter.max_hp);
            }
        }

        let mut input = FrameInput::default();
        for (seat, pad) in self.pads.iter_mut().enumerate() {
            let buttons = InputState::from_packed_byte(pad.next_buttons());
            input.slot_inputs[seat] = Some(if world.round_counter > 0 {
                // A key leads on from the scores.
                InputState {
                    attack: self.tick % 20 < 2,
                    ..Default::default()
                }
            } else if world.stage_exit_open {
                // Around the boxes on the way and over them.
                InputState {
                    right: true,
                    up: self.tick % 160 < 60,
                    down: (80..140).contains(&(self.tick % 160)),
                    jump: self.tick % 50 < 2,
                    ..Default::default()
                }
            } else {
                buttons
            });
        }
        let recorded = world.step_frame(db, &input);
        self.tick += 1;
        recorded.digest(&mut self.trace);
        world.audio_events.digest(&mut self.trace);
        world.world_events.digest(&mut self.trace);
        self.trace.word(world.state_hash64());
    }

    /// What must hold after each tick.
    fn check(&self) -> Result<(), String> {
        let (world, db) = (&self.world, &*self.db);
        for slot in Self::fighters() {
            let object = &world.pool.slots[slot];
            let file = db.file(object.file_idx).filter(|_| world.pool.exists[slot]);
            let file = file.ok_or_else(|| format!("fighter {slot} is gone"))?;
            if file.guest.is_none() {
                return Err(format!("fighter {slot} has become {}", file.id));
            }
            if !file.frames.is_present(object.frame_id1 as i32) {
                let frame = object.frame_id1;
                return Err(format!("fighter {slot} is on {frame}, which is missing"));
            }
        }
        // Whoever has copied one of the players looks like them.
        for enemy in enemies(db, &world.pool).map(|slot| &world.pool.slots[slot]) {
            let guest = db.file(enemy.file_idx).filter(|file| file.guest.is_some());
            if let Some(file) = guest.filter(|file| enemy.transformed_to_id != file.id as i32) {
                return Err(format!("{} is an enemy", file.id));
            }
        }
        Ok(())
    }

    /// Everybody is at the left again, on their feet or about to get up. A chapter begins with those who
    /// were chosen in full health.
    fn check_arrival(&self, new_chapter: bool) -> Result<(), String> {
        for (seat, slot) in Self::fighters().into_iter().enumerate() {
            let fighter = &self.world.pool.slots[slot];
            let (x, hp) = (fighter.x, fighter.hp);
            if !(20..=120).contains(&x) || hp <= 0 {
                return Err(format!("fighter {slot} arrives at {x} with {hp} HP"));
            }
            let id = self.db.file(fighter.file_idx).map(|file| file.id);
            let chosen = self.world.slots[seat].char_id;
            if new_chapter && (id != Some(chosen) || hp != 500) {
                return Err(format!("{chosen} begins as {id:?} with {hp} HP"));
            }
        }
        Ok(())
    }
}

/// Matches are rolled back after so many ticks each. `rollback_state` has shorter ones in which that happens
/// all the time.
const NOW_AND_THEN: u32 = 4 * MAX_ROLLBACK_FRAMES as u32;

/// Rolls back the deepest possible distance, and compares every field.
struct Rollback {
    sim: WorldRollbackSim,
    snapshot: WorldState,
}

impl Rollback {
    fn new(game: &Campaign) -> Self {
        let sim = WorldRollbackSim::new(game.world.clone(), Arc::clone(&game.db));
        let snapshot = sim.alloc_snapshot();
        Self { sim, snapshot }
    }

    /// `base` is the match [`MAX_ROLLBACK_FRAMES`] ticks before `game`.
    fn check(&mut self, base: &Campaign, game: &Campaign) -> Result<(), String> {
        self.sim.world.clone_from(&base.world);
        self.sim.capture_snapshot(&mut self.snapshot);
        self.sim.world.clone_from(&game.world);
        self.sim.restore_snapshot(&self.snapshot);
        let mut replay = base.clone();
        std::mem::swap(&mut replay.world, &mut self.sim.world);
        if !identical(&replay.world, &base.world) {
            let differences = describe_differences(&base.world, &replay.world);
            return Err(format!("restoring tick {}: {differences}", base.tick));
        }
        for _ in 0..MAX_ROLLBACK_FRAMES {
            replay.step();
        }
        if replay.trace.finish() != game.trace.finish() || !identical(&replay.world, &game.world) {
            let differences = describe_differences(&game.world, &replay.world);
            return Err(format!("replaying from tick {}: {differences}", base.tick));
        }
        Ok(())
    }
}

/// Plays until `done` and returns the places on the way.
fn play(game: &mut Campaign, done: impl Fn(&Campaign) -> bool) -> Result<Vec<(u32, u32)>, String> {
    let mut rollback = Rollback::new(game);
    let mut base = game.clone();
    let mut places = Vec::new();
    let mut last_change = 0;
    while !done(game) {
        let before = (game.world.stage_runtime.current_stage_id, game.arrivals());
        game.step();
        let about = |report| format!("tick {}, {:?}: {report}", game.tick, game.place());
        game.check().map_err(about)?;
        let stage = game.world.stage_runtime.current_stage_id;
        if stage != before.0 {
            let new_chapter = stage / 10 != before.0 / 10;
            game.check_arrival(new_chapter).map_err(about)?;
        }
        if let Some(place) = game.place().filter(|place| places.last() != Some(place)) {
            places.push(place);
            last_change = game.tick;
            if game.world.is_survival_stage && !game.all_stand() {
                return Err(about("not everybody has another chance".into()));
            }
        }
        if game.arrivals() != before.1 {
            last_change = game.tick;
        }
        if game.tick - last_change > PATIENCE {
            return Err(about("nothing happens any more".into()));
        }
        let since = game.tick - base.tick;
        if since == MAX_ROLLBACK_FRAMES as u32 {
            rollback.check(&base, game).map_err(about)?;
        }
        if game.tick.is_multiple_of(NOW_AND_THEN) {
            base = game.clone();
        }
    }
    Ok(places)
}

/// Every edition with guests from all the others.
fn all_hosts(check: impl Fn(&Arc<AssetDb>) -> Result<(), String> + Sync) {
    let reports: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = Edition::ALL
            .into_iter()
            .map(|host| {
                let check = &check;
                scope.spawn(move || {
                    let others = Edition::ALL.into_iter().filter(|&guest| guest != host);
                    let others: Vec<_> = others.collect();
                    let db = Arc::new(synthetic_db_with_guests(host, &others));
                    let report = check(&db).err();
                    report.map(|report| format!("in {host:?}: {report}"))
                })
            })
            .collect();
        let reports = workers.into_iter();
        reports
            .filter_map(|worker| worker.join().expect("a match"))
            .collect()
    });
    assert!(reports.is_empty(), "\n{}", reports.join("\n"));
}

/// Humans and computers from every other edition.
const LINEUPS: [[u8; 4]; 2] = [[0, 1, 2, 3], [2, 3, 0, 1]];

#[test]
fn guests_play_the_stages_to_the_end() {
    all_hosts(|db| {
        for editions in LINEUPS {
            let mut game = Campaign::start(db, editions, 0, 60);
            let places = play(&mut game, |game| game.world.curtain_active)?;
            assert_eq!(places, [(0, 0), (0, 1), (0, 2), (1, 0), (10, 0)]);
        }
        Ok(())
    });
}

#[test]
fn guests_who_have_all_fallen_lose_the_match() {
    all_hosts(|db| {
        for editions in LINEUPS {
            let mut game = Campaign::start(db, editions, 0, 60);
            play(&mut game, |game| game.tick == 30)?;
            game.healed = false;
            game.fight = u32::MAX;
            for slot in 0..MAX_OBJECTS {
                let team = game.world.pool.slots[slot].team;
                if team == 1 && is_character(db, &game.world.pool, slot) {
                    beat(&mut game.world.pool, slot);
                }
            }
            let places = play(&mut game, Campaign::is_over)?;
            assert_eq!(places, [(0, 0)]);
            assert!((144..600).contains(&(game.tick - 30)), "{}", game.tick);
        }
        Ok(())
    });
}

/// The first waves come from the file, the others are made up. Whoever has fallen gets up with the next.
#[test]
fn guests_survive_wave_after_wave() {
    all_hosts(|db| {
        for editions in LINEUPS {
            let mut game = Campaign::start(db, editions, SURVIVAL, 60);
            for wave in 1..=12 {
                let arrived = |game: &Campaign| game.place() == Some((SURVIVAL, wave));
                play(&mut game, arrived)?;
                let unlucky = &game.world.pool.slots[UNLUCKY];
                assert!(unlucky.hp > 0, "wave {wave}");
                // Beaten right before the next wave, if not before.
                if wave > 1 {
                    assert!(
                        (50..=150).contains(&unlucky.x),
                        "wave {wave}: {}",
                        unlucky.x
                    );
                }
            }
            assert!(!game.world.stage_runtime.cleared);
        }
        Ok(())
    });
}

/// Every edition's stages with guests from each of the others. The players win every fight, but only
/// after a while, and are beaten up until then.
#[test]
#[ignore = "needs the real game data in dist/"]
fn real_guests_play_the_stages_to_the_end() {
    let dist = DistDir::locate();
    let files = Edition::ALL.map(|edition| (edition, dist.load_vfs(edition, DATA_EXTENSIONS)));
    let reports: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (files.iter())
            .flat_map(|host| files.iter().map(move |guest| (host, guest)))
            .filter(|(host, guest)| host.0 != guest.0)
            .map(|((host, own), (guest, other))| {
                scope.spawn(move || {
                    let db = Arc::new(db_with_guests(*host, own, [(*guest, other)]));
                    let report = play_real_stages(&db).err();
                    report.map(|report| format!("{guest:?} in {host:?}: {report}"))
                })
            })
            .collect();
        let reports = workers.into_iter();
        reports
            .filter_map(|worker| worker.join().expect("a match"))
            .collect()
    });
    assert!(reports.is_empty(), "\n{}", reports.join("\n"));
}

/// In some of Kate's chapters the last thing to come on strikes everybody down. The scores follow, and
/// whoever wants to go on chooses the next chapter.
fn play_real_stages(db: &Arc<AssetDb>) -> Result<(), String> {
    let catalog = &db.stages;
    let (mut played, mut chapter) = (BTreeSet::new(), Some(0));
    while let Some(first) = chapter {
        let mut game = Campaign::start(db, [0; 4], first, 150);
        let over = |game: &Campaign| game.world.curtain_active || game.is_over();
        let places = play(&mut game, over)?;
        played.extend(places.iter().map(|&(stage, _)| stage));
        let &(stage, phase) = places.last().ok_or("nothing comes on")?;
        let phases = catalog.get(stage).map_or(0, |stage| stage.phases.len());
        if catalog.next_in_chapter(stage).is_some() || phase as usize + 1 != phases {
            return Err(format!("lost in phase {phase} of stage {stage}"));
        }
        chapter = catalog.next_chapter(stage);
    }
    let campaign = catalog.stages.keys().copied();
    let campaign: BTreeSet<u32> = campaign.filter(|&stage| stage < SURVIVAL).collect();
    if played != campaign {
        return Err(format!("{played:?} instead of {campaign:?}"));
    }

    let mut game = Campaign::start(db, [0; 4], SURVIVAL, 150);
    let arrived = |game: &Campaign| game.place() == Some((SURVIVAL, 12));
    play(&mut game, arrived)?;
    Ok(())
}

/// Heroes, bandits and criminals of a stage come from its edition, whoever plays. Difficulty changes the HP
/// of all but the criminals.
#[test]
fn a_stage_draws_its_people_from_its_own_edition() {
    for host in Edition::ALL {
        let guests = Edition::ALL.into_iter().filter(|&guest| guest != host);
        let db = synthetic_db_with_guests(host, &guests.collect::<Vec<_>>());
        for (entry, expected, hp) in [
            (STAGE_META_HERO_ID, &STAGE_HERO_IDS[..], 150),
            (STAGE_META_BANDIT_HUNTER_ID, &[30, 31], 150),
            (STAGE_META_MARK_BANDIT_HUNTER_ID, &[30, 31, 32], 150),
            (CRIMINAL_DAT, &[CRIMINAL_DAT], 100),
        ] {
            let mut stage = StageRuntime::new();
            let (mut pool, mut rng) = (ObjectPool::new(), Lf2Prng::new());
            let mut unit = StageUnitSpawnState {
                id: entry as i32,
                hp: 100,
                ..Default::default()
            };
            let env = StageSpawnEnv {
                difficulty: -1,
                ..Default::default()
            };
            let mut seen = BTreeSet::new();
            for _ in 0..100 {
                let slot = stage.spawn_unit(&mut pool, &db, &mut rng, &mut unit, 0, env);
                let object = &pool.slots[usize::try_from(slot).expect("a slot")];
                let id = db.file(object.file_idx).expect("a file").id;
                seen.insert(id);
                let times = if id == 32 { 4 } else { 1 };
                assert_eq!(object.hp, hp * times, "{id} in {host:?}");
            }
            let expected: BTreeSet<u32> = expected.iter().copied().collect();
            assert_eq!(seen, expected, "{entry} in {host:?}");
        }
    }
}

/// When all slots are taken, an enemy may take the place of a soldier who has changed sides. A guest is
/// none, even one with the number of a soldier.
#[test]
fn guests_do_not_make_room_like_soldiers() {
    const BANDIT: u32 = 30;
    let db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Kate3, Edition::Ntsd]);
    let slot_for_enemy = |ally: u32| {
        let mut pool = ObjectPool::new();
        for slot in FIRST_ENEMY..MAX_OBJECTS {
            let object = &mut pool.slots[slot];
            object.file_idx = db.file_idx_by_id(ally).expect("a fighter");
            (object.team, object.owner) = (1, slot as i32);
            (object.hp, object.max_hp) = (180, 180);
            pool.exists[slot] = true;
        }
        let mut stage = StageRuntime::new();
        stage.active_queue.push(StageActiveQueueSlot {
            unit_state: StageUnitSpawnState {
                id: 31,
                hp: 100,
                act: 0,
                ..Default::default()
            },
            total: 1,
            instances: 1,
            ..Default::default()
        });
        let (mut rng, env) = (Lf2Prng::new(), StageSpawnEnv::default());
        stage.spawn_queued_unit(&mut pool, &db, &mut rng, 0, 0, env)
    };
    assert_eq!(slot_for_enemy(BANDIT), FIRST_ENEMY as i32);
    for guest in 0..2 {
        assert_eq!(slot_for_enemy(guest_id(guest, BANDIT)), -1, "guest {guest}");
    }
}

/// What a computer on the side of the players does about an enemy.
fn play_as_ally(db: &AssetDb, id: u32, slot: usize, difficulty: i32) -> Vec<InputState> {
    let mut pool = ObjectPool::new();
    for (slot, id, team, x) in [(slot, id, 1, 300), (300, 31, 5, 700)] {
        let object = &mut pool.slots[slot];
        object.reset();
        object.file_idx = db.file_idx_by_id(id).expect("a fighter");
        (object.team, object.owner) = (team, slot as i32);
        (object.x, object.x_position) = (x, f64::from(x));
        (object.z, object.z_position) = (300, 300.0);
        pool.exists[slot] = true;
    }
    let params = AiWorldParams {
        mode: 1,
        difficulty,
        ..Default::default()
    };
    let mut rng = Lf2Prng::new();
    (0..400)
        .map(|_| {
            ai_control_object(&mut pool, db, &mut rng, ObjSlot(slot as u16), &params);
            clicks_to_input_state(&pool.slots[slot])
        })
        .collect()
}

/// Heroes on the side of the players do their best, however easy the match is. Among guests that is
/// everybody who can be chosen.
#[test]
fn guests_who_can_be_chosen_help_like_heroes() {
    const DAVIS: u32 = 11;
    const BANDIT: u32 = 30;
    const FIRZEN: u32 = 51;
    /// Only comes on as somebody's helper in NTSD.
    const HELPER: u32 = 33;
    let db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Kate3, Edition::Ntsd]);
    let does_its_best =
        |id: u32, slot: usize| play_as_ally(&db, id, slot, 0) == play_as_ally(&db, id, slot, 2);
    for (id, expected) in [
        (DAVIS, true),
        (BANDIT, false),
        (FIRZEN, false),
        (guest_id(0, DAVIS), true),
        (guest_id(0, BANDIT), true),
        (guest_id(0, FIRZEN), true),
        (guest_id(0, HELPER), true),
        (guest_id(1, DAVIS), true),
        (guest_id(1, FIRZEN), true),
        (guest_id(1, HELPER), false),
    ] {
        assert_eq!(does_its_best(id, 40), expected, "{id} as an ally");
        assert!(does_its_best(id, 12), "{id} next to a player");
    }
}

const MILK: u32 = 122;
const BEER: u32 = 123;
const BOTTLE: usize = 60;

/// Somebody who is weak and tired with a bottle in their hand, and somebody else far away.
fn thirsty(db: &AssetDb, id: u32, is_human: bool, bottle: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, id, 1, 300, 400, is_human));
    assert!(world.spawn_fighter(db, 1, id, 2, 1400, 400, true));
    let slot = starting_slot(0, is_human);
    let holder = &mut world.pool.slots[slot];
    (holder.hp, holder.dark_hp, holder.mp) = (100, 200, 0);
    (holder.weapon_type, holder.weapon_id) = (6, BOTTLE as i32);
    let object = &mut world.pool.slots[BOTTLE];
    object.reset();
    object.file_idx = db.file_idx_by_id(bottle).expect("a bottle");
    (object.weapon_hp, object.hp, object.team) = (100, 200, 1);
    (object.weapon_type, object.holder_id) = (-1, slot as i32);
    world.pool.exists[BOTTLE] = true;
    world
}

/// Plays for so many ticks with those keys held.
fn hold(world: &mut WorldState, db: &AssetDb, keys: InputState, ticks: usize) {
    for _ in 0..ticks {
        let mut input = FrameInput::default();
        input.slot_inputs[0] = Some(keys);
        world.step_frame(db, &input);
        let drinker = &world.pool.slots[0];
        let file = db.file(drinker.file_idx).expect("a fighter");
        let frame = drinker.frame_id1;
        assert!(
            file.frames.is_present(frame as i32),
            "{} is on {frame}",
            file.id
        );
    }
}

/// What a bottle gives somebody who presses attack once: HP, dark HP and MP. Nothing if they do not finish
/// it.
fn drink_up(db: &AssetDb, id: u32, bottle: u32) -> Option<[i32; 3]> {
    let mut world = thirsty(db, id, true, bottle);
    let attack = InputState {
        attack: true,
        ..Default::default()
    };
    hold(&mut world, db, InputState::default(), 5);
    hold(&mut world, db, attack, 2);
    hold(&mut world, db, InputState::default(), 118);
    let drinker = &world.pool.slots[0];
    let finished = drinker.weapon_type == 0;
    // They breathe again as soon as nothing is left.
    assert!(!finished || drinker.wait_counter >= 0, "{id} stands still");
    finished.then_some([drinker.hp, drinker.dark_hp, drinker.mp])
}

/// Everybody else goes to the frame for it, whether they are guests or not. So do the fighters of NTSD at
/// home, where that frame is something else.
#[test]
fn whoever_does_not_drink_standing_goes_to_the_frame_for_it() {
    const DAVIS: u32 = 11;
    let frame_of = |host: Edition, guest: Edition, id: u32| {
        let db = synthetic_db_with_guests(host, &[guest]);
        let mut world = thirsty(&db, id, true, MILK);
        for tick in 0..8 {
            let mut input = FrameInput::default();
            input.slot_inputs[0] = Some(InputState {
                attack: tick == 5,
                ..Default::default()
            });
            world.step_frame(&db, &input);
        }
        (world.pool.slots[0].frame_id1, world.pool.slots[BOTTLE].hp)
    };
    let (vanilla, kate, ntsd) = (Edition::Vanilla, Edition::Kate1, Edition::Ntsd);
    let at_home = frame_of(vanilla, kate, DAVIS);
    assert_eq!(at_home.0, 55);
    assert!(at_home.1 < 200);
    assert_eq!(frame_of(vanilla, kate, guest_id(0, DAVIS)), at_home);
    assert_eq!(frame_of(vanilla, ntsd, guest_id(0, DAVIS)), (0, at_home.1));
    assert_eq!(frame_of(ntsd, kate, DAVIS), (55, 200));
}

/// In NTSD there is nothing to drink, so its fighters have no frames for it. As guests they find what the
/// stages of the others heal their players with.
#[test]
fn guests_drink_what_they_find() {
    const DAVIS: u32 = 11;
    for host in Edition::ALL.into_iter().filter(|host| !host.is_ntsd()) {
        let guests = Edition::ALL.into_iter().filter(|&guest| guest != host);
        let db = synthetic_db_with_guests(host, &guests.collect::<Vec<_>>());
        for bottle in [MILK, BEER] {
            let expected = drink_up(&db, DAVIS, bottle);
            assert!(expected.is_some());
            for guest in 0..4 {
                let got = drink_up(&db, guest_id(guest, DAVIS), bottle);
                assert_eq!(got, expected, "guest {guest} in {host:?} with {bottle}");
            }
        }
    }
}

#[test]
#[ignore = "needs the real game data in dist/"]
fn real_guests_drink_what_they_find() {
    let dist = DistDir::locate();
    let files = Edition::ALL.map(|edition| (edition, dist.load_vfs(edition, DATA_EXTENSIONS)));
    for (host, own) in files.iter().filter(|(host, _)| !host.is_ntsd()) {
        for (guest, other) in files.iter().filter(|(guest, _)| guest != host) {
            let db = db_with_guests(*host, own, [(*guest, other)]);
            // One of NTSD has a move of his own for the key.
            let can_drink = |id: &u32| {
                let file = db.file_by_id(*id).map(|(_, file)| file);
                let file = file.filter(|file| file.guest.is_some());
                file.is_some_and(|file| file.frames.get(0).is_some_and(|f| f.hit_a == 0))
            };
            for id in db.roster.iter().map(|entry| entry.id).filter(can_drink) {
                for bottle in [MILK, BEER] {
                    let got = drink_up(&db, id, bottle);
                    assert!(got.is_some(), "{id} in {host:?} with {bottle}");
                }
            }
        }
    }
}

/// Without a frame for it they drink as they stand. That goes on without the key until they defend, as it
/// does with everybody. There is no drinking in the air.
#[test]
fn a_guest_without_a_frame_for_it_drinks_standing() {
    const DAVIS: u32 = 11;
    let db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Ntsd]);
    let left = |world: &WorldState| world.pool.slots[BOTTLE].hp;
    let press = |key: fn(&mut InputState)| {
        let mut keys = InputState::default();
        key(&mut keys);
        keys
    };
    let mut world = thirsty(&db, guest_id(0, DAVIS), true, MILK);
    hold(&mut world, &db, InputState::default(), 5);
    hold(&mut world, &db, press(|keys| keys.attack = true), 2);
    let place = world.pool.slots[0].x;
    hold(&mut world, &db, press(|keys| keys.right = true), 30);
    assert_eq!(world.pool.slots[0].x, place, "nobody drinks on the way");
    let after_a_while = left(&world);
    assert!((130..145).contains(&after_a_while), "{after_a_while} left");

    hold(&mut world, &db, press(|keys| keys.defend = true), 2);
    let stopped = left(&world);
    assert!(after_a_while - stopped <= 2, "{stopped} left");
    hold(&mut world, &db, InputState::default(), 40);
    hold(&mut world, &db, press(|keys| keys.jump = true), 10);
    hold(&mut world, &db, press(|keys| keys.attack = true), 5);
    assert!(world.pool.slots[0].y < 0);
    assert_eq!(left(&world), stopped);

    hold(&mut world, &db, InputState::default(), 60);
    hold(&mut world, &db, press(|keys| keys.attack = true), 90);
    assert_eq!(world.pool.slots[0].weapon_type, 0);
    // Nothing is left of it, and they are free to go.
    let place = world.pool.slots[0].x;
    hold(&mut world, &db, press(|keys| keys.right = true), 20);
    assert!(world.pool.slots[0].x > place);
}

/// A blow ends it. Whoever staggers is not frozen, although a counter stands for either.
#[test]
fn a_blow_ends_the_drink() {
    const DAVIS: u32 = 11;
    const STAGGER: u32 = 220;
    const LYING_DOWN: u32 = 182;
    let db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Ntsd]);
    let mut world = thirsty(&db, guest_id(0, DAVIS), true, MILK);
    let attack = InputState {
        attack: true,
        ..Default::default()
    };
    hold(&mut world, &db, attack, 20);
    // Poisoned, or else a punch would be too much for the shortest stagger.
    world.pool.slots[0].fall = -10;
    let puncher = &mut world.pool.slots[1];
    (puncher.x, puncher.x_position, puncher.facing) = (340, 340.0, 1);
    let mut frames = Vec::new();
    for tick in 0..60 {
        let mut input = FrameInput::default();
        input.slot_inputs[1] = Some(InputState {
            attack: tick < 2,
            ..Default::default()
        });
        world.step_frame(&db, &input);
        let frame = world.pool.slots[0].frame_id1;
        if frames.last() != Some(&frame) {
            frames.push(frame);
        }
    }
    assert!(frames.contains(&STAGGER) && !frames.contains(&LYING_DOWN));
    assert!(
        frames.last() < Some(&5),
        "they do not come round: {frames:?}"
    );
}

/// Once the bottle is broken they only stand there. A punch makes them stagger as it does with anybody,
/// however much of the drink was still to come.
#[test]
fn a_blow_after_the_bottle_broke_is_only_a_blow() {
    const DAVIS: u32 = 11;
    const PUNCH: u32 = 61;
    const STAGGERING: u32 = 11;
    let db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Ntsd]);
    let staggered = |drinks: bool, delay: usize| {
        let mut world = thirsty(&db, guest_id(0, DAVIS), true, MILK);
        let attack = InputState {
            attack: drinks,
            ..Default::default()
        };
        hold(&mut world, &db, attack, 20);
        assert_eq!(world.pool.slots[0].wait_counter < 0, drinks);
        let break_it = FrameInput {
            fkeys: vec![VirtualKey::F9 as u8],
            ..Default::default()
        };
        // The keys are only looked at in every other tick.
        for _ in 0..2 {
            world.step_frame(&db, &break_it);
        }
        hold(&mut world, &db, InputState::default(), delay);
        assert!(!world.pool.exists[BOTTLE]);
        world.pool.slots[0].fall = -10;
        let puncher = &mut world.pool.slots[1];
        (puncher.x, puncher.x_position, puncher.facing) = (340, 340.0, 1);
        (puncher.frame_id1, puncher.frame_id2, puncher.wait_counter) = (PUNCH, PUNCH, 0);
        let mut ticks = 0;
        for _ in 0..130 {
            world.step_frame(&db, &FrameInput::default());
            let victim = &world.pool.slots[0];
            let file = db.file(victim.file_idx).expect("a fighter");
            let frame = file.frames.get(victim.frame_id1 as usize);
            ticks += u32::from(frame.is_some_and(|frame| frame.state == STAGGERING));
        }
        ticks
    };
    let expected = staggered(false, 2);
    assert!((1..30).contains(&expected), "{expected}");
    for delay in 2..100 {
        assert_eq!(staggered(true, delay), expected, "{delay} ticks later");
    }
}

/// Computers know what a bottle is for. How soon they come to it depends on the draws.
#[test]
fn a_computer_without_a_frame_for_it_drinks_too() {
    const DAVIS: u32 = 11;
    let db = synthetic_db_with_guests(Edition::Vanilla, &[Edition::Ntsd]);
    let slot = starting_slot(0, false);
    let empties_it = |id: u32, draws: usize| {
        let mut world = thirsty(&db, id, false, MILK);
        for _ in 0..draws {
            world.rng.next(0, 100);
        }
        (0..600).any(|_| {
            world.step_frame(&db, &FrameInput::default());
            world.pool.slots[slot].weapon_type == 0 && world.pool.slots[BOTTLE].hp <= 0
        })
    };
    for id in [DAVIS, guest_id(0, DAVIS)] {
        let finished = (0..40).filter(|n| empties_it(id, 7 * n)).count();
        assert!(finished >= 36, "{id} drinks in {finished} of 40 matches");
    }
}

/// How much a weapon that has fallen from the sky hurts somebody who is struck with it, and somebody it
/// is thrown at. Only light ones are to strike with. Some fly farther than others.
fn wield(db: &AssetDb, id: u32, weapon: u32) -> Result<[i32; 2], String> {
    let mut ways = [60, 90, 120, 150, 200, 250].into_iter();
    wield_from(db, id, weapon, 30).or_else(|report| {
        let hurt = ways.find_map(|way| wield_from(db, id, weapon, way).ok());
        hurt.ok_or(report)
    })
}

/// The same with somebody that far away for the throw.
fn wield_from(db: &AssetDb, id: u32, weapon: u32, way: i32) -> Result<[i32; 2], String> {
    const SLOT: usize = 60;
    const LIGHT: u32 = 1;
    const FIGHTER: u32 = 1;
    let mut world = WorldState::new(db.edition);
    world.set_background(&db.backgrounds[0], 0);
    for (seat, id, x) in [(0, id, 200), (1, FIGHTER, 700)] {
        assert!(world.spawn_fighter(db, seat, id, seat as u32 + 1, x, 400, true));
    }
    let (index, file) = db.file_by_id(weapon).expect("a weapon");
    let object = &mut world.pool.slots[SLOT];
    object.reset();
    object.file_idx = index;
    (object.weapon_hp, object.hp) = (500, 500);
    (object.x, object.x_position) = (400, 400.0);
    (object.y, object.y_position) = (-100, -100.0);
    (object.z, object.z_position) = (400, 400.0);
    world.pool.exists[SLOT] = true;
    hold(&mut world, db, InputState::default(), 80);

    let armed = |world: &WorldState| {
        let [fighter, weapon] = [0, SLOT].map(|slot| &world.pool.slots[slot]);
        fighter.weapon_type != 0 && fighter.weapon_id == SLOT as i32 && weapon.holder_id == 0
    };
    let move_to = |world: &mut WorldState, slot: usize, x: i32| {
        let fighter = &mut world.pool.slots[slot];
        (fighter.x, fighter.x_position) = (x, f64::from(x));
    };
    // Presses attack, and tells how much that hurts somebody who stands that far in front.
    let attack = |world: &mut WorldState, way: i32, forward: bool| {
        let x = world.pool.slots[0].x + way;
        move_to(world, 1, x);
        world.pool.slots[1].hp = 500;
        world.pool.slots[1].blink_time = 0;
        let mut hurt = 0;
        for tick in 0..90 {
            let keys = InputState {
                attack: tick < 2,
                right: tick < 2 && forward,
                ..Default::default()
            };
            hold(world, db, keys, 1);
            hurt = hurt.max(500 - world.pool.slots[1].hp);
        }
        hurt
    };
    // It may take more than one try to get hold of something that bounces.
    for _ in 0..5 {
        let x = world.pool.slots[SLOT].x;
        move_to(&mut world, 0, x - 5);
        world.pool.slots[0].facing = FACING_RIGHT;
        attack(&mut world, 400, false);
        if armed(&world) {
            break;
        }
    }
    if !armed(&world) {
        return Err("is not picked up".into());
    }
    let mut hurt = [0; 2];
    if file.obj_type == LIGHT {
        hurt[0] = attack(&mut world, 50, false);
        if hurt[0] == 0 || !armed(&world) {
            return Err(format!("hurts for {} and is lost", hurt[0]));
        }
    }
    hurt[1] = attack(&mut world, way, file.obj_type == LIGHT);
    if hurt[1] == 0 || armed(&world) {
        return Err(format!("is thrown for {}", hurt[1]));
    }
    Ok(hurt)
}

#[test]
fn guests_fight_with_what_falls_from_the_sky() {
    const DAVIS: u32 = 11;
    all_hosts(|db| {
        // A knife, a ball, a boomerang, a stone and a box. Whoever stands does not throw a stick.
        for weapon in [120, 121, 124, 150, 151] {
            let expected = wield(db, DAVIS, weapon)?;
            for guest in 0..4 {
                let got = wield(db, guest_id(guest, DAVIS), weapon);
                if got.as_ref() != Ok(&expected) {
                    return Err(format!(
                        "{weapon} of guest {guest}: {got:?}, not {expected:?}"
                    ));
                }
            }
        }
        Ok(())
    });
}

/// Whoever takes weapons at home does so in NTSD, whose weapons are others by the same numbers.
#[test]
#[ignore = "needs the real game data in dist/"]
fn real_guests_fight_with_the_weapons_of_ntsd() {
    const KNIFE: u32 = 120;
    let dist = DistDir::locate();
    let own = dist.load_vfs(Edition::Ntsd, DATA_EXTENSIONS);
    for guest in Edition::ALL.into_iter().filter(|guest| !guest.is_ntsd()) {
        let files = dist.load_vfs(guest, DATA_EXTENSIONS);
        let home = db_with_guests(guest, &files, []);
        let db = db_with_guests(Edition::Ntsd, &own, [(guest, &files)]);
        let armed_at_home = |id: &u32| {
            home.file_by_id(*id).is_some()
                && wield(&home, *id, KNIFE) != Err("is not picked up".into())
        };
        let roster = home.roster.iter().map(|entry| entry.id);
        let fighters: Vec<_> = roster.filter(armed_at_home).collect();
        assert!(fighters.len() > 20, "{guest:?}: {fighters:?}");
        for id in fighters {
            for weapon in [100, 101, KNIFE, 121, 124, 150, 151] {
                let hurt = wield(&db, guest_id(0, id), weapon);
                // One of them misses with a knife, at home too.
                let fine = hurt.is_ok() || (weapon == KNIFE && hurt == wield(&home, id, weapon));
                assert!(fine, "{weapon} of {id} from {guest:?}: {hurt:?}");
            }
        }
    }
}
