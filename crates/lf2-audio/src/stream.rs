//! Command stream between the game-thread [`AudioMixer`] and a [`RealtimeMixer`] that runs on the
//! audio thread (a second Wasm instance inside the browser's `AudioWorklet`, or the `cpal` callback).
//!
//! The game-thread mixer keeps every decision that depends on game state: spatial queues,
//! deduplication, rollback tracking, WAV decoding and the `wma` BGM state machine. While a stream is
//! open it records the resulting voice operations instead of producing PCM, and the audio thread
//! replays them on its own [`AudioMixer`]. Both sides share `start_voice` and `mix_f32`, so channel
//! allocation, preemption, gains and micro-fades are the same code on either path.
//!
//! The game-thread mixer also keeps following its channels without mixing them
//! ([`AudioMixer::advance_stream`]). That keeps the state JSON truthful and lets the caller fall
//! back to local mixing at any moment.

use crate::mixer::{
    get_fixed_sound_path, ui_sound_id, AudioMixer, FIXED_SOUND_BASE, MAX_CHANNELS, UI_SOUND_BASE,
    UI_SOUND_PATHS,
};
use crate::sample::PcmSample;
use std::collections::HashMap;

/// Bumped whenever the command layout or its meaning changes. `web/lf2_loader.js` compares it.
pub const STREAM_ABI_VERSION: i32 = 2;

/// Every command occupies this many `i32` words: the opcode plus seven arguments.
pub const COMMAND_WORDS: usize = 8;

/// A battle sound that reaches the audio thread later than this is dropped instead of being played
/// in a burst with everything else that was held up.
pub const LATE_LIMIT_MS: u32 = 250;

/// UI sounds answer the same gesture that unlocks the audio device, and opening the device can take
/// longer than [`LATE_LIMIT_MS`].
pub const UI_LATE_LIMIT_MS: u32 = 2_000;

/// A voice that passed every game-thread check and only needs a channel.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceStart {
    pub sound_id: u32,
    pub looping: bool,
    pub volume: i32,
    pub left_gain: i32,
    pub right_gain: i32,
    pub voice_id: u32,
    pub frame_cursor: usize,
    /// Set only for voices handed over while playing. Preemption picks channels by index, so they
    /// must keep theirs. New voices leave the choice to [`AudioMixer::start_voice`].
    pub channel: Option<u8>,
    /// Frames already spent in the 8 ms micro-fade of a voice handed over while fading out.
    pub fade_step: Option<u16>,
}

impl VoiceStart {
    /// Bit 0: looping. Bits 1..8: channel + 1. Bits 8..: fade step + 1. Zero means "not set".
    fn flags(&self) -> i32 {
        i32::from(self.looping)
            | self.channel.map_or(0, |ch| (i32::from(ch) + 1) << 1)
            | self.fade_step.map_or(0, |step| (i32::from(step) + 1) << 8)
    }
}

/// What the audio thread has to know about a sample before its PCM arrives.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SampleFormat {
    pub rate: u32,
    pub channels: u16,
    /// Number of `i16` values, counting both channels.
    pub values: usize,
}

impl From<&PcmSample> for SampleFormat {
    fn from(sample: &PcmSample) -> Self {
        Self {
            rate: sample.rate(),
            channels: sample.channels(),
            values: sample.pcm().len(),
        }
    }
}

/// One operation on the audio-thread mixer.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AudioCommand {
    /// Drops all voices and samples and restores default settings.
    Reset,
    /// Marks an item sound as Kate WAV-as-BGM (immune to preemption, frozen by F1).
    KateTrack {
        sound_id: u32,
        kate: bool,
    },
    /// New PCM for `sound_id` is available. The PCM itself travels next to the command.
    LoadSample {
        sound_id: u32,
        format: SampleFormat,
    },
    ClearItemSounds,
    Play(VoiceStart),
    StopSound {
        sound_id: u32,
    },
    StopAll,
    StopKateVoices,
    /// Starts the 8 ms micro-fade on a mispredicted rollback voice.
    CancelVoice {
        voice_id: u32,
    },
    MasterVolume(i32),
    Mute(bool),
    KateBgmPaused(bool),
    /// Outputs silence without advancing voices (online catch-up).
    Hold(bool),
}

/// Opcodes the loader has to recognise to route PCM; the rest are opaque to JavaScript.
pub const OP_RESET: i32 = 0;
pub const OP_LOAD_SAMPLE: i32 = 2;
pub const OP_CLEAR_ITEM_SOUNDS: i32 = 3;
pub const OP_PLAY: i32 = 4;

impl AudioCommand {
    pub fn encode(self) -> [i32; COMMAND_WORDS] {
        let mut w = [0i32; COMMAND_WORDS];
        match self {
            Self::Reset => w[0] = OP_RESET,
            Self::KateTrack { sound_id, kate } => {
                w[..3].copy_from_slice(&[1, sound_id as i32, i32::from(kate)]);
            }
            Self::LoadSample { sound_id, format } => {
                w[..5].copy_from_slice(&[
                    OP_LOAD_SAMPLE,
                    sound_id as i32,
                    format.rate as i32,
                    i32::from(format.channels),
                    format.values as i32,
                ]);
            }
            Self::ClearItemSounds => w[0] = OP_CLEAR_ITEM_SOUNDS,
            Self::Play(v) => {
                w = [
                    OP_PLAY,
                    v.sound_id as i32,
                    v.flags(),
                    v.volume,
                    v.left_gain,
                    v.right_gain,
                    v.voice_id as i32,
                    v.frame_cursor as i32,
                ];
            }
            Self::StopSound { sound_id } => w[..2].copy_from_slice(&[5, sound_id as i32]),
            Self::StopAll => w[0] = 6,
            Self::StopKateVoices => w[0] = 7,
            Self::CancelVoice { voice_id } => w[..2].copy_from_slice(&[8, voice_id as i32]),
            Self::MasterVolume(volume) => w[..2].copy_from_slice(&[9, volume]),
            Self::Mute(on) => w[..2].copy_from_slice(&[10, i32::from(on)]),
            Self::KateBgmPaused(on) => w[..2].copy_from_slice(&[11, i32::from(on)]),
            Self::Hold(on) => w[..2].copy_from_slice(&[12, i32::from(on)]),
        }
        w
    }

    pub fn decode(w: [i32; COMMAND_WORDS]) -> Option<Self> {
        let id = w[1] as u32;
        Some(match w[0] {
            OP_RESET => Self::Reset,
            1 => Self::KateTrack {
                sound_id: id,
                kate: w[2] != 0,
            },
            OP_LOAD_SAMPLE => Self::LoadSample {
                sound_id: id,
                format: SampleFormat {
                    rate: w[2] as u32,
                    channels: w[3] as u16,
                    values: w[4].max(0) as usize,
                },
            },
            OP_CLEAR_ITEM_SOUNDS => Self::ClearItemSounds,
            OP_PLAY => Self::Play(VoiceStart {
                sound_id: id,
                looping: w[2] & 1 != 0,
                volume: w[3],
                left_gain: w[4],
                right_gain: w[5],
                voice_id: w[6] as u32,
                frame_cursor: w[7].max(0) as usize,
                channel: u8::try_from(((w[2] >> 1) & 0x7F) - 1)
                    .ok()
                    .filter(|&ch| usize::from(ch) < MAX_CHANNELS),
                fade_step: u16::try_from((w[2] >> 8) - 1).ok(),
            }),
            5 => Self::StopSound { sound_id: id },
            6 => Self::StopAll,
            7 => Self::StopKateVoices,
            8 => Self::CancelVoice { voice_id: id },
            9 => Self::MasterVolume(w[1]),
            10 => Self::Mute(w[1] != 0),
            11 => Self::KateBgmPaused(w[1] != 0),
            12 => Self::Hold(w[1] != 0),
            _ => return None,
        })
    }
}

/// Game-thread side of an open stream: commands not yet handed over, and the length of every sample
/// whose PCM now lives only on the audio thread.
#[derive(Default)]
pub(crate) struct StreamRecorder {
    commands: Vec<AudioCommand>,
    words: Vec<i32>,
    remote_frames: HashMap<u32, usize>,
    hold: bool,
}

impl StreamRecorder {
    pub(crate) fn remote_len(&self) -> usize {
        self.remote_frames.len()
    }

    /// Uploads that were still pending are dropped too: PCM travels with the first `LoadSample` of
    /// its sound, which must therefore be the one after the clear if the sound is decoded again.
    pub(crate) fn forget_item_sounds(&mut self) {
        self.remote_frames.retain(|&id, _| id >= FIXED_SOUND_BASE);
        self.commands.retain(|command| {
            !matches!(command, AudioCommand::LoadSample { sound_id, .. } if *sound_id < FIXED_SOUND_BASE)
        });
    }
}

impl AudioMixer {
    #[inline]
    pub(crate) fn record(&mut self, command: AudioCommand) {
        if let Some(stream) = &mut self.stream {
            stream.commands.push(command);
        }
    }

    pub(crate) fn record_sample(&mut self, sound_id: u32, sample: &PcmSample) {
        if let Some(stream) = &mut self.stream {
            stream.remote_frames.remove(&sound_id);
            stream.commands.push(AudioCommand::LoadSample {
                sound_id,
                format: sample.into(),
            });
        }
    }

    pub(crate) fn set_kate_track(&mut self, sound_id: u32, kate: bool) {
        if kate {
            self.kate_tracks.insert(sound_id);
        } else {
            self.kate_tracks.remove(&sound_id);
        }
        self.record(AudioCommand::KateTrack { sound_id, kate });
    }

    /// Length of a decoded sample, whether its PCM is held here or on the audio thread.
    pub fn sample_frames(&self, sound_id: u32) -> Option<usize> {
        self.samples
            .get(&sound_id)
            .map(PcmSample::frame_count)
            .or_else(|| self.stream.as_ref()?.remote_frames.get(&sound_id).copied())
    }

    /// True once `sound_id` has been decoded, on either side of the stream.
    pub fn has_sample(&self, sound_id: u32) -> bool {
        self.sample_frames(sound_id).is_some()
    }

    pub fn is_streaming(&self) -> bool {
        self.stream.is_some()
    }

    /// Starts recording commands, beginning with a snapshot of the current settings, samples and
    /// voices. Call [`Self::end_stream`] first if a previous audio thread went away.
    pub fn begin_stream(&mut self) {
        let mut commands = vec![
            AudioCommand::Reset,
            AudioCommand::MasterVolume(self.master_volume),
            AudioCommand::Mute(self.muted),
            AudioCommand::KateBgmPaused(self.kate_bgm_paused),
        ];
        commands.extend(
            self.kate_tracks
                .iter()
                .map(|&sound_id| AudioCommand::KateTrack {
                    sound_id,
                    kate: true,
                }),
        );
        let mut samples: Vec<(&u32, &PcmSample)> = self.samples.iter().collect();
        samples.sort_unstable_by_key(|&(&id, _)| id);
        commands.extend(
            samples
                .into_iter()
                .map(|(&sound_id, sample)| AudioCommand::LoadSample {
                    sound_id,
                    format: sample.into(),
                }),
        );
        for (index, ch) in self.channels.iter().enumerate() {
            if !ch.active {
                continue;
            }
            commands.push(AudioCommand::Play(VoiceStart {
                sound_id: ch.sound_id,
                looping: ch.looping,
                volume: ch.volume,
                left_gain: ch.left_gain,
                right_gain: ch.right_gain,
                voice_id: ch.voice_id,
                frame_cursor: ch.frame_cursor,
                channel: Some(index as u8),
                fade_step: (ch.fade_total > 0).then_some(ch.fade_step as u16),
            }));
        }
        self.stream = Some(Box::new(StreamRecorder {
            commands,
            ..StreamRecorder::default()
        }));
    }

    /// Closes the stream and returns to local mixing.
    ///
    /// Returns the `(sound_id, path)` pairs that must be decoded again before they are audible:
    /// UI and fixed battle sounds, plus whatever is playing right now. Other item sounds are
    /// reloaded by the lazy path in [`AudioMixer::flush_queued_sounds`].
    pub fn end_stream(&mut self) -> Vec<(u32, String)> {
        let Some(stream) = self.stream.take() else {
            return Vec::new();
        };
        let mut ids: Vec<u32> = stream.remote_frames.into_keys().collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter(|&id| {
                id >= FIXED_SOUND_BASE || self.channels.iter().any(|c| c.active && c.sound_id == id)
            })
            .filter_map(|id| Some((id, self.sample_source_path(id)?)))
            .collect()
    }

    fn sample_source_path(&self, sound_id: u32) -> Option<String> {
        if sound_id >= UI_SOUND_BASE {
            return UI_SOUND_PATHS
                .iter()
                .find(|&&(id, _)| ui_sound_id(id) == sound_id)
                .map(|(_, path)| (*path).to_string());
        }
        if sound_id >= FIXED_SOUND_BASE {
            return get_fixed_sound_path((sound_id - FIXED_SOUND_BASE) as usize)
                .map(str::to_string);
        }
        self.sound_path(sound_id)
            .map(str::to_string)
            .or_else(|| (sound_id > 0).then(|| format!("data/{sound_id:03}.wav")))
    }

    /// Takes the commands recorded since the last call. `hold` mirrors the online catch-up state.
    pub fn take_stream_commands(&mut self, hold: bool) -> Vec<AudioCommand> {
        let Some(stream) = &mut self.stream else {
            return Vec::new();
        };
        if stream.hold != hold {
            stream.hold = hold;
            stream.commands.push(AudioCommand::Hold(hold));
        }
        std::mem::take(&mut stream.commands)
    }

    /// Same as [`Self::take_stream_commands`], encoded as [`COMMAND_WORDS`]-word records.
    pub fn drain_stream_words(&mut self, hold: bool) -> &[i32] {
        let commands = self.take_stream_commands(hold);
        let Some(stream) = &mut self.stream else {
            return &[];
        };
        stream.words.clear();
        stream
            .words
            .extend(commands.into_iter().flat_map(AudioCommand::encode));
        &stream.words
    }

    /// PCM that still has to be copied to the audio thread.
    pub fn pending_sample(&self, sound_id: u32) -> Option<&[i16]> {
        self.stream.as_ref()?;
        self.samples.get(&sound_id).map(PcmSample::pcm)
    }

    /// Hands a sample's PCM over to the audio thread and keeps only its length here.
    pub fn take_sample(&mut self, sound_id: u32) -> Option<PcmSample> {
        let stream = self.stream.as_mut()?;
        let sample = self.samples.remove(&sound_id)?;
        stream.remote_frames.insert(sound_id, sample.frame_count());
        Some(sample)
    }

    /// Moves every voice forward by `frames` without producing output, following the same rules as
    /// [`AudioMixer::mix_f32`].
    pub fn advance_voices(&mut self, frames: usize) {
        if self.muted || frames == 0 {
            return;
        }
        self.clock += frames as i64;
        for i in 0..MAX_CHANNELS {
            let sound_id = self.channels[i].sound_id;
            if !self.channels[i].active
                || (self.kate_bgm_paused && self.is_kate_music_track_id(sound_id))
            {
                continue;
            }
            let total = self.sample_frames(sound_id).unwrap_or(0);
            let ch = &mut self.channels[i];
            let next = ch.frame_cursor.saturating_add(frames);
            if total == 0 || (!ch.looping && next >= total) {
                ch.active = false;
                continue;
            }
            ch.frame_cursor = if next > total { next % total } else { next };
            if ch.fade_total > 0 {
                ch.fade_step += frames;
                ch.active = ch.fade_step < ch.fade_total;
            }
        }
    }

    /// Keeps the game-thread view of the voices in step with an open stream.
    pub fn advance_stream(&mut self, frames: usize) {
        if self.stream.as_ref().is_some_and(|s| !s.hold) {
            self.advance_voices(frames);
        }
    }
}

/// Audio-thread mixer: replays [`AudioCommand`]s and renders PCM. It never decodes and never
/// touches the VFS; samples arrive as ready-made PCM.
pub struct RealtimeMixer {
    mixer: AudioMixer,
    hold: bool,
    late_dropped: u32,
}

impl Default for RealtimeMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl RealtimeMixer {
    pub fn new() -> Self {
        Self {
            mixer: AudioMixer::new(),
            hold: false,
            late_dropped: 0,
        }
    }

    /// Triggers dropped because they arrived too late to be meaningful.
    pub fn late_dropped(&self) -> u32 {
        self.late_dropped
    }

    pub fn active_channel_count(&self) -> u32 {
        self.mixer.active_channel_count()
    }

    fn is_too_late(&self, voice: &VoiceStart, late_ms: u32) -> bool {
        // Music and loops still make sense after a delay; a hit sound does not.
        if voice.looping || self.mixer.is_kate_music_track_id(voice.sound_id) {
            return false;
        }
        let limit = if voice.sound_id >= UI_SOUND_BASE {
            UI_LATE_LIMIT_MS
        } else {
            LATE_LIMIT_MS
        };
        late_ms > limit
    }

    /// Applies one command that was recorded `late_ms` milliseconds ago. State changes always
    /// apply; only one-shot triggers can expire.
    pub fn apply(&mut self, command: AudioCommand, late_ms: u32) {
        let m = &mut self.mixer;
        match command {
            AudioCommand::Reset => {
                *self = Self {
                    late_dropped: self.late_dropped,
                    ..Self::new()
                };
            }
            AudioCommand::KateTrack { sound_id, kate } => m.set_kate_track(sound_id, kate),
            AudioCommand::LoadSample { sound_id, format } => {
                self.begin_sample(sound_id, format);
            }
            AudioCommand::ClearItemSounds => m.clear_item_sounds(),
            AudioCommand::Play(voice) => {
                if self.is_too_late(&voice, late_ms) {
                    self.late_dropped = self.late_dropped.wrapping_add(1);
                } else if self.mixer.sample_frames(voice.sound_id).unwrap_or(0) > 0 {
                    self.mixer.start_voice(voice);
                }
            }
            AudioCommand::StopSound { sound_id } => m.stop_sound(sound_id),
            AudioCommand::StopAll => m.stop_all(),
            AudioCommand::StopKateVoices => m.stop_kate_voices(),
            AudioCommand::CancelVoice { voice_id } => {
                m.cancel_voice_with_fade(voice_id);
            }
            AudioCommand::MasterVolume(volume) => m.set_master_volume(volume),
            AudioCommand::Mute(on) => m.set_mute(on),
            AudioCommand::KateBgmPaused(on) => m.set_kate_bgm_paused(on),
            AudioCommand::Hold(on) => self.hold = on,
        }
    }

    /// Reserves room for a sample that will be filled by [`Self::append_sample`].
    ///
    /// Returns true if a voice is currently playing `sound_id`, in which case the caller must
    /// deliver the whole sample before the next render or that voice ends early.
    pub fn begin_sample(&mut self, sound_id: u32, format: SampleFormat) -> bool {
        let pcm = Vec::with_capacity(format.values);
        self.insert_sample(sound_id, PcmSample::new(format.rate, format.channels, pcm));
        self.mixer
            .channels
            .iter()
            .any(|c| c.active && c.sound_id == sound_id)
    }

    /// Appends PCM in the format of the sample. A voice may start as soon as the first part has
    /// arrived, as long as the remaining parts are delivered faster than real time.
    pub fn append_sample(&mut self, sound_id: u32, pcm: &[i16]) -> bool {
        let Some(sample) = self.mixer.samples.get_mut(&sound_id) else {
            return false;
        };
        sample.extend(pcm);
        true
    }

    /// Stores a complete sample and returns the one it replaced, so that a native audio callback
    /// can free it elsewhere.
    pub fn insert_sample(&mut self, sound_id: u32, sample: PcmSample) -> Option<PcmSample> {
        self.mixer.samples.insert(sound_id, sample)
    }

    /// Renders interleaved stereo at 44.1 kHz.
    pub fn render(&mut self, out_interleaved_stereo: &mut [f32]) {
        if self.hold {
            out_interleaved_stereo.fill(0.0);
        } else {
            self.mixer.mix_f32(out_interleaved_stereo);
        }
    }
}
