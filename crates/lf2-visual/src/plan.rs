//! Which matches it takes to see everything an edition has.

use crate::script::Scene;
use crate::session::roster;
use lf2_core::{Edition, TYPE_DRINK, TYPE_HEAVY_WEAPON, TYPE_LIGHT_WEAPON, TYPE_THROW_WEAPON};
use lf2_data::{AssetDb, FileDef};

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
}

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

/// All matches for the fighters in `chosen`, or for the whole roster if that is empty.
pub fn jobs(edition: Edition, db: &AssetDb, chosen: &[u32], scope: Scope) -> Vec<Job> {
    let roster = roster(db);
    let items = db.files.iter().filter(|file| is_item(file.obj_type));
    let items: Vec<u32> = items
        .filter(|file| file.frames.is_present(0))
        .map(|file| file.id)
        .collect();
    let mut jobs = Vec::new();
    let mut add = |scene: Scene, thorough: bool| jobs.push(Job { scene, thorough });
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
        for &p2 in others.filter(|&&id| id != main_opponent).take(met - 1) {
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
        for &ally in helpers.take(HELPERS) {
            let ally = Some(ally);
            add(
                Scene {
                    ally,
                    ..duel.clone()
                },
                false,
            );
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
