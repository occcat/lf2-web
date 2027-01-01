//! Decoding everything a battle needs before it starts.
//!
//! [`Lf2App::enter_battle_from_loading`] sets the match up as always and then calls
//! [`Lf2App::begin_battle_prewarm`]. If anything the match may use is not decoded yet, the Loading
//! scene stays up and [`Lf2App::tick_loading`] works through it in slices, one per frame. The
//! simulation does not move meanwhile, so the match itself is the same with or without it.
//!
//! With files that arrive on demand, the Loading scene also waits for those that are missing, but it
//! only decodes what the match begins with. See [`crate::on_demand`].
//!
//! Hosts that step ticks themselves (tests, QA) leave this off and decode on first use.

use crate::engine::Lf2App;
use crate::ice;
use crate::on_demand::LateAsset;
use crate::scenes::SceneId;
use crate::stage_hud::{LETTERS, SURVIVAL_LETTERS};
use lf2_audio::unpacked_wav_len;
use lf2_core::{
    to_lower_posix_path, FileIdx, GameMode, MAX_BMP_SHEETS, MAX_OBJECTS, TYPE_CHARACTER,
};
use lf2_data::{phase_spawns, stage_chain, AssetDb, BackgroundDef, PrewarmSeeds, PrewarmSet};
use std::collections::VecDeque;

/// Fixed pictures of the battle screen, with their colour key flag, in drawing order.
const BATTLE_TEXTURES: [(&str, bool); 14] = [
    ("SHADOW1.bmp", true),
    ("BARS.bmp", false),
    ("SPARK.bmp", true),
    ("FRAME.bmp", false),
    ("PAUSE.bmp", true),
    ("DEMO.bmp", true),
    ("SCORE_BOARD1.bmp", false),
    ("SCORE_BOARD2.bmp", false),
    ("SCORE_BOARD3.bmp", false),
    ("SCORE_BOARD4.bmp", false),
    ("WIN_ALIVE.bmp", false),
    ("WIN_DEAD.bmp", false),
    ("LOSE_DEAD.bmp", false),
    ("ENDING.bmp", false),
];

/// The built-in arena is drawn from these instead of its layer list.
const DEFAULT_ARENA_TEXTURES: [&str; 3] = ["BACK99_1.bmp", "BACK99_2.bmp", "BACK99_3.bmp"];

/// Where the pictures are that any battle may show apart from its objects and its arena.
pub(crate) fn battle_pictures() -> impl Iterator<Item = String> {
    let names = BATTLE_TEXTURES.iter().map(|(name, _)| name);
    let names = names.chain(&DEFAULT_ARENA_TEXTURES);
    let paths = names.map(|name| to_lower_posix_path(&format!("data/ui/{name}")));
    paths.chain([LETTERS, SURVIVAL_LETTERS].map(to_lower_posix_path))
}

/// Survival waves repeat their line-up from here on.
pub(crate) const LAST_DISTINCT_SURVIVAL_WAVE: u32 = 50;

/// Work done per frame while a battle is running: sheets to rebuild after switching edge
/// smoothing, and the music of the next chapter online. About a millisecond in the browser.
const BACKGROUND_PIXELS_PER_FRAME: i64 = 256 * 1024;

/// What a byte of WAV data costs to decode, in decoded pixels. On average a packed one costs about
/// half as much as a packed pixel. With the Wasm build the longest track takes about ten
/// milliseconds, nearly all of it for unpacking, so no sound is spread over several frames.
const PIXELS_PER_WAV_BYTE: u64 = 1;

/// Work allowed per Loading frame. The engine has no clock of its own, so the amount follows the
/// time between frames: more as long as frames come quickly, less once they are late.
#[derive(Clone, Debug)]
struct FrameBudget {
    pixels: i64,
}

impl FrameBudget {
    const MIN: i64 = 128 * 1024;
    const MAX: i64 = 16 * 1024 * 1024;
    const EARLY_MS: f64 = 25.0;
    const LATE_MS: f64 = 40.0;
    /// Longer gaps mean that the page was hidden, not that the work took long.
    const HIDDEN_MS: f64 = 250.0;

    fn next(&mut self, since_last_frame_ms: f64) -> i64 {
        if since_last_frame_ms < Self::EARLY_MS {
            self.pixels = (self.pixels * 5 / 4).min(Self::MAX);
        } else if (Self::LATE_MS..Self::HIDDEN_MS).contains(&since_last_frame_ms) {
            self.pixels = (self.pixels * 3 / 4).max(Self::MIN);
        }
        self.pixels
    }
}

/// Progress of decoding the assets of the current battle.
#[derive(Clone, Debug)]
pub struct BattlePrewarm {
    pub(crate) enabled: bool,
    /// The battle is set up and waits behind the Loading scene.
    waiting: bool,
    /// Item sounds still to decode, with their cost in pixels.
    sounds: VecDeque<(u32, u64)>,
    /// How many of them, from the front, the waiting match cannot begin without.
    urgent_sounds: usize,
    /// All the work of the Loading scene, in pixels, or in files that arrive on demand.
    total: u64,
    budget: FrameBudget,
    pulse_ms: f64,
    /// A new stage chapter began and may need more.
    pub(crate) chapter_changed: bool,
    /// Stage the music was last looked up for.
    music_stage: u32,
    /// A tick has run since background work was last done.
    pub(crate) ticked: bool,
}

impl BattlePrewarm {
    pub(crate) fn new() -> Self {
        Self {
            enabled: false,
            waiting: false,
            sounds: VecDeque::new(),
            urgent_sounds: 0,
            total: 0,
            budget: FrameBudget {
                pixels: 1024 * 1024,
            },
            pulse_ms: 0.0,
            chapter_changed: false,
            music_stage: 0,
            ticked: false,
        }
    }

    #[inline]
    pub(crate) fn is_waiting(&self) -> bool {
        self.waiting
    }

    /// Moves the sounds the waiting match cannot begin without to the front.
    pub(crate) fn put_sounds_first(&mut self, is_urgent: impl Fn(u32) -> bool) {
        let sounds = std::mem::take(&mut self.sounds).into_iter();
        let (urgent, others): (Vec<_>, Vec<_>) = sounds.partition(|&(id, _)| is_urgent(id));
        self.urgent_sounds = urgent.len();
        self.sounds.extend(urgent.into_iter().chain(others));
    }
}

impl Lf2App {
    /// Whether a battle is set up but still loading its assets.
    #[inline]
    pub fn is_prewarming(&self) -> bool {
        self.prewarm.waiting
    }

    /// Switches decoding ahead of battles on or off. Off, everything decodes on first use.
    pub fn set_prewarm_enabled(&mut self, enabled: bool) {
        self.prewarm.enabled = enabled;
        if !enabled {
            self.finish_loading();
        }
    }

    /// Queues what the battle just set up may need and shows the Loading scene until it is ready.
    /// A match whose assets are all decoded already, such as a rematch, continues right away.
    pub(crate) fn begin_battle_prewarm(&mut self) {
        self.cancel_prewarm();
        if !self.prewarm.enabled {
            return;
        }
        self.request_battle_assets();
        if self.on_demand.is_on() {
            self.plan_match();
            self.wait_for_required();
            return;
        }
        let work = self.prewarm_work_left();
        if work == 0 {
            // Only names without a file are left; settle them now.
            self.prewarm_slice(1);
            return;
        }
        self.show_loading(work);
    }

    pub(crate) fn show_loading(&mut self, work: u64) {
        self.prewarm.total = work;
        self.prewarm.waiting = true;
        self.router.scene = SceneId::Loading;
        self.update_loading_text();
        self.request_redraw();
    }

    /// Forgets pending work, e.g. because the match is over.
    pub(crate) fn cancel_prewarm(&mut self) {
        self.prewarm.waiting = false;
        self.prewarm.chapter_changed = false;
        self.prewarm.sounds.clear();
        self.prewarm.urgent_sounds = 0;
        self.on_demand.forget_match();
        self.renderer.cache.cancel_requests();
    }

    /// Lets the waiting battle begin. Anything not decoded by now decodes on first use.
    pub(crate) fn finish_loading(&mut self) {
        if std::mem::take(&mut self.prewarm.waiting) {
            self.router.scene = SceneId::Battle;
            self.request_redraw();
            self.router.input.clear_fkey_latches();
        }
    }

    /// One frame of the Loading scene. Returns `true` while the battle has to keep waiting.
    pub(crate) fn tick_loading(&mut self, dt_ms: f64) -> bool {
        let budget = self.prewarm.budget.next(dt_ms);
        self.prewarm_slice(budget);
        let ready = if self.on_demand.is_on() {
            self.work_before_match() == 0
        } else {
            self.prewarm.sounds.is_empty() && !self.renderer.cache.has_requests()
        };
        if ready {
            self.finish_loading();
            return false;
        }
        self.prewarm.pulse_ms += dt_ms;
        if self.prewarm.pulse_ms >= f64::from(lf2_core::TICK_STEP_BATTLE_MS) {
            self.prewarm.pulse_ms = 0.0;
            self.loading_state.step_pulse();
            self.update_loading_text();
            self.request_redraw();
        }
        true
    }

    /// Work left over while a battle runs: sheets being rebuilt after switching edge smoothing,
    /// the assets of a stage chapter that has just begun, and the music of the next one online.
    pub(crate) fn prewarm_during_battle(&mut self) {
        if std::mem::take(&mut self.prewarm.chapter_changed) && self.in_battle() {
            self.begin_battle_prewarm();
        }
        // Displays may refresh many times per tick, but the work is meant for one.
        if self.prewarm.waiting || !std::mem::take(&mut self.prewarm.ticked) {
            return;
        }
        let stage = self.world.stage_runtime.current_stage_id;
        if self.prewarm.enabled && self.in_battle() && self.prewarm.music_stage != stage {
            self.prewarm.music_stage = stage;
            if let Some(db) = self.db.clone() {
                let stages = self.upcoming_stages(&db);
                for sound_id in self.upcoming_music(&db, &stages) {
                    self.queue_sound(sound_id);
                }
            }
        }
        if self.renderer.cache.has_requests() || !self.prewarm.sounds.is_empty() {
            self.prewarm_slice(BACKGROUND_PIXELS_PER_FRAME);
        }
    }

    /// Music that `stages` start by themselves, up to the opening of the next chapter. A chapter
    /// has up to 4 MB of it, all five together about 13 MB.
    ///
    /// Fighters never start music. The one exception brings a jukebox with every track there is,
    /// about 27 MB, and the player picks one by hitting it. Those tracks decode when picked, which
    /// takes one or two milliseconds.
    fn upcoming_music(&self, db: &AssetDb, stages: &[u32]) -> Vec<u32> {
        let chapter = |sid: &u32| sid / 10;
        let opening = stages
            .iter()
            .position(|sid| chapter(sid) != chapter(&stages[0]));
        let soon = &stages[..opening.map_or(stages.len(), |at| at + 1)];
        let is_fighter = |id| {
            let file = db.file_by_id(id);
            file.is_some_and(|(_, file)| file.obj_type == TYPE_CHARACTER)
        };
        let phases = soon.iter().filter_map(|&sid| db.stages.get(sid));
        let spawns = phases.flat_map(|st| &st.phases).flat_map(phase_spawns);
        let seeds = PrewarmSeeds {
            spawns: spawns.filter(|&(id, _)| !is_fighter(id)).collect(),
            ..Default::default()
        };
        let sounds = PrewarmSet::compute(db, &seeds).sounds.into_iter();
        sounds
            .filter(|&id| self.audio.is_kate_music_track_id(id))
            .collect()
    }

    /// Has something decoded ahead of use, or as soon as its file is there.
    pub(crate) fn want(&mut self, asset: LateAsset) {
        match asset {
            LateAsset::Texture { path, color_key } => self.want_texture(&path, color_key),
            LateAsset::Sheet { file, sheet } => {
                if let Some(db) = self.db.clone() {
                    self.want_sheet(&db, file, sheet);
                }
            }
            LateAsset::Sound { id } => self.queue_sound(id),
        }
    }

    fn want_texture(&mut self, path: &str, color_key: bool) {
        let late = || LateAsset::Texture {
            path: path.to_string(),
            color_key,
        };
        if !self.on_demand.defer(&self.vfs, path, late) {
            let cache = &mut self.renderer.cache;
            cache.request_texture(&self.vfs, path, color_key);
        }
    }

    fn want_sheet(&mut self, db: &AssetDb, idx: FileIdx, sheet: usize) {
        let Some(file) = db.file(idx) else {
            return;
        };
        let path = file.sheets.get(sheet).map_or("", |desc| &desc.path);
        let late = || LateAsset::Sheet { file: idx, sheet };
        if !self.on_demand.defer(&self.vfs, path, late) {
            self.renderer.cache.request_sheet(&self.vfs, file, sheet);
        }
    }

    /// The sounds still to decode. One without a file of its own has no name.
    pub(crate) fn queued_sounds(&self) -> impl Iterator<Item = &str> {
        let sounds = self.prewarm.sounds.iter();
        sounds.map(|&(id, _)| self.audio.sound_path(id).unwrap_or_default())
    }

    fn queue_sound(&mut self, sound_id: u32) {
        let path = self.audio.sound_path(sound_id).unwrap_or_default();
        let late = || LateAsset::Sound { id: sound_id };
        if self.on_demand.defer(&self.vfs, path, late) {
            return;
        }
        let queued = self.prewarm.sounds.iter().any(|&(id, _)| id == sound_id);
        if !queued && !self.audio.has_sample(sound_id) {
            let bytes = self.audio.item_sound_bytes(&self.vfs, sound_id);
            let cost = bytes.map_or(0, unpacked_wav_len) as u64 * PIXELS_PER_WAV_BYTE;
            self.prewarm.sounds.push_back((sound_id, cost));
        }
    }

    pub(crate) fn prewarm_slice(&mut self, mut budget: i64) {
        // The match waits for these, so they do not queue up behind the pictures of later waves.
        while budget > 0 && self.prewarm.urgent_sounds > 0 {
            self.prewarm.urgent_sounds -= 1;
            self.prewarm_sound(&mut budget);
        }
        self.renderer.cache.build_requested(&self.vfs, &mut budget);
        while budget > 0 && !self.prewarm.sounds.is_empty() {
            self.prewarm_sound(&mut budget);
        }
    }

    fn prewarm_sound(&mut self, budget: &mut i64) {
        if let Some((sound_id, cost)) = self.prewarm.sounds.pop_front() {
            // Does nothing if the sound was played meanwhile or has no usable file.
            self.audio.ensure_item_sound(&self.vfs, sound_id);
            *budget -= cost as i64;
        }
    }

    fn prewarm_work_left(&self) -> u64 {
        let sounds: u64 = self.prewarm.sounds.iter().map(|&(_, cost)| cost).sum();
        self.renderer.cache.requested_pixels() + sounds
    }

    fn update_loading_text(&mut self) {
        if self.on_demand.is_on() {
            let text = self.on_demand_loading_text(self.prewarm.total);
            self.loading_state.set_filename(text);
            return;
        }
        let left = self.prewarm_work_left();
        // Switching edge smoothing while loading adds work.
        self.prewarm.total = self.prewarm.total.max(left).max(1);
        let percent = 100 - left * 100 / self.prewarm.total;
        let sound = || self.audio.sound_path(self.prewarm.sounds.front()?.0);
        let path = self.renderer.cache.requested_path().or_else(sound);
        let name = path.and_then(|p| p.rsplit(['/', '\\']).next());
        let text = format!("{percent:>3}% {}", name.unwrap_or_default());
        self.loading_state.set_filename(text);
    }

    fn request_battle_assets(&mut self) {
        let Some(db) = self.db.clone() else {
            return;
        };
        let stages = self.upcoming_stages(&db);
        let set = PrewarmSet::compute(&db, &self.battle_seeds(&stages));
        self.renderer.cache.unpin_all();

        // A texture first loaded with one colour key flag keeps it, so the order has to be the
        // one the battle screen would load them in.
        let current = db
            .background_by_id(self.active_bg_id)
            .or_else(|| db.backgrounds.get(self.world.bg_index))
            .unwrap_or(&db.default_arena);
        let later = stages.iter().filter_map(|&sid| stage_background(&db, sid));
        for bg in std::iter::once(current).chain(later) {
            if bg.id != 99 && !bg.layers.is_empty() {
                for layer in bg.layers.iter().filter(|l| !l.is_rect) {
                    self.want_texture(&layer.path, layer.transparency != 0);
                }
            } else {
                for name in DEFAULT_ARENA_TEXTURES {
                    self.want_texture(name, true);
                }
            }
            self.want_texture(&bg.shadow_path, true);
        }
        for (name, color_key) in BATTLE_TEXTURES {
            self.want_texture(name, color_key);
        }
        if self.world.mode == GameMode::Stage {
            self.want_texture(LETTERS, true);
            self.want_texture(SURVIVAL_LETTERS, true);
        }
        self.prewarm.music_stage = self.world.stage_runtime.current_stage_id;
        let music = self.upcoming_music(&db, &stages);
        self.want_objects(&db, &set, &music);
    }

    /// Queues the pictures and sounds of `set`, and of the music in it only what is in `music`.
    pub(crate) fn want_objects(&mut self, db: &AssetDb, set: &PrewarmSet, music: &[u32]) {
        for file in set.files.iter().filter_map(|&idx| db.file(idx)) {
            if file.small != "none" {
                self.want_texture(&file.small, false);
            }
        }
        for &(idx, sheet) in set.sheets.iter().filter(|s| s.1 < MAX_BMP_SHEETS) {
            self.want_sheet(db, idx, sheet);
        }
        for (idx, sheet) in ice::sheets(db, set.files.iter().copied()) {
            self.want_sheet(db, idx, sheet);
        }
        for sound_id in set.sounds.iter().chain(music).copied() {
            if music.contains(&sound_id) || !self.audio.is_kate_music_track_id(sound_id) {
                self.queue_sound(sound_id);
            }
        }
    }

    /// The stages to load for: up to the end of the running chapter. The next chapter gets a
    /// Loading scene of its own, except online, where nobody can wait for a single player.
    fn upcoming_stages(&self, db: &AssetDb) -> Vec<u32> {
        if self.world.mode != GameMode::Stage {
            return Vec::new();
        }
        let current = self.world.stage_runtime.current_stage_id;
        let mut chain = stage_chain(&db.stages, current);
        if !self.is_online() {
            chain.retain(|sid| sid / 10 == current / 10);
        }
        chain
    }

    fn battle_seeds(&self, stages: &[u32]) -> PrewarmSeeds {
        let world = &self.world;
        let present = (0..MAX_OBJECTS).filter(|&i| world.pool.exists[i]);
        let mut spawns = Vec::new();
        if world.mode == GameMode::Battle {
            let units = world.battle_hud_ctx.unit_ids.iter();
            let ids = units.filter_map(|&id| u32::try_from(id).ok());
            spawns.extend(ids.filter(|&id| id > 0).map(|id| (id, 0)));
        }
        if world.is_survival_stage {
            for wave in 1..=LAST_DISTINCT_SURVIVAL_WAVE {
                let wave = world.survival_runtime.generate_wave(self.edition(), wave);
                spawns.extend(wave.spawns.iter().map(|spawn| (spawn.id, 0)));
            }
        }
        PrewarmSeeds {
            objects: present
                .map(|i| (world.pool.slots[i].file_idx, world.pool.slots[i].frame_id1))
                .collect(),
            spawns,
            stages: stages.to_vec(),
        }
    }
}

/// The arena a stage is played in, see `WorldState`'s stage-clear progression.
pub(crate) fn stage_background(db: &AssetDb, stage_id: u32) -> Option<&BackgroundDef> {
    db.backgrounds.get(stage_background_index(stage_id))
}

fn stage_background_index(stage_id: u32) -> usize {
    (stage_id / 10).min(5) as usize + 1
}

/// The arena, and its place in the list, of a match that starts with `stage_id`. Editions without a
/// Survival stage or with fewer arenas make do with another one.
pub(crate) fn first_stage_background(
    db: &AssetDb,
    stage_id: u32,
) -> Option<(usize, &BackgroundDef)> {
    let arenas = || db.backgrounds.iter().enumerate();
    let mut index = stage_background_index(stage_id);
    if stage_id >= 50 && db.stages.get(50).is_none() {
        let narrow = arenas().find(|(_, bg)| (794..=1280).contains(&bg.width));
        index = narrow.map_or(index, |(narrow, _)| narrow);
    }
    let by_index = db.backgrounds.get(index).map(|bg| (index, bg));
    by_index.or_else(|| arenas().find(|(_, bg)| bg.id == index as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_grows_while_frames_are_early_and_shrinks_when_they_are_late() {
        let mut budget = FrameBudget { pixels: 1_000_000 };
        assert_eq!(budget.next(16.7), 1_250_000);
        assert_eq!(budget.next(33.3), 1_250_000, "30 frames a second are fine");
        assert_eq!(budget.next(50.0), 937_500);
        assert_eq!(budget.next(5_000.0), 937_500, "a hidden page says nothing");
        for _ in 0..100 {
            budget.next(100.0);
        }
        assert_eq!(budget.next(100.0), FrameBudget::MIN, "always some progress");
        for _ in 0..100 {
            budget.next(1.0);
        }
        assert_eq!(budget.next(1.0), FrameBudget::MAX);
    }
}
