//! Low-latency `128`-frame `cpal` audio driver (CoreAudio / WASAPI / ALSA) with graceful
//! silent-mode fallback on headless CI or remote sessions without active audio hardware.

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, Stream, StreamConfig};

use crate::bgm::BgmPlayer;
use crate::host::{BgmCommand, DesktopEngineHost};

/// Target low-latency audio buffer size in stereo frames (`128 / 44100 ≈ 2.90 ms`).
pub const TARGET_AUDIO_BUFFER_FRAMES: u32 = 128;

/// Shared mixer state accessed by both the main loop (for BGM commands & ticks) and the
/// real-time audio callback thread.
pub struct SharedAudioState<H: DesktopEngineHost> {
    pub host: H,
    pub bgm: BgmPlayer,
    scratch: Vec<f32>,
}

impl<H: DesktopEngineHost> SharedAudioState<H> {
    pub fn new(host: H, bgm: BgmPlayer) -> Self {
        Self {
            host,
            bgm,
            scratch: Vec::with_capacity(TARGET_AUDIO_BUFFER_FRAMES as usize * 2),
        }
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

    fn render_channels_f32(&mut self, out: &mut [f32], channels: usize) {
        if channels == 2 {
            self.render_stereo_f32(out);
            return;
        }
        let ch = channels.max(1);
        let frames = out.len() / ch;
        let needed = frames * 2;
        if self.scratch.len() < needed {
            self.scratch.resize(needed, 0.0);
        }
        let stereo = &mut self.scratch[..needed];
        self.host.mix_audio(stereo);
        self.bgm.mix_into(stereo);
        for f in 0..frames {
            let l = stereo[f * 2].clamp(-1.0, 1.0);
            let r = stereo[f * 2 + 1].clamp(-1.0, 1.0);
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

/// Live desktop audio output handle (or silent fallback when no endpoint is available).
pub struct DesktopAudio {
    _stream: Option<Stream>,
    sample_rate: u32,
    channels: u16,
    silent_fallback: bool,
}

impl DesktopAudio {
    pub fn start<H: DesktopEngineHost>(
        shared: Arc<Mutex<SharedAudioState<H>>>,
        force_silent: bool,
    ) -> Self {
        if force_silent {
            return Self::silent();
        }
        match Self::try_open_default(shared) {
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
            sample_rate: 44_100,
            channels: 2,
            silent_fallback: true,
        }
    }

    pub fn is_silent(&self) -> bool {
        self.silent_fallback
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    fn try_open_default<H: DesktopEngineHost>(
        shared: Arc<Mutex<SharedAudioState<H>>>,
    ) -> Result<Self, String> {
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

        if let Ok(mut guard) = shared.lock() {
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

        let stream = build_typed_stream(&device, sample_format, preferred_cfg, Arc::clone(&shared))
            .or_else(|_| build_typed_stream(&device, sample_format, fallback_cfg, shared))?;
        stream
            .play()
            .map_err(|e| format!("audio stream play failed: {e}"))?;

        Ok(Self {
            _stream: Some(stream),
            sample_rate,
            channels,
            silent_fallback: false,
        })
    }
}

fn build_typed_stream<H: DesktopEngineHost>(
    device: &cpal::Device,
    sample_format: SampleFormat,
    config: StreamConfig,
    shared: Arc<Mutex<SharedAudioState<H>>>,
) -> Result<Stream, String> {
    let ch = config.channels as usize;
    let err_fn = |err| eprintln!("[lf2-desktop] audio stream error: {err}");

    match sample_format {
        SampleFormat::F32 => device
            .build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    if let Ok(mut guard) = shared.try_lock() {
                        guard.render_channels_f32(data, ch);
                    } else {
                        data.fill(0.0);
                    }
                },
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
                        if let Ok(mut guard) = shared.try_lock() {
                            guard.render_channels_f32(buf, ch);
                        } else {
                            buf.fill(0.0);
                        }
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
                        if let Ok(mut guard) = shared.try_lock() {
                            guard.render_channels_f32(buf, ch);
                        } else {
                            buf.fill(0.0);
                        }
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
    fn silent_mode_initializes_without_audio_device() {
        let shared = Arc::new(Mutex::new(SharedAudioState::new(
            DemoHost::new(Edition::Vanilla),
            BgmPlayer::new(PathBuf::from("."), Edition::Vanilla, 44_100),
        )));
        let audio = DesktopAudio::start(shared, true);
        assert!(audio.is_silent());
        assert_eq!(audio.sample_rate(), 44_100);
        assert_eq!(audio.channels(), 2);
    }
}
