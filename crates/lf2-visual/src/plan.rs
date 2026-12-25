//! Which matches it takes to see everything an edition has.

use crate::moves::command_names;
use crate::report::Totals;
use crate::script::{Scene, Script};
use crate::session::roster;
use crate::trail::Stance;
use lf2_core::{
    Edition, MAX_FRAMES, TYPE_DRINK, TYPE_HEAVY_WEAPON, TYPE_LIGHT_WEAPON, TYPE_THROW_WEAPON,
};
use lf2_data::{AssetDb, FileDef, FrameDef};
use std::collections::BTreeSet;

/// Below a third of the full 500, which is where fighters bleed and last resorts unlock.
const WEAK: i32 = 150;
/// Matches of two against one.
const HELPERS: usize = 2;
/// Every file has these poses in its first frames.
const STANDING_AND_MOVING: usize = 12;

#[derive(Clone, Copy, Debug)]
pub struct Scope {
    /// Matches among eight computer fighters.
    pub crowds: u32,
    /// Opponents each fighter meets; all of them if zero.
    pub opponents: usize,
    /// Play the fighters by keys. Without it, only matches that play by themselves are left.
    pub duels: bool,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub scene: Scene,
    pub thorough: bool,
    /// Only try the commands of the pose that a fighter is in after this.
    pub from: Option<Start>,
}

#[derive(Clone, Debug)]
pub struct Start {
    pub script: Script,
    pub tick: u32,
    pub player: u8,
}

/// Fighters that can be made to do something else than walk.
const PLAYERS: usize = 2;

/// Whether fighters can pick this up.
fn is_item(obj_type: u32) -> bool {
    matches!(
        obj_type,
        TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
    )
}

/// Whether a fighter sends out objects just by standing or walking around. That breaks items on
/// the ground and keeps interrupting whoever is with it.
fn is_noisy(db: &AssetDb, id: u32) -> bool {
    let file = db.file_by_id(id).map(|(_, file)| file);
    let has_opoint = |file: &FileDef| {
        let mut frames = (0..STANDING_AND_MOVING).filter_map(|i| file.frames.get(i));
        frames.any(|frame| frame.opoint.kind != 0)
    };
    file.is_some_and(has_opoint)
}

/// The fighter that merges with `id`.
pub fn fusion_partner(db: &AssetDb, id: u32) -> Option<u32> {
    let (a, b, _) = db.ruleset.firzen_fusion?;
    let pair = [(a, b), (b, a)].into_iter().find(|pair| pair.0 == id);
    pair.map(|(_, partner)| partner)
}

/// Whether a throw of this fighter turns it into its victim.
fn copies(db: &AssetDb, id: u32) -> bool {
    let throws = |frame: &FrameDef| frame.cpoint.kind == 1 && frame.cpoint.throwinjury == -1;
    let file = db.file_by_id(id).map(|(_, file)| file);
    file.is_some_and(|file| (0..MAX_FRAMES).any(|i| file.frames.get(i).is_some_and(throws)))
}

/// One more look at every pose with a command that has not been seen to work. Most of them were left
/// out because the same command had worked from a similar pose.
pub fn retries(db: &AssetDb, totals: &Totals, done: &mut BTreeSet<Stance>) -> Vec<Job> {
    let mut jobs = Vec::new();
    for (stance, site) in &totals.trail.stances {
        let frame = db.file_by_id(stance.file);
        let frame = frame.and_then(|(_, file)| file.frames.get(stance.frame as usize));
        let worked = |name| {
            let tried = totals.moves.get(&(stance.file, stance.frame, name));
            tried.is_some_and(|tried| tried.site.is_some())
        };
        if site.slot >= PLAYERS || frame.is_none_or(|it| command_names(it).into_iter().all(worked))
        {
            continue;
        }
        let (Some(scene), Some(script)) = (Scene::parse(&site.scene), Script::parse(&site.script))
        else {
            continue;
        };
        if scene.crowd.is_some() || scene.stage.is_some() || !done.insert(*stance) {
            continue;
        }
        jobs.push(Job {
            scene,
            thorough: true,
            from: Some(Start {
                script,
                tick: site.tick,
                player: site.slot as u8,
            }),
        });
    }
    jobs
}

/// All matches for the fighters in `chosen`, or for the whole roster if that is empty.
pub fn jobs(edition: Edition, db: &AssetDb, chosen: &[u32], scope: Scope) -> Vec<Job> {
    let roster = roster(db);
    let items = db.files.iter().filter(|file| is_item(file.obj_type));
    let items: Vec<u32> = items
        .filter(|file| file.frames.is_present(0))
        .map(|file| file.id)
        .collect();
    let mut jobs = Vec::new();
    let mut add = |scene: Scene, thorough: bool| {
        jobs.push(Job {
            scene,
            thorough,
            from: None,
        })
    };
    for (i, &p1) in roster.iter().enumerate() {
        if !scope.duels || !chosen.is_empty() && !chosen.contains(&p1) {
            continue;
        }
        let others = roster.iter().cycle().skip(i + 1).take(roster.len());
        let quiet = others.clone().find(|&&id| !is_noisy(db, id));
        let main_opponent = quiet.copied().unwrap_or(p1);
        let met = if scope.opponents == 0 {
            roster.len()
        } else {
            scope.opponents
        };
        let duel = Scene::duel(edition, p1, main_opponent);
        add(duel.clone(), true);
        let others = others.filter(|&&id| id != main_opponent).take(met - 1);
        for &p2 in others.clone() {
            add(Scene::duel(edition, p1, p2), false);
        }
        // Room for projectiles, and an opponent behind the back.
        for gap in [250, -60] {
            add(
                Scene {
                    gap,
                    ..duel.clone()
                },
                false,
            );
        }
        add(
            Scene {
                hp: WEAK,
                ..duel.clone()
            },
            true,
        );
        for &item in &items {
            let item = Some(item);
            add(
                Scene {
                    item,
                    ..duel.clone()
                },
                false,
            );
        }
        let partner = fusion_partner(db, p1);
        if let Some(ally) = partner {
            let scene = Scene {
                ally: Some(ally),
                hp: WEAK,
                gap: 250,
                ..duel.clone()
            };
            add(scene, false);
        }
        // Someone to daze the opponent for fighters whose own punches do not.
        let helpers = roster.iter().filter(|&&id| id != p1 && Some(id) != partner);
        for &ally in helpers.clone().take(HELPERS) {
            let ally = Some(ally);
            add(
                Scene {
                    ally,
                    ..duel.clone()
                },
                false,
            );
        }
        // Whoever turns into the one it holds needs to get hold of everyone.
        if let Some(&ally) = helpers.clone().next().filter(|_| copies(db, p1)) {
            for &p2 in others {
                let ally = Some(ally);
                add(
                    Scene {
                        ally,
                        ..Scene::duel(edition, p1, p2)
                    },
                    false,
                );
            }
        }
    }
    if chosen.is_empty() {
        for seed in 1..=scope.crowds {
            add(Scene::crowd(edition, seed), false);
        }
        // Scenes, hostages and bosses' entrances exist nowhere else.
        for (&stage, &p1) in db.stages.stages.keys().zip(roster.iter().cycle()) {
            add(Scene::stage(edition, stage, p1), false);
        }
    }
    jobs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::Site;
    use crate::explore::Tried;
    use crate::trail::Hold;
    use lf2_testkit::synthetic::build_synthetic_db;

    #[test]
    fn poses_are_looked_at_again_until_their_commands_work_and_only_once() {
        let db = build_synthetic_db(Edition::Vanilla);
        let site = |slot, command: &str| Site {
            scene: Scene::duel(Edition::Vanilla, 7, 8).to_string(),
            script: "0:1R+,4:1R-".into(),
            tick: 9,
            slot,
            command: command.into(),
        };
        let stance = |frame| Stance {
            file: 7,
            frame,
            hold: Hold::None,
            airborne: false,
        };
        let mut totals = Totals::default();
        // Standing has a command, punching has none, and a computer fighter takes no keys.
        totals.trail.stances.insert(stance(0), site(0, "start"));
        totals.trail.stances.insert(stance(60), site(0, "A"));
        totals.trail.stances.insert(stance(110), site(4, "start"));

        let jobs = retries(&db, &totals, &mut BTreeSet::new());
        let starts: Vec<_> = jobs.iter().filter_map(|job| job.from.as_ref()).collect();
        assert_eq!(starts.len(), 1);
        assert_eq!((starts[0].tick, starts[0].player), (9, 0));

        let mut done = BTreeSet::new();
        assert_eq!(retries(&db, &totals, &mut done).len(), 1);
        assert!(
            retries(&db, &totals, &mut done).is_empty(),
            "once is enough"
        );

        for name in command_names(db.file_by_id(7).unwrap().1.frames.get(0).unwrap()) {
            let tried = Tried {
                target: 240,
                site: Some(site(0, name)),
                damage: 0,
            };
            totals.moves.insert((7, 0, name), tried);
        }
        assert!(retries(&db, &totals, &mut BTreeSet::new()).is_empty());
    }
}
