//! What a host hears about a rollback match (sounds, music, the end of the match) must be what
//! happened in the match both players end up with: nothing twice, nothing missing, and nothing
//! from a prediction that turned out wrong.

use lf2_core::{Edition, GameMode};
use lf2_data::AssetDb;
use lf2_gameplay::{AudioEvent, FrameInput, InputState, WorldEvent, WorldRollbackSim, WorldState};
use lf2_golden::assets::synthetic_db;
use lf2_golden::pad::Pad;
use lf2_net::{
    GameIdentity, GgpoSession, PeerId, RemotePeerConfig, SessionConfig, TickReport,
    WasmDatagramQueue,
};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A sound and the tick it belongs to.
type Sound = (u32, String);

/// Everything one player's host was told.
#[derive(Default)]
struct Host {
    /// In the order they came.
    events: Vec<WorldEvent>,
    /// Sounds that were started and not taken back, by voice.
    sounds: BTreeMap<u32, Sound>,
}

struct Player {
    session: GgpoSession<WorldRollbackSim, WasmDatagramQueue>,
    pad: Pad,
    /// Buttons really held on each tick this player's own program has run.
    held: Vec<u8>,
    host: Host,
}

impl Player {
    fn hear(&mut self, report: &TickReport) {
        for cancelled in &report.audio_cancellations {
            self.host.sounds.remove(&cancelled.voice_id);
        }
        for trigger in self.session.sim.drain_emitted_audio() {
            let sound = (trigger.tick, sound_name(trigger.event));
            self.host.sounds.insert(trigger.voice_id, sound);
        }
        let events = self
            .session
            .sim
            .take_confirmed_events(report.confirmed_tick);
        self.host.events.extend(events);
    }
}

fn sound_name(event: AudioEvent) -> String {
    match event {
        AudioEvent::ItemSound { sound_id, .. } => format!("item {sound_id}"),
        AudioEvent::FixedSound { fixed_id, .. } => format!("fixed {fixed_id}"),
    }
}

/// The same match played on one machine: buttons per tick in, events and sounds out.
fn play_without_rollback(
    mut world: WorldState,
    db: &AssetDb,
    held: impl Iterator<Item = [u8; 2]>,
) -> (Vec<WorldEvent>, Vec<Sound>) {
    let (mut events, mut sounds) = (Vec::new(), Vec::new());
    for buttons in held {
        let mut input = FrameInput::default();
        for (slot, bits) in buttons.into_iter().enumerate() {
            input.slot_inputs[slot] = Some(InputState::from_packed_byte(bits));
        }
        world.advance_hit_sparks();
        let _ = world.step_frame(db, &input);
        events.extend(world.world_events.iter().cloned());
        let tick = world.tick_count as u32;
        let of_tick = world.audio_events.iter();
        sounds.extend(of_tick.map(|&event| (tick, sound_name(event))));
        if world.world_events.contains(&WorldEvent::ReturnToMenu) {
            break;
        }
    }
    sounds.sort();
    (events, sounds)
}

/// Lets two peers play `world` over a network with latency, jitter and loss and compares what
/// their hosts were told with a run without any rollback. Returns the events for each seed.
fn check(world: &WorldState, db: &Arc<AssetDb>, rounds: u32) -> Vec<Vec<WorldEvent>> {
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..6)
            .map(|seed| scope.spawn(move || check_seed(world, db, rounds, seed)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().expect("the match runs through"))
            .collect()
    })
}

fn check_seed(world: &WorldState, db: &Arc<AssetDb>, rounds: u32, seed: u32) -> Vec<WorldEvent> {
    let mut players = [0, 1].map(|slot: usize| Player {
        session: GgpoSession::new(
            WorldRollbackSim::new(world.clone(), Arc::clone(db)),
            WasmDatagramQueue::new(),
            SessionConfig {
                local_peer_id: PeerId(slot as u8),
                player_count: 2,
                local_players: vec![slot],
                remote_peers: vec![RemotePeerConfig {
                    peer_id: PeerId(1 - slot as u8),
                    player_slots: vec![1 - slot],
                }],
                spectator_delay_frames: 0,
                game: GameIdentity::default(),
            },
        ),
        pad: Pad::new(u64::from(seed) * 2 + slot as u64),
        held: Vec::new(),
        host: Host::default(),
    });
    let mut luck = seed;
    let mut chance = |bound: u32| {
        luck = luck.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (luck >> 16) % bound
    };
    let mut in_flight: Vec<(u32, usize, Vec<u8>)> = Vec::new();
    // The network is perfect in the last rounds, so that the end gets confirmed.
    for round in 0..rounds + 20 {
        for (slot, player) in players.iter_mut().enumerate() {
            in_flight.retain(|(due, to, bytes)| {
                let arrives = *to == slot && *due <= round;
                if arrives {
                    let from = PeerId(1 - slot as u8);
                    player.session.transport.push_incoming(from, bytes.clone());
                }
                !arrives
            });
            let before = player.session.sim.world.tick_count;
            let buttons = player.pad.next_buttons();
            let report = player.session.advance_tick(&[(slot, buttons)]);
            assert_eq!(report.desync, None, "seed {seed}");
            if player.session.sim.world.tick_count > before {
                player.held.push(buttons);
            }
            player.hear(&report);
            while let Some((_, bytes)) = player.session.transport.pop_outgoing() {
                let (lost, delay) = (chance(4) == 0, 2 + chance(4));
                if round >= rounds {
                    in_flight.push((round + 1, 1 - slot, bytes));
                } else if !lost {
                    in_flight.push((round + 1 + delay, 1 - slot, bytes));
                }
            }
        }
    }

    let mut seen = Vec::new();
    for player in &players {
        assert!(player.session.total_rollbacks > 0, "seed {seed}");
        let confirmed = player.session.confirmed_tick();
        let held = (0..confirmed as usize).map(|i| [players[0].held[i], players[1].held[i]]);
        let (events, sounds) = play_without_rollback(world.clone(), db, held);
        assert_eq!(player.host.events, events, "seed {seed}");
        // Later ticks are only predicted so far.
        let heard = player.host.sounds.values();
        let mut heard: Vec<_> = heard
            .filter(|sound| sound.0 <= confirmed)
            .cloned()
            .collect();
        heard.sort();
        assert_eq!(heard, sounds, "seed {seed}");
        seen = events;
    }
    seen
}

fn arena(db: &AssetDb, mode: GameMode, second_team: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.reset_match();
    world.mode = mode;
    world.difficulty = 1;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, 11, 1, 500, 380, true));
    assert!(world.spawn_fighter(db, 1, 9, second_team, 560, 390, true));
    world
}

#[test]
fn the_end_of_a_versus_match_is_announced_once() {
    let db = Arc::new(synthetic_db(Edition::Vanilla));
    let mut world = arena(&db, GameMode::Vs, 2);
    // The second player has lost already. Attack leaves the results. Jump and Defend let the
    // match go on, where the second player stands still and may lose again.
    world.pool.slots[1].hp = 0;
    world.round_counter = 60;
    let mut left = 0;
    for events in check(&world, &db, 130) {
        let end = WorldEvent::UiSound(lf2_core::UiSoundId::End);
        assert_eq!(events.first(), Some(&end), "{events:?}");
        let known = [end, WorldEvent::ReturnToMenu, WorldEvent::RoundRestarted];
        assert!(
            events.iter().all(|event| known.contains(event)),
            "{events:?}"
        );
        // Nothing follows the leaving, and it is said once.
        let leaving = |event: &WorldEvent| *event == WorldEvent::ReturnToMenu;
        if let Some(at) = events.iter().position(leaving) {
            assert_eq!(at + 1, events.len(), "{events:?}");
            left += 1;
        }
    }
    assert!(left > 0, "nobody pressed Attack in any of the runs");
}

#[test]
fn moving_to_another_stage_changes_the_music_once() {
    let db = Arc::new(synthetic_db(Edition::Vanilla));
    let mut world = arena(&db, GameMode::Stage, 1);
    world.start_stage(1);
    while !world.stage_runtime.cleared {
        world.pool.exists[20..].fill(false);
        world.step_frame(&db, &FrameInput::default());
    }
    // Whoever presses a button leaves the results, so that depends on both players' inputs.
    world.round_counter = 140;
    world.tick_count = 0;
    world.audio_events.clear();
    world.world_events.clear();
    let events = check(&world, &db, 150);
    assert!(events
        .iter()
        .flatten()
        .any(|event| matches!(event, WorldEvent::BgmStageDefault(_))));
}

#[test]
fn no_sound_of_a_crowded_fight_is_lost_or_heard_twice() {
    let db = Arc::new(synthetic_db(Edition::Vanilla));
    let mut world = arena(&db, GameMode::Vs, 2);
    // Computer players on top of each other: many equal sounds in the same tick and place.
    for (seat, id) in [(2, 6), (3, 2), (4, 4), (5, 5), (6, 10), (7, 1)] {
        let team = 1 + seat as u32 % 2;
        assert!(world.spawn_fighter(&db, seat, id, team, 520 + seat as i32, 385, false));
    }
    let fighters: Vec<usize> = world.starters().collect();
    for slot in fighters {
        world.pool.slots[slot].hp = 5000;
    }
    check(&world, &db, 150);
}
