//! Simulation scenarios: who fights where, with which scripted inputs.

use crate::digest::{hash_bytes, Digest, Hasher, Sink, WorldDigest};
use crate::pad::Pad;
use crate::record::Record;
use lf2_core::{GameMode, VirtualKey};
use lf2_data::AssetDb;
use lf2_gameplay::{
    starting_slot, FrameInput, InputState, TournamentController, TournamentMatch,
    TournamentMatchType, WorldEvent, WorldState,
};

/// One participant: `(character id, team, x, z, scripted human)`. The place in the list is the seat.
/// Only the first four seats can have humans, as in the original.
type Entrant = (u32, u32, i32, i32, bool);

/// A fixed match. The same scenario runs under every edition's rules.
pub struct Scenario {
    pub name: &'static str,
    pub frames: u32,
    /// Frames between two recorded checkpoints.
    pub interval: u32,
    mode: GameMode,
    difficulty: i32,
    /// `Some` starts this stage of `stage.dat`. Stage 50 is survival mode.
    stage: Option<u32>,
    entrants: &'static [Entrant],
    /// Function keys pressed at fixed frames.
    keys: &'static [(u32, VirtualKey)],
    /// Uses the two-phase input cadence of lockstep matches and recordings.
    lockstep: bool,
    prepare: fn(&mut Match<'_>),
}

fn no_preparation(_: &mut Match<'_>) {}

const DEFAULTS: Scenario = Scenario {
    name: "",
    frames: 600,
    interval: 60,
    mode: GameMode::Vs,
    difficulty: 1,
    stage: None,
    entrants: &[],
    keys: &[],
    lockstep: false,
    prepare: no_preparation,
};

/// Scenarios that run on the synthetic assets.
pub const SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "duel",
        difficulty: 0,
        entrants: &[(11, 1, 500, 380, true), (1, 2, 900, 390, false)],
        ..DEFAULTS
    },
    // Two teams of four with weapons raining down, plus every battle function key.
    Scenario {
        name: "brawl",
        frames: 900,
        entrants: &[
            (6, 1, 700, 360, true),
            (2, 1, 780, 400, true),
            (4, 1, 860, 430, false),
            (50, 1, 640, 380, false),
            (5, 2, 1000, 360, false),
            (10, 2, 1080, 400, false),
            (37, 2, 1160, 430, false),
            (51, 2, 1240, 380, false),
        ],
        keys: &[
            (21, VirtualKey::F8),
            (81, VirtualKey::F6),
            (141, VirtualKey::F8),
            (201, VirtualKey::F1),
            (211, VirtualKey::F2),
            (221, VirtualKey::F1),
            (301, VirtualKey::F5),
            (401, VirtualKey::F7),
            (501, VirtualKey::F8),
            (701, VirtualKey::F9),
            (801, VirtualKey::F3),
            (821, VirtualKey::F6),
        ],
        ..DEFAULTS
    },
    // Rivals running into each other, which triggers the two-fighter fusion.
    Scenario {
        name: "fusion",
        frames: 420,
        interval: 42,
        entrants: &[
            (7, 1, 500, 400, true),
            (8, 1, 900, 400, true),
            (3, 1, 1300, 440, true),
            (8, 1, 1700, 440, true),
            (38, 2, 1000, 360, false),
        ],
        prepare: |game| {
            game.world.cheat_lf2net = true;
            for (seat, to_the_right) in [true, false, true, false].into_iter().enumerate() {
                game.pads[seat] = Some(Pad::charging(seat as u64, to_the_right, 60));
            }
        },
        ..DEFAULTS
    },
    Scenario {
        name: "lockstep",
        entrants: &[
            (9, 1, 700, 380, true),
            (33, 1, 800, 420, true),
            (36, 2, 1000, 380, true),
            (39, 3, 1100, 420, true),
        ],
        lockstep: true,
        ..DEFAULTS
    },
    // Short matches: the winner is reported and the bracket advances.
    Scenario {
        name: "tournament",
        mode: GameMode::OneOnOne,
        entrants: &[(8, 1, 500, 390, true), (5, 2, 700, 390, false)],
        prepare: |game| {
            for slot in [starting_slot(0, true), starting_slot(1, false)] {
                game.world.pool.slots[slot].hp = 60;
            }
            let WorldState {
                tournament_mgr,
                tournament_active_match,
                rng,
                ..
            } = &mut game.world;
            tournament_mgr.init(TournamentMatchType::Match1On1, 8);
            tournament_mgr.set_contestant(0, 8, TournamentController::Human, false, "");
            tournament_mgr.autofill_from_asset_db(game.db, rng);
            *tournament_active_match = Some(TournamentMatch {
                team1_slots: vec![0],
                team2_slots: vec![1],
                is_cpu_vs_cpu: false,
                ..TournamentMatch::default()
            });
        },
        ..DEFAULTS
    },
    Scenario {
        name: "stage",
        frames: 1200,
        interval: 100,
        mode: GameMode::Stage,
        difficulty: -1,
        stage: Some(0),
        entrants: &[
            (11, 1, 200, 370, true),
            (9, 1, 260, 420, true),
            (2, 1, 320, 400, false),
        ],
        ..DEFAULTS
    },
    Scenario {
        name: "survival",
        frames: 1200,
        interval: 100,
        mode: GameMode::Stage,
        difficulty: 2,
        stage: Some(50),
        entrants: &[(1, 1, 300, 370, true), (51, 1, 400, 420, false)],
        ..DEFAULTS
    },
    // Battle mode, where both armies refill from their reserves.
    Scenario {
        name: "battle",
        mode: GameMode::Battle,
        entrants: &[(1, 1, 400, 380, true), (10, 2, 1900, 400, false)],
        prepare: |game| {
            let hud = &mut game.world.battle_hud_ctx;
            hud.slot_count = 11;
            hud.unit_ids = [30, 31, 32, 33, 34, 35, 36, 37, 39, 122, 123];
            hud.battle_over = 0;
            for team in [0, 11] {
                for unit in [0, 1, 4, 7, 9] {
                    hud.reserve_counts[team + unit] = 3;
                    hud.active_caps[team + unit] = 1;
                }
            }
        },
        ..DEFAULTS
    },
];

/// A running scenario.
#[derive(Clone)]
pub struct Match<'a> {
    pub world: WorldState,
    db: &'a AssetDb,
    scenario: &'a Scenario,
    pads: [Option<Pad>; 8],
    frame: u32,
    trace: Hasher,
}

impl<'a> Match<'a> {
    pub fn new(scenario: &'a Scenario, db: &'a AssetDb) -> Self {
        let mut game = Self {
            world: WorldState::new(db.edition),
            db,
            scenario,
            pads: Default::default(),
            frame: 0,
            trace: Hasher::default(),
        };
        for (seat, &(.., human)) in scenario.entrants.iter().enumerate() {
            let seed = hash_bytes(scenario.name.as_bytes()) ^ seat as u64;
            game.pads[seat] = human.then(|| Pad::new(seed));
        }
        game.enter_arena();
        game
    }

    /// Number of frames simulated so far.
    pub fn frame(&self) -> u32 {
        self.frame
    }

    fn enter_arena(&mut self) {
        let (scenario, db) = (self.scenario, self.db);
        self.world.reset_match();
        self.world.mode = scenario.mode;
        self.world.difficulty = scenario.difficulty;
        self.world.set_background(&db.backgrounds[0], 0);
        for (seat, &(id, team, x, z, human)) in scenario.entrants.iter().enumerate() {
            assert!(
                self.world.spawn_fighter(db, seat, id, team, x, z, human),
                "{}: character {id} is not in this edition",
                scenario.name
            );
        }
        if let Some(stage) = scenario.stage {
            self.world.start_stage(db, stage);
        }
        (scenario.prepare)(self);
    }

    /// Inputs for the coming frame. Depends on the scenario and the frame number only.
    pub fn next_input(&mut self) -> FrameInput {
        FrameInput {
            slot_inputs: std::array::from_fn(|seat| {
                self.pads[seat]
                    .as_mut()
                    .map(|pad| InputState::from_packed_byte(pad.next_buttons()))
            }),
            fkeys: self
                .scenario
                .keys
                .iter()
                // Function keys only register in input phase 0, so hold them for two frames.
                .filter(|&&(at, _)| self.frame.checked_sub(at).is_some_and(|held| held < 2))
                .map(|&(_, key)| key as u8)
                .collect(),
            net_active: self.scenario.lockstep,
            curtain_action_pressed: self.frame.is_multiple_of(50),
            ..FrameInput::default()
        }
    }

    pub fn step(&mut self) {
        let input = self.next_input();
        self.step_with(&input);
    }

    /// Advances one frame. A finished match starts over on top of whatever the last one left in
    /// the object pool, as it does in the game.
    pub fn step_with(&mut self, input: &FrameInput) {
        let recorded = self.world.step_frame(self.db, input);
        self.frame += 1;
        recorded.digest(&mut self.trace);
        self.world.audio_events.digest(&mut self.trace);
        self.world.world_events.digest(&mut self.trace);
        self.trace.word(self.world.state_hash64());
        let finished = self.world.world_events.iter().any(|event| {
            matches!(
                event,
                WorldEvent::ReturnToMenu | WorldEvent::TournamentMatchFinished { .. }
            )
        });
        if finished {
            self.enter_arena();
        }
    }

    /// Hash over the sounds, events, recorded input and `state_hash64` of every frame so far.
    pub fn trace(&self) -> u64 {
        self.trace.finish()
    }

    pub fn checkpoint(&self) -> Vec<(&'static str, u64)> {
        let WorldDigest {
            world,
            live,
            residue,
        } = WorldDigest::of(&self.world);
        vec![
            // The buffers of sounds and events are cleared each frame, so the other columns alone
            // would miss them.
            ("trace", self.trace()),
            ("hash64", self.world.state_hash64()),
            ("world", world),
            ("live", live),
            ("residue", residue),
        ]
    }
}

/// Plays a scenario to the end and records its checkpoints.
pub fn record(scenario: &Scenario, db: &AssetDb) -> Vec<Record> {
    let mut game = Match::new(scenario, db);
    let mut records = Vec::new();
    while game.frame() < scenario.frames {
        game.step();
        if game.frame().is_multiple_of(scenario.interval) {
            records.push(Record {
                scene: format!("{}/{}", db.edition.as_str(), scenario.name),
                frame: game.frame(),
                values: game.checkpoint(),
            });
        }
    }
    records
}
