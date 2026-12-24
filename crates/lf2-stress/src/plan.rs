//! Case list shared by the native runner and `tools/stress_wasm.cjs`.
//!
//! Skills come from the matrix built by `tools/qa_moves.py`; stages, survival and brawls are
//! derived from the edition's own roster, stages and arenas so that hidden characters and every
//! background are covered.

use lf2_core::Edition;
use lf2_data::AssetDb;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Position of the key sequence in the `qa_skill` argument list.
pub const SKILL_SEQUENCE: usize = 14;
/// Position of the tick limit in the `qa_skill` argument list.
pub const SKILL_LIMIT: usize = 18;
const SURVIVAL_STAGE: u32 = 50;
/// Copying another fighter only replays that fighter's own frames, so those routes add no load.
const SKIPPED_ROUTES: [&str; 2] = ["copy", "recopy"];

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// `qa_skill` arguments with a tick limit of 0: the harness only sets the scene, then the
    /// runner advances and times every tick itself.
    Skill { args: Vec<Value>, held: usize },
    Stage {
        character: i32,
        stage: i32,
        seed: u32,
    },
    /// One human seat pressing pseudo-random buttons plus seven computer players, in teams of two.
    Brawl {
        background: i32,
        seed: u32,
        slots: [u32; 8],
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    pub edition: Edition,
    /// `skill`, `stage`, `survival` or `brawl`.
    pub kind: String,
    /// Fighter the case is about, as `id name`; brawls list everyone.
    pub fighter: String,
    /// Move, stage or arena.
    pub scene: String,
    pub ticks: usize,
    pub action: Action,
}

/// How much of the full plan to keep.
#[derive(Clone, Copy, Debug)]
pub struct Scope {
    /// Keep every n-th move of each fighter, always including the first.
    pub skill_stride: usize,
    pub stage_ticks: usize,
    pub brawl_ticks: usize,
    pub seeds: u32,
}

impl Case {
    fn to_json(&self) -> Value {
        let action = match &self.action {
            Action::Skill { args, held } => json!({"args": args, "held": held}),
            Action::Stage {
                character,
                stage,
                seed,
            } => json!({"character": character, "stage": stage, "seed": seed}),
            Action::Brawl {
                background,
                seed,
                slots,
            } => json!({"background": background, "seed": seed, "slots": slots}),
        };
        json!({
            "edition": self.edition.as_str(),
            "kind": self.kind,
            "fighter": self.fighter,
            "scene": self.scene,
            "ticks": self.ticks,
            "action": action,
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        let action = &value["action"];
        let int = |key: &str| Some(action[key].as_i64()? as i32);
        let seed = || Some(action["seed"].as_u64()? as u32);
        let kind = value["kind"].as_str()?;
        let action = match kind {
            "skill" => Action::Skill {
                args: action["args"].as_array()?.clone(),
                held: action["held"].as_u64()? as usize,
            },
            "stage" | "survival" => Action::Stage {
                character: int("character")?,
                stage: int("stage")?,
                seed: seed()?,
            },
            "brawl" => {
                let mut slots = [0; 8];
                for (slot, raw) in slots.iter_mut().zip(action["slots"].as_array()?) {
                    *slot = raw.as_u64()? as u32;
                }
                Action::Brawl {
                    background: int("background")?,
                    seed: seed()?,
                    slots,
                }
            }
            _ => return None,
        };
        Some(Self {
            edition: edition_by_name(value["edition"].as_str()?)?,
            kind: kind.to_string(),
            fighter: value["fighter"].as_str()?.to_string(),
            scene: value["scene"].as_str()?.to_string(),
            ticks: value["ticks"].as_u64()? as usize,
            action,
        })
    }
}

pub fn edition_by_name(name: &str) -> Option<Edition> {
    Edition::ALL.into_iter().find(|e| e.as_str() == name)
}

pub fn to_json(cases: &[Case]) -> Value {
    json!({"cases": cases.iter().map(Case::to_json).collect::<Vec<_>>()})
}

pub fn from_json(plan: &Value) -> Option<Vec<Case>> {
    plan["cases"]
        .as_array()?
        .iter()
        .map(Case::from_json)
        .collect()
}

/// Every case of one edition. `matrix` is that edition's entry in the `qa_moves.py` output.
pub fn build(db: &AssetDb, matrix: &Value, scope: Scope) -> Vec<Case> {
    let mut cases = skills(db.edition, matrix, scope);
    for seed in 1..=scope.seeds {
        cases.extend(stages(db, seed, scope.stage_ticks));
        cases.extend(brawls(db, seed, scope.brawl_ticks));
    }
    cases
}

fn skills(edition: Edition, matrix: &Value, scope: Scope) -> Vec<Case> {
    let names: Vec<(i64, &str)> = matrix["characters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some((c["id"].as_i64()?, c["name"].as_str()?)))
        .collect();
    // A move appears once per facing. Playing one of them, alternating between moves, exercises
    // both blit directions for half the work.
    let mut moves: Vec<(String, Vec<&Value>)> = Vec::new();
    let mut known = BTreeMap::new();
    for list in ["cases", "basic_cases"] {
        for case in matrix[list].as_array().into_iter().flatten() {
            if SKIPPED_ROUTES.contains(&route_of(case)) {
                continue;
            }
            let id = case["case_id"].as_str().unwrap_or("");
            let key = id.replace(":right", "").replace(":left", "");
            let at = *known.entry(key.clone()).or_insert(moves.len());
            if at == moves.len() {
                moves.push((key, Vec::new()));
            }
            moves[at].1.push(case);
        }
    }
    let mut played = BTreeMap::<i64, usize>::new();
    let mut out = Vec::new();
    for (_, facings) in moves {
        let id = facings[0]["character_id"].as_i64().unwrap_or(-1);
        let nth = played.entry(id).or_default();
        *nth += 1;
        if !(*nth - 1).is_multiple_of(scope.skill_stride.max(1)) {
            continue;
        }
        let name = names.iter().find(|n| n.0 == id).map_or("?", |n| n.1);
        let case = facings[(*nth - 1) / scope.skill_stride.max(1) % facings.len()];
        out.push(skill_case(edition, case, route_of(case), id, name, *nth));
    }
    out
}

fn route_of(case: &Value) -> &str {
    let route = &case["route"];
    route["mechanism"]
        .as_str()
        .or_else(|| route["kind"].as_str())
        .unwrap_or("direct")
}

/// Mirrors `simulate()` in `tools/qa_skills.cjs`.
fn skill_case(
    edition: Edition,
    case: &Value,
    route: &str,
    id: i64,
    name: &str,
    nth: usize,
) -> Case {
    let int = |v: &Value, default: i64| v.as_i64().unwrap_or(default);
    let kind = match route {
        "state" => 1,
        "fusion" => 2,
        "helper" => 5,
        _ => 0,
    };
    let expected = &case["expected"];
    let duration: i64 = expected["timing"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|step| int(&step[1], 0))
        .sum();
    let sustained = expected["sustained"]
        .as_array()
        .is_some_and(|s| !s.is_empty());
    let held = if sustained || expected["end"] == "loop" {
        42
    } else {
        1
    };
    let motion = &expected["motion"][0];
    let descending = motion["frame"] == case["target_frame"] && int(&motion["dvy"], 0) > 0;
    let airborne = case["setup"]["grounded"] == false;
    let sequence: String = case["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|key| match key.as_str()? {
            "attack" => Some('J'),
            "jump" => Some('K'),
            "defend" => Some('L'),
            "right" => Some('D'),
            "left" => Some('A'),
            "up" => Some('W'),
            "down" => Some('S'),
            _ => None,
        })
        .collect();
    let route = &case["route"];
    let args = json!([
        id,
        kind,
        int(&route["source_id"], id),
        int(&route["trigger_frame"], -1),
        int(&route["partner_id"], -1),
        int(&case["source_frame"], 0),
        i64::from(case["facing"] == "left"),
        if airborne || descending { -55 } else { 0 },
        int(&case["setup"]["grabbed"], 0),
        0,
        0,
        int(&case["setup"]["can_hit_flag"], 0),
        i64::from(case["setup"]["moving"] == true),
        0,
        sequence,
        held,
        62,
        23 * (nth as i64 % 5),
        0,
        0,
        1,
        0,
    ]);
    let skill = case["skill"]
        .as_str()
        .or_else(|| case["case_id"].as_str()?.split(':').nth(2))
        .unwrap_or("");
    Case {
        edition,
        kind: "skill".into(),
        fighter: format!("{id} {name}"),
        scene: format!(
            "{skill} [{}->{} {}]",
            case["command"].as_str().unwrap_or("?"),
            case["target_frame"],
            case["facing"].as_str().unwrap_or("?"),
        ),
        ticks: (duration + 52).max(held + 40).clamp(90, 240) as usize,
        action: Action::Skill {
            args: args.as_array().cloned().unwrap_or_default(),
            held: held as usize,
        },
    }
}

/// The fighter enters every main stage from its first section, and survival.
fn stages(db: &AssetDb, seed: u32, ticks: usize) -> Vec<Case> {
    let mut ids: Vec<u32> = db
        .stages
        .stages
        .keys()
        .copied()
        .filter(|id| id % 10 == 0 && *id < SURVIVAL_STAGE)
        .collect();
    ids.push(SURVIVAL_STAGE);
    let mut out = Vec::new();
    for entry in db.roster.iter().skip(1) {
        for &stage in &ids {
            let survival = stage == SURVIVAL_STAGE;
            out.push(Case {
                edition: db.edition,
                kind: if survival { "survival" } else { "stage" }.into(),
                fighter: format!("{} {}", entry.id, entry.name),
                scene: if survival {
                    "survival".into()
                } else {
                    format!("stage {}", stage / 10 + 1)
                },
                ticks,
                action: Action::Stage {
                    character: entry.id as i32,
                    stage: stage as i32,
                    seed: seed * 97 + entry.id,
                },
            });
        }
    }
    out
}

/// Eight-fighter free-for-alls that visit every arena and give every fighter at least one match.
fn brawls(db: &AssetDb, seed: u32, ticks: usize) -> Vec<Case> {
    let roster: Vec<_> = db.roster.iter().skip(1).collect();
    if roster.is_empty() {
        return Vec::new();
    }
    let arenas = if db.backgrounds.is_empty() {
        std::slice::from_ref(&db.default_arena)
    } else {
        &db.backgrounds[..]
    };
    let matches = arenas.len().max(roster.len().div_ceil(8));
    (0..matches)
        .map(|n| {
            let arena = &arenas[n % arenas.len()];
            // Rotating by the seed changes who meets whom between rounds.
            let first = n * 8 + seed as usize - 1;
            let players: Vec<_> = (0..8).map(|i| roster[(first + i) % roster.len()]).collect();
            let slots = std::array::from_fn(|i| {
                let team = (i as u32 % 4 + 1) << 16;
                let computer = if i == 0 { 0 } else { 1 << 24 };
                players[i].id | team | computer
            });
            Case {
                edition: db.edition,
                kind: "brawl".into(),
                fighter: players
                    .iter()
                    .map(|p| p.id.to_string())
                    .collect::<Vec<_>>()
                    .join("+"),
                scene: format!("arena {} {}", arena.id, arena.name),
                ticks,
                action: Action::Brawl {
                    background: arena.id,
                    seed: seed * 7919 + n as u32,
                    slots,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_testkit::synthetic::build_synthetic_db;
    use std::collections::BTreeSet;

    fn scope() -> Scope {
        Scope {
            skill_stride: 1,
            stage_ticks: 10,
            brawl_ticks: 10,
            seeds: 2,
        }
    }

    fn matrix() -> Value {
        let case = |frame: i32, facing: &str, route: Value| {
            let mechanism = route["mechanism"].as_str().unwrap_or("hit");
            let case_id = format!("vanilla:1:{frame}:Fa:{mechanism}:{facing}");
            json!({
                "character_id": 1, "facing": facing, "route": route, "keys": ["defend", "right", "attack"],
                "case_id": case_id, "command": "Fa", "source_frame": frame,
                "target_frame": 235, "skill": "ball",
                "setup": {"grounded": true, "grabbed": 0},
                "expected": {"timing": [[235, 100], [236, 20]], "sustained": [], "end": "loop",
                             "motion": []},
            })
        };
        json!({
            "characters": [{"id": 1, "name": "Deep"}],
            "cases": [
                case(0, "right", json!({"kind": "direct"})),
                case(0, "left", json!({"kind": "direct"})),
                case(5, "right", json!({"kind": "direct"})),
                case(5, "left", json!({"kind": "direct"})),
                case(0, "left", json!({"kind": "transform", "mechanism": "copy", "source_id": 5})),
            ],
        })
    }

    #[test]
    fn each_move_is_played_once_with_alternating_facings() {
        let cases = skills(Edition::Vanilla, &matrix(), scope());
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].fighter, "1 Deep");
        assert_eq!(cases[0].scene, "ball [Fa->235 right]");
        assert_eq!(cases[1].scene, "ball [Fa->235 left]");
        assert_eq!(cases[0].ticks, 172);
        let Action::Skill { args, held } = &cases[1].action else {
            panic!("expected a skill");
        };
        assert_eq!(args.len(), 22);
        assert_eq!(args[SKILL_SEQUENCE], "LDJ");
        assert_eq!(args[SKILL_LIMIT], 0);
        assert_eq!(args[6], 1);
        assert_eq!(*held, 42);

        let sampled = Scope {
            skill_stride: 2,
            ..scope()
        };
        assert_eq!(skills(Edition::Vanilla, &matrix(), sampled).len(), 1);
    }

    #[test]
    fn every_fighter_and_arena_appears_and_the_plan_round_trips() {
        let db = build_synthetic_db(Edition::Vanilla);
        let cases = build(&db, &matrix(), scope());
        let brawlers: BTreeSet<u32> = cases
            .iter()
            .filter_map(|c| match &c.action {
                Action::Brawl { slots, .. } => Some(slots.map(|s| s & 0xFFFF)),
                _ => None,
            })
            .flatten()
            .collect();
        let roster: BTreeSet<u32> = db.roster.iter().skip(1).map(|r| r.id).collect();
        assert_eq!(brawlers, roster);
        for entry in db.roster.iter().skip(1) {
            let fighter = format!("{} {}", entry.id, entry.name);
            assert!(cases
                .iter()
                .any(|c| c.kind == "survival" && c.fighter == fighter));
        }
        assert_eq!(from_json(&to_json(&cases)), Some(cases));
    }
}
