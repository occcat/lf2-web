//! Which poses fighters get into in a match and what each of them leads to.
//!
//! The move sweep puts fighters into a pose by hand. This tells it which of those poses exist.

use crate::check::Site;
use crate::explore::FrameKey;
use lf2_core::{MAX_OBJECTS, TYPE_CHARACTER};
use lf2_data::AssetDb;
use lf2_gameplay::{Object, WorldState};
use std::collections::btree_map::{BTreeMap, Entry};

/// Seats keep their fighter for the whole match. Another file there means a transformation, while
/// any other slot may have been given to a new object, unless its last frame says otherwise.
const SEATS: usize = 8;

/// The numbers `cpoint` uses in the data files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hold {
    None = 0,
    Holding = 1,
    Held = 2,
}

/// A frame of a fighter with what cannot be told from its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stance {
    pub file: u32,
    pub frame: u32,
    pub hold: Hold,
    pub airborne: bool,
}

/// Where something was seen for the first time.
pub type Firsts<K> = BTreeMap<K, Site>;

#[derive(Default)]
pub struct Trail {
    last: Vec<Option<Stance>>,
    pub stances: Firsts<Stance>,
    /// From a stance to the frame of the next tick.
    pub steps: Firsts<(Stance, FrameKey)>,
}

pub fn hold_of(world: &WorldState, slot: usize) -> Hold {
    let object = |slot: i32| -> Option<&Object> {
        let slot = usize::try_from(slot).ok().filter(|&s| s < MAX_OBJECTS)?;
        world.pool.exists[slot].then(|| &world.pool.slots[slot])
    };
    let me = &world.pool.slots[slot];
    if object(me.cpoint_catcher).is_some_and(|victim| victim.cpoint_caught == slot as i32) {
        Hold::Holding
    } else if object(me.cpoint_caught).is_some_and(|it| it.cpoint_catcher == slot as i32) {
        Hold::Held
    } else {
        Hold::None
    }
}

fn stance(world: &WorldState, db: &AssetDb, slot: usize) -> Option<Stance> {
    let object = &world.pool.slots[slot];
    let file = db
        .file(object.file_idx)
        .filter(|_| world.pool.exists[slot])?;
    (file.obj_type == TYPE_CHARACTER).then(|| Stance {
        file: file.id,
        frame: object.frame_id1,
        hold: hold_of(world, slot),
        airborne: object.y < 0,
    })
}

/// Whether the frame of `before` turns whoever is in it into `file`.
fn turns_into(db: &AssetDb, before: &Stance, file: u32) -> bool {
    let frames = db.file_by_id(before.file).map(|(_, it)| &it.frames);
    let frame = frames.and_then(|it| it.get(before.frame as usize));
    frame.is_some_and(|it| [4000, 8000].map(|base| base + file).contains(&it.state))
}

impl Trail {
    /// Goes on from `world`, which was looked at before.
    pub fn resume(&mut self, world: &WorldState, db: &AssetDb) {
        self.last = (0..MAX_OBJECTS)
            .map(|slot| stance(world, db, slot))
            .collect();
    }

    pub fn look(&mut self, world: &WorldState, db: &AssetDb, site: &dyn Fn(usize) -> Site) {
        self.last.resize(MAX_OBJECTS, None);
        for slot in 0..MAX_OBJECTS {
            let now = stance(world, db, slot);
            let before = std::mem::replace(&mut self.last[slot], now);
            let Some(now) = now.filter(|now| before != Some(*now)) else {
                continue;
            };
            let known = self.stances.get(&now);
            if known.is_none_or(|known| rank(slot) < rank(known.slot)) {
                self.stances.insert(now, site(slot));
            }
            let same = |before: &Stance| {
                before.file == now.file || slot < SEATS || turns_into(db, before, now.file)
            };
            if let Some(before) = before.filter(same) {
                let step = (before, (now.file, now.frame));
                self.steps.entry(step).or_insert_with(|| site(slot));
            }
        }
    }
}

/// Fighters under control come first, since there keys can be tried.
fn rank(slot: usize) -> usize {
    slot.min(2)
}

/// Keeps the better site of what both have seen, or the earlier one.
pub fn merge<K: Ord>(all: &mut Firsts<K>, more: Firsts<K>) {
    for (key, site) in more {
        match all.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(site);
            }
            Entry::Occupied(mut entry) if rank(site.slot) < rank(entry.get().slot) => {
                entry.insert(site);
            }
            Entry::Occupied(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::Edition;
    use lf2_testkit::synthetic::build_synthetic_db;

    fn site(tick: u32) -> impl Fn(usize) -> Site {
        move |slot| Site {
            scene: String::new(),
            script: String::new(),
            tick,
            slot,
            command: String::new(),
        }
    }

    fn put(world: &mut WorldState, db: &AssetDb, slot: u16, file: u32, frame: u32) {
        let fighter = &mut world.pool.slots[usize::from(slot)];
        fighter.reset();
        fighter.file_idx = db.file_by_id(file).unwrap().0;
        fighter.frame_id1 = frame;
        world.pool.exists[usize::from(slot)] = true;
    }

    #[test]
    fn a_seat_that_changes_its_file_transforms_and_a_reused_slot_does_not() {
        let db = build_synthetic_db(Edition::Vanilla);
        let mut world = WorldState::new(Edition::Vanilla);
        let mut trail = Trail::default();
        for (tick, (file, frame)) in [(7, 0), (7, 60), (51, 0), (7, 60)].into_iter().enumerate() {
            put(&mut world, &db, 0, file, frame);
            put(&mut world, &db, 20, file, frame);
            trail.look(&world, &db, &site(tick as u32));
        }
        let steps = trail.steps.iter();
        let steps = steps.map(|((from, to), site)| ((from.file, from.frame), *to, site.slot));
        let expected = [
            ((7, 0), (7, 60), 0),
            ((7, 60), (51, 0), 0),
            ((51, 0), (7, 60), 0),
        ];
        assert_eq!(steps.collect::<Vec<_>>(), expected);
        let ticks: Vec<_> = trail.stances.values().map(|site| site.tick).collect();
        assert_eq!(ticks, [0, 1, 2], "the first site stays");
    }

    #[test]
    fn a_frame_that_turns_its_fighter_into_another_counts_in_any_slot() {
        let mut db = build_synthetic_db(Edition::Vanilla);
        let (turning, _) = db.file_by_id(7).unwrap();
        let frame = db.files[usize::from(turning.0)].frames.get_mut(60).unwrap();
        frame.state = 8051;
        for (file, expected) in [(51, 1), (8, 0)] {
            let mut world = WorldState::new(Edition::Vanilla);
            let mut trail = Trail::default();
            put(&mut world, &db, 20, 7, 60);
            trail.look(&world, &db, &site(0));
            put(&mut world, &db, 20, file, 0);
            trail.look(&world, &db, &site(1));
            assert_eq!(trail.steps.len(), expected, "into {file}");
        }
    }

    #[test]
    fn after_going_back_the_next_step_starts_from_there() {
        let db = build_synthetic_db(Edition::Vanilla);
        let mut world = WorldState::new(Edition::Vanilla);
        let mut trail = Trail::default();
        put(&mut world, &db, 0, 7, 60);
        trail.look(&world, &db, &site(0));
        put(&mut world, &db, 0, 7, 0);
        trail.resume(&world, &db);
        put(&mut world, &db, 0, 7, 110);
        trail.look(&world, &db, &site(1));
        let steps: Vec<_> = trail
            .steps
            .keys()
            .map(|(at, to)| (at.frame, to.1))
            .collect();
        assert_eq!(steps, [(0, 110)]);
    }

    #[test]
    fn a_hold_needs_both_sides() {
        let db = build_synthetic_db(Edition::Vanilla);
        let mut world = WorldState::new(Edition::Vanilla);
        put(&mut world, &db, 0, 7, 120);
        put(&mut world, &db, 1, 8, 130);
        world.pool.slots[0].cpoint_catcher = 1;
        assert_eq!(hold_of(&world, 0), Hold::None);
        world.pool.slots[1].cpoint_caught = 0;
        assert_eq!(hold_of(&world, 0), Hold::Holding);
        assert_eq!(hold_of(&world, 1), Hold::Held);
        world.pool.exists[0] = false;
        assert_eq!(hold_of(&world, 1), Hold::None);
    }

    #[test]
    fn a_fighter_under_control_is_the_better_witness() {
        let mut all = Firsts::from([(1, site(5)(6)), (2, site(5)(0))]);
        merge(&mut all, Firsts::from([(1, site(9)(0)), (2, site(1)(6))]));
        assert_eq!((all[&1].tick, all[&1].slot), (9, 0));
        assert_eq!((all[&2].tick, all[&2].slot), (5, 0));
    }
}
