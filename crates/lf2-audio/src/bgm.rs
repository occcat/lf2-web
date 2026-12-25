//! Background Music state machine & WMA->MP3 command queue (`0x00401c90`..`0x004025d0`).
//!
//! Emits [`BgmCommand`] events consumed by either the Web `<audio id="bgmAudio">` bridge
//! (`__lf2BgmPlay` / `__lf2BgmStop` / `__lf2BgmPause` / `__lf2BgmVolume`) or the 64-bit
//! native `lf2-desktop` `symphonia` MP3 streamer.

use lf2_core::normalize_posix_path;
use std::collections::VecDeque;

pub const BGM_TRACK_OFF: i32 = -1;
pub const BGM_TRACK_RANDOM: i32 = 0;
pub const BGM_TRACK_MAIN: i32 = 1;
pub const BGM_TRACK_STAGE1: i32 = 2;
pub const BGM_TRACK_STAGE2: i32 = 3;
pub const BGM_TRACK_STAGE3: i32 = 4;
pub const BGM_TRACK_STAGE4: i32 = 5;
pub const BGM_TRACK_STAGE5: i32 = 6;
pub const BGM_TRACK_BOSS1: i32 = 7;
pub const BGM_TRACK_BOSS2: i32 = 8;

pub const DEFAULT_BGM_VOLUME: i32 = 80;

const TRACK_PATHS: [&str; 9] = [
    "",
    "bgm/main.wma",
    "bgm/stage1.wma",
    "bgm/stage2.wma",
    "bgm/stage3.wma",
    "bgm/stage4.wma",
    "bgm/stage5.wma",
    "bgm/boss1.wma",
    "bgm/boss2.wma",
];

const TRACK_NAMES: [&str; 9] = [
    "Random",
    "Main Theme",
    "Stage 1",
    "Stage 2",
    "Stage 3",
    "Stage 4",
    "Stage 5",
    "Boss",
    "Final Boss",
];

/// Host-facing command emitted by [`BgmController`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BgmCommand {
    Play {
        wma_path: String,
        mp3_path: String,
        volume: i32,
        looping: bool,
    },
    Stop,
    Pause(bool),
    SetVolume(i32),
}

/// Converts a legacy LF2 `.wma` track path into its normalized `.mp3` equivalent
/// (e.g. `r"bgm\stage1.wma"` -> `"bgm/stage1.mp3"`).
pub fn wma_to_mp3_path(wma_path: &str) -> String {
    let norm = normalize_posix_path(wma_path);
    if norm.len() >= 4 && norm[norm.len() - 4..].eq_ignore_ascii_case(".wma") {
        format!("{}.mp3", &norm[..norm.len() - 4])
    } else {
        norm
    }
}

/// Returns the authentic LF2 `.wma` path for track ID `1..=8`.
pub fn bgm_track_filepath(track_id: i32) -> &'static str {
    if (1..=8).contains(&track_id) {
        TRACK_PATHS[track_id as usize]
    } else {
        ""
    }
}

/// Returns the display title for a BGM track ID (`-1..=8`).
pub fn bgm_track_name(track_id: i32) -> &'static str {
    if track_id == BGM_TRACK_OFF {
        return "OFF";
    }
    if (0..=8).contains(&track_id) {
        TRACK_NAMES[track_id as usize]
    } else {
        "Unknown"
    }
}

/// Tracks BGM state (`wma_path`, `playing`, `paused`, `volume`) and queues [`BgmCommand`]s.
#[derive(Clone, Debug)]
pub struct BgmController {
    enabled: bool,
    playing: bool,
    paused: bool,
    looping: bool,
    volume: i32,
    track_id: i32,
    wma_path: String,
    saved_stage_track_path: String,
    commands: VecDeque<BgmCommand>,
}

impl Default for BgmController {
    fn default() -> Self {
        Self::new()
    }
}

impl BgmController {
    pub fn new() -> Self {
        Self {
            enabled: true,
            playing: false,
            paused: false,
            looping: true,
            volume: DEFAULT_BGM_VOLUME,
            track_id: BGM_TRACK_RANDOM,
            wma_path: String::new(),
            saved_stage_track_path: String::new(),
            commands: VecDeque::new(),
        }
    }

    #[inline]
    pub fn wma_path(&self) -> &str {
        &self.wma_path
    }

    #[inline]
    pub fn mp3_path(&self) -> String {
        wma_to_mp3_path(&self.wma_path)
    }

    #[inline]
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    #[inline]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[inline]
    pub fn is_looping(&self) -> bool {
        self.looping
    }

    #[inline]
    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    #[inline]
    pub fn volume(&self) -> i32 {
        self.volume
    }

    #[inline]
    pub fn track_id(&self) -> i32 {
        self.track_id
    }

    /// Drains all queued [`BgmCommand`]s in FIFO order.
    pub fn take_commands(&mut self) -> Vec<BgmCommand> {
        self.commands.drain(..).collect()
    }

    /// Pops the next queued [`BgmCommand`], if any.
    pub fn pop_command(&mut self) -> Option<BgmCommand> {
        self.commands.pop_front()
    }

    /// Starts playing `filepath` (`0x00402020`).
    pub fn play(&mut self, filepath: &str) -> bool {
        if !self.enabled || filepath.is_empty() {
            return false;
        }
        let norm = normalize_posix_path(filepath);
        let mp3 = wma_to_mp3_path(&norm);
        self.wma_path = norm.clone();
        self.playing = true;
        self.paused = false;
        self.commands.push_back(BgmCommand::Play {
            wma_path: norm,
            mp3_path: mp3,
            volume: self.volume,
            looping: self.looping,
        });
        true
    }

    /// Plays what the players chose for their matches. `lot` decides if that is "Random".
    pub fn play_choice(&mut self, lot: u32) {
        let track = match self.track_id {
            BGM_TRACK_RANDOM => BGM_TRACK_MAIN + (lot % 8) as i32,
            track => track,
        };
        self.play(bgm_track_filepath(track));
    }

    /// Stops playback and clears `wma_path` (`0x00402000`).
    pub fn stop(&mut self) {
        self.playing = false;
        self.paused = false;
        self.wma_path.clear();
        self.commands.push_back(BgmCommand::Stop);
    }

    /// Pauses or resumes playback without losing the current track (`Pause(true/false)`).
    pub fn set_paused(&mut self, paused: bool) {
        if paused {
            if self.playing {
                self.playing = false;
                self.paused = true;
                self.commands.push_back(BgmCommand::Pause(true));
            }
        } else if self.paused && self.enabled {
            self.playing = true;
            self.paused = false;
            self.commands.push_back(BgmCommand::Pause(false));
        }
    }

    /// Sets volume percentage (`0..=100`, `0x00401f30`).
    pub fn set_volume(&mut self, vol: i32) {
        self.volume = vol.clamp(0, 100);
        self.commands.push_back(BgmCommand::SetVolume(self.volume));
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.stop();
        }
    }

    /// Chooses the music of the next matches (`0x00402130`): nothing, a random track, or one of the
    /// tracks. It starts with the match, but silence begins at once.
    pub fn choose(&mut self, step: i32) {
        self.track_id = (self.track_id + 1 + step).rem_euclid(10) - 1;
        self.set_enabled(self.track_id != BGM_TRACK_OFF);
    }

    /// Turns the music on or off. This is all there is to choose in stage mode, where the stages
    /// bring their own.
    pub fn toggle(&mut self) {
        self.track_id = if self.track_id == BGM_TRACK_OFF {
            BGM_TRACK_RANDOM
        } else {
            BGM_TRACK_OFF
        };
        self.set_enabled(self.track_id != BGM_TRACK_OFF);
    }

    /// Plays the usual track of a stage that does not name any.
    pub fn on_stage_start(&mut self, stage_id: i32) {
        let track_path = bgm_track_filepath(BGM_TRACK_STAGE1 + (stage_id - 1).rem_euclid(5));
        self.saved_stage_track_path = track_path.to_string();
        self.play(track_path);
    }

    pub fn on_boss_spawn(&mut self, stage_id: i32) {
        let tid = if stage_id == 5 {
            BGM_TRACK_BOSS2
        } else {
            BGM_TRACK_BOSS1
        };
        self.play(bgm_track_filepath(tid));
    }

    pub fn on_boss_defeated(&mut self) {
        if !self.saved_stage_track_path.is_empty() {
            let path = self.saved_stage_track_path.clone();
            self.play(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgm_controller_tracks_state_and_emits_commands() {
        let mut bgm = BgmController::new();
        assert_eq!(wma_to_mp3_path(r"bgm\stage1.WMA"), "bgm/stage1.mp3");

        assert!(bgm.play("bgm/main.wma"));
        assert!(bgm.is_playing());
        assert_eq!(bgm.wma_path(), "bgm/main.wma");
        assert_eq!(bgm.mp3_path(), "bgm/main.mp3");

        bgm.set_volume(65);
        bgm.set_paused(true);
        assert!(!bgm.is_playing() && bgm.is_paused());
        bgm.set_paused(false);
        assert!(bgm.is_playing() && !bgm.is_paused());
        bgm.stop();
        assert!(!bgm.is_playing() && bgm.wma_path().is_empty());

        let cmds = bgm.take_commands();
        assert_eq!(
            cmds,
            vec![
                BgmCommand::Play {
                    wma_path: "bgm/main.wma".into(),
                    mp3_path: "bgm/main.mp3".into(),
                    volume: DEFAULT_BGM_VOLUME,
                    looping: true,
                },
                BgmCommand::SetVolume(65),
                BgmCommand::Pause(true),
                BgmCommand::Pause(false),
                BgmCommand::Stop,
            ]
        );
    }
}
