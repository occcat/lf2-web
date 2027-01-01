//! Matches whose pictures and sounds are still on their way.
//!
//! A host that loads files when they are needed names all of them once with
//! [`Lf2App::expect_files`]. From then on
//!
//! * a match starts behind the Loading scene until the files of its fighters, its arena and the
//!   first enemies are there. A stage that follows another one waits in the same way while the
//!   shutter is closed. Within a stage nothing waits, and online nothing does at all: a picture
//!   that is late is left out, a sound that is late is not played;
//! * [`Lf2App::wanted_files_json`] tells which files hold the match up and what it needs next;
//! * files that arrive during a match are decoded in slices, never while drawing.
//!
//! The simulation only stands still between two ticks, so a match is the same with or without all
//! this. Unless a host calls `expect_files`, nothing here has any effect.

use crate::asset_query::{
    opening_assets, plan, push_groups, push_paths, AssetGroup, AssetGroupKind, AssetLayers,
    BattlePlan, BattleQuery,
};
use crate::engine::Lf2App;
use crate::scenes::SceneId;
use lf2_audio::is_kate_music_track_path;
use lf2_core::{to_lower_posix_path, FileIdx, GameMode, MemoryVfs, VirtualKey, MAX_OBJECTS};
use lf2_data::{AssetDb, PrewarmSeeds, PrewarmSet};
use std::collections::{BTreeSet, HashSet};

/// Something to decode once its file is there.
#[derive(Clone, Debug)]
pub(crate) enum LateAsset {
    Texture { path: String, color_key: bool },
    Sheet { file: FileIdx, sheet: usize },
    Sound { id: u32 },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct OnDemand {
    layers: AssetLayers,
    /// Files the host brings when they are needed. None while the mode is off.
    expected: HashSet<String>,

    /// What the running match uses, in the order of use, and the object files it is known to use.
    groups: Vec<AssetGroup>,
    files: BTreeSet<FileIdx>,
    /// What has to be there before the match or the stage begins, in the order of use.
    required: Vec<String>,
    is_required: HashSet<String>,
    late: Vec<(String, LateAsset)>,
    /// The stage that `required` is for.
    stage: u32,
}

impl OnDemand {
    pub(crate) fn is_on(&self) -> bool {
        !self.expected.is_empty()
    }

    /// Whether a file of the edition is not there yet but will be.
    fn is_awaited(&self, vfs: &MemoryVfs, path: &str) -> bool {
        self.expected.contains(path) && !vfs.exists(path)
    }

    /// Keeps an asset for later if its file is still on its way.
    pub(crate) fn defer(
        &mut self,
        vfs: &MemoryVfs,
        path: &str,
        asset: impl FnOnce() -> LateAsset,
    ) -> bool {
        if !self.is_on() {
            return false;
        }
        let path = to_lower_posix_path(path);
        let is_awaited = self.is_awaited(vfs, &path);
        if is_awaited {
            self.late.push((path, asset()));
        }
        is_awaited
    }

    /// Whether a match cannot begin before `path` is decoded: it is required, or it is not brought
    /// on demand and would be decoded while drawing.
    fn holds_match(&self, path: &str) -> bool {
        let path = to_lower_posix_path(path);
        self.is_required.contains(&path) || !self.expected.contains(&path)
    }

    fn require(&mut self, paths: Vec<String>, stage: u32) {
        self.is_required = paths.iter().cloned().collect();
        self.required = paths;
        self.stage = stage;
    }

    pub(crate) fn forget_match(&mut self) {
        self.groups.clear();
        self.files.clear();
        self.require(Vec::new(), 0);
        self.late.clear();
    }
}

impl Lf2App {
    /// Names the files that this host brings when they are needed, one per line and spelled like
    /// the keys of the asset manifest. The whole manifest will do: files that the title screen
    /// needs are ignored. Returns how many were taken; with none the mode is off.
    ///
    /// A match does not wait for files that are not named. A host that fails to get one calls this
    /// again without it. Loading an edition switches the mode off.
    pub fn expect_files(&mut self, paths: &str) -> usize {
        let on_demand = &mut self.on_demand;
        let db = self.db.as_ref();
        on_demand.layers = db.map(|db| AssetLayers::compute(db)).unwrap_or_default();
        let names = paths.lines().map(|line| to_lower_posix_path(line.trim()));
        let layers = &on_demand.layers;
        on_demand.expected = names.filter(|path| layers.is_on_demand(path)).collect();
        // One that was given up may still arrive.
        let all = layers.late.difference(&layers.early).cloned();
        let sliced = all.filter(|_| !on_demand.expected.is_empty());
        self.renderer.cache.set_sliced(sliced.collect());
        on_demand.expected.len()
    }

    /// The files that have to arrive before the match or the stage begins, in the order of use.
    /// A match that runs online does not wait for them.
    pub fn missing_files(&self) -> impl Iterator<Item = &str> {
        let required = self.on_demand.required.iter();
        let missing = required.filter(|path| self.on_demand.is_awaited(&self.vfs, path));
        missing.map(String::as_str)
    }

    /// Whether the match stands still because a file is missing.
    pub fn waits_for_files(&self) -> bool {
        self.is_prewarming() && !self.is_online() && self.missing_files().next().is_some()
    }

    /// The files of [`Self::wanted_files_json`] in one list, without the music of a jukebox.
    pub fn wanted_files(&self) -> Vec<String> {
        let groups = self.on_demand.groups.iter();
        let groups = groups.filter(|group| group.kind != AssetGroupKind::Jukebox);
        let next = groups.flat_map(|group| group.paths.iter().map(String::as_str));
        let absent = next.filter(|path| self.on_demand.is_awaited(&self.vfs, path));
        let mut listed = HashSet::new();
        let paths = self.missing_files().chain(absent);
        let paths = paths.filter(|path| listed.insert(*path));
        paths.map(str::to_string).collect()
    }

    /// `{"waiting":false,"missing":[..],"next":[{"kind":"wave",..,"paths":[..]},..]}`: the
    /// [missing files](Self::missing_files), and what else of the match has not arrived.
    pub fn wanted_files_json(&self) -> String {
        let missing: Vec<String> = self.missing_files().map(str::to_string).collect();
        let mut listed: HashSet<&str> = missing.iter().map(String::as_str).collect();
        let mut next = Vec::new();
        for group in &self.on_demand.groups {
            let paths = group.paths.iter();
            let absent = paths.filter(|path| self.on_demand.is_awaited(&self.vfs, path));
            let paths: Vec<_> = absent.filter(|path| listed.insert(path)).cloned().collect();
            if !paths.is_empty() {
                let kind = group.kind;
                next.push(AssetGroup { kind, paths });
            }
        }
        let mut out = format!("{{\"waiting\":{},\"missing\":", self.waits_for_files());
        push_paths(&mut out, &missing);
        out.push_str(",\"next\":");
        push_groups(&mut out, &next);
        out.push('}');
        out
    }

    /// Looks up what the match that was just set up needs.
    pub(crate) fn plan_match(&mut self) {
        let Some(db) = self.db.clone() else {
            return;
        };
        let query = self.query_of_match(&db);
        let BattlePlan { groups, files } = plan(&db, &self.on_demand.layers, &query, false);
        self.on_demand.groups = groups;
        self.on_demand.files = files;
        self.require_opening(&db, &query);
    }

    fn query_of_match(&self, db: &AssetDb) -> BattleQuery {
        let world = &self.world;
        let present = (0..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]);
        let present = present.filter_map(|slot| db.file(world.pool.slots[slot].file_idx));
        let mut objects: Vec<u32> = present.map(|file| file.id).collect();
        if world.mode == GameMode::Battle {
            let units = world.battle_hud_ctx.unit_ids.iter();
            objects.extend(units.filter_map(|&id| u32::try_from(id).ok().filter(|&id| id > 0)));
        }
        let stage = (world.mode == GameMode::Stage).then_some(world.stage_runtime.current_stage_id);
        BattleQuery {
            objects,
            arena: stage.is_none().then_some(self.active_bg_id),
            stage,
            first_wave: world.stage_runtime.current_phase,
        }
    }

    fn require_opening(&mut self, db: &AssetDb, query: &BattleQuery) {
        let opening = opening_assets(db, &self.on_demand.layers, query);
        // Music starts by itself once it is there, so nobody has to wait for it.
        let groups = opening.groups.into_iter();
        let groups = groups.filter(|group| group.kind != AssetGroupKind::Jukebox);
        let paths = groups.flat_map(|group| group.paths);
        let paths = paths.filter(|path| !is_kate_music_track_path(path));
        let stage = query.stage.unwrap_or_default();
        self.on_demand.require(paths.collect(), stage);
    }

    /// Shows the Loading scene if anything is left to do before the match can go on.
    pub(crate) fn wait_for_required(&mut self) {
        self.put_required_first();
        // Settles names without a file, which take no time.
        self.prewarm_slice(1);
        let work = self.work_before_match();
        if work > 0 {
            self.show_loading(work as u64);
        }
    }

    /// Files and decoding that the match has to wait for. Other files of the match are decoded
    /// while it runs.
    pub(crate) fn work_before_match(&self) -> usize {
        let missing = if self.is_online() {
            0
        } else {
            self.missing_files().count()
        };
        let pictures = self.renderer.cache.requested_paths();
        let queued = pictures.chain(self.queued_sounds());
        let holds = queued.filter(|path| self.on_demand.holds_match(path));
        missing + holds.count()
    }

    fn put_required_first(&mut self) {
        let on_demand = &self.on_demand;
        let holds = |path: &str| on_demand.holds_match(path);
        self.renderer.cache.request_first(holds);
        let path = |id| self.audio.sound_path(id).unwrap_or_default();
        self.prewarm.put_sounds_first(|id| holds(path(id)));
    }

    /// Queues what was waiting for files that are there by now, or that will not come any more.
    pub(crate) fn take_up_late_assets(&mut self) {
        if self.on_demand.late.is_empty() {
            return;
        }
        let late = std::mem::take(&mut self.on_demand.late);
        let (waiting, ready): (Vec<_>, Vec<_>) = late
            .into_iter()
            .partition(|(path, _)| self.on_demand.is_awaited(&self.vfs, path));
        self.on_demand.late = waiting;
        if ready.is_empty() {
            return;
        }
        for (_, asset) in ready {
            self.want(asset);
        }
        if self.is_prewarming() {
            self.put_required_first();
        }
    }

    /// Runs after every tick of a local match: stops before a stage whose files are not there.
    pub(crate) fn hold_for_next_stage(&mut self) {
        let runtime = &self.world.stage_runtime;
        let stage = runtime.current_stage_id;
        if !self.on_demand.is_on()
            || !self.prewarm.enabled
            || self.is_online()
            || !self.in_battle()
            || self.world.mode != GameMode::Stage
            || runtime.phase_spawned
            || stage == self.on_demand.stage
        {
            return;
        }
        if std::mem::take(&mut self.prewarm.chapter_changed) {
            self.begin_battle_prewarm();
        } else if let Some(db) = self.db.clone() {
            let query = self.query_of_match(&db);
            self.require_opening(&db, &query);
            self.wait_for_required();
        }
    }

    /// Objects that nothing in the data announced, for example those that a cheat brings, are
    /// looked up when they come on.
    pub(crate) fn plan_surprises(&mut self) {
        if !self.on_demand.is_on() || self.on_demand.files.is_empty() || !self.in_battle() {
            return;
        }
        let pool = &self.world.pool;
        let present = (0..MAX_OBJECTS).filter(|&slot| pool.exists[slot]);
        let present = present.map(|slot| pool.slots[slot].file_idx);
        let is_new = |idx: &FileIdx| !self.on_demand.files.contains(idx);
        let new: BTreeSet<FileIdx> = present.filter(is_new).collect();
        let Some(db) = self.db.clone().filter(|_| !new.is_empty()) else {
            return;
        };
        for idx in new {
            self.on_demand.files.insert(idx);
            let Some(file) = db.file(idx) else {
                continue;
            };
            let query = BattleQuery {
                objects: vec![file.id],
                ..Default::default()
            };
            let found = opening_assets(&db, &self.on_demand.layers, &query);
            self.on_demand.files.extend(found.files);
            // It is on screen already, so it comes before everything that is still ahead.
            self.on_demand.groups.splice(0..0, found.groups);
            let seeds = PrewarmSeeds {
                spawns: vec![(file.id, 0)],
                ..Default::default()
            };
            self.want_objects(&db, &PrewarmSet::compute(&db, &seeds), &[]);
        }
    }

    /// `F4` and `Esc` leave a match that waits for files, which may take long.
    pub(crate) fn leave_waiting_match(&mut self, vk: u8) -> bool {
        let leaves = [VirtualKey::F4, VirtualKey::Escape].map(VirtualKey::as_u8);
        if !leaves.contains(&vk) || !self.waits_for_files() {
            return false;
        }
        self.return_to(match self.world.mode {
            GameMode::Battle => SceneId::BattleSetup,
            GameMode::Vs | GameMode::Stage => SceneId::CharSelect,
            _ => SceneId::ModeSelect,
        });
        true
    }

    /// `" 40% davis_0.bmp"`, by the number of files. The one being decoded, or else the first one
    /// that is missing.
    pub(crate) fn on_demand_loading_text(&self, total: u64) -> String {
        let left = self.work_before_match() as u64;
        let percent = 100 - (left * 100 / total.max(1)).min(100);
        let mut queued = self.renderer.cache.requested_paths();
        let decoding = queued.find(|path| self.on_demand.holds_match(path));
        let path = decoding.or_else(|| self.missing_files().next());
        let name = path.and_then(|path| path.rsplit(['/', '\\']).next());
        format!("{percent:>3}% {}", name.unwrap_or_default())
    }
}
