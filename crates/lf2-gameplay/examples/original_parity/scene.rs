//! Scenes shared with the original's driver, and the state both sides record after every tick.

use lf2_core::{Edition, GameMode, MAX_OBJECTS};
use lf2_data::{AssetDb, BackgroundDef};
use lf2_gameplay::{FrameInput, WorldState};
use std::io::Read;

/// An empty arena wide enough that no move of the matrix reaches its edge by itself.
pub const ARENA: (i32, i32, i32) = (2400, 300, 500);
const RECORD: usize = 96;

#[derive(Debug, Default)]
pub struct Scene {
    pub name: String,
    pub ticks: usize,
    /// Slot, object id, x, y, z, frame, facing, team.
    spawns: Vec<[i32; 8]>,
    pokes: Vec<(usize, String, i32)>,
    /// Tick, slot, key mask (up, down, left, right, attack, jump, defend from bit 0).
    keys: Vec<[i32; 3]>,
}

pub fn numbers<const N: usize>(list: &str) -> Vec<[i32; N]> {
    list.split(';')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let values: Vec<i32> = entry.split(',').map(|v| v.parse().unwrap()).collect();
            values.try_into().unwrap()
        })
        .collect()
}

impl Scene {
    pub fn parse_all(text: &str) -> Vec<Self> {
        text.lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                let columns: Vec<&str> = line.split('\t').collect();
                let &[name, ticks, spawns, pokes, keys] = columns.as_slice() else {
                    panic!("malformed scene: {line}");
                };
                let pokes = pokes.split(';').filter(|p| !p.is_empty()).map(|poke| {
                    let mut part = poke.split(',');
                    let mut next = || part.next().unwrap();
                    (
                        next().parse().unwrap(),
                        next().to_owned(),
                        next().parse().unwrap(),
                    )
                });
                Self {
                    name: name.to_owned(),
                    ticks: ticks.parse().unwrap(),
                    spawns: numbers(spawns),
                    pokes: pokes.collect(),
                    keys: numbers(keys),
                }
            })
            .collect()
    }

    /// The object and frame each spawn starts on.
    pub fn starts(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        self.spawns.iter().map(|s| (s[1] as u32, s[5] as usize))
    }

    /// Plays the scene in the port and hands each tick to `each`.
    pub fn play(&self, db: &AssetDb, edition: Edition, mut each: impl FnMut(Tick)) {
        let mut world = WorldState::new(edition);
        world.mode = GameMode::Vs;
        let (width, zboundary_min, zboundary_max) = ARENA;
        let arena = BackgroundDef {
            width,
            zboundary_min,
            zboundary_max,
            ..db.backgrounds[0].clone()
        };
        world.set_background(&arena, 0);
        for &[slot, id, x, y, z, frame, facing, team] in &self.spawns {
            let slot = slot as usize;
            assert!(
                world.spawn_fighter(db, slot, id as u32, team as u32, x, z, true),
                "{}",
                self.name
            );
            let object = &mut world.pool.slots[slot];
            (object.y, object.y_position) = (y, f64::from(y));
            (object.frame_id1, object.facing) = (frame as u32, facing as u8);
            // Placed at rest, as run.cjs does, whatever a newborn object starts with.
            (object.x_velocity, object.y_velocity, object.z_velocity) = (0.0, 0.0, 0.0);
            (object.pic_x_gain, object.y_accl, object.z_accl) = (0.0, 0.0, 0.0);
        }
        for (slot, field, value) in &self.pokes {
            if field == "seed" {
                world.rng.reseed(*value as u32);
                continue;
            }
            let object = &mut world.pool.slots[*slot];
            *match field.as_str() {
                "catching" => &mut object.cpoint_catcher,
                "caught_by" => &mut object.cpoint_caught,
                "hold" => &mut object.cpoint_hold_timer,
                "hp" => &mut object.hp,
                "mp" => &mut object.mp,
                _ => panic!("unknown field {field}"),
            } = *value;
        }
        let mut input = FrameInput::default();
        for tick in 1..=self.ticks {
            for &[at, slot, mask] in &self.keys {
                if at as usize == tick {
                    let keys =
                        input.slot_inputs[slot as usize].get_or_insert_with(Default::default);
                    let held = |bit: i32| mask >> bit & 1 == 1;
                    (keys.up, keys.down, keys.left, keys.right) =
                        (held(0), held(1), held(2), held(3));
                    (keys.attack, keys.jump, keys.defend) = (held(4), held(5), held(6));
                }
            }
            world.step_frame(db, &input);
            each(Tick::of(&world, db));
        }
    }
}

/// One object after a tick. The order of `numbers` follows [`Entry::NAMES`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub slot: u16,
    pub id: u16,
    pub frame: i32,
    /// Position, then velocity.
    pub motion: [f64; 6],
    pub numbers: [i32; 11],
}

impl Entry {
    pub const MOTION: [&'static str; 6] = ["x", "y", "z", "vx", "vy", "vz"];
    pub const NAMES: [&'static str; 11] = [
        "hp",
        "dark_hp",
        "mp",
        "weapon_hp",
        "stop",
        "wait",
        "fall",
        "bdefend",
        "blink",
        "facing",
        "team",
    ];

    pub fn hp(&self) -> i32 {
        self.numbers[0]
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tick {
    /// Position in the 3000-byte random table, which moves by one with every draw.
    pub draws: u16,
    pub objects: Vec<Entry>,
}

impl Tick {
    pub fn of(world: &WorldState, db: &AssetDb) -> Self {
        let objects = (0..MAX_OBJECTS).filter(|&i| world.pool.exists[i]).map(|i| {
            let o = &world.pool.slots[i];
            Entry {
                slot: i as u16,
                id: db.file(o.file_idx).unwrap().id as u16,
                frame: o.frame_id1 as i32,
                motion: [
                    o.x_position,
                    o.y_position,
                    o.z_position,
                    o.x_velocity,
                    o.y_velocity,
                    o.z_velocity,
                ],
                numbers: [
                    o.hp,
                    o.dark_hp,
                    o.mp,
                    o.weapon_hp,
                    o.shaking,
                    o.wait_counter,
                    o.fall,
                    o.bdefend,
                    o.blink_time,
                    i32::from(o.facing),
                    i32::from(o.team as u8),
                ],
            }
        });
        Self {
            draws: world.rng.index_j() as u16,
            objects: objects.collect(),
        }
    }

    /// Takes the next tick off a trace written by `tools/original_parity/run.cjs`.
    pub fn read(trace: &mut impl Read) -> Self {
        let mut take = |n: usize| {
            let mut bytes = vec![0; n];
            trace
                .read_exact(&mut bytes)
                .expect("the trace ends too early");
            bytes
        };
        let short = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
        let head = take(4);
        let records = take(usize::from(short(&head)) * RECORD);
        let objects = records.chunks_exact(RECORD).map(|r| {
            let int = |at: usize| i32::from_le_bytes(r[at..at + 4].try_into().unwrap());
            let mut numbers = [0; 11];
            for (k, number) in numbers[..9].iter_mut().enumerate() {
                *number = int(56 + 4 * k);
            }
            (numbers[9], numbers[10]) = (i32::from(r[92]), i32::from(r[93]));
            Entry {
                slot: short(r),
                id: short(&r[2..]),
                frame: int(4),
                motion: std::array::from_fn(|k| {
                    f64::from_le_bytes(r[8 + 8 * k..16 + 8 * k].try_into().unwrap())
                }),
                numbers,
            }
        });
        Self {
            draws: short(&head[2..]),
            objects: objects.collect(),
        }
    }
}

/// Takes the next numbers off a recording.
pub fn integers<const N: usize>(trace: &mut impl Read) -> [i32; N] {
    std::array::from_fn(|_| {
        let mut bytes = [0; 4];
        trace
            .read_exact(&mut bytes)
            .expect("the recording ends too early");
        i32::from_le_bytes(bytes)
    })
}
