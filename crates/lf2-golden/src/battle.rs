//! Simulation scenarios: who fights where, with which scripted inputs.

use crate::assets::guest_id;
use crate::digest::{hash_bytes, Digest, Hasher, Sink, WorldDigest};
use crate::pad::Pad;
use crate::record::Record;
use lf2_core::{GameMode, VirtualKey};
use lf2_data::AssetDb;
use lf2_gameplay::{
    starting_slot, FrameInput, InputState, TournamentController, TournamentMatchType, WorldEvent,
    WorldState,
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

/// The first four seats run into each other in pairs, and fusions need no low health.
fn charge_at_each_other(game: &mut Match<'_>) {
    game.world.cheat_lf2net = true;
    for (seat, to_the_right) in [true, false, true, false].into_iter().enumerate() {
        game.pads[seat] = Some(Pad::charging(seat as u64, to_the_right, 60));
    }
}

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
        prepare: charge_at_each_other,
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
            tournament_mgr.init(TournamentMatchType::OneOnOne, 8);
            tournament_mgr.contestants[0].controller = TournamentController::Human;
            tournament_mgr.contestants[0].set_character(8, "");
            tournament_mgr.autofill_randoms(&game.db.tournament_candidates(), rng);
            *tournament_active_match = tournament_mgr.find_next_match();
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

/// Versus matches in which nothing depends on the edition being played, except for what falls from the
/// sky. They go the same way in every edition if all fighters are guests from the same one.
pub const AWAY_GAMES: &[Scenario] = &[
    Scenario {
        name: "away_brawl",
        entrants: &[
            (6, 1, 700, 360, true),
            (2, 1, 780, 400, true),
            (5, 2, 1000, 360, true),
            (8, 2, 1080, 400, true),
            (3, 1, 640, 380, false),
            (34, 1, 860, 430, false),
            (37, 2, 1160, 430, false),
            (51, 2, 1240, 380, false),
        ],
        // Breaks the swords that some of them have brought.
        keys: &[
            (151, VirtualKey::F9),
            (301, VirtualKey::F9),
            (451, VirtualKey::F9),
        ],
        ..DEFAULTS
    },
    Scenario {
        name: "away_shapes",
        entrants: &[
            (50, 1, 700, 360, true),
            (55, 1, 780, 400, true),
            (36, 2, 1000, 360, true),
            (38, 2, 1080, 400, true),
            (56, 1, 640, 380, false),
            (52, 1, 860, 430, false),
            (39, 2, 1160, 430, false),
            (7, 2, 1240, 380, false),
        ],
        ..DEFAULTS
    },
    Scenario {
        name: "away_fusion",
        frames: 420,
        entrants: &[
            (7, 1, 500, 400, true),
            (8, 1, 900, 400, true),
            (3, 1, 1300, 440, true),
            (8, 1, 1700, 440, true),
            (38, 2, 1000, 360, false),
        ],
        prepare: charge_at_each_other,
        ..DEFAULTS
    },
];

/// Another one for the real data, in which these numbers belong to a fighter in every edition.
pub const AWAY_CLASSIC: Scenario = Scenario {
    name: "away_classic",
    frames: 1200,
    entrants: &[
        (11, 1, 700, 360, true),
        (2, 1, 780, 400, true),
        (6, 2, 1000, 360, true),
        (4, 2, 1080, 400, true),
        (1, 1, 640, 380, false),
        (8, 1, 860, 430, false),
        (9, 2, 1160, 430, false),
        (10, 2, 1240, 380, false),
    ],
    ..DEFAULTS
};

/// The edition being played against its first guest, for the real data as well.
pub const CROSSOVER_CLASSIC: Scenario = Scenario {
    name: "crossover_classic",
    frames: 1800,
    entrants: &[
        (11, 1, 700, 360, true),
        (guest_id(0, 2), 1, 780, 400, true),
        (6, 2, 1000, 360, true),
        (guest_id(0, 11), 2, 1080, 400, true),
        (guest_id(0, 1), 1, 640, 380, false),
        (8, 1, 860, 430, false),
        (guest_id(0, 9), 2, 1160, 430, false),
        (10, 2, 1240, 380, false),
    ],
    ..DEFAULTS
};

/// Matches of an edition against guests from the four others, in the order of `Edition::ALL`.
pub const CROSSOVERS: &[Scenario] = &[
    Scenario {
        name: "crossover_brawl",
        frames: 900,
        entrants: &[
            (6, 1, 700, 360, true),
            (guest_id(3, 2), 1, 780, 400, true),
            (guest_id(0, 5), 2, 1000, 360, true),
            (guest_id(3, 6), 2, 1080, 400, true),
            (guest_id(2, 8), 1, 640, 380, false),
            (guest_id(1, 56), 1, 860, 430, false),
            (guest_id(3, 34), 2, 1160, 430, false),
            (50, 2, 1240, 380, false),
        ],
        keys: &[
            (21, VirtualKey::F8),
            (201, VirtualKey::F8),
            (401, VirtualKey::F7),
            (601, VirtualKey::F9),
        ],
        ..DEFAULTS
    },
    // The first pair comes from the same edition, the second one does not.
    Scenario {
        name: "crossover_fusion",
        frames: 420,
        entrants: &[
            (guest_id(0, 7), 1, 500, 400, true),
            (guest_id(0, 8), 1, 900, 400, true),
            (guest_id(1, 3), 1, 1300, 440, true),
            (guest_id(2, 8), 1, 1700, 440, true),
            (guest_id(3, 1), 2, 1000, 360, false),
        ],
        prepare: charge_at_each_other,
        ..DEFAULTS
    },
    Scenario {
        name: "crossover_stage",
        frames: 1200,
        mode: GameMode::Stage,
        stage: Some(0),
        entrants: &[
            (guest_id(3, 11), 1, 200, 370, true),
            (guest_id(1, 5), 1, 260, 420, true),
            (guest_id(0, 2), 1, 320, 400, false),
        ],
        ..DEFAULTS
    },
    Scenario {
        name: "crossover_survival",
        frames: 1200,
        mode: GameMode::Stage,
        difficulty: 2,
        stage: Some(50),
        entrants: &[
            (guest_id(3, 2), 1, 300, 370, true),
            (guest_id(2, 6), 1, 360, 400, true),
            (guest_id(1, 38), 1, 400, 420, false),
        ],
        ..DEFAULTS
    },
];

/// A running scenario.
#[derive(Clone)]
pub struct Match<'a> {
    pub world: WorldState,
    db: &'a AssetDb,
    scenario: &'a Scenario,
    /// All fighters are guests from this edition.
    guest: Option<u8>,
    pads: [Option<Pad>; 8],
    frame: u32,
    trace: Hasher,
}

impl<'a> Match<'a> {
    pub fn new(scenario: &'a Scenario, db: &'a AssetDb) -> Self {
        Self::between(scenario, db, None)
    }

    /// The same match, but its fighters are guests from an edition in [`AssetDb::guests`].
    pub fn between_guests(scenario: &'a Scenario, db: &'a AssetDb, guest: u8) -> Self {
        Self::between(scenario, db, Some(guest))
    }

    fn between(scenario: &'a Scenario, db: &'a AssetDb, guest: Option<u8>) -> Self {
        let mut game = Self {
            world: WorldState::new(db.edition),
            db,
            scenario,
            guest,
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
            let id = self.guest.map_or(id, |guest| guest_id(guest, id));
            assert!(
                self.world.spawn_fighter(db, seat, id, team, x, z, human),
                "{}: character {id} is not in this edition",
                scenario.name
            );
        }
        if let Some(stage) = scenario.stage {
            self.world.start_stage(stage);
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
                WorldEvent::ReturnToMenu | WorldEvent::TournamentMatchFinished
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
