//! Finds out by pressing keys what a fighter can do.
//!
//! Starting from a normal opening, every pose a fighter gets into for the first time is a place to
//! try things from: the commands its frame lists and the actions of its state. Whatever that leads
//! to is tried in turn. Every tick on the way is checked.

use crate::album::{Album, Rank};
use crate::cases::Cases;
use crate::check::{Checker, Findings, Kind, Site, Subject};
use crate::expect::Common;
use crate::moves::{arrived, clearing_key, has_commands, plans, tap, Plan};
use crate::plan::{fusion_partner, Job, Start};
use crate::script::{Key, KeyEvent, Scene, Script};
use crate::session::{arena, Session, Snapshot};
use crate::trail::{hold_of, Hold, Trail};
use lf2_core::{MAX_OBJECTS, STATE_DIZZY, STATE_ICE, TYPE_CHARACTER};
use lf2_data::BackgroundDef;
use lf2_gameplay::Object;
use lf2_render::compose::ATLAS_LAYERS;
use lf2_render::{FrameComposer, ReferenceGpu, Software794x550Renderer};
use std::collections::{BTreeMap, HashSet, VecDeque};

/// A probe ends once nothing new has shown up for this long after its last key.
const QUIET_TICKS: u32 = 45;
/// The same when it has not found anything new at all.
const KNOWN_TICKS: u32 = 14;
const MAX_PROBE_TICKS: u32 = 700;
/// While the scoreboard is up after a match.
const SCOREBOARD: std::ops::Range<i32> = 101..350;
/// Poses reached later than this are not explored further.
const MAX_START_TICK: u32 = 4000;
/// How many ticks before a pose its first key may already go down.
const MAX_LEAD: usize = 3;
/// Every so many pictures one is also drawn the way a graphics card would.
const GPU_INTERVAL: usize = 40;
/// Time to daze the other fighter and grab it.
const GRAB_TICKS: u32 = 500;
/// How close to stay to somebody who is about to be dazed.
const NEAR: i32 = 60;
/// Time for the energy bar to fill up.
const REST_TICKS: u32 = 900;
/// Time to wear down a guard.
const GUARD_TICKS: u32 = 240;
/// Two fighters stay merged for 4500 ticks.
const FUSION_TICKS: u32 = 4700;
const CROWD_TICKS: u32 = 3000;
/// Enough for every part of the longest stage to run out of time. Most end long before.
const STAGE_TICKS: u32 = 60_000;

/// How a fighter is standing there, as far as it matters for what keys do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Pose {
    player: u8,
    file: u16,
    frame: u16,
    /// Kind of the held item, 0 for none.
    item: i32,
    facing: u8,
    /// Took over the looks of another fighter, or can do so again.
    copies: bool,
}

impl Pose {
    fn of(player: u8, fighter: &Object) -> Self {
        Self {
            player,
            file: fighter.file_idx.0,
            frame: fighter.frame_id1 as u16,
            item: fighter.weapon_type,
            facing: fighter.facing,
            copies: fighter.uid >= 0 || fighter.transformed_to_id >= 0,
        }
    }
}

/// A pose and how to get there.
struct Node {
    pose: Pose,
    script: Script,
    tick: u32,
}

/// How often and how a frame of an object was seen.
#[derive(Clone, Debug)]
pub struct Seen {
    pub ticks: u32,
    /// Ticks with a picture on it.
    pub visible: u32,
    pub facing: [u32; 2],
    pub first: Site,
}

/// `(object file, frame)`.
pub type FrameKey = (u32, u32);

/// A command listed by a frame, by file, frame and name.
pub type MoveKey = (u32, u32, &'static str);

#[derive(Clone, Debug)]
pub struct Tried {
    pub target: u32,
    /// Where it worked.
    pub site: Option<Site>,
    /// The most hit points it cost the other fighter there.
    pub damage: i32,
}

impl Tried {
    pub fn to(target: u32) -> Self {
        Self {
            target,
            site: None,
            damage: 0,
        }
    }

    pub fn note(&mut self, site: Site, damage: i32) {
        self.site.get_or_insert(site);
        self.damage = self.damage.max(damage);
    }
}

#[derive(Default)]
pub struct Outcome {
    pub seen: BTreeMap<FrameKey, Seen>,
    pub moves: BTreeMap<MoveKey, Tried>,
    pub trail: Trail,
    pub findings: Findings,
    pub poses: usize,
    pub probes: usize,
    pub ticks: u64,
    pub pictures: usize,
    pub gpu_pictures: usize,
    /// A stage that was not played to its end, and where it stood.
    pub unfinished: Option<String>,
}

/// Draws the current picture in software and, now and then, like a graphics card.
struct Painter {
    screen: Software794x550Renderer,
    composer: FrameComposer,
    gpu: ReferenceGpu,
    painted: usize,
    compared: usize,
}

pub struct Explorer<'a> {
    session: &'a mut Session,
    album: &'a Album,
    /// Battles for the original code to draw.
    cases: Option<&'a Cases>,
    painter: Painter,
    bg: BackgroundDef,
    checker: Checker,
    /// Which of the matches this is.
    number: usize,
    scene: Scene,
    scene_text: String,
    script: Script,
    /// What is being tried, for the reader.
    command: String,
    tick: u32,
    start: Option<Snapshot>,
    known: HashSet<Pose>,
    /// Try everything from every frame rather than once per state.
    thorough: bool,
    /// The only pose to try the commands of.
    from: Option<Start>,
    /// Plans that need no second try: by file, state, in the air or not, item, facing and name.
    settled: HashSet<(Pose, u32, &'static str, u32)>,
    queue: VecDeque<Node>,
    /// Something appeared for the first time in the current tick.
    fresh: bool,
    outcome: Outcome,
}

impl<'a> Explorer<'a> {
    pub fn new(
        session: &'a mut Session,
        album: &'a Album,
        cases: Option<&'a Cases>,
        job: &Job,
        number: usize,
    ) -> Self {
        let checker = Checker::new(session.db.clone());
        Self {
            bg: arena(&session.db).clone(),
            painter: Painter {
                screen: Software794x550Renderer::new(),
                composer: FrameComposer::new(ATLAS_LAYERS),
                gpu: ReferenceGpu::default(),
                painted: 0,
                compared: 0,
            },
            session,
            album,
            checker,
            number,
            scene_text: job.scene.to_string(),
            scene: job.scene.clone(),
            script: Script::default(),
            command: "opening".into(),
            tick: 0,
            start: None,
            known: HashSet::new(),
            thorough: job.thorough,
            from: job.from.clone(),
            cases,
            settled: HashSet::new(),
            queue: VecDeque::new(),
            fresh: false,
            outcome: Outcome::default(),
        }
    }

    /// Plays everything there is to find from the scene's opening.
    pub fn run(mut self) -> Result<Outcome, String> {
        self.session.open(&self.scene)?;
        self.bg = self.session.background().clone();
        self.start = Some(self.session.save());
        self.observe();
        if let Some(start) = self.from.take() {
            self.retry(start);
        } else if self.scene.stage.is_some() {
            if self.watch(STAGE_TICKS) {
                let part = self.session.app.world.stage_runtime.current_phase + 1;
                self.outcome.unfinished = Some(format!("{}: part {part}", self.scene));
            }
        } else if self.scene.crowd.is_some() {
            self.watch(CROWD_TICKS);
        } else if let Some(ally) = self.scene.ally {
            if fusion_partner(&self.session.db, self.scene.p1) == Some(ally) {
                self.fuse();
            } else {
                self.grab(2, [0, 1]);
            }
        } else if self.scene.item.is_none() {
            self.grab(0, [0, 1]);
            self.wear_down();
            // Being dazed and held comes with moves of its own.
            self.grab(1, [1, 0]);
        }
        while let Some(node) = self.queue.pop_front() {
            self.expand(&node, false);
        }
        self.outcome.findings = self.checker.findings;
        self.outcome.poses = self.known.len();
        self.outcome.pictures = self.painter.painted;
        self.outcome.gpu_pictures = self.painter.compared;
        Ok(self.outcome)
    }

    fn restart(&mut self) {
        if let Some(start) = &self.start {
            self.session.load(start);
        }
        self.script = Script::default();
        self.tick = 0;
        self.cut();
    }

    /// The world is about to go on from another tick than the one looked at last.
    fn cut(&mut self) {
        self.checker.cut();
        let world = &self.session.app.world;
        self.outcome.trail.resume(world, &self.session.db);
    }

    /// Plays `script` again up to tick `end` and keeps the last few states on it, newest first.
    fn return_to(&mut self, script: &Script, end: u32) -> Vec<(Snapshot, u32)> {
        self.restart();
        let mut states = Vec::with_capacity(MAX_LEAD + 1);
        for tick in 0..end {
            if tick + MAX_LEAD as u32 >= end {
                states.push((self.session.save(), tick));
            }
            self.session.press(script, tick);
            self.session.step();
        }
        states.push((self.session.save(), end));
        states.reverse();
        states
    }

    /// Tries the commands of one pose and nothing else.
    fn retry(&mut self, start: Start) {
        let slot = usize::from(start.player);
        // Some moves take more energy than there is so early, so go there once more after a rest.
        for rest in [0, REST_TICKS] {
            let (script, tick) = (start.script.later(rest), start.tick + rest);
            self.return_to(&script, tick);
            let pose = Pose::of(start.player, &self.session.app.world.pool.slots[slot]);
            self.expand(&Node { pose, script, tick }, true);
            if self.outcome.moves.values().all(|it| it.site.is_some()) {
                break;
            }
        }
        self.queue.clear();
    }

    fn expand(&mut self, node: &Node, only_commands: bool) {
        let Pose { player, .. } = node.pose;
        let states = self.return_to(&node.script, node.tick);
        let world = &self.session.app.world;
        let fighter = &world.pool.slots[usize::from(player)];
        let Some(file) = self.session.db.file(fighter.file_idx) else {
            return;
        };
        let state = file.frames.get(fighter.frame_id1 as usize);
        let Some(state) = state.map(|frame| frame.state) else {
            return;
        };
        let (file_id, frame) = (file.id, fighter.frame_id1);
        let airborne = fighter.y < 0;
        let plans = plans(world, file, player).into_iter();
        for plan in plans.filter(|plan| !only_commands || plan.target.is_some()) {
            // Which frame it is does not matter for these.
            let pose = Pose {
                frame: airborne.into(),
                ..node.pose
            };
            let settled = (pose, state, plan.name, plan.target.unwrap_or(0));
            let key = (file_id, frame, plan.name);
            let done = self.outcome.moves.get(&key);
            let done = only_commands && done.is_some_and(|tried| tried.site.is_some());
            if done || !self.thorough && self.settled.contains(&settled) {
                continue;
            }
            let mut hit = None;
            for &lead in &plan.leads {
                if let Some((state, tick)) = states.get(lead) {
                    hit = self.probe(node, state, *tick, &plan);
                }
                if hit.is_some() {
                    break;
                }
            }
            if hit.is_some() || plan.target.is_none() {
                self.settled.insert(settled);
            }
            if let Some(target) = plan.target {
                let tried = self.outcome.moves.entry(key).or_insert(Tried::to(target));
                if let Some((site, damage)) = hit {
                    tried.note(site, damage);
                }
            }
        }
    }

    /// Follows `plan` from a state on the way to `node`. Returns where its target came up and what
    /// the other fighter lost from there on.
    fn probe(
        &mut self,
        node: &Node,
        from: &Snapshot,
        tick: u32,
        plan: &Plan,
    ) -> Option<(Site, i32)> {
        let player = node.pose.player;
        let opponent = usize::from(player != 1);
        self.session.load(from);
        self.script = node.script.before(tick);
        let fighter = &self.session.app.world.pool.slots[usize::from(player)];
        let file = self.session.db.file(fighter.file_idx);
        let (file, frame) = (file.map_or(0, |file| file.id), node.pose.frame);
        let spare = clearing_key(fighter, plan);
        self.command = format!("P{} {file}:{frame} {}", player + 1, plan.name);
        self.tick = tick;
        self.cut();
        self.outcome.probes += 1;
        // A key still down from the way here has to come up before it counts as pressed again.
        let mut delay = 0;
        for key in Key::ALL {
            if self.session.is_held(usize::from(player), key) {
                self.press(player, key, false);
                let wanted = plan.keys.iter().any(|&(at, k, _)| at == 0 && k == key);
                delay = delay.max(u32::from(wanted || spare == Some(key)));
            }
        }
        let mut keys: Vec<_> = spare.into_iter().flat_map(|key| tap(delay, key)).collect();
        delay += u32::from(spare.is_some());
        let own_keys = plan.keys.iter();
        keys.extend(own_keys.map(|&(at, key, down)| (at + delay, key, down)));
        let last_key = keys.iter().map(|&(at, ..)| at).max().unwrap_or(0);
        let mut reached = None;
        let mut quiet = 0;
        let mut found = false;
        for elapsed in 0..MAX_PROBE_TICKS {
            for &(_, key, down) in keys.iter().filter(|&&(at, ..)| at == elapsed) {
                self.hold(player, key, down);
            }
            let before = self.health(opponent);
            if !self.advance() {
                break;
            }
            if reached.is_none() && elapsed <= last_key + 2 && self.has_arrived(player, plan) {
                let site = self.site(usize::from(player));
                reached = Some((site, before));
            }
            found |= self.fresh;
            quiet = if self.fresh || self.thaws() {
                0
            } else {
                quiet + 1
            };
            let patience = if found { QUIET_TICKS } else { KNOWN_TICKS };
            if elapsed >= last_key && quiet >= patience {
                break;
            }
        }
        let left = self.health(opponent);
        reached.map(|(site, before)| (site, before - left))
    }

    fn health(&self, slot: usize) -> i32 {
        self.session.app.world.pool.slots[slot].hp
    }

    fn has_arrived(&self, player: u8, plan: &Plan) -> bool {
        let fighter = &self.session.app.world.pool.slots[usize::from(player)];
        let file = self.session.db.file(fighter.file_idx);
        file.zip(plan.target)
            .is_some_and(|(file, target)| arrived(file, target, fighter.frame_id1))
    }

    /// Whether a fighter is frozen that has not been seen to break the ice yet.
    fn thaws(&self) -> bool {
        let pool = &self.session.app.world.pool;
        (0..2).any(|slot| {
            let fighter = &pool.slots[slot];
            let Some(file) = self.session.db.file(fighter.file_idx) else {
                return false;
            };
            let frame = file.frames.get(fighter.frame_id1 as usize);
            frame.is_some_and(|frame| {
                let after = (file.id, frame.next.unsigned_abs());
                frame.state == STATE_ICE && !self.outcome.seen.contains_key(&after)
            })
        })
    }

    fn hold(&mut self, player: u8, key: Key, down: bool) {
        if self.session.is_held(usize::from(player), key) != down {
            self.press(player, key, down);
        }
    }

    /// Lets player 1 and its ally run into each other, then waits for them to part again.
    fn fuse(&mut self) {
        self.restart();
        self.command = "merge".into();
        let ahead = self.session.app.world.pool.slots[0].x < self.session.app.world.pool.slots[2].x;
        let keys = if ahead {
            [Key::Right, Key::Left]
        } else {
            [Key::Left, Key::Right]
        };
        for tick in 0..FUSION_TICKS {
            for (player, key) in [0, 2].into_iter().zip(keys) {
                self.hold(
                    player,
                    key,
                    (2..4).contains(&tick) || (6..60).contains(&tick),
                );
            }
            if !self.advance() {
                break;
            }
        }
    }

    /// Hits the other fighter while it guards, until the guard breaks.
    fn wear_down(&mut self) {
        self.restart();
        self.command = "break the guard".into();
        for tick in 0..GUARD_TICKS {
            let other = &self.session.app.world.pool.slots[1];
            let guards = matches!(other.frame_id1, 110..=112);
            self.hold(1, Key::Defend, guards || tick % 4 < 2);
            self.approach([0, 1], tick, false);
            if !self.advance() {
                break;
            }
        }
    }

    /// Walks up to the other fighter and punches it, or walks into it when `into` is set.
    fn approach(&mut self, [player, other]: [u8; 2], tick: u32, into: bool) {
        let apart = self.follow([player, other], if into { -1 } else { 45 });
        let punch = !into && apart <= 70 && tick.is_multiple_of(3);
        self.hold(player, Key::Attack, punch);
    }

    /// Walks towards the other fighter while it is farther away than `gap`. Returns how far it is.
    fn follow(&mut self, [player, other]: [u8; 2], gap: i32) -> i32 {
        let slots = [player, other].map(usize::from);
        let [me, other] = slots.map(|slot| self.session.app.world.pool.slots[slot].x);
        let apart = other - me;
        let walk = apart.abs() > gap;
        self.hold(player, Key::Left, walk && apart <= 0);
        self.hold(player, Key::Right, walk && apart > 0);
        apart.abs()
    }

    /// Has `puncher` punch the victim until it is dazed, then the catcher walks into it.
    fn grab(&mut self, puncher: u8, [catcher, victim]: [u8; 2]) {
        self.restart();
        self.command = "daze and grab".into();
        for tick in 0..GRAB_TICKS {
            let world = &self.session.app.world;
            if world.pool.slots[usize::from(catcher)].cpoint_catcher == i32::from(victim) {
                break;
            }
            let other = &world.pool.slots[usize::from(victim)];
            let file = self.session.db.file(other.file_idx);
            let frame = file.and_then(|file| file.frames.get(other.frame_id1 as usize));
            let dazed = frame.is_some_and(|frame| frame.state == STATE_DIZZY);
            if puncher != catcher {
                if dazed {
                    for key in Key::ALL {
                        self.hold(puncher, key, false);
                    }
                } else {
                    // Nobody stays dazed for long enough to walk there first.
                    self.follow([catcher, victim], NEAR);
                }
            }
            let walker = if dazed { catcher } else { puncher };
            self.approach([walker, victim], tick, dazed);
            if !self.advance() {
                break;
            }
        }
    }

    fn press(&mut self, player: u8, key: Key, down: bool) {
        self.script.0.push(KeyEvent {
            tick: self.tick,
            player,
            key,
            down,
        });
        self.session.set_key(usize::from(player), key, down);
    }

    /// Looks on without trying any keys. Tells whether the match is still going on after `ticks`.
    fn watch(&mut self, ticks: u32) -> bool {
        self.command = "computer players".into();
        let goes_on = (0..ticks).all(|_| self.advance());
        self.queue.clear();
        goes_on
    }

    /// Plays one tick and checks it. Returns `false` once the match is over.
    fn advance(&mut self) -> bool {
        self.session.step();
        self.tick += 1;
        self.outcome.ticks += 1;
        if !self.session.in_battle() {
            return false;
        }
        self.observe();
        true
    }

    fn site(&self, slot: usize) -> Site {
        Site {
            scene: self.scene_text.clone(),
            script: self.script.to_string(),
            tick: self.tick,
            slot,
            command: self.command.clone(),
        }
    }

    fn observe(&mut self) {
        self.fresh = false;
        let (scene, script, tick) = (&self.scene_text, &self.script, self.tick);
        let command = &self.command;
        let site = |slot| Site {
            scene: scene.clone(),
            script: script.to_string(),
            tick,
            slot,
            command: command.clone(),
        };
        let app = &mut self.session.app;
        let expected = self.checker.look(app, &self.bg, &site);
        self.outcome.trail.look(&app.world, &self.session.db, &site);
        if let Some(cases) = self.cases {
            let common = Common::load(&mut app.renderer.cache, &app.vfs, &self.bg);
            let is_sheet = |id| self.checker.is_sheet(&app.renderer.cache, id);
            let (world, db) = (&app.world, &self.session.db);
            cases
                .add(world, db, &app.renderer, &common, &expected, is_sheet)
                .expect("write cases");
        }
        let scoreboard = SCOREBOARD.contains(&app.world.round_counter);
        let mut painted = false;
        for (i, (slot, body)) in expected.bodies.iter().enumerate() {
            let object = &app.world.pool.slots[*slot];
            let Some(file) = self.session.db.file(object.file_idx) else {
                continue;
            };
            let key = (file.id, object.frame_id1);
            let seen = self.outcome.seen.entry(key).or_insert_with(|| {
                self.fresh = true;
                Seen {
                    ticks: 0,
                    visible: 0,
                    facing: [0; 2],
                    first: site(*slot),
                }
            });
            seen.ticks += 1;
            seen.facing[usize::from(object.facing & 1)] += 1;
            let Ok(body) = body else {
                continue;
            };
            seen.visible += 1;
            let mut rank = Rank {
                covered: scoreboard,
                other: *slot != 0 || file.id != self.scene.p1,
                number: self.number,
            };
            if !self.album.wants(key, rank, body) {
                continue;
            }
            let above = expected.bodies[i + 1..].iter();
            let above = above.filter_map(|(_, body)| body.as_ref().ok());
            rank.covered |= self.checker.hidden(&app.renderer.cache, body, above);
            if self.album.wants(key, rank, body) {
                if !painted {
                    painted = true;
                    app.renderer.render_to_software(&mut self.painter.screen);
                    self.painter.painted += 1;
                }
                let state = file.frames.get(object.frame_id1 as usize);
                let state = state.map_or(0, |frame| frame.state);
                self.album.add(key, rank, body, state, &self.painter.screen);
            }
        }
        if painted && self.painter.painted % GPU_INTERVAL == 1 {
            self.compare_gpu();
        }
        self.note_poses();
    }

    fn compare_gpu(&mut self) {
        let renderer = &self.session.app.renderer;
        let painter = &mut self.painter;
        painter.compared += 1;
        let commands = renderer.commands();
        let result = painter
            .gpu
            .render(&mut painter.composer, commands, &renderer.cache);
        let screen = painter.screen.as_rgba_bytes();
        let (wrong, detail) = match result {
            Ok(bytes) => {
                let pixels = bytes.chunks_exact(4).zip(screen.chunks_exact(4));
                let wrong = pixels.filter(|(a, b)| a[..3] != b[..3]).count();
                (wrong, format!("{wrong} 个像素不同"))
            }
            Err(problem) => (1, problem.to_string()),
        };
        if wrong > 0 {
            let subject = Subject {
                kind: Kind::Gpu,
                file: self.scene.p1,
                frame: self.session.app.world.pool.slots[0].frame_id1,
                other: 0,
            };
            let site = self.site(0);
            let site = |_| site.clone();
            self.checker
                .report(subject, 0, wrong as i32, || detail, &site);
        }
    }

    /// Queues poses the fighters are in for the first time.
    fn note_poses(&mut self) {
        let world = &self.session.app.world;
        for player in 0..3u8 {
            let slot = usize::from(player);
            if slot >= MAX_OBJECTS || !world.pool.exists[slot] {
                continue;
            }
            let fighter = &world.pool.slots[slot];
            let Some(file) = self.session.db.file(fighter.file_idx) else {
                continue;
            };
            // The other fighter only gets to act while it is falling or held.
            let falling = matches!(fighter.frame_id1, 182 | 188);
            let frame = file.frames.get(fighter.frame_id1 as usize);
            let struggles = hold_of(world, slot) == Hold::Held && frame.is_some_and(has_commands);
            let picking_up =
                self.scene.item.is_none() || fighter.weapon_type != 0 || self.known.is_empty();
            let subject = if player == 0 {
                picking_up
            } else {
                falling || struggles
            };
            if file.obj_type != TYPE_CHARACTER || !subject || fighter.hp <= 0 {
                continue;
            }
            let pose = Pose::of(player, fighter);
            if self.known.insert(pose) && self.tick <= MAX_START_TICK {
                self.fresh = true;
                self.queue.push_back(Node {
                    pose,
                    script: self.script.clone(),
                    tick: self.tick,
                });
            }
        }
    }
}
