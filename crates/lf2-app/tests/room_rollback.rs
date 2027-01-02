//! Rollback matches of a room: everybody plays the match that the relay describes, over a network
//! that is as bad as the test asks for, and gets the result that lockstep would have had.

use std::ops::Range;

use lf2_app::devices::{set_pad_button, Device};
use lf2_app::{
    Lf2App, RollbackMatchSession, RoomOutcome, RoomPhase, RoomSetup, SceneId, TouchPhase,
};
use lf2_core::{CtrlAction, Edition, PlayerControl, VirtualKey, GUEST_ID_SPAN};
use lf2_data::{encrypt_dat, guest_path};
use lf2_gameplay::starting_slot;
use lf2_net::{InputDatagram, RollbackSim, SpectatorFrame, MAX_ROLLBACK_FRAMES};
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use lf2_testkit::synthetic::synthetic_vfs;

const FIREN: u32 = 7;
const FREEZE: u32 = 8;
const DAVIS: u32 = 11;
const COMPUTER: u32 = 1 << 24;
/// A fighter of the first guest. The one of the second guest is twice that.
const GUEST: u32 = 1 << 25;

const LEFT: u8 = 0x20;
const RIGHT: u8 = 0x10;
const UP: u8 = 0x80;
const DOWN: u8 = 0x40;
const ATTACK: u8 = 0x08;
const JUMP: u8 = 0x04;
const DEFEND: u8 = 0x02;

/// The round counter when the score board of a versus match begins to wait for the host.
const BOARD: i32 = 144;

const fn fighter(character: u32, team: u32) -> u32 {
    character | team << 16
}

/// A fighter who can walk, punch, get hurt, fall and get up again. Those of the synthetic edition
/// lack most of that, and a fight between them is never decided.
fn fighter_dat() -> Vec<u8> {
    const PUNCH: &str =
        "  itr: kind: 0 x: 35 y: 15 w: 45 h: 50 dvx: 6 fall: 25 bdefend: 16 injury: 90 itr_end:\n";
    // Frames, their state, how long each lasts, and which one follows: 0 for the same one, and 999
    // for standing up.
    let moves = [
        (0..=3, 0, 5, 0),
        (5..=8, 1, 4, 5),
        (9..=11, 2, 3, 9),
        (60..=69, 3, 2, 999),
        (110..=111, 7, 5, 999),
        (112..=114, 8, 3, 999),
        (180..=191, 12, 4, 0),
        (210..=210, 4, 1, 211),
        (211..=211, 4, 1, 212),
        (212..=214, 4, 1, 0),
        (215..=219, 15, 2, 999),
        (220..=229, 11, 3, 999),
        (230..=231, 14, 12, 219),
    ];
    let mut text = String::from(
        "<bmp_begin>\nname: Fighter\nwalking_frame_rate 3\nwalking_speed 4.0\nwalking_speedz 2.0\n\
         running_frame_rate 3\nrunning_speed 8.0\nrunning_speedz 2.0\njump_height -16.0\n\
         jump_distance 8.0\njump_distancez 3.0\n<bmp_end>\n",
    );
    for (numbers, state, wait, next) in moves {
        for number in numbers {
            let hits = if state == 3 { PUNCH } else { "" };
            let body = match state {
                14 => "",
                _ => "  bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:\n",
            };
            text += &format!(
                "<frame> {number} move\n  pic: {number} state: {state} wait: {wait} next: {next} \
                 centerx: 40 centery: 79\n{hits}{body}<frame_end>\n"
            );
        }
    }
    encrypt_dat(text.as_bytes())
}

fn app() -> Lf2App {
    app_with_guests("")
}

/// The guests are the same small edition again, but they play by the rules of their own.
fn app_with_guests(guests: &str) -> Lf2App {
    let mut files = synthetic_vfs();
    for name in ["rudolf", "firen", "freeze", "davis", "firzen", "julian"] {
        files.write_file(&format!("data/{name}.dat"), fighter_dat());
    }
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.set_guests(guests);
    for guest in guests.split(',').filter_map(Edition::from_key) {
        for (path, bytes) in files.iter() {
            app.vfs.write_file(&guest_path(guest, path), bytes);
        }
    }
    for (path, bytes) in files.iter() {
        app.vfs.write_file(path, bytes);
    }
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    app
}

/// One who can play this match, with the guests that its seats ask for.
fn app_for(setup: &RoomSetup) -> Lf2App {
    let guests = setup.slots.iter().map(|raw| raw / GUEST).max();
    app_with_guests(["", "ntsd", "ntsd,ver3"][guests.unwrap() as usize])
}

fn versus(slots: [u32; 8], start_hp: i32) -> RoomSetup {
    RoomSetup {
        mode: 0,
        map: 0,
        difficulty: 1,
        seed: 0xF00D,
        local: 0,
        slots,
        start_hp,
    }
}

const DUEL: [u32; 8] = [fighter(DAVIS, 1), fighter(FREEZE, 2), 0, 0, 0, 0, 0, 0];

/// What a player does while the score board waits. `ticks` counts from when it came up.
type BoardKeys = fn(seat: usize, ticks: i32) -> u8;

fn nobody_says_anything(_: usize, _: i32) -> u8 {
    0
}

/// What a player does during the fight. Goes by what this player sees, predictions included.
type FightKeys = fn(app: &Lf2App, seat: usize) -> u8;

/// Walks up to the nearest enemy and hits it.
fn fight(app: &Lf2App, seat: usize) -> u8 {
    let world = &app.world;
    let me = &world.pool.slots[seat];
    let fighters = (0..8)
        .filter(|&seat| world.slots[seat].joined)
        .map(|seat| starting_slot(seat, world.slots[seat].is_human));
    let enemies = fighters.filter(|&slot| {
        let other = &world.pool.slots[slot];
        world.pool.exists[slot] && other.hp > 0 && other.team != me.team
    });
    let distance = |slot: &usize| {
        let other = &world.pool.slots[*slot];
        (other.x - me.x).abs() + 3 * (other.z - me.z).abs()
    };
    let Some(enemy) = enemies.min_by_key(distance) else {
        return 0;
    };
    let enemy = &world.pool.slots[enemy];
    let (dx, dz) = (enemy.x - me.x, enemy.z - me.z);
    let mut keys = 0;
    if dz.abs() > 6 {
        keys |= if dz < 0 { UP } else { DOWN };
    }
    if dx.abs() > 40 || world.tick_count % 16 < 2 {
        keys |= if dx < 0 { LEFT } else { RIGHT };
    }
    // Not all at the same pace, or they would all fall at the same time.
    if dx.abs() < 70 && dz.abs() < 12 && world.tick_count % (5 + seat as u64) < 2 {
        keys |= ATTACK;
    }
    keys
}

/// How the datagrams travel. All of it counts in ticks.
#[derive(Clone, Default)]
struct Weather {
    latency: u32,
    /// Up to this much on top, for each datagram anew. They overtake each other.
    jitter: u32,
    loss_percent: u32,
    /// Nothing from the first to the second seat arrives during these rounds.
    outages: Vec<(usize, usize, Range<u32>)>,
}

/// Something to run, in the direction that comes with it. No key of a match has this bit.
const RUN: u8 = 0x01;

/// What a player holds in their hands. All of them do the same with it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hands {
    Keyboard,
    Pad,
    Touch,
}

/// How far somebody is with pressing a direction twice, and the keys that are down.
#[derive(Default)]
struct Fingers {
    is_running: bool,
    steps: u8,
    down: u8,
}

impl Hands {
    /// Does to the devices what a player does who wants `keys` in the next tick.
    fn press(self, app: &mut Lf2App, fingers: &mut Fingers, keys: u8) {
        let side =
            |more: u8, less: u8| f32::from(i8::from(keys & more != 0) - i8::from(keys & less != 0));
        let (x, y) = (side(RIGHT, LEFT), side(DOWN, UP));
        let far = if keys & RUN != 0 { 1.0 } else { 0.6 } / x.hypot(y).max(1.0);
        match self {
            Self::Keyboard => {
                let runs = keys & RUN != 0;
                let ran = std::mem::replace(&mut fingers.is_running, runs);
                if runs && !ran {
                    fingers.steps = 3;
                }
                let mut wanted = keys & !RUN;
                if fingers.steps > 0 {
                    if fingers.steps.is_multiple_of(2) {
                        wanted &= !(LEFT | RIGHT);
                    }
                    fingers.steps -= 1;
                }
                let codes = app.router.control_cfg.players[0].keys;
                for (action, &code) in codes.iter().enumerate().take(8).skip(1) {
                    let bit = (0x100u32 >> action) as u8;
                    if (wanted ^ fingers.down) & bit == 0 {
                        continue;
                    }
                    if wanted & bit != 0 {
                        app.send_vk_down(code as u8);
                    } else {
                        app.send_vk_up(code as u8);
                    }
                }
                fingers.down = wanted;
            }
            Self::Pad => {
                app.pad_stick(7, far * x, far * y);
                for (bit, button) in [(ATTACK, 2), (JUMP, 0), (DEFEND, 1)] {
                    app.pad_button(7, button, keys & bit != 0);
                }
            }
            Self::Touch => {
                app.set_touch_size(915.0, 412.0);
                let layout = *app.touch_layout();
                let (stick, reach) = (layout.stick, far * layout.stick.r);
                // The ring where one runs begins before the edge.
                let places = [
                    (
                        x != 0.0 || y != 0.0,
                        stick.x + reach * x,
                        stick.y + reach * y,
                    ),
                    (keys & ATTACK != 0, layout.keys[0].x, layout.keys[0].y),
                    (keys & JUMP != 0, layout.keys[1].x, layout.keys[1].y),
                    (keys & DEFEND != 0, layout.keys[2].x, layout.keys[2].y),
                ];
                for (finger, (is_down, x, y)) in places.into_iter().enumerate() {
                    let bit = 1 << finger;
                    let phase = match (is_down, fingers.down & bit != 0) {
                        (true, false) => TouchPhase::Down,
                        (true, true) => TouchPhase::Move,
                        (false, true) => TouchPhase::Up,
                        (false, false) => continue,
                    };
                    fingers.down ^= if phase == TouchPhase::Move { 0 } else { bit };
                    app.touch(finger as i64, phase, x, y);
                }
            }
        }
    }
}

/// Like [`fight`], and begins every other second with a run.
fn fight_and_run(app: &Lf2App, seat: usize) -> u8 {
    let world = &app.world;
    match world.tick_count % 60 {
        0..2 => 0,
        2..14 => {
            // Away from the nearer edge, which does not change on the way.
            let way = if (world.tick_count / 60).is_multiple_of(2) {
                RIGHT
            } else {
                LEFT
            };
            RUN | way | if world.tick_count % 60 > 8 { ATTACK } else { 0 }
        }
        14..18 => 0,
        18..22 => JUMP,
        22..26 => DEFEND,
        _ => fight(app, seat),
    }
}

struct Room {
    /// The seat of the player for each client.
    clients: Vec<(usize, Lf2App)>,
    weather: Weather,
    board_keys: BoardKeys,
    fight_keys: FightKeys,
    /// What the first player plays with. Without this the keys get there by themselves.
    hands: Option<(Hands, Fingers)>,
    /// Whether anybody touches the keys before the score board comes up.
    fighting: bool,
    round: u32,
    random: u32,
    /// When it arrives, from whom, for whom, and what.
    wire: Vec<(u32, usize, usize, Vec<u8>)>,
}

impl Room {
    /// Everybody has prepared the match. Nobody has started it.
    fn prepared(setup: RoomSetup) -> Self {
        let is_human = |raw: u32| raw != 0 && raw & COMPUTER == 0;
        let seats = (0..8).filter(|&seat| is_human(setup.slots[seat]));
        Self::prepared_by(seats.map(|_| app_for(&setup)).collect(), setup)
    }

    /// The same for clients that are there already, one for each human.
    fn prepared_by(apps: Vec<Lf2App>, setup: RoomSetup) -> Self {
        let is_human = |raw: u32| raw != 0 && raw & COMPUTER == 0;
        let seats = (0..8).filter(|&seat| is_human(setup.slots[seat]));
        let clients = seats.zip(apps).map(|(seat, mut app)| {
            let local = seat as i32;
            assert!(app.rollback_begin_room(&RoomSetup { local, ..setup }));
            (seat, app)
        });
        Self {
            clients: clients.collect(),
            weather: Weather::default(),
            board_keys: nobody_says_anything,
            fight_keys: fight,
            hands: None,
            fighting: true,
            round: 0,
            random: 0x2545_F491,
            wire: Vec::new(),
        }
    }

    fn started(setup: RoomSetup) -> Self {
        Self::prepared(setup).start()
    }

    fn start(mut self) -> Self {
        for (_, app) in &mut self.clients {
            assert!(app.rollback_start());
        }
        self
    }

    fn below(&mut self, end: u32) -> u32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        self.random % end
    }

    fn deliver(&mut self) {
        let (arrived, waiting): (Vec<_>, Vec<_>) =
            (self.wire.drain(..)).partition(|&(due, ..)| due <= self.round);
        self.wire = waiting;
        for (_, from, to, data) in arrived {
            let (_, app) = self
                .clients
                .iter_mut()
                .find(|(seat, _)| *seat == to)
                .unwrap();
            assert!(app.rollback_receive(from as u32, &data));
        }
    }

    /// Sends what the clients have to say. Returns it as well.
    fn send(&mut self) -> Vec<(usize, usize, InputDatagram)> {
        let mut sent = Vec::new();
        for client in 0..self.clients.len() {
            let from = self.clients[client].0;
            while let Some((to, data)) = self.clients[client].1.rollback_take_datagram() {
                let to = usize::from(to);
                sent.push((from, to, InputDatagram::decode(&data).unwrap()));
                let round = self.round;
                let cut = |(a, b, when): &(usize, usize, Range<u32>)| {
                    (*a, *b) == (from, to) && when.contains(&round)
                };
                let lost = self.weather.outages.iter().any(cut);
                if lost || self.below(100) < self.weather.loss_percent {
                    continue;
                }
                let jitter = self.weather.jitter;
                let due = round + 1 + self.weather.latency + self.below(jitter + 1);
                self.wire.push((due, from, to, data));
            }
        }
        sent
    }

    fn round(&mut self) -> Vec<(usize, usize, InputDatagram)> {
        self.round += 1;
        self.deliver();
        for (seat, app) in &mut self.clients {
            let board = app.world.round_counter;
            let keys = if board >= BOARD {
                // The counter stays where it is, so this counts by itself.
                let waited = app.rollback.as_ref().unwrap().last_report.tick;
                (self.board_keys)(*seat, waited as i32)
            } else if self.fighting {
                (self.fight_keys)(app, *seat)
            } else {
                0
            };
            match self.hands.as_mut().filter(|_| *seat == 0) {
                Some((hands, fingers)) => hands.press(app, fingers, keys),
                None => app.rollback.as_mut().unwrap().held = keys & !RUN,
            }
            app.step_one_tick();
        }
        self.send()
    }

    /// Plays until everybody knows how the match ended.
    fn play(&mut self) -> RoomOutcome {
        while self
            .clients
            .iter()
            .any(|(_, app)| app.rollback_phase() != RoomPhase::Over)
        {
            assert!(self.round < 8000, "no result: {}", self.describe());
            self.round();
        }
        let outcomes = self.clients.iter().map(|(_, app)| app.rollback_outcome());
        let outcomes: Vec<_> = outcomes.collect();
        assert!(outcomes.iter().all(|o| *o == outcomes[0]), "{outcomes:?}");
        outcomes[0].unwrap()
    }

    /// Where the fighters are for the first client, to see why a match does not end.
    fn describe(&self) -> String {
        let world = &self.clients[0].1.world;
        let here = (0..world.pool.slots.len()).filter(|&slot| world.pool.exists[slot]);
        let of = |slot: usize| {
            let o = &world.pool.slots[slot];
            let place = (o.x, o.y, o.z);
            format!(
                "{slot}: team {} hp {} frame {} {place:?}",
                o.team, o.hp, o.frame_id1
            )
        };
        here.map(of).collect::<Vec<_>>().join(", ")
    }

    fn stats(&self) -> Vec<String> {
        let stats = self
            .clients
            .iter()
            .map(|(_, app)| app.rollback_stats_json());
        stats.collect()
    }

    fn stat(&self, client: usize, name: &str) -> i64 {
        let stats: serde_json::Value = serde_json::from_str(&self.stats()[client]).unwrap();
        stats[name].as_i64().unwrap()
    }

    fn session(&mut self, client: usize) -> &mut RollbackMatchSession {
        self.clients[client].1.rollback.as_mut().unwrap()
    }

    /// The inputs and the state of every tick, once they are certain.
    fn certain_ticks(&mut self, client: usize) -> Vec<SpectatorFrame> {
        let feed = &mut self.session(client).session.spectator;
        std::iter::from_fn(|| feed.pop_ready(u32::MAX)).collect()
    }

    /// Compares every tick of all clients, and of lockstep with the same inputs.
    fn assert_as_in_lockstep(&mut self, setup: RoomSetup, outcome: RoomOutcome) {
        let ticks = self.certain_ticks(0);
        for client in 1..self.clients.len() {
            let theirs = self.certain_ticks(client);
            let until = outcome.frame as usize;
            assert_eq!(theirs[..until], ticks[..until], "client {client}");
        }

        let mut lockstep = app_for(&setup);
        begin_lockstep(&mut lockstep, &setup);
        let mut prepared = app_for(&setup);
        assert!(prepared.rollback_begin_room(&setup));
        let start = lockstep.world.state_hash32();
        assert_eq!(prepared.rollback_start_hash(), start);
        for (expected, tick) in (1..).zip(&ticks) {
            assert_eq!(tick.tick, expected);
            let actions = std::array::from_fn(|seat| u32::from(tick.inputs[seat]));
            let result = lockstep.online_step(tick.tick, actions);
            assert_eq!(result, if tick.tick == outcome.frame { 2 } else { 1 });
            let hash = lockstep.world.state_hash32();
            assert_eq!(hash, tick.state_hash32, "tick {expected}");
            if result == 2 {
                assert_eq!(lockstep.online.result, outcome.result);
                assert_eq!(hash, outcome.hash);
                return;
            }
        }
        panic!("lockstep has no result by tick {}", ticks.len());
    }
}

/// The same match, played in lockstep.
fn begin_lockstep(app: &mut Lf2App, setup: &RoomSetup) {
    assert!(app.set_online_start_hp(setup.start_hp));
    assert!(app.online_begin(
        setup.mode,
        setup.map,
        setup.difficulty,
        setup.seed,
        setup.local,
        setup.slots
    ));
}

/// Plays a match to its end and checks all that must hold for any of them.
fn play_and_compare(setup: RoomSetup, weather: Weather, board_keys: BoardKeys) -> RoomOutcome {
    let mut room = Room::started(setup);
    room.weather = weather;
    room.board_keys = board_keys;
    let outcome = room.play();
    let latency = room.weather.latency;
    for client in 0..room.clients.len() {
        let went_back = room.stat(client, "totalRollbacks");
        assert!(
            latency == 0 || went_back > 50,
            "client {client}: {went_back}"
        );
    }
    room.assert_as_in_lockstep(setup, outcome);
    outcome
}

fn bad_weather() -> Weather {
    Weather {
        latency: 2,
        jitter: 3,
        loss_percent: 20,
        outages: Vec::new(),
    }
}

/// The host leaves the score board soon, with a key that was not held before.
fn host_leaves(seat: usize, tick: i32) -> u8 {
    if seat == 0 && tick % 40 < 3 {
        ATTACK
    } else {
        0
    }
}

#[test]
fn two_players_get_the_result_of_lockstep() {
    let outcome = play_and_compare(versus(DUEL, 500), bad_weather(), host_leaves);
    assert!([1, 2].contains(&outcome.result), "{outcome:?}");
}

/// The ticks of a match that the first player plays with `hands`, and its result.
fn rollback_match(hands: Hands, weather: Weather) -> (Vec<SpectatorFrame>, RoomOutcome) {
    let setup = versus(DUEL, 500);
    let mut room = Room::started(setup);
    (room.weather, room.fight_keys) = (weather, fight_and_run);
    (room.hands, room.board_keys) = (Some((hands, Fingers::default())), host_leaves);
    let outcome = room.play();
    let mut ticks = room.certain_ticks(0);
    ticks.truncate(outcome.frame as usize);
    (ticks, outcome)
}

/// The same in lockstep: the inputs of the first player, and the state after each of them.
fn lockstep_match(hands: Hands) -> (Vec<(u8, u32)>, i32) {
    let setup = versus(DUEL, 500);
    let (mut app, mut fingers) = (app_for(&setup), Fingers::default());
    begin_lockstep(&mut app, &setup);
    let mut ticks = Vec::new();
    loop {
        let board = app.world.round_counter >= BOARD;
        let keys = |seat: usize| match board {
            true => host_leaves(seat, ticks.len() as i32),
            false => fight_and_run(&app, seat),
        };
        let (first, second) = (keys(0), keys(1) & !RUN);
        hands.press(&mut app, &mut fingers, first);
        let sent = app.online_input();
        let frame = ticks.len() as u32 + 1;
        let result = app.online_step(frame, [sent as u32, u32::from(second), 0, 0]);
        ticks.push((sent as u8, app.world.state_hash32()));
        if result != 1 {
            assert_eq!(result, 2, "frame {frame}");
            return (ticks, app.online.result);
        }
        assert!(frame < 8000, "no result");
    }
}

/// Nobody can tell from a match what somebody played it with.
#[test]
fn a_gamepad_and_a_touch_screen_play_the_match_of_a_keyboard() {
    let ran = |ticks: &[u8]| {
        let taps = |ticks: &[u8], way: u8| ticks.iter().map(|bits| bits & way).eq([way, 0, way]);
        let taps = |ticks: &&[u8]| taps(ticks, LEFT) || taps(ticks, RIGHT);
        ticks.windows(3).filter(taps).count()
    };
    let lockstep = lockstep_match(Hands::Keyboard);
    let sent: Vec<u8> = lockstep.0.iter().map(|&(sent, _)| sent).collect();
    assert!(ran(&sent) > 3, "{} ticks without a run", sent.len());
    let windy = || Weather {
        latency: 2,
        jitter: 2,
        ..Weather::default()
    };
    let (ticks, outcome) = rollback_match(Hands::Keyboard, windy());
    for hands in [Hands::Pad, Hands::Touch] {
        let (theirs, result) = lockstep_match(hands);
        for (frame, (theirs, ours)) in (1..).zip(theirs.iter().zip(&lockstep.0)) {
            assert_eq!(theirs, ours, "{hands:?} in lockstep, frame {frame}");
        }
        assert_eq!((theirs.len(), result), (lockstep.0.len(), lockstep.1));

        let (theirs, result) = rollback_match(hands, windy());
        for (theirs, ours) in theirs.iter().zip(&ticks) {
            assert_eq!(theirs, ours, "{hands:?} with rollback");
        }
        assert_eq!((theirs.len(), result), (ticks.len(), outcome));
    }
}

/// Seats with a gap, teams, computers on both sides, and more health than usual.
#[test]
fn three_players_and_computers_get_the_result_of_lockstep() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(FIREN, 2),
        0,
        fighter(FREEZE, 1),
        fighter(DAVIS, 2) | COMPUTER,
        0,
        fighter(FIREN, 3) | COMPUTER,
        0,
    ];
    let outcome = play_and_compare(versus(slots, 1000), bad_weather(), host_leaves);
    assert!((1..=3).contains(&outcome.result), "{outcome:?}");
}

#[test]
fn four_players_and_four_computers_get_the_result_of_lockstep() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(FREEZE, 2),
        fighter(FIREN, 1),
        fighter(DAVIS, 2),
        fighter(FIREN, 1) | COMPUTER,
        fighter(DAVIS, 2) | COMPUTER,
        fighter(FREEZE, 1) | COMPUTER,
        fighter(FIREN, 2) | COMPUTER,
    ];
    let outcome = play_and_compare(versus(slots, 500), bad_weather(), host_leaves);
    assert!([1, 2].contains(&outcome.result), "{outcome:?}");
}

/// People of three editions, each by the rules of their own, on both sides and at the keys as well as
/// played by the computer.
#[test]
fn guests_and_hosts_get_the_result_of_lockstep() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(DAVIS, 2) | GUEST,
        fighter(FREEZE, 1) | (2 * GUEST),
        fighter(FIREN, 2),
        fighter(FIREN, 1) | GUEST | COMPUTER,
        fighter(FREEZE, 2) | COMPUTER,
        fighter(DAVIS, 1) | COMPUTER,
        fighter(FIREN, 2) | (2 * GUEST) | COMPUTER,
    ];
    let setup = versus(slots, 500);
    let room = Room::prepared(setup);
    for (_, app) in &room.clients {
        assert_eq!(app.rollback_rules(), u32::from(lf2_app::ROLLBACK_RULES));
        let (db, pool) = (app.db.as_ref().unwrap(), &app.world.pool);
        let homes = [(0, 0), (1, 1), (2, 2), (3, 0)].map(|(slot, home)| {
            let id = db.file(pool.slots[slot].file_idx).unwrap().id;
            (id / GUEST_ID_SPAN, home)
        });
        assert!(homes.iter().all(|(is, home)| is == home), "{homes:?}");
    }
    let outcome = play_and_compare(setup, bad_weather(), host_leaves);
    assert!([1, 2].contains(&outcome.result), "{outcome:?}");
}

/// Now and then a special move, a different one each time. In between like [`fight`].
fn show_off(app: &Lf2App, seat: usize) -> u8 {
    let tick = app.world.tick_count as usize + 20 * seat;
    let (turn, moment) = (tick / 45, tick % 45);
    let ahead = match app.world.pool.slots[seat].facing {
        0 => RIGHT,
        _ => LEFT,
    };
    match moment {
        0..3 => DEFEND,
        3..6 => [ahead, UP, DOWN][turn % 3],
        6..9 => [ATTACK, JUMP][turn / 3 % 2],
        _ => fight(app, seat),
    }
}

/// Everybody of NTSD as a guest of Kate's edition, and the other way around.
#[test]
#[ignore = "requires dist/"]
fn real_guests_and_hosts_get_the_match_of_lockstep() {
    const ROUNDS: u32 = 600;
    let dist = DistDir::locate();
    std::thread::scope(|scope| {
        for (host, guest) in [
            (Edition::Kate3, Edition::Ntsd),
            (Edition::Ntsd, Edition::Kate3),
        ] {
            let dist = &dist;
            scope.spawn(move || {
                let load = || {
                    let mut app = Lf2App::new(host, true);
                    dist.load_into(host, DATA_EXTENSIONS, &mut app.vfs);
                    dist.load_guest_into(guest, DATA_EXTENSIONS, &mut app.vfs);
                    app.set_guests(guest.as_str());
                    assert!(app.load_edition_internal(host, false) > 0);
                    app
                };
                let (mut apps, mut lockstep) = (vec![load(), load()], load());
                let (mut compared, mut went_back) = (0, 0);
                let roster = &lockstep.db.as_ref().unwrap().roster;
                let ids = roster.iter().map(|entry| entry.id);
                let ids: Vec<u32> = ids.filter(|&id| id != u32::MAX).collect();
                let (hosts, guests): (Vec<u32>, Vec<u32>) =
                    ids.iter().partition(|&&id| id < GUEST_ID_SPAN);
                assert!(hosts.len() > 20 && guests.len() > 20);
                for (n, pair) in guests.chunks(2).enumerate() {
                    let theirs = |id: u32, team: u32| fighter(id - GUEST_ID_SPAN, team) | GUEST;
                    let ours = |n: usize, team: u32| fighter(hosts[n % hosts.len()], team);
                    let slots = [
                        theirs(pair[0], 1),
                        ours(2 * n, 2),
                        ours(2 * n + 1, 1) | COMPUTER,
                        theirs(*pair.last().unwrap(), 2) | COMPUTER,
                        0,
                        0,
                        0,
                        0,
                    ];
                    // With less, some are beaten before they have shown much.
                    let mut setup = versus(slots, 2000);
                    setup.map = lockstep.db.as_ref().unwrap().backgrounds[0].id;
                    let mut room = Room::prepared_by(apps, setup).start();
                    (room.weather, room.fight_keys) = (bad_weather(), show_off);
                    while room.round < ROUNDS {
                        room.round();
                    }
                    let ticks = room.certain_ticks(0);
                    let theirs = room.certain_ticks(1);
                    let both = ticks.len().min(theirs.len());
                    let what = format!("{pair:?} in {host:?}");
                    assert!(both > 450, "{what}: only {both} ticks");
                    assert_eq!(ticks[..both], theirs[..both], "{what}");
                    begin_lockstep(&mut lockstep, &setup);
                    for tick in &ticks {
                        let actions = std::array::from_fn(|seat| u32::from(tick.inputs[seat]));
                        let result = lockstep.online_step(tick.tick, actions);
                        let hash = lockstep.world.state_hash32();
                        assert_eq!(hash, tick.state_hash32, "{what}, tick {}", tick.tick);
                        compared += 1;
                        if result == 2 {
                            break;
                        }
                    }
                    for client in 0..2 {
                        assert_eq!(room.stat(client, "desyncFrame"), -1, "{what}");
                        let times = room.stat(client, "totalRollbacks");
                        assert!(times > 20, "{what}: went back {times} times");
                        went_back += times;
                    }
                    lockstep.online_end();
                    apps = (room.clients.into_iter())
                        .map(|(_, mut app)| {
                            app.rollback_end();
                            app
                        })
                        .collect();
                }
                let guests = guests.len();
                println!(
                    "{guests} guests in {host:?}: {compared} ticks, went back {went_back} times"
                );
            });
        }
    });
}

/// The others press every key at the score board. It waits for the host all the same, and for ten
/// seconds at most.
#[test]
fn only_the_host_decides_and_the_board_does_not_wait_forever() {
    fn guests_mash(seat: usize, tick: i32) -> u8 {
        let taps = [ATTACK, 0, JUMP, 0, DEFEND, 0];
        if seat == 0 {
            0
        } else {
            taps[tick as usize % taps.len()]
        }
    }
    let mut room = Room::started(versus(DUEL, 500));
    room.weather.latency = 2;
    room.board_keys = guests_mash;
    let mut board_since = None;
    let outcome = loop {
        room.round();
        let (_, app) = &room.clients[0];
        if app.world.round_counter == BOARD && board_since.is_none() {
            board_since = Some(app.rollback.as_ref().unwrap().last_report.tick);
        }
        if let Some(outcome) = app.rollback_outcome() {
            break outcome;
        }
        assert!(room.round < 8000);
    };
    assert_eq!(outcome.frame, board_since.unwrap() + 299);
    assert_eq!(outcome, room.play());
    room.assert_as_in_lockstep(versus(DUEL, 500), outcome);
}

/// A match that goes on after the score board, twice in different ways, is still the same match.
#[test]
fn the_host_lets_the_match_go_on() {
    fn revive(seat: usize, tick: i32) -> u8 {
        if seat == 0 && tick < 1200 && tick % 30 < 3 {
            JUMP
        } else {
            host_leaves(seat, tick)
        }
    }
    fn restart(seat: usize, tick: i32) -> u8 {
        if seat == 0 && tick < 1200 && tick % 30 < 3 {
            DEFEND
        } else {
            host_leaves(seat, tick)
        }
    }
    let once = play_and_compare(versus(DUEL, 500), Weather::default(), host_leaves);
    assert!(once.frame < 1200, "{once:?}");
    for goes_on in [revive as BoardKeys, restart] {
        let longer = play_and_compare(versus(DUEL, 500), bad_weather(), goes_on);
        assert!(longer.frame > once.frame + 100, "{longer:?}");
    }
}

/// Nothing from one player to another arrives for up to two seconds, also just when somebody sees
/// how the match ends and the others do not know yet.
#[test]
fn a_match_goes_on_after_two_seconds_without_a_datagram() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(FREEZE, 2),
        fighter(FIREN, 1),
        0,
        0,
        0,
        0,
        0,
    ];
    let setup = versus(slots, 500);
    let everybody = |when: Range<u32>| {
        let pairs = (0..3).flat_map(|from| (0..3).map(move |to| (from, to)));
        pairs.map(move |(from, to)| (from, to, when.clone()))
    };
    let mut room = Room::started(setup);
    room.weather = bad_weather();
    room.board_keys = host_leaves;
    // Everything to one player, then one direction only, then everything to everybody.
    room.weather.outages = vec![(0, 1, 60..120), (2, 1, 60..120), (1, 2, 200..235)];
    room.weather.outages.extend(everybody(300..360));
    let sees_the_end = |(_, app): &(usize, Lf2App)| {
        let rb = app.rollback.as_ref().unwrap();
        rb.session.sim.is_over()
    };
    while !room.clients.iter().any(sees_the_end) {
        assert!(room.round < 8000, "no result: {}", room.describe());
        room.round();
    }
    assert!(!room.clients.iter().all(sees_the_end));
    let ends = room.round;
    room.weather.outages.extend(everybody(ends..ends + 60));
    let outcome = room.play();
    assert!(room.round > ends + 60, "the others could not know before");
    room.assert_as_in_lockstep(setup, outcome);
}

/// Somebody has run past the end before they hear of it, and the others have acknowledged that. They
/// still get the last inputs of the third player.
#[test]
fn a_player_who_ran_past_the_end_still_hears_from_everybody() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(FREEZE, 2),
        fighter(FIREN, 1),
        0,
        0,
        0,
        0,
        0,
    ];
    let setup = versus(slots, 500);
    let play_until_the_host_sees_the_end = |outages: Vec<_>| {
        let mut room = Room::started(setup);
        room.weather.latency = 3;
        room.weather.outages = outages;
        room.board_keys = host_leaves;
        while !room.session(0).session.sim.is_over() {
            assert!(room.round < 8000, "no result: {}", room.describe());
            room.round();
        }
        room
    };
    let ends = play_until_the_host_sees_the_end(Vec::new()).round;
    let mut room = play_until_the_host_sees_the_end(vec![(2, 1, ends - 4..ends + 10)]);
    assert_eq!(room.round, ends);
    let outcome = room.play();
    let ran = room.session(1).session.sim.tick();
    assert!(ran > outcome.frame, "{ran} / {outcome:?}");
    room.assert_as_in_lockstep(setup, outcome);
}

/// What the players still need is different for each of them.
#[test]
fn an_acknowledgement_counts_for_the_player_who_sent_it() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(FREEZE, 2),
        fighter(FIREN, 3),
        0,
        0,
        0,
        0,
        0,
    ];
    let mut room = Room::started(versus(slots, 5000));
    for _ in 0..20 {
        room.round();
    }
    let known = room.stat(1, "confirmedTick") as u32;
    room.weather.outages = vec![(0, 1, 0..41)];
    let mut last = Vec::new();
    for _ in 0..20 {
        last = room.round();
    }
    let ticks_for = |seat: usize| {
        let to_them = last
            .iter()
            .filter(|(from, to, _)| (*from, *to) == (0, seat));
        let ticks = to_them.flat_map(|(.., sent)| {
            sent.current_tick
                .saturating_sub(MAX_ROLLBACK_FRAMES as u32 - 1)..=sent.current_tick
        });
        let mut ticks: Vec<u32> = ticks.collect();
        ticks.sort_unstable();
        ticks.dedup();
        ticks
    };
    let now = room.stat(0, "tick") as u32;
    let (one, two) = (ticks_for(1), ticks_for(2));
    assert!(now >= known + MAX_ROLLBACK_FRAMES as u32, "{now} / {known}");
    assert!((known + 2..=now).all(|tick| one.contains(&tick)), "{one:?}");
    assert!(two[0] > one[0], "the other one has got these: {two:?}");
    // Each datagram says what has arrived from the one who gets it.
    let acks: Vec<_> = (last.iter().filter(|(from, ..)| *from == 0))
        .map(|(_, to, sent)| (*to, sent.ack_tick))
        .collect();
    assert!(acks.iter().any(|&(to, _)| to == 1) && acks.iter().any(|&(to, _)| to == 2));

    for _ in 0..40 {
        room.round();
    }
    assert!(room.stat(1, "tick") as u32 > now + 20, "{:?}", room.stats());
    for client in 0..3 {
        assert_eq!(room.stat(client, "desyncFrame"), -1);
    }
}

/// A page that is slow to fetch gets what is still needed, not everything since the last time.
#[test]
fn datagrams_that_nobody_fetched_do_not_pile_up() {
    let mut room = Room::started(versus(DUEL, 5000));
    let (_, app) = &mut room.clients[0];
    for _ in 0..100 {
        app.step_one_tick();
    }
    let waiting = std::iter::from_fn(|| app.rollback_take_datagram());
    let sent: Vec<_> = waiting
        .map(|(to, data)| (to, InputDatagram::decode(&data).unwrap().current_tick))
        .collect();
    // It waits for the other one after eight ticks, and all of them are in here.
    assert_eq!(sent, [(1, MAX_ROLLBACK_FRAMES as u32)]);
}

/// One of three sees another match. All three get to know, and which tick it was.
#[test]
fn a_player_who_sees_another_match_is_noticed() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(FREEZE, 2),
        fighter(FIREN, 3),
        0,
        0,
        0,
        0,
        0,
    ];
    let mut room = Room::started(versus(slots, 5000));
    // Whoever has to go back in time would undo the change below.
    room.fighting = false;
    for _ in 0..30 {
        room.round();
    }
    let sim = &mut room.session(1).session.sim;
    sim.world.pool.slots[0].hp -= 1;
    let changed_after = sim.world.tick_count as i64;
    for _ in 0..30 {
        room.round();
    }
    for client in 0..3 {
        assert_eq!(room.clients[client].1.rollback_phase(), RoomPhase::Desync);
        assert!(room.stat(client, "desyncFrame") > changed_after);
        assert_eq!(room.clients[client].1.rollback_outcome(), None);
    }
}

/// Everybody has the same match before it starts, and it waits for the room.
#[test]
fn a_prepared_match_waits_for_the_start() {
    let mut room = Room::prepared(versus(DUEL, 2000));
    let hashes: Vec<u32> = (room.clients.iter())
        .map(|(_, app)| app.rollback_start_hash())
        .collect();
    assert_ne!(hashes[0], 0);
    assert_eq!(hashes[0], hashes[1]);
    assert_eq!(room.clients[0].1.world.pool.slots[1].hp, 2000);
    for (_, app) in &mut room.clients {
        for now in 0..50 {
            assert!(app.rollback_advance(f64::from(now) * 33.0));
        }
        assert_eq!(app.rollback_phase(), RoomPhase::Ready);
        assert_eq!(app.world.tick_count, 0);
        assert_eq!(app.rollback_take_datagram(), None);
    }

    // One of them hears of the start first. What it sends must not get lost.
    let (_, early) = &mut room.clients[0];
    assert!(early.rollback_start());
    assert!(!early.rollback_start(), "only once");
    assert_eq!(early.rollback_start_hash(), 0);
    for _ in 0..5 {
        room.round();
    }
    assert_eq!(room.clients[1].1.world.tick_count, 0);
    assert!(room.clients[1].1.rollback_start());
    room.round();
    assert!(room.stat(1, "confirmedTick") >= 1);

    // Another seed is another match.
    let mut other = app();
    let mut setup = versus(DUEL, 2000);
    setup.seed += 1;
    assert!(other.rollback_begin_room(&setup));
    assert_ne!(other.rollback_start_hash(), hashes[0]);
}

#[test]
fn the_outcome_outlives_the_match_and_the_player_is_back_in_the_menu() {
    let mut room = Room::started(versus(DUEL, 500));
    room.board_keys = host_leaves;
    let (_, app) = &mut room.clients[1];
    assert_eq!(app.rollback_outcome(), None);
    let outcome = room.play();
    // The others may still need this one, however long the relay takes.
    for _ in 0..100 {
        room.round();
    }
    let (_, app) = &mut room.clients[1];
    assert!(app.in_battle());
    assert_eq!(app.rollback_phase(), RoomPhase::Over);
    assert_eq!(app.rollback.as_ref().unwrap().notice(), None);
    app.rollback_end();
    assert_eq!(app.router.scene, SceneId::Title);
    assert_eq!(app.rollback_phase(), RoomPhase::None);
    assert_eq!(app.rollback_outcome(), Some(outcome));
    assert_eq!(app.router.char_select.start_hp, 500);
    assert!(app.router.char_select.slots.iter().all(|slot| !slot.joined));

    let mut next = versus(DUEL, 5000);
    next.local = 1;
    assert!(app.rollback_begin_room(&next));
    assert_eq!(app.rollback_outcome(), None);
}

/// One player against a computer needs nobody else, which leaves only the clock.
fn alone() -> Lf2App {
    let slots = [
        fighter(DAVIS, 1),
        0,
        0,
        0,
        fighter(FREEZE, 2) | COMPUTER,
        0,
        0,
        0,
    ];
    let mut app = app();
    assert!(app.rollback_begin_room(&versus(slots, 5000)));
    app
}

/// A page that nobody looks at gets no pictures, only a timer.
#[test]
fn a_match_goes_on_without_pictures() {
    let mut app = alone();
    app.frame_tick(1000.0);
    assert!(app.rollback_start());
    let pictures = app.frame_serial();
    for step in 1..=66 {
        assert!(app.rollback_advance(1000.0 + f64::from(step) * 50.0));
    }
    assert_eq!(app.world.tick_count, 100, "3300 ms are 100 ticks");
    assert_eq!(app.frame_serial(), pictures);

    // The time stamp of the next picture may be older than the last call.
    app.frame_tick(4290.0);
    assert_eq!(app.world.tick_count, 100);
    assert_ne!(app.frame_serial(), pictures);
    app.frame_tick(4300.0);
    app.frame_tick(4332.0);
    assert_eq!(app.world.tick_count, 100);
    app.frame_tick(4334.0);
    assert_eq!(app.world.tick_count, 101);

    app.rollback_end();
    assert!(!app.rollback_advance(4400.0));
}

#[test]
fn letting_go_of_all_keys_covers_what_was_tapped() {
    let mut app = alone();
    app.send_vk_down(b'J');
    assert!(app.rollback_start());
    app.step_one_tick();
    app.send_vk_down(b'D');
    app.step_one_tick();
    app.send_vk_down(b'J');
    app.rollback_clear_input();
    app.step_one_tick();
    let feed = &mut app.rollback.as_mut().unwrap().session.spectator;
    let inputs: Vec<u8> = std::iter::from_fn(|| feed.pop_ready(u32::MAX))
        .map(|tick| tick.inputs[0])
        .collect();
    assert_eq!(inputs, [0, RIGHT, 0]);
}

/// A match like that of [`alone`], and what the player does in each tick of it.
fn alone_in(rollback: bool) -> (Lf2App, impl FnMut(&mut Lf2App) -> u8) {
    let mut app = alone();
    if rollback {
        assert!(app.rollback_start());
    } else {
        app.rollback_end();
        let mut slots = [0; 8];
        slots[0] = fighter(DAVIS, 1);
        slots[4] = fighter(FREEZE, 2) | COMPUTER;
        begin_lockstep(&mut app, &versus(slots, 5000));
    }
    let mut frame = 0;
    let tick = move |app: &mut Lf2App| {
        frame += 1;
        if !rollback {
            let keys = app.online_input() as u8;
            assert_eq!(app.online_step(frame, [u32::from(keys), 0, 0, 0]), 1);
            return keys;
        }
        app.step_one_tick();
        let feed = &mut app.rollback.as_mut().unwrap().session.spectator;
        let tick = std::iter::from_fn(|| feed.pop_ready(u32::MAX)).last();
        tick.expect("nobody else is in the match").inputs[0]
    };
    (app, tick)
}

/// There is one fighter for everybody at this computer, whatever the players have chosen.
#[test]
fn every_device_plays_the_one_fighter_of_a_room() {
    type Choose = fn(&mut [PlayerControl; 4]);
    let choices: [(&str, Choose); 5] = [
        ("nobody chose anything", |_| {}),
        ("player 1 has the first gamepad", |players| {
            Device::Pad(0).give_to(&mut players[0]);
        }),
        ("player 2 has the first gamepad", |players| {
            Device::Pad(0).give_to(&mut players[1]);
        }),
        ("player 1 has the last gamepad", |players| {
            Device::Pad(3).give_to(&mut players[0]);
        }),
        ("everybody has the screen", |players| {
            for player in players {
                Device::Touch.give_to(player);
            }
        }),
    ];
    for (rollback, (choice, choose)) in [false, true]
        .into_iter()
        .flat_map(|rollback| choices.map(|choice| (rollback, choice)))
    {
        let (mut app, mut tick) = alone_in(rollback);
        choose(&mut app.router.control_cfg.players);
        app.set_touch_size(915.0, 412.0);
        for pad in 1..=4 {
            app.connect_pad(pad);
        }
        let mut expect = |app: &mut Lf2App, keys: u8, device: &str| {
            assert_eq!(tick(app), keys, "{device}, {choice}, rollback: {rollback}");
        };
        // Twice, because somebody may take up another device and then the first one again.
        for _ in 0..2 {
            for pad in 1..=4 {
                app.pad_stick(pad, 0.6, 0.0);
                app.pad_button(pad, 2, true);
                expect(&mut app, RIGHT | ATTACK, &format!("gamepad {pad}"));
                app.pad_stick(pad, 0.0, 0.0);
                app.pad_button(pad, 2, false);
                expect(&mut app, 0, &format!("gamepad {pad}"));
            }
            app.send_vk_down(b'D');
            app.send_vk_down(b'K');
            expect(&mut app, RIGHT | JUMP, "the keyboard");
            app.send_vk_up(b'D');
            app.send_vk_up(b'K');
            let defend = app.touch_layout().keys[2];
            app.touch(1, TouchPhase::Down, defend.x, defend.y);
            expect(&mut app, DEFEND, "the screen");
            app.touch(1, TouchPhase::Up, defend.x, defend.y);
            expect(&mut app, 0, "the screen");
        }
        // All of them together. The keys of the other players stay out of it.
        app.pad_button(4, 0, true);
        app.pad_button(3, 1, true);
        app.send_vk_down(b'D');
        app.send_vk_down(VirtualKey::Up.as_u8());
        expect(&mut app, RIGHT | JUMP | DEFEND, "everything");
        for pad in [3, 4] {
            assert_eq!(app.pad_button(pad, 9, true), None, "nothing pauses it");
            assert_eq!(app.pad_button(pad, 8, true), Some(VirtualKey::Escape));
            app.pad_button(pad, 8, false);
        }
    }

    // The buttons of a gamepad do what its player has made of them.
    let (mut app, mut tick) = alone_in(true);
    let players = &mut app.router.control_cfg.players;
    Device::Pad(0).give_to(&mut players[1]);
    set_pad_button(&mut players[1], CtrlAction::Attack, 3);
    app.pad_button(1, 3, true);
    assert_eq!(tick(&mut app), ATTACK);
}

/// A page lets go of everything again and again while it covers the match with something else. It
/// does not say where the sticks and the fingers are in the meantime.
#[test]
fn letting_go_covers_every_device_until_the_page_tells_about_it_again() {
    for rollback in [false, true] {
        let (mut app, mut tick) = alone_in(rollback);
        app.set_touch_size(915.0, 412.0);
        let (attack, pause) = (app.touch_layout().keys[0], app.touch_layout().pause);
        let touch = |app: &mut Lf2App, phase| app.touch(1, phase, attack.x, attack.y);

        app.pad_stick(7, 0.6, 0.0);
        app.pad_button(7, 0, true);
        touch(&mut app, TouchPhase::Down);
        assert_eq!(tick(&mut app), RIGHT | JUMP | ATTACK, "{rollback}");
        for _ in 0..3 {
            app.online_clear_input();
            app.rollback_clear_input();
            assert_eq!(tick(&mut app), 0, "{rollback}");
        }
        touch(&mut app, TouchPhase::Move);
        assert_eq!(tick(&mut app), 0, "the finger has to go up first");
        touch(&mut app, TouchPhase::Up);

        for _ in 0..3 {
            app.pad_stick(7, 0.6, 0.0);
            assert_eq!(tick(&mut app), RIGHT, "{rollback}");
        }
        app.pad_button(7, 0, true);
        touch(&mut app, TouchPhase::Down);
        assert_eq!(tick(&mut app), RIGHT | JUMP | ATTACK, "{rollback}");

        // Back is for the page, which learns about it once. Nothing pauses a match of a room.
        assert_eq!(app.pad_button(7, 8, true), Some(VirtualKey::Escape));
        assert_eq!(app.pad_button(7, 8, true), None);
        let state: serde_json::Value = serde_json::from_str(&app.touch_json(915.0, 412.0)).unwrap();
        assert!(state["pause"].is_null() && state["back"].is_null());
        assert!(state["menu"].is_array() && state["inMatch"] == true);
        for phase in [TouchPhase::Down, TouchPhase::Up] {
            assert!(!app.touch(2, phase, pause.x + 5.0, pause.y + 5.0));
        }
        assert_eq!(tick(&mut app), RIGHT | JUMP | ATTACK, "{rollback}");
    }
}

#[test]
fn a_datagram_has_to_come_from_whom_it_names() {
    let slots = [
        fighter(DAVIS, 1),
        fighter(FREEZE, 2),
        fighter(FIREN, 3),
        0,
        fighter(FIREN, 3) | COMPUTER,
        0,
        0,
        0,
    ];
    let mut room = Room::started(versus(slots, 500));
    let sent = room.round();
    let (_, _, from_one) = sent
        .iter()
        .find(|(from, to, _)| (*from, *to) == (1, 0))
        .unwrap();
    let data = from_one.to_bytes();
    let (_, app) = &mut room.clients[0];
    assert!(app.rollback_receive(1, &data));
    assert!(!app.rollback_receive(2, &data), "somebody else");
    assert!(!app.rollback_receive(1, &data[..47]));
    assert!(!app.rollback_receive(1, &[]));
    assert!(!app.rollback_receive(1 << 8 | 1, &data));
    for (seat, what) in [(0, "itself"), (3, "nobody"), (4, "a computer")] {
        let mut data = data;
        data[1] = data[1] & 0xF0 | seat;
        assert!(!app.rollback_receive(u32::from(seat), &data), "{what}");
    }
}

/// Nothing on this computer may change a match that others play as well.
#[test]
fn a_match_is_closed_to_everything_but_the_keys_of_the_player() {
    let mut app = alone();
    assert!(app.rollback_start());
    app.set_edition_index(Edition::Ntsd.as_index());
    assert!(!app.reload_edition_assets());
    assert!(app.eval_lua_mod("x.lua", "").is_err());
    app.quick_vs(DAVIS as i32, FREEZE as i32, 0);
    app.refill_mp();
    for key in VirtualKey::F1.as_u8()..=VirtualKey::F9.as_u8() {
        app.send_vk_down(key);
        app.send_vk_up(key);
    }
    app.send_vk_down(VirtualKey::Escape.as_u8());
    for _ in 0..10 {
        app.step_one_tick();
    }
    let mut untouched = alone();
    assert!(untouched.rollback_start());
    for _ in 0..10 {
        untouched.step_one_tick();
    }
    assert_eq!(app.world.state_hash64(), untouched.world.state_hash64());
    assert_eq!(app.rollback_phase(), RoomPhase::Running);
}

/// Hooks of a mod have state of their own that does not go back with the match.
#[test]
fn mods_leave_only_lockstep() {
    let mut app = app();
    assert_eq!(app.rollback_rules(), u32::from(lf2_app::ROLLBACK_RULES));
    let item = r#"lf2.register_item({ id = "blade", name = "Blade", kind = "light_weapon",
        frames = { [0] = { pic = 0, state = 1004, wait = 5, next = 0 } },
        hooks = { on_tick = function(ctx, self) self.vars.age = 1 end } })"#;
    app.eval_lua_mod("blade.lua", item).unwrap();
    assert_eq!(app.rollback_rules(), 0);
    assert!(!app.rollback_begin_room(&versus(DUEL, 500)));
    assert!(app.online_begin(0, 0, 1, 1, 0, DUEL));
}

#[test]
fn a_match_that_cannot_be_played_does_not_begin() {
    let good = versus(DUEL, 500);
    let bad = [
        RoomSetup { local: 2, ..good },
        RoomSetup { map: 5, ..good },
        RoomSetup {
            start_hp: 750,
            ..good
        },
        RoomSetup {
            slots: [fighter(DAVIS, 1), fighter(FREEZE, 1), 0, 0, 0, 0, 0, 0],
            ..good
        },
        RoomSetup {
            slots: [fighter(DAVIS, 1), fighter(999, 2), 0, 0, 0, 0, 0, 0],
            ..good
        },
        RoomSetup {
            slots: [fighter(DAVIS, 1), fighter(999, 2) | GUEST, 0, 0, 0, 0, 0, 0],
            ..good
        },
        // There is only one guest.
        RoomSetup {
            slots: [
                fighter(DAVIS, 1),
                fighter(DAVIS, 2) | (2 * GUEST),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
            ..good
        },
    ];
    let mut app = app_with_guests("ntsd");
    for setup in bad {
        assert!(!app.rollback_begin_room(&setup), "{setup:?}");
        assert_eq!(app.rollback_phase(), RoomPhase::None);
    }
    // Neither kind of match gets in the way of the other.
    assert!(app.online_begin(0, 0, 1, 1, 0, DUEL));
    assert!(app.rollback_begin_room(&good));
    assert!(!app.online.active);
    assert!(app.online_begin(0, 0, 1, 1, 0, DUEL));
    assert!(app.rollback.is_none());
}
