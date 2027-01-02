//! Low-latency `128`-frame `cpal` audio driver (CoreAudio / WASAPI / ALSA) with graceful
//! silent-mode fallback on headless CI or remote sessions without active audio hardware.
//!
//! Sound effects are mixed inside the callback from a lock-free command queue ([`crate::sfx`]).
//! BGM, and the PCM ring of hosts without a command stream, sit behind a mutex that the callback
//! only ever tries to take: contention costs one block of music, never a sound effect.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, SampleFormat, Stream, StreamConfig};

use crate::bgm::BgmPlayer;
use crate::host::{BgmCommand, DesktopEngineHost};
use crate::sfx::{sfx_channel, SfxRenderer, SfxSender};

/// Target low-latency audio buffer size in stereo frames (`128 / 44100 ≈ 2.90 ms`).
pub const TARGET_AUDIO_BUFFER_FRAMES: u32 = 128;

/// Stereo SFX ring buffer capacity in stereo frames (`4096 / 44100 ≈ 92 ms` max headroom).
const SFX_RING_CAPACITY_FRAMES: usize = 4096;

/// Target queued SFX buffer depth fed from the main loop (`~1456` frames ≈ 1 tick @ 44.1 kHz).
pub const TARGET_QUEUED_SFX_FRAMES: usize = 2048;

/// Thread-safe audio sink shared between the main loop (pushes mixed SFX & BGM commands)
/// and the real-time `cpal` callback thread (consumes SFX ring + mixes pure-Rust MP3 BGM).
pub struct AudioSink {
    bgm: BgmPlayer,
    ring: Vec<f32>,
    read_pos: usize,
    write_pos: usize,
    avail_frames: usize,
}

impl AudioSink {
    pub fn new(bgm: BgmPlayer) -> Self {
        Self {
            bgm,
            ring: vec![0.0f32; SFX_RING_CAPACITY_FRAMES * 2],
            read_pos: 0,
            write_pos: 0,
            avail_frames: 0,
        }
    }

    pub fn bgm_mut(&mut self) -> &mut BgmPlayer {
        &mut self.bgm
    }

    pub fn available_frames(&self) -> usize {
        self.avail_frames
    }

    pub fn apply_bgm_command(&mut self, cmd: BgmCommand) {
        match cmd {
            BgmCommand::Play {
                path,
                volume,
                looping,
            } => {
                self.bgm.play(&path, volume, looping);
            }
            BgmCommand::Stop => self.bgm.stop(),
            BgmCommand::Pause(paused) => self.bgm.set_paused(paused),
            BgmCommand::SetVolume(vol) => self.bgm.set_volume(vol),
            BgmCommand::Edition(edition) => self.bgm.set_edition(edition),
        }
    }

    /// Appends interleaved stereo `f32` SFX frames produced by the main-thread engine mixer.
    pub fn push_sfx_stereo(&mut self, interleaved_stereo: &[f32]) {
        let frames = interleaved_stereo.len() / 2;
        for f in 0..frames {
            if self.avail_frames >= SFX_RING_CAPACITY_FRAMES {
                self.read_pos = (self.read_pos + 1) % SFX_RING_CAPACITY_FRAMES;
                self.avail_frames -= 1;
            }
            let off = self.write_pos * 2;
            self.ring[off] = interleaved_stereo[f * 2];
            self.ring[off + 1] = interleaved_stereo[f * 2 + 1];
            self.write_pos = (self.write_pos + 1) % SFX_RING_CAPACITY_FRAMES;
            self.avail_frames += 1;
        }
    }

    /// Pops buffered SFX frames and mixes pure-Rust MP3 BGM into `out_interleaved_stereo`.
    pub fn render_stereo_f32(&mut self, out_interleaved_stereo: &mut [f32]) {
        let frames = out_interleaved_stereo.len() / 2;
        for f in 0..frames {
            let dst = f * 2;
            if self.avail_frames > 0 {
                let off = self.read_pos * 2;
                out_interleaved_stereo[dst] = self.ring[off];
                out_interleaved_stereo[dst + 1] = self.ring[off + 1];
                self.read_pos = (self.read_pos + 1) % SFX_RING_CAPACITY_FRAMES;
                self.avail_frames -= 1;
            } else {
                out_interleaved_stereo[dst] = 0.0;
                out_interleaved_stereo[dst + 1] = 0.0;
            }
        }
        self.bgm.mix_into(out_interleaved_stereo);
        for s in out_interleaved_stereo.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }
}

/// Does what the game asks for its music. A track is read on a thread of its own: the game goes on, and
/// so does the sound.
pub fn direct_music(sink: &Arc<Mutex<AudioSink>>, cmd: BgmCommand) {
    let Ok(mut held) = sink.lock() else {
        return;
    };
    let BgmCommand::Play {
        path,
        volume,
        looping,
    } = cmd
    else {
        return held.apply_bgm_command(cmd);
    };
    let Some(wanted) = held.bgm.begin(&path, volume, looping) else {
        return;
    };
    drop(held);
    let sink = Arc::clone(sink);
    std::thread::spawn(move || {
        let track = wanted.read();
        if let Ok(mut sink) = sink.lock() {
            sink.bgm.finish(&wanted, track);
        }
    });
}

/// Everything the `cpal` callback owns.
struct CallbackMixer {
    sfx: SfxRenderer,
    sink: Arc<Mutex<AudioSink>>,
    stereo: Vec<f32>,
    sfx_buf: Vec<f32>,
}

impl CallbackMixer {
    fn new(sfx: SfxRenderer, sink: Arc<Mutex<AudioSink>>) -> Self {
        let len = TARGET_AUDIO_BUFFER_FRAMES as usize * 2;
        Self {
            sfx,
            sink,
            stereo: vec![0.0; len],
            sfx_buf: vec![0.0; len],
        }
    }

    fn render_channels_f32(&mut self, out: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let frames = out.len() / ch;
        let needed = frames * 2;
        if self.stereo.len() < needed {
            self.stereo.resize(needed, 0.0);
            self.sfx_buf.resize(needed, 0.0);
        }
        let stereo = &mut self.stereo[..needed];
        let sfx = &mut self.sfx_buf[..needed];
        self.sfx.render(sfx);
        if let Ok(mut sink) = self.sink.try_lock() {
            sink.render_stereo_f32(stereo);
        } else {
            stereo.fill(0.0);
        }
        for (s, x) in stereo.iter_mut().zip(sfx.iter()) {
            *s = (*s + *x).clamp(-1.0, 1.0);
        }
        for f in 0..frames {
            let l = stereo[f * 2];
            let r = stereo[f * 2 + 1];
            let dst = &mut out[f * ch..(f + 1) * ch];
            if ch == 1 {
                dst[0] = (l + r) * 0.5;
            } else {
                dst[0] = l;
                dst[1] = r;
                for extra in &mut dst[2..] {
                    *extra = 0.0;
                }
            }
        }
    }
}

/// Convenience synchronous host + BGM mixer for headless verification and unit tests.
pub struct SharedAudioState<H: DesktopEngineHost> {
    pub host: H,
    pub bgm: BgmPlayer,
}

impl<H: DesktopEngineHost> SharedAudioState<H> {
    pub fn new(host: H, bgm: BgmPlayer) -> Self {
        Self { host, bgm }
    }

    pub fn apply_bgm_command(&mut self, cmd: BgmCommand) {
        match cmd {
            BgmCommand::Play {
                path,
                volume,
                looping,
            } => {
                self.bgm.play(&path, volume, looping);
            }
            BgmCommand::Stop => self.bgm.stop(),
            BgmCommand::Pause(paused) => self.bgm.set_paused(paused),
            BgmCommand::SetVolume(vol) => self.bgm.set_volume(vol),
            BgmCommand::Edition(edition) => self.bgm.set_edition(edition),
        }
    }

    /// Mix `frames` stereo samples from the engine SFX mixer + pure-Rust MP3 BGM player into
    /// `out_interleaved_stereo`, soft-clamping to `[-1.0, 1.0]`.
    pub fn render_stereo_f32(&mut self, out_interleaved_stereo: &mut [f32]) {
        self.host.mix_audio(out_interleaved_stereo);
        self.bgm.mix_into(out_interleaved_stereo);
        for s in out_interleaved_stereo.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }
}

/// Live desktop audio output handle (or silent fallback when no endpoint is available).
pub struct DesktopAudio {
    _stream: Option<Stream>,
    sfx: Option<SfxSender>,
    sample_rate: u32,
    channels: u16,
    silent_fallback: bool,
    /// The system has taken away what it was played on, like headphones that were pulled out.
    is_lost: Arc<AtomicBool>,
}

impl DesktopAudio {
    pub fn start(sink: Arc<Mutex<AudioSink>>, force_silent: bool) -> Self {
        if force_silent {
            return Self::silent();
        }
        match Self::try_open_default(sink) {
            Ok(active) => active,
            Err(reason) => {
                eprintln!("[lf2-desktop] Audio running in silent mode: {reason}");
                Self::silent()
            }
        }
    }

    fn silent() -> Self {
        Self {
            _stream: None,
            sfx: None,
            sample_rate: 44_100,
            channels: 2,
            silent_fallback: true,
            is_lost: Arc::default(),
        }
    }

    /// Whether there was a sound that can no longer be heard. Another start finds what there is now.
    pub fn is_lost(&self) -> bool {
        self.is_lost.load(Ordering::Relaxed)
    }

    pub fn is_silent(&self) -> bool {
        self.silent_fallback
    }

    /// Stops the sound where it is, for a game that waits, or goes on with it.
    pub fn set_paused(&self, is_paused: bool) {
        let Some(stream) = &self._stream else {
            return;
        };
        let done = if is_paused {
            stream.pause()
        } else {
            stream.play()
        };
        if let Err(err) = done {
            eprintln!("[lf2-desktop] the sound cannot pause or go on: {err}");
        }
    }

    /// Command queue of the mixer inside the callback, while the callback is consuming it.
    pub fn sfx_mut(&mut self) -> Option<&mut SfxSender> {
        self.sfx.as_mut().filter(|sfx| sfx.is_open())
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    fn try_open_default(sink: Arc<Mutex<AudioSink>>) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no default audio output device".to_string())?;
        let default_cfg = device
            .default_output_config()
            .map_err(|e| format!("default_output_config failed: {e}"))?;

        let sample_format = default_cfg.sample_format();
        let channels = default_cfg.channels().max(1);
        let sample_rate = default_cfg.sample_rate();

        if let Ok(mut guard) = sink.lock() {
            guard.bgm.set_output_sample_rate(sample_rate);
        }

        let preferred_cfg = StreamConfig {
            channels,
            sample_rate,
            buffer_size: BufferSize::Fixed(TARGET_AUDIO_BUFFER_FRAMES),
        };
        let fallback_cfg = StreamConfig {
            channels,
            sample_rate,
            buffer_size: BufferSize::Default,
        };

        let is_lost = Arc::new(AtomicBool::new(false));
        let open = |config| {
            let (sender, renderer) = sfx_channel(sample_rate);
            let mixer = CallbackMixer::new(renderer, Arc::clone(&sink));
            let lost = Arc::clone(&is_lost);
            build_typed_stream(&device, sample_format, config, mixer, lost)
                .map(|stream| (stream, sender))
        };
        // Android knows best what its devices need, and is quick with that.
        let (stream, sfx) = if cfg!(target_os = "android") {
            open(fallback_cfg)?
        } else {
            open(preferred_cfg).or_else(|_| open(fallback_cfg))?
        };
        stream
            .play()
            .map_err(|e| format!("audio stream play failed: {e}"))?;

        Ok(Self {
            _stream: Some(stream),
            sfx: Some(sfx),
            sample_rate,
            channels,
            silent_fallback: false,
            is_lost,
        })
    }
}

fn build_typed_stream(
    device: &cpal::Device,
    sample_format: SampleFormat,
    config: StreamConfig,
    mut mixer: CallbackMixer,
    is_lost: Arc<AtomicBool>,
) -> Result<Stream, String> {
    let ch = config.channels as usize;
    let err_fn = move |err: cpal::Error| {
        eprintln!("[lf2-desktop] audio stream error: {err}");
        if matches!(
            err.kind(),
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
        ) {
            is_lost.store(true, Ordering::Relaxed);
        }
    };

    match sample_format {
        SampleFormat::F32 => device
            .build_output_stream(
                config,
                move |data: &mut [f32], _| mixer.render_channels_f32(data, ch),
                err_fn,
                None,
            )
            .map_err(|e| format!("build_output_stream(f32) failed: {e}")),
        SampleFormat::I16 => {
            let mut tmp = Vec::<f32>::new();
            device
                .build_output_stream(
                    config,
                    move |data: &mut [i16], _| {
                        if tmp.len() < data.len() {
                            tmp.resize(data.len(), 0.0);
                        }
                        let buf = &mut tmp[..data.len()];
                        mixer.render_channels_f32(buf, ch);
                        for (dst, &src) in data.iter_mut().zip(buf.iter()) {
                            *dst = (src.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        }
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("build_output_stream(i16) failed: {e}"))
        }
        SampleFormat::U16 => {
            let mut tmp = Vec::<f32>::new();
            device
                .build_output_stream(
                    config,
                    move |data: &mut [u16], _| {
                        if tmp.len() < data.len() {
                            tmp.resize(data.len(), 0.0);
                        }
                        let buf = &mut tmp[..data.len()];
                        mixer.render_channels_f32(buf, ch);
                        for (dst, &src) in data.iter_mut().zip(buf.iter()) {
                            let u = ((src.clamp(-1.0, 1.0) * 0.5) + 0.5) * u16::MAX as f32;
                            *dst = u as u16;
                        }
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("build_output_stream(u16) failed: {e}"))
        }
        other => Err(format!("unsupported sample format: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use lf2_core::constants::Edition;

    use super::*;
    use crate::bgm::DecodedStereoTrack;
    use crate::host::DemoHost;

    #[test]
    fn shared_mixer_combines_host_sfx_and_bgm_with_clamping() {
        let mut host = DemoHost::new(Edition::Kate1);
        host.on_key(0x41, true);
        let mut bgm = BgmPlayer::new(PathBuf::from("."), Edition::Kate1, 44_100);
        bgm.load_track(
            "loud",
            DecodedStereoTrack {
                sample_rate: 44_100,
                samples: vec![0.95, -0.95, 0.95, -0.95],
            },
            100,
            true,
        );
        let mut state = SharedAudioState::new(host, bgm);
        let mut out = [0.0f32; TARGET_AUDIO_BUFFER_FRAMES as usize * 2];
        state.render_stereo_f32(&mut out);
        assert!(out.iter().all(|&s| (-1.0..=1.0).contains(&s)));
        assert!(out.iter().any(|&s| s.abs() > 0.5));
    }

    #[test]
    fn sound_effects_survive_a_held_bgm_lock() {
        let sink = Arc::new(Mutex::new(AudioSink::new(BgmPlayer::new(
            PathBuf::from("."),
            Edition::Vanilla,
            44_100,
        ))));
        if let Ok(mut s) = sink.lock() {
            s.push_sfx_stereo(&[0.25; 512]);
        }
        let (mut sender, renderer) = sfx_channel(44_100);
        let mut game = lf2_audio::AudioMixer::new();
        game.insert_sample(1, lf2_audio::PcmSample::new(44_100, 2, vec![16_384; 2_000]));
        game.begin_stream();
        game.play_sound(1, false, lf2_audio::MIX_MAX_VOLUME, 100, 100);
        let commands = game.take_stream_commands(false);
        sender.send(commands, &mut game);

        let mut callback = CallbackMixer::new(renderer, Arc::clone(&sink));
        let mut quad = [0.0f32; 128 * 4];
        {
            // The event loop decodes an MP3 while holding the lock.
            let _busy = sink.lock();
            callback.render_channels_f32(&mut quad, 4);
        }
        assert_eq!(quad[..4], [0.5, 0.5, 0.0, 0.0]);
        let mut stereo = [0.0f32; 256];
        callback.render_channels_f32(&mut stereo, 2);
        assert_eq!(stereo[0], 0.75, "ring and command stream add up");
    }

    #[test]
    fn silent_mode_initializes_without_audio_device() {
        let bgm = BgmPlayer::new(PathBuf::from("."), Edition::Vanilla, 44_100);
        let sink = Arc::new(Mutex::new(AudioSink::new(bgm)));
        let audio = DesktopAudio::start(sink, true);
        assert!(audio.is_silent());
        assert_eq!(audio.sample_rate(), 44_100);
        assert_eq!(audio.channels(), 2);
    }
}
