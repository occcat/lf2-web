//! The keys worth trying in a given situation.

use crate::script::Key;
use lf2_core::{
    FACING_RIGHT, STATE_DASHING, STATE_JUMPING, STATE_RUNNING, STATE_STANDING, STATE_WALKING,
    TYPE_HEAVY_WEAPON,
};
use lf2_data::{FileDef, FrameDef};
use lf2_gameplay::{Object, WorldState};

/// Frames with a meaning of their own in the engine.
const TAKING_OFF: [u32; 2] = [210, 211];
const CROUCH: u32 = 215;
const FALLING: [u32; 2] = [182, 188];
/// Where `next: 999` leads, on the ground and in the air.
pub const IDLE: [u32; 2] = [0, 212];

/// Keys to press, counted in ticks from where the plan starts.
#[derive(Clone, Debug)]
pub struct Plan {
    pub name: &'static str,
    pub keys: Vec<(u32, Key, bool)>,
    /// The frame a command leads to.
    pub target: Option<u32>,
    /// How many ticks before the pose to start, in the order to try.
    pub leads: Vec<usize>,
}

/// Whether a frame entered by a command or a hit is over in the same tick: that tick counts towards
/// its `wait`, so without one it is never drawn.
pub fn is_skipped(frame: &FrameDef) -> bool {
    frame.wait == 0
}

/// Whether being in `frame` right after a command shows that it led to `target`. No edition has a
/// command that leads from standing or jumping to a skipped frame with `next: 999`.
pub fn arrived(file: &FileDef, target: u32, frame: u32) -> bool {
    let entry = file.frames.get(target as usize);
    let follows = |next: u32| next == frame || next == 999 && IDLE.contains(&frame);
    // Standing up in the air means falling.
    let stops = target == IDLE[0] && IDLE.contains(&frame);
    frame == target
        || stops
        || entry.is_some_and(|it| is_skipped(it) && follows(it.next.unsigned_abs()))
}

pub fn tap(at: u32, key: Key) -> [(u32, Key, bool); 2] {
    [(at, key, true), (at + 2, key, false)]
}

fn hold(at: u32, key: Key, ticks: u32) -> [(u32, Key, bool); 2] {
    [(at, key, true), (at + ticks, key, false)]
}

fn action(name: &'static str, keys: impl IntoIterator<Item = (u32, Key, bool)>) -> Plan {
    Plan {
        name,
        keys: keys.into_iter().collect(),
        target: None,
        leads: vec![0],
    }
}

/// Keys pressed one tick after the other, each held for two ticks.
fn command(name: &'static str, keys: &[Key], target: u32, frame: &FrameDef) -> Plan {
    let last = keys.len() - 1;
    // Short frames are over before the last key of a command unless the first ones come early.
    let leads = match (last, frame.wait) {
        (0, _) => vec![0],
        (_, 0 | 1) => vec![last, 1, 0, 3],
        _ => vec![0, last, 1, 3],
    };
    let mut leads: Vec<usize> = leads;
    leads.dedup();
    let keys = (0..).zip(keys);
    Plan {
        name,
        keys: keys.flat_map(|(at, &key)| tap(at, key)).collect(),
        target: Some(target),
        leads,
    }
}

/// The commands of a frame that a fighter can use, with their keys and the frame they lead to.
fn commands(frame: &FrameDef) -> impl Iterator<Item = (&'static str, &'static [Key], u32)> {
    use Key::{Attack, Defend, Down, Jump, Left, Right, Up};
    let commands: [(&'static str, &'static [Key], u32); 14] = [
        ("A", &[Attack], frame.hit_a),
        ("D", &[Defend], frame.hit_d),
        ("J", &[Jump], frame.hit_j),
        ("D>A", &[Defend, Right, Attack], frame.hit_fa),
        ("D<A", &[Defend, Left, Attack], frame.hit_fa),
        ("D^A", &[Defend, Up, Attack], frame.hit_ua),
        ("DvA", &[Defend, Down, Attack], frame.hit_da),
        ("D>J", &[Defend, Right, Jump], frame.hit_fj),
        ("D<J", &[Defend, Left, Jump], frame.hit_fj),
        ("D^J", &[Defend, Up, Jump], frame.hit_uj),
        ("DvJ", &[Defend, Down, Jump], frame.hit_dj),
        ("DJA", &[Defend, Jump, Attack], frame.hit_ja),
        ("cpoint A", &[Attack], frame.cpoint.aaction as u32),
        ("cpoint J", &[Jump], frame.cpoint.jaction as u32),
    ];
    let catching = catches(frame);
    commands
        .into_iter()
        .filter_map(move |(name, keys, target)| {
            let target = (target as i32).unsigned_abs();
            let exists = target != 0 && (target < 400 || target == 999);
            let usable = exists && (catching || !name.starts_with('c'));
            usable.then_some((name, keys, target % 999))
        })
}

/// Holding somebody goes with its own state as a rule, but the keys only ask for the point.
fn catches(frame: &FrameDef) -> bool {
    frame.cpoint.kind == 1
}

/// The names of the plans that show whether a command of `frame` works.
pub fn command_names(frame: &FrameDef) -> Vec<&'static str> {
    let throws = catches(frame) && frame.cpoint.taction != 0;
    let names = commands(frame).map(|(name, ..)| name);
    names.chain(throws.then_some("throw")).collect()
}

/// Whether the data gives a frame keys of its own.
pub fn has_commands(frame: &FrameDef) -> bool {
    let commands = [
        frame.hit_a,
        frame.hit_d,
        frame.hit_j,
        frame.hit_fa,
        frame.hit_ua,
        frame.hit_da,
        frame.hit_fj,
        frame.hit_uj,
        frame.hit_dj,
        frame.hit_ja,
    ];
    commands.iter().any(|&target| target != 0)
}

/// A key to press before `plan`, if the first one of the plan would be lost otherwise.
///
/// Guarding and rolling leave the start of a command on record, and with that the next Defend only
/// clears the record. So does any other key.
pub fn clearing_key(fighter: &Object, plan: &Plan) -> Option<Key> {
    let stages = [
        fighter.click_dra,
        fighter.click_dla,
        fighter.click_dua,
        fighter.click_dda,
        fighter.click_drj,
        fighter.click_dlj,
        fighter.click_duj,
        fighter.click_ddj,
        fighter.click_dja,
    ];
    let uses = |key: Key| plan.keys.iter().any(|&(_, it, _)| it == key);
    let is_command = plan.keys.len() > 2 && plan.keys[0].1 == Key::Defend;
    let is_lost = is_command && stages.iter().any(|&stage| stage != 0);
    let spare = [Key::Up, Key::Down].into_iter().find(|&key| !uses(key));
    spare.filter(|_| is_lost)
}

/// Everything to try with the fighter in `slot` as it is now.
pub fn plans(world: &WorldState, file: &FileDef, player: u8) -> Vec<Plan> {
    use Key::{Attack, Defend, Down, Jump, Left, Right, Up};

    let fighter = &world.pool.slots[usize::from(player)];
    let Some(frame) = file.frames.get(fighter.frame_id1 as usize) else {
        return Vec::new();
    };
    let falling = FALLING.contains(&fighter.frame_id1);
    if player > 0 && falling {
        return vec![
            action("recover", tap(0, Jump)),
            action("recover+A", tap(0, Jump).into_iter().chain(tap(8, Attack))),
        ];
    }
    let (ahead, back) = if fighter.facing == FACING_RIGHT {
        (Right, Left)
    } else {
        (Left, Right)
    };
    let mut plans = Vec::new();
    for (name, keys, target) in commands(frame) {
        plans.push(command(name, keys, target, frame));
    }
    if player > 0 {
        return plans;
    }
    plans.push(action("wait", []));
    if catches(frame) {
        // Only some of the frames of a grab lead to a throw.
        let taction = frame.cpoint.taction.unsigned_abs();
        for (name, way) in [("throw", ahead), ("throw back", back)] {
            if taction != 0 {
                let keys = [hold(0, way, 6), tap(1, Attack)].concat();
                plans.push(Plan {
                    target: Some(taction),
                    ..action(name, keys)
                });
            }
        }
        plans.push(action("turn", hold(0, back, 12)));
        plans.push(action(
            "keep hitting",
            (0..8).flat_map(|i| tap(i * 8, Attack)),
        ));
    }

    let heavy = fighter.weapon_type == TYPE_HEAVY_WEAPON as i32;
    match frame.state {
        STATE_STANDING | STATE_WALKING => {
            plans.push(action("walk right", hold(0, Right, 26)));
            plans.push(action("walk left", hold(0, Left, 26)));
            plans.push(action("walk up", hold(0, Up, 14)));
            plans.push(action("walk down", hold(0, Down, 14)));
            plans.push(action(
                "run right",
                [tap(0, Right), hold(4, Right, 24)].concat(),
            ));
            plans.push(action(
                "run left",
                [tap(0, Left), hold(4, Left, 24)].concat(),
            ));
            plans.push(action("attack", tap(0, Attack)));
            plans.push(action(
                "attack+dir",
                [hold(0, ahead, 5), tap(1, Attack)].concat(),
            ));
            plans.push(action("attacks", (0..12).flat_map(|i| tap(i * 4, Attack))));
            plans.push(action("jump", tap(0, Jump)));
            plans.push(action(
                "jump ahead",
                [hold(0, ahead, 8), tap(1, Jump)].concat(),
            ));
            plans.push(action("guard", hold(0, Defend, 20)));
            if fighter.uid >= 0 {
                let keys = (0..).zip([Defend, Jump, Attack]);
                plans.push(action(
                    "change back",
                    keys.flat_map(|(at, key)| tap(at, key)),
                ));
            }
            if heavy {
                plans.push(action(
                    "throw up",
                    [hold(0, Up, 5), tap(1, Attack)].concat(),
                ));
            }
        }
        STATE_RUNNING => {
            plans.push(action("run attack", tap(0, Attack)));
            plans.push(action(
                "run attack+dir",
                [hold(0, ahead, 5), tap(1, Attack)].concat(),
            ));
            plans.push(action("dash", tap(0, Jump)));
            plans.push(action("roll", tap(0, Defend)));
            plans.push(action("stop", tap(0, back)));
            plans.push(action("run up", hold(0, Up, 14)));
        }
        // The crouch before a jump has the same state, but the fighter cannot act yet.
        STATE_JUMPING if !TAKING_OFF.contains(&fighter.frame_id1) => {
            plans.push(action("air attack", tap(0, Attack)));
            plans.push(action(
                "air attack+dir",
                [hold(0, ahead, 5), tap(1, Attack)].concat(),
            ));
            plans.push(action("air turn", hold(0, back, 6)));
            plans.push(action("air guard", tap(0, Defend)));
            plans.push(action("air jump", tap(0, Jump)));
        }
        STATE_DASHING => {
            plans.push(action("dash attack", tap(0, Attack)));
            plans.push(action(
                "dash attack+dir",
                [hold(0, ahead, 5), tap(1, Attack)].concat(),
            ));
            plans.push(action("dash turn", tap(0, back)));
            plans.push(action(
                "dash turn attack",
                [hold(0, back, 6), tap(2, Attack)].concat(),
            ));
        }
        _ => {}
    }
    if fighter.frame_id1 == CROUCH {
        plans.push(action(
            "crouch dash",
            [hold(0, ahead, 5), tap(0, Jump)].concat(),
        ));
        plans.push(action(
            "crouch dash back",
            [hold(0, back, 5), tap(0, Jump)].concat(),
        ));
        plans.push(action("crouch roll", tap(0, Defend)));
    }
    if falling {
        plans.push(action("recover", tap(0, Jump)));
        plans.push(action("recover+A", [tap(0, Jump), tap(8, Attack)].concat()));
    }
    // Moves that cost mana while they last end or turn with the direction keys.
    if frame.mp < 0 || !matches!(frame.state, 0..=20) {
        plans.push(action("steer ahead", hold(0, ahead, 30)));
        plans.push(action("steer back", hold(0, back, 30)));
        plans.push(action("steer up", hold(0, Up, 20)));
        plans.push(action("steer down", hold(0, Down, 20)));
    }
    plans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_to_a_frame_without_a_wait_shows_in_the_next_one() {
        let file = |wait, next| {
            let mut file = FileDef::new(1, 0);
            let frame = FrameDef {
                wait,
                next,
                ..FrameDef::default()
            };
            file.frames.upsert_frame(240, frame, &[], &[]);
            file
        };
        let (skipped, drawn) = (file(0, -241), file(1, -241));
        assert!(arrived(&skipped, 240, 240) && arrived(&skipped, 240, 241));
        assert!(arrived(&drawn, 240, 240) && !arrived(&drawn, 240, 241));
        assert!(!arrived(&skipped, 240, 0));
        assert!(!arrived(&skipped, 399, 241));
        let (stop, slow_stop) = (file(0, 999), file(1, 999));
        assert!(arrived(&stop, 240, 0) && arrived(&stop, 240, 212));
        assert!(!arrived(&stop, 240, 1) && !arrived(&slow_stop, 240, 0));
    }

    #[test]
    fn what_is_left_of_a_command_is_cleared_with_a_key_the_next_one_does_not_use() {
        use Key::{Attack, Defend, Down, Jump, Up};
        let frame = FrameDef::default();
        let fresh = WorldState::new(lf2_core::Edition::Ntsd).pool.slots[0];
        let mut left = fresh;
        left.click_drj = 1;
        let clearing =
            |fighter: &Object, keys: &[Key]| clearing_key(fighter, &command("", keys, 240, &frame));
        assert_eq!(clearing(&left, &[Defend, Down, Jump]), Some(Up));
        assert_eq!(clearing(&left, &[Defend, Up, Attack]), Some(Down));
        assert_eq!(clearing(&left, &[Defend]), None);
        assert_eq!(clearing(&fresh, &[Defend, Down, Jump]), None);
    }

    #[test]
    fn the_other_fighter_only_uses_the_commands_of_its_frame() {
        let mut file = FileDef::new(1, 0);
        let struggling = FrameDef {
            hit_j: 254,
            state: STATE_WALKING,
            ..FrameDef::default()
        };
        assert!(has_commands(&struggling) && !has_commands(&FrameDef::default()));
        file.frames.upsert_frame(130, struggling, &[], &[]);
        let mut world = WorldState::new(lf2_core::Edition::Ntsd);
        world.pool.slots[0].frame_id1 = 130;
        world.pool.slots[1].frame_id1 = 130;
        let names = |player| {
            plans(&world, &file, player)
                .into_iter()
                .map(|plan| plan.name)
        };
        assert_eq!(names(1).collect::<Vec<_>>(), ["J"]);
        assert!(names(0).any(|name| name == "walk right"));
    }
}
