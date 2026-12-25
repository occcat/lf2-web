//! Rollback sessions over a network that loses, delays and reorders datagrams for longer than the
//! rollback window.
//!
//! Time is a round counter. In every round each peer receives what is due and tries to run one
//! tick, and every datagram sent gets a fate chosen by the test, so a run always unfolds the same
//! way however slow the machine is.

use lf2_net::{
    AudioRollbackTracker, DesyncCause, DesyncReport, GameIdentity, GgpoSession, InputDatagram,
    PeerId, RemotePeerConfig, RollbackSim, SessionConfig, StallReport, WasmDatagramQueue,
    MAX_PLAYERS, MAX_ROLLBACK_FRAMES,
};

const WINDOW: u32 = MAX_ROLLBACK_FRAMES as u32;

/// Remembers the inputs of every tick on its current timeline. Two peers agree exactly if their
/// tapes do, and a difference names the tick and the player.
struct TapeSim {
    first_tick: u32,
    tape: Vec<[u8; MAX_PLAYERS]>,
    /// Hash of the tape up to and including each tick.
    hashes: Vec<u64>,
}

impl TapeSim {
    fn starting_at(first_tick: u32) -> Self {
        Self {
            first_tick,
            tape: Vec::new(),
            hashes: Vec::new(),
        }
    }
}

impl RollbackSim for TapeSim {
    type Snapshot = usize;

    fn alloc_snapshot(&self) -> usize {
        0
    }

    fn tick(&self) -> u32 {
        self.first_tick + self.tape.len() as u32
    }

    fn step(&mut self, inputs: &[u8; MAX_PLAYERS], _live: u32, _audio: &mut AudioRollbackTracker) {
        let hash = inputs.iter().fold(self.state_hash64(), |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
        });
        self.tape.push(*inputs);
        self.hashes.push(hash);
    }

    fn capture_snapshot(&self, dst: &mut usize) {
        *dst = self.tape.len();
    }

    fn restore_snapshot(&mut self, src: &usize) {
        self.tape.truncate(*src);
        self.hashes.truncate(*src);
    }

    fn state_hash64(&self) -> u64 {
        self.hashes.last().copied().unwrap_or(0xCBF2_9CE4_8422_2325)
    }
}

/// A repeatable stand-in for chance: the same arguments always give the same number.
fn scramble(a: u32, b: u32) -> u32 {
    let mut x = a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B) ^ 0x1F20_2026;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^ (x >> 15)
}

/// What a player holds in a round. It changes nearly every round, so predictions keep failing.
fn pressed(slot: usize, round: u32) -> u8 {
    (scramble(slot as u32 + 1, round) & 0xFE) as u8
}

struct Datagram {
    due: u32,
    from: usize,
    to: usize,
    bytes: Vec<u8>,
}

struct Match {
    peers: Vec<GgpoSession<TapeSim, WasmDatagramQueue>>,
    slots: Vec<Vec<usize>>,
    /// What each player really pressed on the ticks their own peer ran.
    truth: Vec<Vec<[u8; MAX_PLAYERS]>>,
    in_flight: Vec<Datagram>,
    round: u32,
}

impl Match {
    /// `slots[peer]` lists the players sitting at that peer.
    fn new(slots: &[&[usize]]) -> Self {
        Self::starting_at(0, slots)
    }

    fn starting_at(first_tick: u32, slots: &[&[usize]]) -> Self {
        Self::of(first_tick, slots, |_| GameIdentity::default())
    }

    /// `game(peer)` is what that peer plays by.
    fn playing_by(slots: &[&[usize]], game: impl Fn(usize) -> GameIdentity) -> Self {
        Self::of(0, slots, game)
    }

    fn of(first_tick: u32, slots: &[&[usize]], game: impl Fn(usize) -> GameIdentity) -> Self {
        let peers = (0..slots.len())
            .map(|local| {
                let remote_peers = (0..slots.len())
                    .filter(|&peer| peer != local)
                    .map(|peer| RemotePeerConfig {
                        peer_id: PeerId(peer as u8),
                        player_slots: slots[peer].to_vec(),
                    })
                    .collect();
                GgpoSession::new(
                    TapeSim::starting_at(first_tick),
                    WasmDatagramQueue::new(),
                    SessionConfig {
                        local_peer_id: PeerId(local as u8),
                        player_count: slots.iter().map(|s| s.len()).sum(),
                        local_players: slots[local].to_vec(),
                        remote_peers,
                        spectator_delay_frames: 0,
                        game: game(local),
                    },
                )
            })
            .collect();
        Self {
            peers,
            slots: slots.iter().map(|s| s.to_vec()).collect(),
            truth: vec![Vec::new(); slots.len()],
            in_flight: Vec::new(),
            round: 0,
        }
    }

    fn deliver_due(&mut self) {
        let round = self.round;
        let (due, waiting): (Vec<_>, Vec<_>) =
            self.in_flight.drain(..).partition(|d| d.due <= round);
        self.in_flight = waiting;
        for d in due {
            self.peers[d.to]
                .transport
                .push_incoming(PeerId(d.from as u8), d.bytes);
        }
    }

    /// Runs one round for the peers in `awake`. `route(round, from, to, nth)` returns after how
    /// many rounds the nth datagram of this round arrives, or `None` if it is lost.
    fn round_with(
        &mut self,
        awake: &[usize],
        route: &dyn Fn(u32, usize, usize, u32) -> Option<u32>,
    ) {
        self.round += 1;
        self.deliver_due();
        for &p in awake {
            let session = &mut self.peers[p];
            let before = session.sim.tick();
            let inputs: Vec<_> = self.slots[p]
                .iter()
                .map(|&slot| (slot, pressed(slot, self.round)))
                .collect();
            let report = session.advance_tick(&inputs);
            assert_eq!(report.desync, None, "peer {p}, round {}", self.round);
            let after = session.sim.tick();
            assert_eq!(report.tick, after);
            assert!(after == before || after == before + 1);
            if after > before {
                let mut row = [0; MAX_PLAYERS];
                for (slot, bits) in inputs {
                    row[slot] = bits;
                }
                self.truth[p].push(row);
            }
            let lead = after - session.confirmed_tick();
            assert!(
                lead <= WINDOW,
                "round {}: peer {p} is {lead} ticks ahead of the inputs it knows",
                self.round
            );
            let mut nth = 0;
            while let Some((PeerId(to), bytes)) = self.peers[p].transport.pop_outgoing() {
                if let Some(delay) = route(self.round, p, to as usize, nth) {
                    self.in_flight.push(Datagram {
                        due: self.round + 1 + delay,
                        from: p,
                        to: to as usize,
                        bytes,
                    });
                }
                nth += 1;
            }
        }
    }

    fn run(&mut self, rounds: u32, route: &dyn Fn(u32, usize, usize, u32) -> Option<u32>) {
        let everyone: Vec<_> = (0..self.peers.len()).collect();
        for _ in 0..rounds {
            self.round_with(&everyone, route);
        }
    }

    fn ticks(&self) -> Vec<u32> {
        self.peers.iter().map(|p| p.sim.tick()).collect()
    }

    /// Lets every datagram through and checks that no peer lost an input on the way.
    fn assert_recovers(&mut self) {
        let before = self.ticks();
        self.run(40, &|_, _, _, _| Some(0));
        for (peer, (&old, new)) in before.iter().zip(self.ticks()).enumerate() {
            assert!(
                new >= old + 30,
                "peer {peer} is stuck: tick {old} before the network recovered, {new} after"
            );
        }
        self.assert_same_fight();
    }

    /// Every peer used exactly the inputs that were pressed, up to its last confirmed tick.
    fn assert_same_fight(&self) {
        for (peer, session) in self.peers.iter().enumerate() {
            let confirmed = (session.confirmed_tick() - session.sim.first_tick) as usize;
            for i in 0..confirmed {
                let mut expected = [0; MAX_PLAYERS];
                for (owner, slots) in self.slots.iter().enumerate() {
                    for &slot in slots {
                        expected[slot] = self.truth[owner][i][slot];
                    }
                }
                assert_eq!(
                    session.sim.tape[i],
                    expected,
                    "peer {peer} replayed tick {} with inputs nobody pressed",
                    session.sim.first_tick + i as u32 + 1
                );
            }
            assert_eq!(session.last_desync, None);
        }
    }
}

const TWO: &[&[usize]] = &[&[0], &[1]];

#[test]
fn an_outage_longer_than_the_window_loses_no_input() {
    let mut fight = Match::new(TWO);
    fight.run(20, &|_, _, _, _| Some(0));
    fight.run(30, &|_, _, _, _| None);
    fight.assert_recovers();
}

#[test]
fn an_outage_in_one_direction_loses_no_input() {
    for deaf in 0..2 {
        let mut fight = Match::new(TWO);
        fight.run(20, &|_, _, _, _| Some(0));
        fight.run(30, &|_, _, to, _| (to != deaf).then_some(0));
        fight.assert_recovers();
    }
}

#[test]
fn a_latency_spike_beyond_the_window_loses_no_input() {
    // Datagrams sent during the spike arrive after the ones sent when it is over.
    let mut fight = Match::new(TWO);
    fight.run(20, &|_, _, _, _| Some(1));
    fight.run(12, &|_, _, _, _| Some(25));
    fight.run(40, &|_, _, _, _| Some(1));
    fight.assert_recovers();
}

#[test]
fn constant_latency_beyond_the_window_slows_the_match_down_instead_of_splitting_it() {
    let mut fight = Match::new(TWO);
    fight.run(200, &|_, _, _, _| Some(2 * WINDOW));
    let ticks = fight.ticks();
    assert!(
        ticks.iter().all(|&t| t >= 60),
        "the match must still move: {ticks:?}"
    );
    fight.assert_same_fight();
    fight.assert_recovers();
}

#[test]
fn one_way_latency_beyond_the_window_loses_no_input() {
    for slow in 0..2 {
        let mut fight = Match::new(TWO);
        fight.run(120, &|_, from, _, _| {
            Some(if from == slow { WINDOW + 4 } else { 0 })
        });
        fight.assert_same_fight();
        fight.assert_recovers();
    }
}

#[test]
fn heavy_random_loss_with_reordering_loses_no_input() {
    for seed in 0..20 {
        let mut fight = Match::new(TWO);
        fight.run(400, &|round, from, _, nth| {
            let chance = scramble(round * 16 + nth, seed * 2 + from as u32);
            (chance % 100 >= 80).then_some(chance / 100 % 14)
        });
        fight.assert_same_fight();
        fight.assert_recovers();
    }
}

#[test]
fn duplicated_and_stale_datagrams_change_nothing() {
    let mut fight = Match::new(TWO);
    let mut old = Vec::new();
    for _ in 0..80 {
        fight.round_with(&[0, 1], &|_, _, _, _| Some(0));
        old.extend(
            fight
                .in_flight
                .iter()
                .map(|d| (d.from, d.to, d.bytes.clone())),
        );
        // Everything ever sent arrives again, newest first.
        for (from, to, bytes) in old.iter().rev() {
            fight.peers[*to]
                .transport
                .push_incoming(PeerId(*from as u8), bytes.clone());
        }
    }
    fight.assert_recovers();
}

#[test]
fn a_peer_that_joins_late_is_waited_for() {
    let mut fight = Match::new(TWO);
    for _ in 0..50 {
        // The second program has not started yet, so nothing listens there.
        fight.round_with(&[0], &|_, _, _, _| None);
    }
    assert_eq!(fight.ticks(), [WINDOW, 0]);
    fight.assert_recovers();
}

#[test]
fn matches_that_start_at_a_later_tick_confirm_inputs_too() {
    let mut fight = Match::starting_at(100, TWO);
    fight.run(20, &|_, _, _, _| Some(1));
    fight.run(20, &|_, _, _, _| None);
    fight.assert_recovers();
    assert!(fight.peers.iter().all(|p| p.confirmed_tick() > 130));
}

#[test]
fn one_broken_link_among_three_peers_holds_everyone_back_without_losing_inputs() {
    let mut fight = Match::new(&[&[0], &[1], &[2]]);
    fight.run(20, &|_, _, _, _| Some(1));
    fight.run(40, &|_, from, to, _| (from + to != 3).then_some(1));
    let ticks = fight.ticks();
    assert!(
        ticks.iter().all(|&t| t < 20 + 2 * WINDOW + 2),
        "nobody may run away from the peers that cannot hear each other: {ticks:?}"
    );
    fight.assert_recovers();
}

#[test]
fn losing_only_the_second_half_of_a_peers_players_is_noticed() {
    // Eight players do not fit into one datagram, so this peer sends two per tick.
    let mut fight = Match::new(&[&[0, 1, 4, 5], &[2, 6]]);
    fight.run(20, &|_, _, _, _| Some(0));
    fight.run(12, &|_, _, _, nth| (nth % 2 == 0).then_some(0));
    fight.assert_recovers();
}

#[test]
fn datagrams_with_impossible_ticks_are_ignored() {
    let mut fight = Match::new(TWO);
    fight.run(20, &|_, _, _, _| Some(0));
    for current_tick in [u32::MAX, 1 << 20, 20 + 64, 20 + 128] {
        let forged = InputDatagram {
            magic_ver: InputDatagram::MAGIC_VER,
            flags: InputDatagram::make_flags(1, true, false, false),
            seq: 9,
            current_tick,
            ack_tick: current_tick,
            inputs: [0xFFFF_FFFF; MAX_ROLLBACK_FRAMES],
            state_hash32: 0xBAD0_F00D,
        };
        fight.peers[0]
            .transport
            .push_incoming(PeerId(1), forged.to_bytes().to_vec());
    }
    fight.assert_recovers();
}

#[test]
fn waiting_is_reported_with_the_peer_and_the_tick_it_is_about() {
    let mut fight = Match::new(&[&[0], &[1], &[2]]);
    fight.run(20, &|_, _, _, _| Some(0));
    // Peer 2 falls silent.
    for _ in 0..WINDOW + 1 {
        fight.round_with(&[0, 1], &|_, _, _, _| Some(0));
    }
    let session = &mut fight.peers[0];
    let (tick, missing_tick) = (session.sim.tick(), session.confirmed_tick() + 1);
    let tape = session.sim.tape.clone();
    for waited_ticks in 2..5 {
        let report = session.advance_tick(&[(0, 0xFE)]);
        assert_eq!(
            report.stall,
            Some(StallReport {
                peer_id: PeerId(2),
                missing_tick,
                waited_ticks,
            })
        );
        assert_eq!(report.tick, tick);
        assert!(report.packets_sent > 0, "a waiting peer must keep sending");
    }
    assert_eq!(session.sim.tape, tape, "waiting must not touch the match");

    fight.assert_recovers();
    let waited = (0..=WINDOW)
        .find_map(|_| fight.peers[0].advance_tick(&[(0, 0)]).stall)
        .map(|stall| stall.waited_ticks);
    assert_eq!(waited, Some(1), "a new outage starts counting afresh");
}

#[test]
fn a_real_desync_is_still_noticed_after_an_outage() {
    let mut fight = Match::new(TWO);
    fight.run(20, &|_, _, _, _| Some(0));
    fight.run(30, &|_, _, _, _| None);
    fight.assert_recovers();
    // Something the inputs do not explain changed the state of one peer.
    let settled = fight.peers[1].confirmed_tick() as usize - 1;
    for hash in &mut fight.peers[1].sim.hashes[settled..] {
        *hash ^= 1;
    }
    for _ in 0..12 {
        for p in 0..2 {
            fight.peers[p].advance_tick(&[(p, 0)]);
            while let Some((PeerId(to), bytes)) = fight.peers[p].transport.pop_outgoing() {
                fight.peers[to as usize]
                    .transport
                    .push_incoming(PeerId(p as u8), bytes);
            }
        }
    }
    for session in &fight.peers {
        let desync = session.last_desync.expect("both peers must notice");
        assert!(
            matches!(desync.cause, DesyncCause::StateHash { local, remote } if local != remote)
        );
    }
}

/// The version byte is all that differs, as if only the rules of the game had changed.
#[test]
fn peers_with_another_version_refuse_each_other() {
    let old = 0x51;
    let newer = InputDatagram::MAGIC_VER + 1;
    for version in [old, newer] {
        let mut fight = Match::new(TWO);
        for _ in 0..30 {
            for p in 0..2 {
                fight.peers[p].advance_tick(&[(p, 0x10)]);
                while let Some((PeerId(to), mut bytes)) = fight.peers[p].transport.pop_outgoing() {
                    bytes[0] = version;
                    let to = &mut fight.peers[to as usize].transport;
                    to.push_incoming(PeerId(p as u8), bytes);
                }
            }
        }
        for (p, session) in fight.peers.iter().enumerate() {
            assert_eq!(session.confirmed_tick(), 0, "no input may be taken over");
            assert_eq!(
                session.last_desync,
                Some(DesyncReport {
                    tick: 1,
                    peer_id: PeerId(1 - p as u8),
                    cause: DesyncCause::OtherVersion { remote: version },
                })
            );
        }
    }
}

const GAME: GameIdentity = GameIdentity {
    edition: 0,
    engine: 0x1234_5678,
    data: 0x9ABC_DEF0,
};

/// A match whose second player plays by `other`, after 30 rounds. The first datagrams of both get
/// lost.
fn match_with(other: GameIdentity) -> Match {
    let games = [GAME, other];
    let mut fight = Match::playing_by(TWO, |peer| games[peer]);
    for round in 0..30 {
        for p in 0..2 {
            fight.peers[p].advance_tick(&[(p, 0x10)]);
            while let Some((PeerId(to), bytes)) = fight.peers[p].transport.pop_outgoing() {
                if round > 10 {
                    let to = &mut fight.peers[to as usize].transport;
                    to.push_incoming(PeerId(p as u8), bytes);
                }
            }
        }
    }
    fight
}

#[test]
fn peers_with_other_sources_or_data_refuse_each_other() {
    let engine = GameIdentity {
        engine: GAME.engine + 1,
        ..GAME
    };
    let data = GameIdentity {
        data: GAME.data + 1,
        ..GAME
    };
    // If both differ, the version is what the players have to look at first.
    let both = GameIdentity {
        engine: engine.engine,
        ..data
    };
    for (other, cause) in [
        (engine, DesyncCause::OtherEngine),
        (data, DesyncCause::OtherData),
        (both, DesyncCause::OtherEngine),
    ] {
        for (p, session) in match_with(other).peers.iter().enumerate() {
            assert_eq!(session.confirmed_tick(), 0, "no input may be taken over");
            let expected = DesyncReport {
                tick: 1,
                peer_id: PeerId(1 - p as u8),
                cause,
            };
            assert_eq!(session.last_desync, Some(expected));
        }
    }
    for session in &match_with(GAME).peers {
        assert_eq!(session.last_desync, None);
        assert!(session.confirmed_tick() > 10);
    }
}

#[test]
fn stray_datagrams_do_not_pass_for_another_version() {
    let mut fight = Match::new(TWO);
    let stray = |fight: &mut Match, first: u8, len: usize| {
        let transport = &mut fight.peers[0].transport;
        transport.push_incoming(PeerId(1), vec![first; len]);
        fight.peers[0].advance_tick(&[(0, 0)]).desync
    };
    // Relay control, the lobby, something else altogether, and one that is cut short.
    for (first, len) in [(0x52, 48), (0x53, 48), (0x00, 48), (0x51, 47)] {
        assert_eq!(stray(&mut fight, first, len), None);
    }
    // The match is under way, so the peer has our version.
    fight.run(20, &|_, _, _, _| Some(0));
    assert_eq!(stray(&mut fight, 0x51, 48), None);
}

#[test]
fn a_correction_without_a_snapshot_to_start_from_is_reported() {
    let mut fight = Match::new(TWO);
    fight.run(20, &|_, _, _, _| Some(0));
    fight.round += 1;
    fight.deliver_due();
    let session = &mut fight.peers[0];
    session.flush_remote_and_reconcile();
    // Someone else runs a tick, so the session never sees the state the next one starts from.
    let mut audio = AudioRollbackTracker::new();
    session.sim.step(&[0; MAX_PLAYERS], 0, &mut audio);
    let report = session.advance_tick(&[(0, 0)]);
    assert_eq!((report.desync, report.stall), (None, None));

    // The peer held nothing in the tick in between, as assumed, and something in this one.
    let mut inputs = [0; MAX_ROLLBACK_FRAMES];
    inputs[0] = u32::from(0x10u8) << 8;
    let datagram = InputDatagram {
        magic_ver: InputDatagram::MAGIC_VER,
        flags: InputDatagram::make_flags(1, false, false, false),
        seq: 1,
        current_tick: report.tick,
        ack_tick: 1,
        inputs,
        state_hash32: 0,
    };
    session
        .transport
        .push_incoming(PeerId(1), datagram.to_bytes().to_vec());
    let desync = session.advance_tick(&[(0, 0)]).desync;
    assert_eq!(
        desync,
        Some(DesyncReport {
            tick: report.tick,
            peer_id: PeerId(1),
            cause: DesyncCause::RollbackOutOfReach,
        })
    );
    assert_eq!(session.last_desync, desync);
}
