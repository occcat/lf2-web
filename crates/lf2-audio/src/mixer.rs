//! 64-channel spatial stereo audio mixer (`0x00401970`..`0x00419e60`), dual virtual ears
//! (`screen_x = 200` and `600`), Kate WAV-as-BGM management, and `AudioRollbackTracker`
//! 8ms cosine micro-fade integration.

use crate::bgm::BgmController;
use crate::rollback::{
    cosine_fade_gain, AudioRollbackAction, AudioRollbackTracker, MICRO_FADE_FRAMES,
};
use crate::sample::PcmSample;
use crate::stream::{AudioCommand, StreamRecorder, VoiceStart};
use crate::tracked::Start;
use crate::wav::{decode_wav, WavError, TARGET_SAMPLE_RATE};
use lf2_core::{to_lower_posix_path, MemoryVfs, UiSoundId};
use std::collections::{BTreeSet, HashMap};

pub const MAX_CHANNELS: usize = 64;
pub const MAX_ITEM_SOUNDS: usize = 512;
pub const MAX_FIXED_SOUNDS: usize = 80;
pub const NUM_FIXED_SOUNDS: usize = 18;
pub const FIXED_SOUND_BASE: u32 = 600;
pub const UI_SOUND_BASE: u32 = 700;
pub const MIX_MAX_VOLUME: i32 = 128;

/// 18 fixed battle sound WAVs (`600..617`, parity `0x0041C000`).
pub const FIXED_BATTLE_SOUND_PATHS: [&str; NUM_FIXED_SOUNDS] = [
    "data/001.wav",
    "data/002.wav",
    "data/006.wav",
    "data/010.wav",
    "data/011.wav",
    "data/004.wav",
    "data/016.wav",
    "data/017.wav",
    "data/020.wav",
    "data/021.wav",
    "data/025.wav",
    "data/032.wav",
    "data/033.wav",
    "data/039.wav",
    "data/065.wav",
    "data/066.wav",
    "data/068.wav",
    "data/085.wav",
];

/// 5 authentic UI sound WAVs (`700..704`).
pub const UI_SOUND_PATHS: [(UiSoundId, &str); 5] = [
    (UiSoundId::Join, "data/m_join.wav"),
    (UiSoundId::Ok, "data/m_ok.wav"),
    (UiSoundId::Cancel, "data/m_cancel.wav"),
    (UiSoundId::Pass, "data/m_pass.wav"),
    (UiSoundId::End, "data/m_end.wav"),
];

/// Computes dual virtual ear volumes at `screen_x = 200` (left ear) and `screen_x = 600` (right ear).
///
/// Parity: `0x00416fb0` / `0x00417090`:
/// - `dist < 200 -> 100`
/// - `200..400 -> ((400 - dist) * 100) / 200`
/// - `>= 400 -> 0`
#[inline]
pub fn compute_ear_volumes(world_x: i32, camera_x: i32) -> (i32, i32) {
    let screen_x = world_x - camera_x;

    let left_dist = (screen_x - 200).abs();
    let left = if left_dist < 200 {
        100
    } else if left_dist < 400 {
        ((400 - left_dist) * 100) / 200
    } else {
        0
    };

    let right_dist = (screen_x - 600).abs();
    let right = if right_dist < 200 {
        100
    } else if right_dist < 400 {
        ((400 - right_dist) * 100) / 200
    } else {
        0
    };

    (left, right)
}

/// How a sound plays that reaches the two ears with these volumes, added up over everything that
/// asked for it in the same tick. The loudness and the shift to one side are in hundredths of a
/// decibel, a negative shift goes to the left. Nothing plays if no ear hears it.
///
/// Parity: `0x00419e60`.
#[inline]
pub fn loudness_and_pan(left: i32, right: i32) -> Option<(i32, i32)> {
    let strength = (left + right).min(100);
    (strength >= 1).then(|| ((strength - 100) * 2000 / 100, (right - left) * 1500 / 100))
}

/// How loud each side plays a sound that reaches the ears with these volumes, out of 100.
///
/// The original hands [`loudness_and_pan`] to DirectSound. There a shift makes the far side quieter
/// and leaves the near side alone. A sound at the edge of the screen is 15 dB quieter on the far
/// side, so it can still be heard there.
pub fn side_gains(left: i32, right: i32) -> Option<(i32, i32)> {
    let (loudness, pan) = loudness_and_pan(left, right)?;
    let gain = |hundredths: i32| (100.0 * 10f32.powf(hundredths as f32 / 2000.0)).round() as i32;
    Some((gain(loudness - pan.max(0)), gain(loudness + pan.min(0))))
}

/// Returns true if `path` identifies a Kate WAV-as-BGM track (`data/m_`, `data/mn`, `data/mg`),
/// excluding `data/m_none.wav` and the 5 UI sound WAVs (`m_join`, `m_ok`, `m_cancel`, `m_pass`, `m_end`).
pub fn is_kate_music_track_path(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let s = to_lower_posix_path(path);
    if matches!(
        s.as_str(),
        "data/m_none.wav"
            | "data/m_join.wav"
            | "data/m_ok.wav"
            | "data/m_cancel.wav"
            | "data/m_pass.wav"
            | "data/m_end.wav"
    ) {
        return false;
    }
    s.starts_with("data/m_") || s.starts_with("data/mn") || s.starts_with("data/mg")
}

/// Returns the fixed battle sound path for `index in 0..18`.
pub fn get_fixed_sound_path(index: usize) -> Option<&'static str> {
    FIXED_BATTLE_SOUND_PATHS.get(index).copied()
}

/// Returns the UI sound path for a [`UiSoundId`].
pub fn get_ui_sound_path(id: UiSoundId) -> &'static str {
    match id {
        UiSoundId::Join => "data/m_join.wav",
        UiSoundId::Ok => "data/m_ok.wav",
        UiSoundId::Cancel => "data/m_cancel.wav",
        UiSoundId::Pass => "data/m_pass.wav",
        UiSoundId::End => "data/m_end.wav",
    }
}

#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct ActiveChannel {
    pub(crate) sound_id: u32,
    pub(crate) frame_cursor: usize,
    pub(crate) active: bool,
    pub(crate) looping: bool,
    pub(crate) volume: i32,
    pub(crate) left_gain: i32,
    pub(crate) right_gain: i32,
    pub(crate) voice_id: u32,
    /// When `fade_total > 0`, channel is executing an 8ms cosine micro-fade cancellation.
    pub(crate) fade_step: usize,
    pub(crate) fade_total: usize,
}

/// Pure-Rust 64-channel spatial audio mixer, Kate WAV-as-BGM controller, BGM state machine,
/// and rollback deduplication/micro-fade tracker.
pub struct AudioMixer {
    pub bgm: BgmController,
    pub rollback: AudioRollbackTracker,

    pub(crate) muted: bool,
    clean_kate_bgm: bool,
    pub(crate) kate_bgm_paused: bool,
    pub(crate) master_volume: i32,
    camera_x: i32,

    /// Loaded samples keyed by sound ID (`0..512` items, `600..617` fixed, `700..704` UI).
    pub(crate) samples: HashMap<u32, PcmSample>,
    /// Sound path lookup table for item sounds (`0..512`), typically populated from `AssetDb::sound_paths`.
    sound_paths: Vec<String>,
    /// Item sound IDs whose path is a Kate WAV-as-BGM track, so the audio thread never compares paths.
    pub(crate) kate_tracks: BTreeSet<u32>,
    pub(crate) channels: [ActiveChannel; MAX_CHANNELS],
    /// How many frames the voices have moved forward since the mixer was made.
    pub(crate) clock: i64,
    /// What the ticks of a rollback match asked for, see [`crate::tracked`].
    pub(crate) starts: Vec<Start>,
    /// The music that should be playing by now, but whose file has not arrived yet.
    waiting_track: Option<u32>,
    /// Present while a [`crate::stream::RealtimeMixer`] on the audio thread produces the output.
    pub(crate) stream: Option<Box<StreamRecorder>>,

    // Per-tick deduplication queues (0x00457588 / 0x00453E10)
    item_queued: [bool; MAX_ITEM_SOUNDS],
    item_left: [i32; MAX_ITEM_SOUNDS],
    item_right: [i32; MAX_ITEM_SOUNDS],
    last_item_pan: [i32; MAX_ITEM_SOUNDS],
    last_item_vol: [i32; MAX_ITEM_SOUNDS],
    item_play_count: [u32; MAX_ITEM_SOUNDS],

    fixed_queued: [bool; MAX_FIXED_SOUNDS],
    fixed_left: [i32; MAX_FIXED_SOUNDS],
    fixed_right: [i32; MAX_FIXED_SOUNDS],
    last_fixed_pan: [i32; MAX_FIXED_SOUNDS],
    last_fixed_vol: [i32; MAX_FIXED_SOUNDS],
    fixed_play_count: [u32; MAX_FIXED_SOUNDS],
}

impl Default for AudioMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMixer {
    pub fn new() -> Self {
        Self {
            bgm: BgmController::new(),
            rollback: AudioRollbackTracker::new(),
            muted: false,
            clean_kate_bgm: true,
            kate_bgm_paused: false,
            master_volume: MIX_MAX_VOLUME,
            camera_x: 0,
            samples: HashMap::new(),
            sound_paths: Vec::new(),
            kate_tracks: BTreeSet::new(),
            channels: [ActiveChannel::default(); MAX_CHANNELS],
            clock: 0,
            starts: Vec::new(),
            waiting_track: None,
            stream: None,
            item_queued: [false; MAX_ITEM_SOUNDS],
            item_left: [0; MAX_ITEM_SOUNDS],
            item_right: [0; MAX_ITEM_SOUNDS],
            last_item_pan: [0; MAX_ITEM_SOUNDS],
            last_item_vol: [0; MAX_ITEM_SOUNDS],
            item_play_count: [0; MAX_ITEM_SOUNDS],
            fixed_queued: [false; MAX_FIXED_SOUNDS],
            fixed_left: [0; MAX_FIXED_SOUNDS],
            fixed_right: [0; MAX_FIXED_SOUNDS],
            last_fixed_pan: [0; MAX_FIXED_SOUNDS],
            last_fixed_vol: [0; MAX_FIXED_SOUNDS],
            fixed_play_count: [0; MAX_FIXED_SOUNDS],
        }
    }

    // ---------------------------------------------------------------------
    // Configuration & Sound Path Registry
    // ---------------------------------------------------------------------

    pub fn set_sound_paths(&mut self, paths: Vec<String>) {
        self.sound_paths = paths.into_iter().map(|p| to_lower_posix_path(&p)).collect();
        let kate: BTreeSet<u32> = (0..FIXED_SOUND_BASE)
            .filter(|&id| self.sound_path(id).is_some_and(is_kate_music_track_path))
            .collect();
        for &id in self.kate_tracks.clone().symmetric_difference(&kate) {
            self.set_kate_track(id, kate.contains(&id));
        }
    }

    pub fn register_sound_path(&mut self, sound_id: u32, path: &str) {
        let idx = sound_id as usize;
        if idx >= MAX_ITEM_SOUNDS {
            return;
        }
        if self.sound_paths.len() <= idx {
            self.sound_paths.resize(idx + 1, String::new());
        }
        self.sound_paths[idx] = to_lower_posix_path(path);
        let kate = is_kate_music_track_path(&self.sound_paths[idx]);
        if kate != self.kate_tracks.contains(&sound_id) {
            self.set_kate_track(sound_id, kate);
        }
    }

    pub fn sound_path(&self, sound_id: u32) -> Option<&str> {
        self.sound_paths
            .get(sound_id as usize)
            .filter(|s| !s.is_empty())
            .map(String::as_str)
    }

    pub fn is_kate_music_track_id(&self, sound_id: u32) -> bool {
        self.kate_tracks.contains(&sound_id)
    }

    pub fn set_clean_kate_bgm_mode(&mut self, enabled: bool) {
        self.clean_kate_bgm = enabled;
    }

    pub fn is_clean_kate_bgm_mode(&self) -> bool {
        self.clean_kate_bgm
    }

    pub fn set_kate_bgm_paused(&mut self, paused: bool) {
        if self.kate_bgm_paused != paused {
            self.record(AudioCommand::KateBgmPaused(paused));
        }
        self.kate_bgm_paused = paused;
    }

    pub fn is_kate_bgm_paused(&self) -> bool {
        self.kate_bgm_paused
    }

    pub fn set_camera_x(&mut self, camera_x: i32) {
        self.camera_x = camera_x;
    }

    pub fn camera_x(&self) -> i32 {
        self.camera_x
    }

    /// Sets raw mixer master volume (`0..=128`, parity `0x00402810`).
    pub fn set_master_volume(&mut self, volume: i32) {
        let volume = volume.clamp(0, MIX_MAX_VOLUME);
        if self.master_volume != volume {
            self.record(AudioCommand::MasterVolume(volume));
        }
        self.master_volume = volume;
    }

    pub fn master_volume(&self) -> i32 {
        self.master_volume
    }

    /// Sets master volume by percentage (`0..=100`, matching `_lf2_web_set_master_volume`),
    /// updating both the SFX mixer `(pct * 128) / 100` and `self.bgm.set_volume(pct)`.
    pub fn set_master_volume_pct(&mut self, pct: i32) {
        let clamped = pct.clamp(0, 100);
        self.set_master_volume((clamped * MIX_MAX_VOLUME) / 100);
        self.bgm.set_volume(clamped);
    }

    pub fn set_mute(&mut self, mute: bool) {
        if self.muted != mute {
            self.record(AudioCommand::Mute(mute));
        }
        self.muted = mute;
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn loaded_count(&self) -> usize {
        self.samples.len() + self.stream.as_ref().map_or(0, |s| s.remote_len())
    }

    pub fn active_channel_count(&self) -> u32 {
        self.channels.iter().filter(|c| c.active).count() as u32
    }

    pub fn active_kate_bgm_path(&self) -> Option<&str> {
        for ch in &self.channels {
            if ch.active && self.is_kate_music_track_id(ch.sound_id) {
                return self.sound_path(ch.sound_id);
            }
        }
        None
    }

    // ---------------------------------------------------------------------
    // Loading Samples
    // ---------------------------------------------------------------------

    /// Decodes a WAV blob from memory (raw, Zstd, zlib, or `DP1\0`) and stores it at `sound_id`.
    pub fn load_sound_from_memory(&mut self, sound_id: u32, data: &[u8]) -> Result<(), WavError> {
        let sample = decode_wav(data)?;
        self.insert_sample(sound_id, sample);
        Ok(())
    }

    /// Inserts a decoded sample directly (useful for streaming & tests).
    ///
    /// Every decoded sound passes through here exactly when it becomes playable, which makes this
    /// the place to hand samples on to another consumer such as an audio thread.
    pub fn insert_sample(&mut self, sound_id: u32, sample: PcmSample) {
        self.record_sample(sound_id, &sample);
        self.samples.insert(sound_id, sample);
    }

    /// Loads a WAV file from `MemoryVfs` into `sound_id`.
    pub fn load_sound_from_vfs(&mut self, vfs: &MemoryVfs, sound_id: u32, path: &str) -> bool {
        let Some(bytes) = vfs.read_file(path) else {
            return false;
        };
        self.load_sound_from_memory(sound_id, bytes).is_ok()
    }

    /// Decodes an item sound unless that has happened already. Returns whether it can be played.
    pub fn ensure_item_sound(&mut self, vfs: &MemoryVfs, sound_id: u32) -> bool {
        self.has_sample(sound_id)
            || self
                .item_sound_bytes(vfs, sound_id)
                .is_some_and(|bytes| self.load_sound_from_memory(sound_id, bytes).is_ok())
    }

    /// The WAV file of an item sound.
    pub fn item_sound_bytes<'v>(&self, vfs: &'v MemoryVfs, sound_id: u32) -> Option<&'v [u8]> {
        match self.sound_path(sound_id) {
            Some(path) => vfs.read_file(path),
            None if sound_id > 0 => vfs.read_file(&format!("data/{sound_id:03}.wav")),
            None => None,
        }
    }

    /// Plays a Kate track as soon as [`Self::start_waiting_track`] finds its file, unless other
    /// music begins or everything falls silent before that. A short sound that comes too late is
    /// better left out, but a stage would stay without music until the next track.
    pub fn wait_for_track(&mut self, sound_id: u32) {
        if self.is_kate_music_track_id(sound_id) && !self.has_sample(sound_id) {
            self.waiting_track = Some(sound_id);
        }
    }

    /// Other music was chosen in the meantime.
    pub fn forget_waiting_track(&mut self) {
        self.waiting_track = None;
    }

    /// Starts the track of [`Self::wait_for_track`] from its beginning if its file is there now.
    pub fn start_waiting_track(&mut self, vfs: &MemoryVfs) {
        if let Some(sound_id) = self.waiting_track {
            if self.ensure_item_sound(vfs, sound_id) {
                self.play_at_ears(sound_id, (100, 100), 0, 0);
            }
        }
    }

    /// The sounds that exist whatever the edition's data says, with the file each of them comes
    /// from: those of the menus and the fixed ones of every battle.
    pub fn standing_sounds() -> impl Iterator<Item = (u32, &'static str)> {
        let menus = UI_SOUND_PATHS.iter().map(|&(id, path)| (id as u32, path));
        menus.chain((FIXED_SOUND_BASE..).zip(FIXED_BATTLE_SOUND_PATHS))
    }

    // ---------------------------------------------------------------------
    // Playback & Channel Management (0x00401a30)
    // ---------------------------------------------------------------------

    /// Plays `sound_id` on an available channel (or preempts a non-Kate-BGM channel when full).
    /// Returns `Some(channel_index)` on success.
    pub fn play_sound(
        &mut self,
        sound_id: u32,
        looping: bool,
        volume: i32,
        left_gain: i32,
        right_gain: i32,
    ) -> Option<usize> {
        self.play_sound_with_voice(sound_id, looping, volume, left_gain, right_gain, 0, 0)
    }

    /// Plays `sound_id` attached to a rollback `voice_id`, optionally fast-forwarding
    /// `catchup_ticks` ticks (`1,470` stereo frames per 30fps tick).
    #[allow(clippy::too_many_arguments)]
    pub fn play_sound_with_voice(
        &mut self,
        sound_id: u32,
        looping: bool,
        volume: i32,
        left_gain: i32,
        right_gain: i32,
        voice_id: u32,
        catchup_ticks: u32,
    ) -> Option<usize> {
        let frames_per_tick = (TARGET_SAMPLE_RATE as usize) / 30;
        let start_cursor = (catchup_ticks as usize).saturating_mul(frames_per_tick);
        self.play_from(
            sound_id,
            looping,
            volume,
            left_gain,
            right_gain,
            voice_id,
            start_cursor,
        )
    }

    /// Plays a sound that reaches the ears with these volumes, see [`side_gains`].
    pub(crate) fn play_at_ears(
        &mut self,
        sound_id: u32,
        ears: (i32, i32),
        voice_id: u32,
        start_cursor: usize,
    ) -> Option<usize> {
        let (left, right) = side_gains(ears.0, ears.1)?;
        let volume = MIX_MAX_VOLUME;
        self.play_from(sound_id, false, volume, left, right, voice_id, start_cursor)
    }

    /// Plays `sound_id` from the frame `start_cursor`. Nothing happens if it is over by then.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn play_from(
        &mut self,
        sound_id: u32,
        looping: bool,
        mut volume: i32,
        mut left_gain: i32,
        mut right_gain: i32,
        voice_id: u32,
        start_cursor: usize,
    ) -> Option<usize> {
        let frame_count = self.sample_frames(sound_id)?;
        if frame_count == 0 {
            return None;
        }

        let is_kate_track = self.is_kate_music_track_id(sound_id);
        if is_kate_track {
            self.waiting_track = None;
            left_gain = 100;
            right_gain = 100;
            volume = MIX_MAX_VOLUME;
            self.bgm.stop();
        }

        if is_kate_track && self.clean_kate_bgm {
            self.stop_kate_voices();
        }

        if !looping && start_cursor >= frame_count {
            return None;
        }
        let frame_cursor = if looping {
            start_cursor % frame_count
        } else {
            start_cursor
        };

        Some(self.start_voice(VoiceStart {
            sound_id,
            looping,
            volume: volume.clamp(0, MIX_MAX_VOLUME),
            left_gain: left_gain.clamp(0, 100),
            right_gain: right_gain.clamp(0, 100),
            voice_id,
            frame_cursor,
            channel: None,
            fade_step: None,
        }))
    }

    /// Assigns a validated voice to a free channel, or preempts one when all 64 are busy.
    ///
    /// The original keeps a single buffer for each sound and stops it before it starts again
    /// (`0x00401a30`), so a sound never plays over itself. A voice in its 8 ms fade is on its way
    /// out and may finish.
    ///
    /// The game-thread mixer and the audio-thread mixer both go through this function, so
    /// channel allocation cannot differ between the two paths.
    pub(crate) fn start_voice(&mut self, start: VoiceStart) -> usize {
        self.record(AudioCommand::Play(start));
        // A voice handed over while playing is no new request.
        if start.channel.is_none() {
            for ch in &mut self.channels {
                ch.active &= ch.sound_id != start.sound_id || ch.fade_total > 0;
            }
        }
        let mut chosen = start
            .channel
            .map(usize::from)
            .or_else(|| self.channels.iter().position(|c| !c.active));
        if chosen.is_none() {
            // Kate WAV-as-BGM channels are immune to SFX preemption!
            for i in 0..MAX_CHANNELS {
                if !self.is_kate_music_track_id(self.channels[i].sound_id) {
                    chosen = Some(i);
                    break;
                }
            }
        }
        let ch_idx = chosen.unwrap_or(0);
        self.channels[ch_idx] = ActiveChannel {
            sound_id: start.sound_id,
            frame_cursor: start.frame_cursor,
            active: true,
            looping: start.looping,
            volume: start.volume,
            left_gain: start.left_gain,
            right_gain: start.right_gain,
            voice_id: start.voice_id,
            fade_step: start.fade_step.map_or(0, usize::from),
            fade_total: start.fade_step.map_or(0, |_| MICRO_FADE_FRAMES),
        };
        ch_idx
    }

    pub fn play_ui_sound(&mut self, id: UiSoundId) -> Option<usize> {
        self.play_sound(id as u32, false, MIX_MAX_VOLUME, 100, 100)
    }

    pub fn stop_sound(&mut self, sound_id: u32) {
        self.record(AudioCommand::StopSound { sound_id });
        for ch in &mut self.channels {
            if ch.active && ch.sound_id == sound_id {
                ch.active = false;
            }
        }
    }

    pub fn stop_all(&mut self) {
        self.record(AudioCommand::StopAll);
        self.starts.clear();
        self.waiting_track = None;
        for ch in &mut self.channels {
            ch.active = false;
        }
    }

    pub fn stop_kate_bgm(&mut self) {
        self.set_kate_bgm_paused(false);
        self.stop_kate_voices();
    }

    pub(crate) fn stop_kate_voices(&mut self) {
        self.record(AudioCommand::StopKateVoices);
        self.waiting_track = None;
        for i in 0..MAX_CHANNELS {
            if self.channels[i].active && self.is_kate_music_track_id(self.channels[i].sound_id) {
                self.channels[i].active = false;
            }
        }
    }

    /// Stops and removes all item sounds (`sound_id < 600`), including Kate WAV-as-BGM,
    /// while preserving fixed battle sounds (`600..617`) and UI sounds (`700..704`).
    pub fn clear_item_sounds(&mut self) {
        self.record(AudioCommand::ClearItemSounds);
        self.starts.clear();
        self.waiting_track = None;
        if let Some(stream) = &mut self.stream {
            stream.forget_item_sounds();
        }
        for ch in &mut self.channels {
            if ch.active && ch.sound_id < FIXED_SOUND_BASE {
                ch.active = false;
                ch.frame_cursor = 0;
            }
        }
        self.samples.retain(|&id, _| id >= FIXED_SOUND_BASE);
        self.item_queued.fill(false);
        self.item_left.fill(0);
        self.item_right.fill(0);
        self.last_item_pan.fill(0);
        self.last_item_vol.fill(0);
        self.item_play_count.fill(0);
    }

    /// Triggers an 8ms raised-cosine micro-fade on any active channel matching `voice_id`.
    pub fn cancel_voice_with_fade(&mut self, voice_id: u32) -> bool {
        if voice_id == 0 {
            return false;
        }
        self.record(AudioCommand::CancelVoice { voice_id });
        let mut matched = false;
        for ch in &mut self.channels {
            if ch.active && ch.voice_id == voice_id && ch.fade_total == 0 {
                ch.fade_step = 0;
                ch.fade_total = MICRO_FADE_FRAMES;
                matched = true;
            }
        }
        matched
    }

    /// Rollback-aware sound trigger: consults `self.rollback` to suppress duplicate SFX on
    /// re-simulation, or plays with `voice_id` & catchup frame offset.
    #[allow(clippy::too_many_arguments)]
    pub fn emit_rollback_sound(
        &mut self,
        tick: u32,
        current_live_tick: u32,
        slot: u16,
        sound_id: u32,
        volume: i32,
        left_gain: i32,
        right_gain: i32,
    ) -> AudioRollbackAction {
        let action = self
            .rollback
            .emit(tick, current_live_tick, slot, sound_id as u16);
        if let AudioRollbackAction::Play {
            voice_id,
            catchup_ticks,
        } = action
        {
            self.play_sound_with_voice(
                sound_id,
                false,
                volume,
                left_gain,
                right_gain,
                voice_id,
                catchup_ticks,
            );
        }
        action
    }

    /// Finalizes rollback on `self.rollback` and applies 8ms cosine micro-fades to all
    /// mispredicted voices that were cancelled.
    pub fn finish_rollback_and_fade(&mut self, live_tick: u32) -> Vec<u32> {
        let cancelled = self.rollback.finish_rollback(live_tick);
        for &vid in &cancelled {
            self.cancel_voice_with_fade(vid);
        }
        cancelled
    }

    // ---------------------------------------------------------------------
    // Spatial Sound Queues & End-of-Frame Flush (0x00416fb0, 0x00417090, 0x00419e60)
    // ---------------------------------------------------------------------

    /// Parity: `0x00416fb0` (`queue_item_sound`).
    pub fn queue_item_sound_at(&mut self, world_x: i32, camera_x: i32, sound_id: i32) {
        if sound_id < 0 || (sound_id as usize) >= MAX_ITEM_SOUNDS {
            return;
        }
        let sid = sound_id as usize;
        let (left, right) = if self.is_kate_music_track_id(sound_id as u32) {
            (100, 100)
        } else {
            compute_ear_volumes(world_x, camera_x)
        };
        if !self.item_queued[sid] {
            self.item_left[sid] = 0;
            self.item_right[sid] = 0;
        }
        self.item_left[sid] += left;
        self.item_right[sid] += right;
        self.item_queued[sid] = true;
    }

    pub fn queue_item_sound(&mut self, world_x: i32, sound_id: i32) {
        self.queue_item_sound_at(world_x, self.camera_x, sound_id);
    }

    /// Parity: `0x00417090` (`queue_fixed_sound`).
    pub fn queue_fixed_sound_at(&mut self, world_x: i32, camera_x: i32, fixed_idx: i32) {
        if fixed_idx < 0 || (fixed_idx as usize) >= MAX_FIXED_SOUNDS {
            return;
        }
        let fid = fixed_idx as usize;
        let (left, right) = compute_ear_volumes(world_x, camera_x);
        if !self.fixed_queued[fid] {
            self.fixed_left[fid] = 0;
            self.fixed_right[fid] = 0;
        }
        self.fixed_left[fid] += left;
        self.fixed_right[fid] += right;
        self.fixed_queued[fid] = true;
    }

    pub fn queue_fixed_sound(&mut self, world_x: i32, fixed_idx: i32) {
        self.queue_fixed_sound_at(world_x, self.camera_x, fixed_idx);
    }

    /// Flushes deduplicated spatial sound queues, lazily loading missing WAVs from `vfs`
    /// if provided (`0x00419e60`).
    pub fn flush_queued_sounds(&mut self, vfs: Option<&MemoryVfs>) {
        let master_pct = (self.master_volume * 100) / MIX_MAX_VOLUME;

        for i in 0..MAX_ITEM_SOUNDS {
            if !self.item_queued[i] {
                continue;
            }
            let ears = (self.item_left[i], self.item_right[i]);
            self.item_queued[i] = false;
            let Some((loudness, pan)) = loudness_and_pan(ears.0, ears.1) else {
                continue;
            };
            self.last_item_pan[i] = pan;
            self.last_item_vol[i] = ((master_pct - 100) * 3800) / 100 + loudness;

            if master_pct > 0 {
                let sid = i as u32;
                if vfs.is_some_and(|vfs| !self.ensure_item_sound(vfs, sid)) {
                    self.wait_for_track(sid);
                }
                self.item_play_count[i] += 1;
                self.play_at_ears(sid, ears, 0, 0);
            }
        }

        for i in 0..MAX_FIXED_SOUNDS {
            if !self.fixed_queued[i] {
                continue;
            }
            let ears = (self.fixed_left[i], self.fixed_right[i]);
            self.fixed_queued[i] = false;
            let Some((loudness, pan)) = loudness_and_pan(ears.0, ears.1) else {
                continue;
            };
            self.last_fixed_pan[i] = pan;
            self.last_fixed_vol[i] = ((master_pct - 100) * 3800) / 100 + loudness;

            if master_pct > 0 {
                let sid = FIXED_SOUND_BASE + i as u32;
                if i < NUM_FIXED_SOUNDS && !self.has_sample(sid) {
                    if let Some(vfs_ref) = vfs {
                        if let Some(fp) = get_fixed_sound_path(i) {
                            self.load_sound_from_vfs(vfs_ref, sid, fp);
                        }
                    }
                }
                self.fixed_play_count[i] += 1;
                self.play_at_ears(sid, ears, 0, 0);
            }
        }
    }

    pub fn last_item_pan(&self, sound_id: i32) -> i32 {
        if sound_id < 0 || (sound_id as usize) >= MAX_ITEM_SOUNDS {
            0
        } else {
            self.last_item_pan[sound_id as usize]
        }
    }

    pub fn last_item_vol(&self, sound_id: i32) -> i32 {
        if sound_id < 0 || (sound_id as usize) >= MAX_ITEM_SOUNDS {
            0
        } else {
            self.last_item_vol[sound_id as usize]
        }
    }

    pub fn last_fixed_pan(&self, fixed_idx: i32) -> i32 {
        if fixed_idx < 0 || (fixed_idx as usize) >= MAX_FIXED_SOUNDS {
            0
        } else {
            self.last_fixed_pan[fixed_idx as usize]
        }
    }

    pub fn last_fixed_vol(&self, fixed_idx: i32) -> i32 {
        if fixed_idx < 0 || (fixed_idx as usize) >= MAX_FIXED_SOUNDS {
            0
        } else {
            self.last_fixed_vol[fixed_idx as usize]
        }
    }

    pub fn item_play_count(&self, sound_id: i32) -> u32 {
        if sound_id < 0 || (sound_id as usize) >= MAX_ITEM_SOUNDS {
            0
        } else {
            self.item_play_count[sound_id as usize]
        }
    }

    pub fn fixed_play_count(&self, fixed_idx: i32) -> u32 {
        if fixed_idx < 0 || (fixed_idx as usize) >= MAX_FIXED_SOUNDS {
            0
        } else {
            self.fixed_play_count[fixed_idx as usize]
        }
    }

    // ---------------------------------------------------------------------
    // Real-Time Stereo Mixing (`cpal` & WebAudio `AudioWorklet`)
    // ---------------------------------------------------------------------

    /// Mixes all active voices into an interleaved stereo `f32` buffer (`[L0, R0, L1, R1, ...]`)
    /// at `44,100 Hz`, clamped to `[-1.0, 1.0]`. Silent while the audio thread owns the output.
    pub fn mix_f32(&mut self, out_interleaved_stereo: &mut [f32]) {
        out_interleaved_stereo.fill(0.0);
        if self.muted || self.stream.is_some() {
            return;
        }
        let out_frames = out_interleaved_stereo.len() / 2;
        if out_frames == 0 {
            return;
        }
        self.clock += out_frames as i64;

        let master_scale = (self.master_volume as f32) / (MIX_MAX_VOLUME as f32);
        const INV_I16: f32 = 1.0 / 32768.0;

        for i in 0..MAX_CHANNELS {
            if !self.channels[i].active {
                continue;
            }
            let sid = self.channels[i].sound_id;
            if self.kate_bgm_paused && self.is_kate_music_track_id(sid) {
                // Freeze Kate WAV-as-BGM while battle is F1-paused.
                continue;
            }
            let Some(sample) = self.samples.get(&sid) else {
                self.channels[i].active = false;
                continue;
            };
            let total_frames = sample.frame_count();
            if total_frames == 0 {
                self.channels[i].active = false;
                continue;
            }

            let ch = &mut self.channels[i];
            let vol_scale = ((ch.volume as f32) / (MIX_MAX_VOLUME as f32)) * master_scale;
            let gain_l = vol_scale * (ch.left_gain as f32) * 0.01 * INV_I16;
            let gain_r = vol_scale * (ch.right_gain as f32) * 0.01 * INV_I16;
            let gain = [gain_l, gain_r];

            // Each round runs up to the end of the block, of the sample or of the fade.
            let mut done = 0;
            while done < out_frames {
                if ch.frame_cursor >= total_frames {
                    if ch.looping {
                        ch.frame_cursor = 0;
                    } else {
                        ch.active = false;
                        break;
                    }
                }
                let mut run = (out_frames - done).min(total_frames - ch.frame_cursor);
                if ch.fade_total > 0 {
                    run = run.min(ch.fade_total.saturating_sub(ch.fade_step));
                    if run == 0 {
                        ch.active = false;
                        break;
                    }
                }
                let out = &mut out_interleaved_stereo[done * 2..(done + run) * 2];
                if ch.fade_total > 0 {
                    let (step, total) = (ch.fade_step, ch.fade_total);
                    sample.mix_into(ch.frame_cursor, out, gain, |i| {
                        cosine_fade_gain(step + i, total)
                    });
                    ch.fade_step += run;
                } else {
                    sample.mix_into(ch.frame_cursor, out, gain, |_| 1.0);
                }
                ch.frame_cursor += run;
                done += run;
            }

            if ch.active && ch.frame_cursor >= total_frames && !ch.looping {
                ch.active = false;
            }
            if ch.active && ch.fade_total > 0 && ch.fade_step >= ch.fade_total {
                ch.active = false;
            }
        }

        for s in out_interleaved_stereo.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }

    /// Mixes all active voices into an interleaved stereo `i16` buffer at `44,100 Hz`.
    pub fn mix_i16(&mut self, out_interleaved_stereo: &mut [i16]) {
        let mut tmp = vec![0.0f32; out_interleaved_stereo.len()];
        self.mix_f32(&mut tmp);
        for (dst, src) in out_interleaved_stereo.iter_mut().zip(tmp.iter()) {
            let v = (*src * 32768.0).round().clamp(-32768.0, 32767.0) as i32;
            *dst = v as i16;
        }
    }
}
