//! The random line-up of a demo match (`0x00429730`).
//!
//! The draws come from the generator of the engine and in the order of the original, so that a
//! generator in the same state always gives the same match.

use crate::scenes::{standard_heroes, CharSlotUi};
use lf2_core::Lf2Prng;
use lf2_data::{AssetDb, BackgroundDef, RosterEntry};
use lf2_gameplay::starting_slot;

const SEATS: usize = 8;

/// Mana that the fighters of a demo start with.
pub const DEMO_MP: i32 = 200;

/// Two to eight computers, where they stand, and the arena and music they get.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemoMatch {
    /// Number of the track, from 1 to 8.
    pub music: i32,
    pub bg_id: i32,
    pub slots: [CharSlotUi; SEATS],
    /// `x` and `z` by seat.
    pub positions: [(i32, i32); SEATS],
}

impl DemoMatch {
    /// `last_fighters` are the roster indices that the seats had in the previous match, or 0.
    pub fn draw(rng: &mut Lf2Prng, db: &AssetDb, last_fighters: [usize; SEATS]) -> Self {
        let music = rng.next(2, 8) + 1;
        let arena = draw_arena(rng, db);
        let fighters = draw_fighters(rng, &db.roster, last_fighters);
        // The original also places the fighters who then do not take part.
        let positions = fighters.map(|_| {
            let x = rng.next(0xe2, arena.width / 2) + arena.width / 4;
            let depth = arena.zboundary_max - arena.zboundary_min;
            (x, rng.next(0xe3, depth) + arena.zboundary_min)
        });
        let teams = draw_teams(rng);
        let slots = std::array::from_fn(|seat| CharSlotUi {
            joined: teams[seat].is_some(),
            is_ready: teams[seat].is_some(),
            roster_idx: fighters[seat],
            team: teams[seat].unwrap_or_default(),
            ..CharSlotUi::default()
        });
        Self {
            music,
            bg_id: arena.id,
            slots,
            positions,
        }
    }
}

/// Any arena but the last three, which are templates for people who make their own, or the built-in
/// one.
fn draw_arena<'a>(rng: &mut Lf2Prng, db: &'a AssetDb) -> &'a BackgroundDef {
    let count = db.backgrounds.len() as i32;
    let pick = rng.next(0xe0, count - 2);
    let listed = db.backgrounds.get(pick as usize);
    listed
        .filter(|_| pick != count - 3)
        .unwrap_or(&db.default_arena)
}

/// Eight different fighters. Whoever was in the previous match rests, until their seat is drawn
/// again.
fn draw_fighters(
    rng: &mut Lf2Prng,
    roster: &[RosterEntry],
    mut seats: [usize; SEATS],
) -> [usize; SEATS] {
    let heroes = standard_heroes(roster);
    for seat in 0..SEATS {
        let without = |taken: &[usize]| -> Vec<usize> {
            let free = heroes.iter().filter(|hero| !taken.contains(hero));
            free.copied().collect()
        };
        let mut free = without(&seats);
        // The original needs more than eight heroes. With fewer, nobody rests, then some come twice.
        if free.is_empty() {
            free = without(&seats[..seat]);
        }
        if free.is_empty() {
            free.clone_from(&heroes);
        }
        let pick = rng.next(0xe1, free.len() as i32) as usize;
        seats[seat] = free.get(pick).copied().unwrap_or_default();
    }
    seats
}

/// The team of each seat, or `None` if it does not take part.
fn draw_teams(rng: &mut Lf2Prng) -> [Option<i32>; SEATS] {
    /// Fights alone.
    const ALONE: i32 = 0;
    let teams = match rng.next(0xe4, 30) {
        // All eight. The first is alone, the others are too or join one of four teams.
        0..=6 => {
            std::array::from_fn(|seat| Some(if seat == 0 { ALONE } else { rng.next(0xe5, 5) }))
        }
        // Four against four, or without the last of each side, or with these two as a third team.
        7..=17 => {
            let mut teams = [1, 1, 1, 1, 2, 2, 2, 2].map(Some);
            let smaller = rng.next(0xe6, 3) == 0;
            let third_team = rng.next(0xe7, 6) == 0;
            for seat in [3, 7] {
                if smaller {
                    teams[seat] = None;
                } else if third_team {
                    teams[seat] = Some(3);
                }
            }
            teams
        }
        // Two to four pairs.
        18..=24 => {
            let count = rng.next(0xe8, 3) as usize * 2 + 4;
            std::array::from_fn(|seat| (seat < count).then_some(seat as i32 / 2 + 1))
        }
        // Two to four fighters, each alone.
        _ => {
            let count = rng.next(0xe9, 3) as usize + 2;
            std::array::from_fn(|seat| (seat < count).then_some(ALONE))
        }
    };
    // Who fights alone is in the team with the number of their object slot.
    let mut seat = 0;
    teams.map(|team| {
        let own = starting_slot(seat, false) as i32;
        seat += 1;
        team.map(|team| if team == ALONE { own } else { team })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::Edition;
    use std::collections::BTreeSet;

    /// `heroes` fighters between a "Random" entry and one that is not a hero, and `arenas` arenas.
    fn db(heroes: u32, arenas: i32) -> AssetDb {
        let mut db = AssetDb::empty(Edition::Vanilla);
        let ids = [0].into_iter().chain(1..=heroes).chain([30]);
        db.roster = ids
            .map(|id| RosterEntry {
                id,
                ..db.roster[0].clone()
            })
            .collect();
        db.backgrounds = (0..arenas)
            .map(|i| BackgroundDef {
                id: 100 + i,
                width: 1000 + i * 100,
                zboundary_min: 300,
                zboundary_max: 400,
                ..db.default_arena.clone()
            })
            .collect();
        db
    }

    fn draw_many(db: &AssetDb) -> Vec<DemoMatch> {
        let mut rng = Lf2Prng::new();
        let mut last = [0; SEATS];
        (0..3000)
            .map(|_| {
                let demo = DemoMatch::draw(&mut rng, db, last);
                last = demo.slots.map(|slot| slot.roster_idx);
                demo
            })
            .collect()
    }

    #[test]
    fn teams_are_those_of_the_original() {
        let mut formats = BTreeSet::new();
        for demo in draw_many(&db(10, 12)) {
            assert!(demo.slots.iter().all(|slot| !slot.is_human));
            let teams: Vec<i32> = demo
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.joined)
                .map(|(seat, slot)| {
                    let alone = slot.team == seat as i32 + 10;
                    assert!(alone || (1..=4).contains(&slot.team));
                    if alone {
                        0
                    } else {
                        slot.team
                    }
                })
                .collect();
            let distinct: BTreeSet<i32> = demo
                .slots
                .iter()
                .filter(|slot| slot.joined)
                .map(|slot| slot.team)
                .collect();
            assert!(distinct.len() >= 2, "nobody to fight in {demo:?}");
            // The eight that draw their teams one by one come in too many ways to list.
            let drawn = teams.len() == 8 && teams[0] == 0;
            formats.insert(if drawn { vec![0; 8] } else { teams });
        }
        let expected: [&[i32]; 10] = [
            &[0, 0],
            &[0, 0, 0],
            &[0, 0, 0, 0],
            &[0; 8],
            &[1, 1, 1, 2, 2, 2],
            &[1, 1, 1, 1, 2, 2, 2, 2],
            &[1, 1, 1, 3, 2, 2, 2, 3],
            &[1, 1, 2, 2],
            &[1, 1, 2, 2, 3, 3],
            &[1, 1, 2, 2, 3, 3, 4, 4],
        ];
        assert_eq!(formats, expected.map(<[i32]>::to_vec).into());
    }

    #[test]
    fn everyone_is_a_different_hero_who_rests_after_a_match() {
        let demos = draw_many(&db(10, 12));
        for demo in &demos {
            let fighters: BTreeSet<usize> = demo.slots.iter().map(|s| s.roster_idx).collect();
            assert_eq!(fighters.len(), SEATS);
            assert!(fighters.iter().all(|idx| (1..=10).contains(idx)));
        }
        for pair in demos.windows(2) {
            let last = pair[0].slots.map(|slot| slot.roster_idx);
            assert!(!last.contains(&pair[1].slots[0].roster_idx));
        }
        // Editions with few heroes work as well, though some fight their double.
        for heroes in [1, 4, 8] {
            for demo in draw_many(&db(heroes, 12)) {
                let fighters: BTreeSet<usize> = demo.slots.iter().map(|s| s.roster_idx).collect();
                assert_eq!(fighters.len(), heroes as usize);
            }
        }
    }

    #[test]
    fn arenas_are_all_but_the_templates() {
        let drawn = |arenas| -> BTreeSet<i32> {
            let demos = draw_many(&db(10, arenas));
            demos.iter().map(|demo| demo.bg_id).collect()
        };
        assert_eq!(drawn(12), (100..109).chain([99]).collect());
        assert_eq!(drawn(3), [99].into());
        assert_eq!(drawn(1), [100].into());
        assert_eq!(drawn(0), [99].into());

        for demo in draw_many(&db(10, 12)) {
            assert!((1..=8).contains(&demo.music));
            let width = if demo.bg_id == 99 {
                db(10, 0).default_arena.width
            } else {
                1000 + (demo.bg_id - 100) * 100
            };
            for (x, z) in demo.positions {
                assert!((width / 4..width / 4 + width / 2).contains(&x));
                assert!(demo.bg_id == 99 || (300..400).contains(&z));
            }
        }
    }
}
