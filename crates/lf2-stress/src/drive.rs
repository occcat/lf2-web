//! Native runner: plays one case tick by tick and times each part from outside the engine.

use crate::frames::{CaseLog, Frame};
use crate::plan::{Action, Case, SKILL_LIMIT, SKILL_SEQUENCE};
use lf2_audio::{decode_and_resample_44k, get_fixed_sound_path, AudioMixer, NUM_FIXED_SOUNDS};
use lf2_core::{Edition, MemoryVfs, MAX_OBJECTS};
use lf2_render::{RenderCommand, Software794x550Renderer};
use lf2_wasm::{QaHost, QaSkillArgs};
use serde_json::Value;
use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::Instant;

/// Stereo frames per tick at 44.1 kHz and 30 ticks per second.
const AUDIO_FRAMES_PER_TICK: usize = 1470;
/// Splitting the raster cost takes three extra passes, so only every n-th tick pays for it.
const RASTER_SPLIT_INTERVAL: usize = 8;

/// An engine with one edition mounted.
pub struct Player {
    host: QaHost,
    scratch: Vec<u8>,
    split_target: Software794x550Renderer,
    sheet_paths: BTreeSet<String>,
}

/// Runs `f` and returns its duration in microseconds.
pub fn timed<R>(f: impl FnOnce() -> R) -> (f64, R) {
    let start = Instant::now();
    let result = f();
    (start.elapsed().as_nanos() as f64 / 1000.0, result)
}

impl Player {
    /// `vfs` must hold every file of the edition, images and sounds included.
    pub fn new(edition: Edition, vfs: MemoryVfs) -> Self {
        let mut host = QaHost::new();
        host.app.vfs = vfs;
        let loaded = host.qa_init(edition.as_index());
        assert!(loaded > 0, "[{}] edition failed to load", edition.as_str());
        let sheet_paths = host.app.db.iter().flat_map(|db| &db.files);
        let sheet_paths = sheet_paths
            .flat_map(|file| &file.sheets)
            .map(|sheet| lf2_core::to_lower_posix_path(&sheet.path))
            .collect();
        Self {
            host,
            scratch: Vec::new(),
            split_target: Software794x550Renderer::new(),
            sheet_paths,
        }
    }

    /// Plays `case` with cold texture and sound caches, as in a page that was just opened.
    pub fn run(&mut self, index: usize, case: &Case) -> (CaseLog, Vec<Frame>) {
        self.forget_decoded_assets();
        let mut textures = self.host.app.renderer.cache.last_serial();
        let (enter_us, started) = timed(|| self.enter(case));
        let mut log = CaseLog {
            case: index,
            enter_us,
            status: "completed".into(),
            ..CaseLog::default()
        };
        if let Err(reason) = started {
            log.status = reason;
            return (log, Vec::new());
        }

        let mut frames = Vec::with_capacity(case.ticks);
        let mut heard = BTreeSet::new();
        for tick in 0..case.ticks {
            let (step, running) = timed(|| self.step(case, tick));
            if !running {
                log.status = self.stop_reason(case);
                break;
            }
            frames.push(self.measure(step, tick, &mut heard, &mut textures, &mut log));
        }
        log.rows = frames.len();
        if matches!(case.action, Action::Brawl { .. }) {
            self.host.online_end();
        }
        (log, frames)
    }

    fn forget_decoded_assets(&mut self) {
        let app = &mut self.host.app;
        app.renderer.clear_textures();
        let mut audio = AudioMixer::new();
        if let Some(db) = &app.db {
            audio.set_sound_paths(db.sound_paths.clone());
        }
        app.audio = audio;
        // Menu sounds are decoded while the edition loads, not when a match starts.
        app.ui_sounds_loaded = false;
        app.ensure_ui_sounds_loaded();
    }

    fn enter(&mut self, case: &Case) -> Result<(), String> {
        match &case.action {
            Action::Skill { args, .. } => {
                let reply = self.host.qa_skill(&skill_args(args));
                let reply: Value = serde_json::from_str(&reply).unwrap_or_default();
                match reply["error"].as_str() {
                    Some(error) => Err(format!("rejected: {error}")),
                    None => Ok(()),
                }
            }
            Action::Stage {
                character,
                stage,
                seed,
            } => match self
                .host
                .qa_stage_start(*character, *stage, 1, *seed, 1, 1, 0)
            {
                0 => Err("rejected: stage".into()),
                _ => Ok(()),
            },
            Action::Brawl {
                background,
                seed,
                slots,
            } => match self.host.online_begin(0, *background, 1, *seed, 0, *slots) {
                false => Err("rejected: brawl".into()),
                true => Ok(()),
            },
        }
    }

    /// Advances one tick. Returns `false` once the match is over.
    fn step(&mut self, case: &Case, tick: usize) -> bool {
        match &case.action {
            Action::Skill { args, held } => {
                // `qa_skill` leaves a tap pending; pressing again turns it into a hold.
                if *held > 1 && (tick == 0 || tick == *held) {
                    for key in args[SKILL_SEQUENCE].as_str().unwrap_or("").bytes() {
                        if tick == 0 {
                            self.host.send_vk_down(key);
                        } else {
                            self.host.send_vk_up(key);
                        }
                    }
                }
                self.host.qa_ticks(1);
                true
            }
            Action::Stage { .. } => {
                if !self.host.stage_run.status.is_empty() {
                    return false;
                }
                black_box(self.host.qa_stage_advance(1, 0));
                true
            }
            Action::Brawl { seed, .. } => {
                let actions = [brawl_input(*seed, tick), 0, 0, 0];
                self.host.online_step(tick as u32 + 1, actions) == 1
            }
        }
    }

    fn stop_reason(&self, case: &Case) -> String {
        match case.action {
            Action::Stage { .. } => self.host.stage_run.status.clone(),
            _ => "finished".into(),
        }
    }

    fn measure(
        &mut self,
        step: f64,
        tick: usize,
        heard: &mut BTreeSet<String>,
        textures: &mut u64,
        log: &mut CaseLog,
    ) -> Frame {
        let app = &mut self.host.app;
        let (render_first, ()) = timed(|| app.render());
        let (render_again, ()) = timed(|| app.render());
        let (mix, _) = timed(|| app.mix_audio_f32(AUDIO_FRAMES_PER_TICK).len());
        let (json, _) = timed(|| black_box(app.build_state_json()).len());
        let scratch = &mut self.scratch;
        let (copy, ()) = timed(|| {
            scratch.clear();
            scratch.extend_from_slice(app.sw.as_rgba_bytes());
        });

        let ready = app.renderer.cache.ready_since(*textures);
        let new_textures = ready.len();
        // Everything on the opening screen is part of entering the match.
        if tick > 0 {
            let paths = ready.iter().map(|(_, entry)| (tick, entry.path.clone()));
            log.decoded.extend(paths);
        }
        *textures = app.renderer.cache.last_serial();
        let known_sounds = heard.len();
        let mut sound_decode = 0.0;
        for path in played_sounds(&app.audio) {
            if !heard.contains(&path) {
                if let Some(raw) = app.vfs.read_file(&path) {
                    sound_decode += timed(|| black_box(decode_and_resample_44k(raw)).is_ok()).0;
                }
                if tick > 0 {
                    log.decoded.push((tick, path.clone()));
                }
                heard.insert(path);
            }
        }
        let new_sounds = heard.len() - known_sounds;

        let [raster_background, raster_sprites, raster_overlay] =
            if tick.is_multiple_of(RASTER_SPLIT_INTERVAL) {
                self.split_raster()
            } else {
                [f32::NAN; 3]
            };
        let (objects, stuck_objects) = self.count_objects();
        Frame {
            step: step as f32,
            render_first: render_first as f32,
            render_again: render_again as f32,
            mix: mix as f32,
            json: json as f32,
            copy: copy as f32,
            raster_background,
            raster_sprites,
            raster_overlay,
            sound_decode: sound_decode as f32,
            new_textures: new_textures as f32,
            new_sounds: new_sounds as f32,
            objects: objects as f32,
            stuck_objects: stuck_objects as f32,
        }
    }

    /// Replays the frame's draw commands in three groups: arena, fighters with their effects,
    /// and everything on top (HUD, bars, name tags, text).
    fn split_raster(&mut self) -> [f32; 3] {
        let app = &self.host.app;
        let mut groups: [Vec<RenderCommand>; 3] = Default::default();
        let mut arena = true;
        for command in app.renderer.commands() {
            let group = match command {
                RenderCommand::BlitSprite { texture, alpha, .. } => {
                    let path = app.renderer.cache.get(*texture).map_or("", |e| &e.path);
                    let sprite = *alpha < 255
                        || self.sheet_paths.contains(path)
                        || path.ends_with("spark.bmp");
                    arena &= !sprite && !path.ends_with("frame.bmp");
                    match (arena, sprite) {
                        (true, _) => 0,
                        (false, true) => 1,
                        (false, false) => 2,
                    }
                }
                RenderCommand::Clear { .. } | RenderCommand::FillRect { .. } if arena => 0,
                _ => 2,
            };
            groups[group].push(command.clone());
        }
        let target = &mut self.split_target;
        groups.map(|group| timed(|| target.execute_commands(&group, &app.renderer.cache)).0 as f32)
    }

    fn count_objects(&self) -> (usize, usize) {
        let app = &self.host.app;
        let Some(db) = &app.db else { return (0, 0) };
        let mut objects = 0;
        let mut stuck = 0;
        for slot in (0..MAX_OBJECTS).filter(|&slot| app.world.pool.exists[slot]) {
            objects += 1;
            let object = &app.world.pool.slots[slot];
            let defined = db
                .file(object.file_idx)
                .is_some_and(|file| file.frames.is_present(object.frame_id1 as i32));
            stuck += usize::from(!defined);
        }
        (objects, stuck)
    }
}

fn played_sounds(audio: &AudioMixer) -> Vec<String> {
    let items = (0..lf2_audio::MAX_ITEM_SOUNDS as i32)
        .filter(|&id| audio.item_play_count(id) > 0)
        .filter_map(|id| audio.sound_path(id as u32))
        .map(str::to_string);
    let fixed = (0..NUM_FIXED_SOUNDS)
        .filter(|&id| audio.fixed_play_count(id as i32) > 0)
        .filter_map(get_fixed_sound_path)
        .map(str::to_string);
    items.chain(fixed).collect()
}

/// Packed direction and action bits for the human seat of a brawl, held for eight ticks each.
/// `tools/stress_wasm.cjs` computes the same sequence.
fn brawl_input(seed: u32, tick: usize) -> u32 {
    let mut x = seed ^ (tick as u32 / 8 + 1).wrapping_mul(0x9E37_79B9);
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x & 0xFE
}

fn skill_args(args: &[Value]) -> QaSkillArgs<'_> {
    let int = |i: usize| args.get(i).and_then(Value::as_i64).unwrap_or(0) as i32;
    QaSkillArgs {
        id: int(0),
        kind: int(1),
        from: int(2),
        trigger: int(3),
        partner: int(4),
        source: int(5),
        facing: int(6),
        y: int(7),
        grip: int(8),
        target_y: int(9),
        target_z: int(10),
        can_hit: int(11),
        moving: int(12),
        friendly: int(13),
        sequence: args
            .get(SKILL_SEQUENCE)
            .and_then(Value::as_str)
            .unwrap_or(""),
        held: int(15),
        distance: int(16),
        seed: int(17),
        limit: int(SKILL_LIMIT),
        edge_x: int(19),
        target_id: int(20),
        target_frame: int(21),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_runners_press_the_same_buttons() {
        // tests/stress_wasm.test.cjs expects the same values.
        let ticks = [0, 7, 8, 16, 599];
        assert_eq!(ticks.map(|t| brawl_input(1, t)), [56, 56, 18, 202, 160]);
        assert_eq!(
            ticks.map(|t| brawl_input(u32::MAX, t)),
            [6, 6, 44, 244, 158]
        );
    }
}
