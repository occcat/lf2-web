//! Which files the parts of an edition need, for hosts that do not load everything at once.
//!
//! [`AssetLayers`] tells what the title screen can do without, [`battle_assets`] what a match needs
//! and in which order. Both only read the loaded data, so they work before any picture or sound is
//! there. Paths are lowercase with forward slashes, like the keys of the asset manifests. The data
//! may name files that an edition does not ship; hosts have to skip what is not in the manifest.
//!
//! See `docs/loading.md` for how a host uses this.

use crate::ice;
use crate::prewarm::{
    battle_pictures, first_stage_background, stage_background, LAST_DISTINCT_SURVIVAL_WAVE,
};
use crate::state_json::json_escape;
use lf2_audio::{is_kate_music_track_path, AudioMixer, FIXED_BATTLE_SOUND_PATHS, UI_SOUND_PATHS};
use lf2_core::{to_lower_posix_path, FileIdx, MAX_BMP_SHEETS, TYPE_CHARACTER};
use lf2_data::{phase_spawns, stage_chain, AssetDb, BackgroundDef, PrewarmSeeds, PrewarmSet};
use lf2_gameplay::SurvivalRuntime;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

/// Pictures of the menus and of the battle screen itself. They may not come late even if an object
/// or an arena happens to use one of them as well.
const SCREEN_PICTURES: &str = "data/ui/";

/// What an online room shows apart from the portraits: its page, and a fighter nobody knows.
const ROOM_PICTURES: [&str; 2] = ["data/ui/charmenu.bmp", "data/ui/rface.bmp"];

/// Survival waves go round in this many once every line-up has been seen.
const SURVIVAL_CYCLE: u32 = 10;

/// The files of an edition that the title screen can do without, with the exceptions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetLayers {
    /// Sprite sheets and sounds of all objects, layers and shadows of all arenas.
    pub late: BTreeSet<String>,
    /// The part of `late` that has to be there with the title screen all the same: portraits, the
    /// sounds of the menus and of every fight, and the effects and weapons any battle may bring.
    pub early: BTreeSet<String>,
}

impl AssetLayers {
    pub fn compute(db: &AssetDb) -> Self {
        let mut late: BTreeSet<String> = db.sound_paths.iter().map(|p| name(p)).collect();
        for file in &db.files {
            late.extend(file.sheets.iter().map(|sheet| name(&sheet.path)));
        }
        for bg in &db.backgrounds {
            late.extend(bg.layers.iter().map(|layer| name(&layer.path)));
            late.insert(name(&bg.shadow_path));
        }
        late.remove("");

        let faces = db.roster.iter().flat_map(|e| [&e.head_f, &e.head_s]);
        let faces = faces.chain(db.files.iter().flat_map(|f| [&f.head, &f.small]));
        let mut early: BTreeSet<String> = faces.map(|p| name(p)).collect();
        early.extend(AudioMixer::standing_sounds().map(|(_, path)| path.to_string()));
        let common = PrewarmSet::compute(db, &PrewarmSeeds::default());
        early.extend(paths_of(db, &common).filter(|path| !is_kate_music_track_path(path)));
        early.extend(late.iter().filter(|p| is_screen_picture(p)).cloned());
        early.retain(|path| late.contains(path));
        Self { late, early }
    }

    /// Whether a host loads `path` for a match rather than for the title screen.
    pub fn is_on_demand(&self, path: &str) -> bool {
        self.late.contains(path) && !self.early.contains(path)
    }

    /// `{"late":[..],"early":[..]}`
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"late\":");
        push_paths(&mut out, &self.late);
        out.push_str(",\"early\":");
        push_paths(&mut out, &self.early);
        out.push('}');
        out
    }
}

/// What a match is about to use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BattleQuery {
    /// Ids of the fighters, or of anything else that takes part. Unknown ones are skipped, and so
    /// is "Random", which stands for a fighter only once the match begins.
    pub objects: Vec<u32>,
    /// Id of the arena. A stage brings its own.
    pub arena: Option<i32>,
    /// Stage to start with. The stages that follow it are included.
    pub stage: Option<u32>,
    /// Wave of that stage to start with, counted from 0.
    pub first_wave: u32,
}

/// What an [`AssetGroup`] is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetGroupKind {
    /// One of [`BattleQuery::objects`] with everything it may bring along or turn into.
    Object {
        id: u32,
    },
    Arena {
        id: i32,
    },
    /// The enemies of one wave.
    Wave {
        stage: u32,
        wave: u32,
    },
    /// Music that nobody hears unless a player picks it from a jukebox that a fighter puts up.
    Jukebox,
}

/// Files that are needed together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetGroup {
    pub kind: AssetGroupKind,
    /// In the order of use. Every path is only in the first group that needs it.
    pub paths: Vec<String>,
}

/// The files of a match in the order it needs them, without those of the title screen.
///
/// First come the objects, then the arena, then wave after wave up to the end of the last chapter,
/// each new arena before its first wave. Waves that need nothing new are listed as well.
pub fn battle_assets(db: &AssetDb, layers: &AssetLayers, query: &BattleQuery) -> Vec<AssetGroup> {
    plan(db, layers, query, false).groups
}

/// The part of [`battle_assets`] that has to be there before the match or the stage begins: the
/// objects, the arena and the enemies who come first. Waves without a fighter, such as the rules
/// some editions put up, are over too soon to wait for the next one, so they do not count as one.
pub(crate) fn opening_assets(
    db: &AssetDb,
    layers: &AssetLayers,
    query: &BattleQuery,
) -> BattlePlan {
    plan(db, layers, query, true)
}

/// The groups of a match together with the object files they were found through.
pub(crate) struct BattlePlan {
    pub groups: Vec<AssetGroup>,
    pub files: BTreeSet<FileIdx>,
}

pub(crate) fn plan(
    db: &AssetDb,
    layers: &AssetLayers,
    query: &BattleQuery,
    opening_only: bool,
) -> BattlePlan {
    let mut plan = Plan::new(db, layers);
    for &id in &query.objects {
        if db.file_idx_by_id(id).is_some() {
            plan.begin(AssetGroupKind::Object { id });
            plan.add_spawn(id, 0);
        }
    }
    let arena = query.arena.and_then(|id| db.background_by_id(id));
    if let Some(bg) = arena {
        plan.add_arena(bg);
    }
    let stages = query.stage.map(|sid| stage_chain(&db.stages, sid));
    let mut stages = stages.unwrap_or_default();
    if stages.is_empty() {
        // Survival goes on without a stage of its own.
        stages.extend(query.stage.filter(|&sid| is_survival(sid)));
    }
    let mut shown = arena.map(|bg| bg.id);
    let mut first_wave = query.first_wave;
    stages.truncate(if opening_only { 1 } else { usize::MAX });
    for (n, sid) in stages.into_iter().enumerate() {
        let bg = match n {
            0 => first_stage_background(db, sid).map(|(_, bg)| bg),
            _ => stage_background(db, sid),
        };
        if let Some(bg) = bg.filter(|bg| shown != Some(bg.id)) {
            shown = Some(bg.id);
            plan.add_arena(bg);
        }
        plan.add_stage(sid, std::mem::take(&mut first_wave), opening_only);
    }
    plan.finish()
}

/// What a room asks for while the pictures and sounds of its edition are still on their way, each
/// list in the order of use. No path is in two of them. What is not named can wait until the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomAssets {
    /// What the page of the room shows, and the small portraits of a match.
    pub page: Vec<String>,
    /// What has to be there before the match begins, because online nobody waits for files after
    /// that: what every match uses, the fighters, the arena, and all of the chapter for a stage.
    pub opening: Vec<String>,
    /// The sounds of the menus, the other chapters, and then what other matches need.
    pub later: Vec<String>,
}

/// The files of a room whose next match is `query`.
pub fn room_assets(db: &AssetDb, query: &BattleQuery) -> RoomAssets {
    let layers = AssetLayers::compute(db);
    let mut listed = HashSet::new();
    let mut list = |paths: &mut dyn Iterator<Item = String>| -> Vec<String> {
        // "Random" has a picture that is not called by its path.
        let paths = paths.filter(|path| path.contains('.') && !is_kate_music_track_path(path));
        paths.filter(|path| listed.insert(path.clone())).collect()
    };
    let faces = db.roster.iter().map(|entry| name(&entry.head_f));
    let small = db.roster.iter().map(|entry| name(&entry.head_s));
    let page = ROOM_PICTURES.iter().map(|path| path.to_string());
    let page = list(&mut page.chain(faces).chain(small));

    let mut groups = battle_assets(db, &layers, query);
    groups.retain(|group| group.kind != AssetGroupKind::Jukebox);
    let other_chapters = groups.split_off(end_of_chapter(&groups, query.stage));
    let common = battle_pictures().chain(FIXED_BATTLE_SOUND_PATHS.map(str::to_string));
    let common = common.chain(layers.early.iter().cloned());
    let opening = groups.into_iter().flat_map(|group| group.paths);
    let opening = list(&mut common.chain(opening));

    // The stages before the fighters, as most of these have been chosen by then.
    let stages = BattleQuery {
        stage: Some(0),
        ..Default::default()
    };
    let fighters = BattleQuery {
        objects: db.roster.iter().map(|entry| entry.id).collect(),
        ..Default::default()
    };
    let [stages, fighters] = [stages, fighters].map(|query| battle_assets(db, &layers, &query));
    let others = [other_chapters, stages, fighters].into_iter().flatten();
    let others = others.filter(|group| group.kind != AssetGroupKind::Jukebox);
    let sounds = UI_SOUND_PATHS.iter().map(|(_, path)| path.to_string());
    let later = list(&mut sounds.chain(others.flat_map(|group| group.paths)));
    RoomAssets {
        page,
        opening,
        later,
    }
}

/// How many of `groups` come before the chapter after that of `stage`.
fn end_of_chapter(groups: &[AssetGroup], stage: Option<u32>) -> usize {
    let is_next = |group: &AssetGroup| match group.kind {
        AssetGroupKind::Wave { stage: sid, .. } => {
            stage.is_some_and(|stage| sid / 10 != stage / 10)
        }
        _ => false,
    };
    let Some(mut end) = groups.iter().position(is_next) else {
        return groups.len();
    };
    // Its arena is listed before it.
    while end > 0 && matches!(groups[end - 1].kind, AssetGroupKind::Arena { .. }) {
        end -= 1;
    }
    end
}

/// `{"groups":[{"kind":"object","id":11,"paths":[..]},..]}`
pub fn groups_to_json(groups: &[AssetGroup]) -> String {
    let mut out = String::from("{\"groups\":");
    push_groups(&mut out, groups);
    out.push('}');
    out
}

pub(crate) fn push_groups(out: &mut String, groups: &[AssetGroup]) {
    out.push('[');
    for (n, group) in groups.iter().enumerate() {
        out.push_str(if n > 0 { ",{" } else { "{" });
        let _ = match group.kind {
            AssetGroupKind::Object { id } => write!(out, "\"kind\":\"object\",\"id\":{id}"),
            AssetGroupKind::Arena { id } => write!(out, "\"kind\":\"arena\",\"id\":{id}"),
            AssetGroupKind::Wave { stage, wave } => {
                write!(out, "\"kind\":\"wave\",\"stage\":{stage},\"wave\":{wave}")
            }
            AssetGroupKind::Jukebox => write!(out, "\"kind\":\"jukebox\""),
        };
        out.push_str(",\"paths\":");
        push_paths(out, &group.paths);
        out.push('}');
    }
    out.push(']');
}

pub(crate) fn push_paths<'p>(out: &mut String, paths: impl IntoIterator<Item = &'p String>) {
    out.push('[');
    for (n, path) in paths.into_iter().enumerate() {
        let comma = if n > 0 { "," } else { "" };
        let _ = write!(out, "{comma}\"{}\"", json_escape(path));
    }
    out.push(']');
}

fn name(path: &str) -> String {
    to_lower_posix_path(path)
}

fn is_screen_picture(path: &str) -> bool {
    path.starts_with(SCREEN_PICTURES)
}

fn is_survival(stage: u32) -> bool {
    stage / 10 == 5
}

/// Sheets first, because a missing one is seen at once.
fn paths_of<'a>(db: &'a AssetDb, set: &'a PrewarmSet) -> impl Iterator<Item = String> + 'a {
    let sheets = set.sheets.iter().filter(|sheet| sheet.1 < MAX_BMP_SHEETS);
    let sheets = sheets.filter_map(|&(idx, sheet)| db.file(idx)?.sheets.get(sheet));
    let sounds = set.sounds.iter();
    let sounds = sounds.filter_map(|&id| db.sound_paths.get(id as usize));
    let paths = sheets.map(|sheet| &sheet.path).chain(sounds);
    paths.map(|path| name(path)).filter(|path| !path.is_empty())
}

struct Plan<'a> {
    db: &'a AssetDb,
    layers: &'a AssetLayers,
    groups: Vec<AssetGroup>,
    listed: HashSet<String>,
    /// What each spawn brings, because the same enemies come again and again.
    sets: HashMap<(u32, u32), PrewarmSet>,
    present: BTreeSet<FileIdx>,
    jukebox: Vec<String>,
    has_ice: bool,
}

impl<'a> Plan<'a> {
    fn new(db: &'a AssetDb, layers: &'a AssetLayers) -> Self {
        Self {
            db,
            layers,
            groups: Vec::new(),
            listed: HashSet::new(),
            sets: HashMap::new(),
            present: BTreeSet::new(),
            jukebox: Vec::new(),
            has_ice: false,
        }
    }

    fn begin(&mut self, kind: AssetGroupKind) {
        let paths = Vec::new();
        self.groups.push(AssetGroup { kind, paths });
    }

    /// Adds a file to the newest group.
    fn add(&mut self, path: String) {
        if self.layers.is_on_demand(&path) && !self.listed.contains(&path) {
            self.listed.insert(path.clone());
            if let Some(group) = self.groups.last_mut() {
                group.paths.push(path);
            }
        }
    }

    fn add_arena(&mut self, bg: &BackgroundDef) {
        self.begin(AssetGroupKind::Arena { id: bg.id });
        for layer in bg.layers.iter().filter(|layer| !layer.is_rect) {
            self.add(name(&layer.path));
        }
        self.add(name(&bg.shadow_path));
    }

    /// An object that starts in `frame`, as in [`PrewarmSeeds::spawns`].
    fn add_spawn(&mut self, id: u32, frame: u32) {
        let db = self.db;
        if self.sets.contains_key(&(id, frame)) {
            return;
        }
        let seeds = PrewarmSeeds {
            spawns: vec![(id, frame)],
            ..Default::default()
        };
        let set = PrewarmSet::compute(db, &seeds);
        // Stages play music by placing an object that sounds like it. What fighters bring is a
        // jukebox with every track there is.
        let picks_music = self.is_fighter(id);
        for path in paths_of(db, &set) {
            if picks_music && is_kate_music_track_path(&path) {
                self.jukebox.push(path);
            } else {
                self.add(path);
            }
        }
        self.present.extend(set.files.iter().copied());
        self.sets.insert((id, frame), set);
        self.add_fusion();
        self.add_ice();
    }

    /// Ids without a file stand for some fighter.
    fn is_fighter(&self, id: u32) -> bool {
        let file = self.db.file_by_id(id).map(|(_, file)| file);
        file.is_none_or(|file| file.obj_type == TYPE_CHARACTER)
    }

    /// Two fighters who may merge into a third one do not have to come from the same spawn. They have
    /// to come from the same edition, whose rules they go by.
    fn add_fusion(&mut self) {
        let db = self.db;
        let guests = (0..).map(Some).zip(&db.guests);
        for (guest, rules) in std::iter::once((None, &db.ruleset)).chain(guests) {
            let Some((a, b, result)) = rules.firzen_fusion else {
                continue;
            };
            let [a, b, result] = [a, b, result].map(|id| db.file_idx_in(guest, id));
            let is_present = |idx: Option<FileIdx>| idx.is_some_and(|i| self.present.contains(&i));
            if is_present(a) && is_present(b) && !is_present(result) {
                if let Some(file) = result.and_then(|idx| db.file(idx)) {
                    self.add_spawn(file.id, 0);
                }
            }
        }
    }

    /// The ice around those who have no picture of it, once somebody is there who can freeze them.
    fn add_ice(&mut self) {
        if self.has_ice {
            return;
        }
        for (idx, sheet) in ice::sheets(self.db, self.present.iter().copied()) {
            self.has_ice = true;
            let sheet = self.db.file(idx).and_then(|file| file.sheets.get(sheet));
            if let Some(sheet) = sheet {
                self.add(name(&sheet.path));
            }
        }
    }

    /// All waves from `first_wave` on, or only up to the first one with a fighter.
    fn add_stage(&mut self, stage: u32, first_wave: u32, opening_only: bool) {
        let db = self.db;
        let phases = db.stages.get(stage).map_or(&[][..], |st| &st.phases);
        let waves = phases.len() as u32;
        for (wave, phase) in (0..).zip(phases).skip(first_wave as usize) {
            self.begin(AssetGroupKind::Wave { stage, wave });
            let mut fighters = false;
            for (id, frame) in phase_spawns(phase) {
                self.add_spawn(id, frame);
                fighters |= self.is_fighter(id);
            }
            if wave == first_wave && db.lua_stage_ids.contains_key(&stage) {
                self.add_scripted(stage);
            }
            if opening_only && fighters {
                return;
            }
        }
        if is_survival(stage) {
            let first = first_wave.max(waves);
            let last = LAST_DISTINCT_SURVIVAL_WAVE.max(first + SURVIVAL_CYCLE);
            for wave in first..last {
                self.begin(AssetGroupKind::Wave { stage, wave });
                let line_up = SurvivalRuntime::default().generate_wave(db.edition, wave + 1);
                for spawn in &line_up.spawns {
                    self.add_spawn(spawn.id, 0);
                }
                if opening_only {
                    return;
                }
            }
        }
    }

    /// The script of a stage may bring in anything that was scripted.
    fn add_scripted(&mut self, stage: u32) {
        let seeds = PrewarmSeeds {
            stages: vec![stage],
            ..Default::default()
        };
        let set = PrewarmSet::compute(self.db, &seeds);
        for file in set.files.iter().filter_map(|&idx| self.db.file(idx)) {
            if self.db.lua_entity_ids.contains_key(&file.id) {
                self.add_spawn(file.id, 0);
            }
        }
    }

    fn finish(mut self) -> BattlePlan {
        let jukebox = std::mem::take(&mut self.jukebox);
        self.begin(AssetGroupKind::Jukebox);
        jukebox.into_iter().for_each(|path| self.add(path));
        if self
            .groups
            .last()
            .is_some_and(|group| group.paths.is_empty())
        {
            self.groups.pop();
        }
        BattlePlan {
            groups: self.groups,
            files: self.present,
        }
    }
}
