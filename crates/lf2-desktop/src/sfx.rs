//! Lock-free sound-effect path: the event loop sends voice commands and decoded samples through a
//! bounded channel, and the `cpal` callback mixes them itself. A slow frame, a shader compile or an
//! MP3 decode on the event loop therefore cannot interrupt sounds that are already playing.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::Instant;

use lf2_audio::{AudioCommand, AudioMixer, RealtimeMixer, ResampledStereo, TARGET_SAMPLE_RATE};

/// Messages the callback may lag behind before the sender starts keeping them back.
const QUEUE_MESSAGES: usize = 4096;

/// Source frames mixed at a time while resampling.
const BLOCK_FRAMES: usize = 64;

enum SfxMessage {
    Command(AudioCommand, Instant),
    /// The sample moves to the callback thread, so it is never stored twice.
    Sample(u32, ResampledStereo),
}

/// Event-loop side.
pub struct SfxSender {
    queue: SyncSender<SfxMessage>,
    backlog: VecDeque<SfxMessage>,
    played: Arc<AtomicU64>,
    seen: u64,
    closed: bool,
}

/// Callback side. Never blocks and never decodes. It only frees memory when an edition reload
/// replaces samples, after every voice has been stopped.
pub struct SfxRenderer {
    queue: Receiver<SfxMessage>,
    mixer: RealtimeMixer,
    played: Arc<AtomicU64>,
    /// Source frames per output frame.
    step: f64,
    phase: f64,
    from: [f32; 2],
    to: [f32; 2],
    block: [f32; BLOCK_FRAMES * 2],
    block_pos: usize,
}

pub fn sfx_channel(output_sample_rate: u32) -> (SfxSender, SfxRenderer) {
    let (tx, rx) = sync_channel(QUEUE_MESSAGES);
    let played = Arc::new(AtomicU64::new(0));
    (
        SfxSender {
            queue: tx,
            backlog: VecDeque::new(),
            played: Arc::clone(&played),
            seen: 0,
            closed: false,
        },
        SfxRenderer {
            queue: rx,
            mixer: RealtimeMixer::new(),
            played,
            step: f64::from(TARGET_SAMPLE_RATE) / f64::from(output_sample_rate.max(1)),
            // Both interpolation endpoints are loaded before the first output frame.
            phase: 2.0,
            from: [0.0; 2],
            to: [0.0; 2],
            block: [0.0; BLOCK_FRAMES * 2],
            block_pos: BLOCK_FRAMES,
        },
    )
}

impl SfxSender {
    /// False once the callback has stopped consuming, e.g. because the device disappeared.
    pub fn is_open(&self) -> bool {
        !self.closed
    }

    /// 44.1 kHz frames played since the previous call.
    pub fn take_played_frames(&mut self) -> usize {
        let played = self.played.load(Ordering::Relaxed);
        let delta = played.wrapping_sub(self.seen);
        self.seen = played;
        delta as usize
    }

    /// Queues `commands` in order, moving the PCM they announce out of `mixer`.
    pub fn send(&mut self, commands: Vec<AudioCommand>, mixer: &mut AudioMixer) {
        let now = Instant::now();
        for command in commands {
            let message = match command {
                AudioCommand::LoadSample { sound_id, .. } => match mixer.take_sample(sound_id) {
                    Some(sample) => SfxMessage::Sample(sound_id, sample),
                    None => continue,
                },
                other => SfxMessage::Command(other, now),
            };
            self.backlog.push_back(message);
        }
        while let Some(message) = self.backlog.pop_front() {
            match self.queue.try_send(message) {
                Ok(()) => {}
                Err(TrySendError::Full(message)) => {
                    self.backlog.push_front(message);
                    break;
                }
                Err(TrySendError::Disconnected(_)) => self.closed = true,
            }
        }
        if self.backlog.len() > QUEUE_MESSAGES {
            self.closed = true;
        }
        if self.closed {
            self.backlog.clear();
        }
    }
}

impl SfxRenderer {
    fn receive(&mut self) {
        while let Ok(message) = self.queue.try_recv() {
            match message {
                SfxMessage::Command(command, at) => {
                    let late_ms = at.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                    self.mixer.apply(command, late_ms);
                }
                SfxMessage::Sample(sound_id, sample) => {
                    self.mixer.insert_sample(sound_id, sample);
                }
            }
        }
    }

    fn mix(mixer: &mut RealtimeMixer, played: &AtomicU64, out: &mut [f32]) {
        mixer.render(out);
        played.fetch_add((out.len() / 2) as u64, Ordering::Relaxed);
    }

    /// Fills `out` with interleaved stereo at the device's sample rate.
    pub fn render(&mut self, out: &mut [f32]) {
        self.receive();
        if self.step == 1.0 {
            Self::mix(&mut self.mixer, &self.played, out);
            return;
        }
        for frame in out.chunks_exact_mut(2) {
            while self.phase >= 1.0 {
                if self.block_pos == BLOCK_FRAMES {
                    Self::mix(&mut self.mixer, &self.played, &mut self.block);
                    self.block_pos = 0;
                }
                self.from = self.to;
                self.to = [
                    self.block[self.block_pos * 2],
                    self.block[self.block_pos * 2 + 1],
                ];
                self.block_pos += 1;
                self.phase -= 1.0;
            }
            let t = self.phase as f32;
            frame[0] = self.from[0] + (self.to[0] - self.from[0]) * t;
            frame[1] = self.from[1] + (self.to[1] - self.from[1]) * t;
            self.phase += self.step;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_audio::MIX_MAX_VOLUME;

    fn tone(frames: usize, period: usize) -> ResampledStereo {
        ResampledStereo {
            src_sample_rate: TARGET_SAMPLE_RATE,
            src_channels: 2,
            src_bits: 16,
            stereo_i16: (0..frames)
                .flat_map(|i| {
                    let s = if i % period < period / 2 {
                        9_000
                    } else {
                        -9_000
                    };
                    [s, s / 2]
                })
                .collect(),
        }
    }

    fn streaming_mixer(frames: usize) -> AudioMixer {
        let mut game = AudioMixer::new();
        game.insert_sample(1, tone(frames, 100));
        game.begin_stream();
        game.play_sound(1, false, MIX_MAX_VOLUME, 100, 100);
        game
    }

    fn pump(game: &mut AudioMixer, sfx: &mut SfxSender) {
        game.advance_stream(sfx.take_played_frames());
        let commands = game.take_stream_commands(false);
        sfx.send(commands, game);
    }

    #[test]
    fn callback_mixes_exactly_what_the_event_loop_would_have() {
        let mut direct = AudioMixer::new();
        direct.insert_sample(1, tone(3_000, 100));
        direct.play_sound(1, false, MIX_MAX_VOLUME, 100, 100);

        let mut game = streaming_mixer(3_000);
        let (mut sfx, mut renderer) = sfx_channel(TARGET_SAMPLE_RATE);
        for _ in 0..30 {
            pump(&mut game, &mut sfx);
            let (mut expected, mut actual) = ([0.0f32; 256], [0.0f32; 256]);
            direct.mix_f32(&mut expected);
            renderer.render(&mut actual);
            assert_eq!(actual, expected);
        }
        pump(&mut game, &mut sfx);
        assert_eq!(game.active_channel_count(), 0);
        assert_eq!(game.loaded_count(), 1, "PCM moved, length still known");
        assert!(game.pending_sample(1).is_none());
    }

    #[test]
    fn device_rate_changes_neither_pitch_nor_length() {
        for rate in [44_100u32, 48_000, 96_000, 22_050] {
            let mut game = streaming_mixer(44_100);
            let (mut sfx, mut renderer) = sfx_channel(rate);
            pump(&mut game, &mut sfx);
            let mut out = vec![0.0f32; rate as usize * 4];
            renderer.render(&mut out);
            let left: Vec<f32> = out.iter().step_by(2).copied().collect();
            let end = left.iter().rposition(|s| *s != 0.0).unwrap() as f64;
            assert!((end / f64::from(rate) - 1.0).abs() < 0.001, "{rate}: {end}");
            let rises = left
                .windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count();
            assert!((439..=442).contains(&rises), "{rate}: {rises} periods");
        }
    }

    #[test]
    fn closes_when_nobody_consumes() {
        let mut game = streaming_mixer(100);
        let (mut sfx, renderer) = sfx_channel(48_000);
        for _ in 0..QUEUE_MESSAGES {
            game.stop_all();
            game.stop_all();
            pump(&mut game, &mut sfx);
        }
        for _ in 0..QUEUE_MESSAGES {
            game.stop_all();
        }
        pump(&mut game, &mut sfx);
        assert!(!sfx.is_open());
        drop(renderer);

        let (mut sfx, renderer) = sfx_channel(48_000);
        drop(renderer);
        game.stop_all();
        pump(&mut game, &mut sfx);
        assert!(!sfx.is_open());
    }
}
