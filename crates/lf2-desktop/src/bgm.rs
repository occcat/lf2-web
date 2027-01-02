//! 100% pure-Rust MP3/PCM BGM decoder and streaming mixer powered by `symphonia`.

use std::fs::File;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use lf2_core::constants::Edition;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Decoded interleaved stereo `f32` audio track at a known sample rate.
#[derive(Clone, Debug)]
pub struct DecodedStereoTrack {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

/// Stateful BGM player mixed directly inside the low-latency desktop audio callback.
pub struct BgmPlayer {
    assets_root: PathBuf,
    edition: Edition,
    output_sample_rate: u32,
    current_path: Option<String>,
    track: Option<DecodedStereoTrack>,
    cursor_frames: f64,
    volume: f32,
    looping: bool,
    paused: bool,
    /// Counts what was asked for. What was read for an earlier one is not played.
    asked: u64,
}

/// A track that [`BgmPlayer::begin`] needs the samples of. Reading them takes longer than the game can
/// wait.
pub struct WantedTrack {
    file: PathBuf,
    asked: u64,
}

impl WantedTrack {
    /// What belongs into [`BgmPlayer::finish`].
    pub fn read(&self) -> Option<DecodedStereoTrack> {
        let track = decode_audio_file(&self.file).ok()?;
        (!track.samples.is_empty()).then_some(track)
    }
}

impl BgmPlayer {
    pub fn new(assets_root: PathBuf, edition: Edition, output_sample_rate: u32) -> Self {
        Self {
            assets_root,
            edition,
            output_sample_rate: output_sample_rate.max(8_000),
            current_path: None,
            track: None,
            cursor_frames: 0.0,
            volume: 0.85,
            looping: true,
            paused: false,
            asked: 0,
        }
    }

    pub fn set_output_sample_rate(&mut self, sample_rate: u32) {
        self.output_sample_rate = sample_rate.max(8_000);
    }

    /// Plays the tracks of `edition` from now on. They have the same names in every edition, so the
    /// one that was playing ends.
    pub fn set_edition(&mut self, edition: Edition) {
        if self.edition != edition {
            self.edition = edition;
            self.stop();
        }
    }

    pub fn is_playing(&self) -> bool {
        self.track.is_some() && !self.paused
    }

    pub fn current_path(&self) -> Option<&str> {
        self.current_path.as_deref()
    }

    /// Resolve a logical BGM path (such as `bgm/main.wma` or `bgm/vanilla/main.mp3`) under
    /// `assets_root` and decode it via pure-Rust `symphonia`.
    pub fn play(&mut self, logical_path: &str, volume_pct: u8, looping: bool) -> bool {
        if let Some(wanted) = self.begin(logical_path, volume_pct, looping) {
            let track = wanted.read();
            self.finish(&wanted, track);
        }
        self.track.is_some()
    }

    /// The same without waiting for the samples. It is silent until [`Self::finish`] brings them, unless
    /// the track is there already.
    pub fn begin(
        &mut self,
        logical_path: &str,
        volume_pct: u8,
        looping: bool,
    ) -> Option<WantedTrack> {
        self.volume = (volume_pct.min(100) as f32) / 100.0;
        self.looping = looping;
        self.paused = false;
        if self.current_path.as_deref() == Some(logical_path) {
            return None;
        }

        self.forget_track();
        let file = resolve_bgm_file(&self.assets_root, self.edition, logical_path)?;
        self.current_path = Some(logical_path.to_string());
        Some(WantedTrack {
            file,
            asked: self.asked,
        })
    }

    /// The samples of a track are there, or cannot be had.
    pub fn finish(&mut self, wanted: &WantedTrack, track: Option<DecodedStereoTrack>) {
        if wanted.asked != self.asked {
            return;
        }
        if track.is_none() {
            // It is tried again the next time.
            self.current_path = None;
        }
        self.track = track;
    }

    fn forget_track(&mut self) {
        self.asked += 1;
        self.current_path = None;
        self.track = None;
        self.cursor_frames = 0.0;
    }

    /// Load an already-decoded track directly (used by unit tests and custom providers).
    pub fn load_track(
        &mut self,
        name: impl Into<String>,
        track: DecodedStereoTrack,
        volume_pct: u8,
        looping: bool,
    ) {
        self.forget_track();
        self.current_path = Some(name.into());
        self.track = Some(track);
        self.volume = (volume_pct.min(100) as f32) / 100.0;
        self.looping = looping;
        self.paused = false;
    }

    pub fn stop(&mut self) {
        self.forget_track();
        self.paused = false;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn set_volume(&mut self, volume_pct: u8) {
        self.volume = (volume_pct.min(100) as f32) / 100.0;
    }

    /// Additively mix BGM into an interleaved stereo `f32` buffer with arbitrary-ratio linear
    /// resampling to match the live OS audio output sample rate.
    pub fn mix_into(&mut self, out_interleaved_stereo: &mut [f32]) {
        if self.paused || self.volume <= 0.0 {
            return;
        }
        let Some(track) = self.track.as_ref() else {
            return;
        };
        let total_frames = track.samples.len() / 2;
        if total_frames == 0 {
            return;
        }

        let ratio = (track.sample_rate as f64) / (self.output_sample_rate as f64);
        let gain = self.volume;
        let mut ended = false;

        for out_frame in out_interleaved_stereo.chunks_exact_mut(2) {
            if self.cursor_frames >= total_frames as f64 {
                if self.looping {
                    self.cursor_frames %= total_frames as f64;
                } else {
                    ended = true;
                    break;
                }
            }
            let idx0 = (self.cursor_frames as usize).min(total_frames - 1);
            let frac = (self.cursor_frames - idx0 as f64) as f32;
            let idx1 = if idx0 + 1 < total_frames {
                idx0 + 1
            } else if self.looping {
                0
            } else {
                idx0
            };

            let l0 = track.samples[idx0 * 2];
            let r0 = track.samples[idx0 * 2 + 1];
            let l1 = track.samples[idx1 * 2];
            let r1 = track.samples[idx1 * 2 + 1];

            out_frame[0] += (l0 + (l1 - l0) * frac) * gain;
            out_frame[1] += (r0 + (r1 - r0) * frac) * gain;
            self.cursor_frames += ratio;
        }

        if ended {
            self.forget_track();
        }
    }
}

/// Resolve `bgm/<stem>.wma`, `data/<stem>.wma`, or relative `.mp3` paths across `dist/bgm/{family}/`.
pub fn resolve_bgm_file(
    assets_root: &Path,
    edition: Edition,
    logical_path: &str,
) -> Option<PathBuf> {
    let norm = logical_path.trim().replace('\\', "/");
    let stripped = norm.trim_start_matches('/');
    let direct = assets_root.join(stripped);
    if direct.is_file() {
        return Some(direct);
    }

    let family = if edition.is_vanilla() {
        "vanilla"
    } else if edition.is_ntsd() {
        "ntsd"
    } else {
        "kate"
    };

    let file_name = Path::new(stripped)
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    let stem = file_name
        .strip_suffix(".wma")
        .or_else(|| file_name.strip_suffix(".mp3"))
        .unwrap_or(&file_name);

    let candidates = [
        assets_root
            .join("bgm")
            .join(family)
            .join(format!("{stem}.mp3")),
        assets_root
            .join("dist")
            .join("bgm")
            .join(family)
            .join(format!("{stem}.mp3")),
        assets_root.join("bgm").join(format!("{stem}.mp3")),
        assets_root.join("bgm/vanilla").join(format!("{stem}.mp3")),
        assets_root
            .join("dist/bgm/vanilla")
            .join(format!("{stem}.mp3")),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Decode an MP3 or PCM file on disk using pure-Rust `symphonia`.
pub fn decode_audio_file(path: &Path) -> Result<DecodedStereoTrack, String> {
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    decode_media_source(Box::new(file), hint)
}

/// Decode an MP3 or PCM byte slice in memory using pure-Rust `symphonia`.
pub fn decode_audio_bytes(
    bytes: Vec<u8>,
    ext_hint: Option<&str>,
) -> Result<DecodedStereoTrack, String> {
    let mut hint = Hint::new();
    if let Some(ext) = ext_hint {
        hint.with_extension(ext);
    }
    decode_media_source(Box::new(Cursor::new(bytes)), hint)
}

fn decode_media_source(
    source: Box<dyn MediaSource>,
    hint: Hint,
) -> Result<DecodedStereoTrack, String> {
    let mss = MediaSourceStream::new(source, Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("probe failed: {e}"))?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| "no supported audio track found".to_string())?;
    let track_id = track.id;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(44_100);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("codec init failed: {e}"))?;

    let mut stereo_out = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let capacity = decoded.capacity() as u64;
        let sbuf = sample_buf.get_or_insert_with(|| SampleBuffer::<f32>::new(capacity, spec));
        if sbuf.capacity() < decoded.frames() * channels {
            *sbuf = SampleBuffer::<f32>::new(capacity, spec);
        }
        sbuf.copy_interleaved_ref(decoded);
        let interleaved = sbuf.samples();
        if channels == 1 {
            stereo_out.reserve(interleaved.len() * 2);
            for &s in interleaved {
                stereo_out.push(s);
                stereo_out.push(s);
            }
        } else {
            stereo_out.reserve((interleaved.len() / channels) * 2);
            for frame in interleaved.chunks_exact(channels) {
                stereo_out.push(frame[0]);
                stereo_out.push(frame[1]);
            }
        }
    }

    Ok(DecodedStereoTrack {
        sample_rate,
        samples: stereo_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgm_player_mixes_loops_and_resamples() {
        let mut player = BgmPlayer::new(PathBuf::from("."), Edition::Vanilla, 44_100);
        player.load_track(
            "test",
            DecodedStereoTrack {
                sample_rate: 44_100,
                samples: vec![0.5, -0.5, 0.25, -0.25],
            },
            100,
            true,
        );
        let mut out = [0.0f32; 8];
        player.mix_into(&mut out);
        assert!((out[0] - 0.5).abs() < 1e-6);
        assert!((out[1] + 0.5).abs() < 1e-6);
        assert!((out[2] - 0.25).abs() < 1e-6);
        assert!((out[4] - 0.5).abs() < 1e-6, "loop wraps cleanly");

        player.set_paused(true);
        let mut silent = [0.0f32; 4];
        player.mix_into(&mut silent);
        assert_eq!(silent, [0.0; 4]);
    }

    #[test]
    fn a_track_that_comes_late_is_not_played() {
        let tmp = std::env::temp_dir().join(format!("lf2_bgm_late_{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("bgm/vanilla")).unwrap();
        for name in ["main.mp3", "boss1.mp3"] {
            std::fs::write(tmp.join("bgm/vanilla").join(name), b"no music").unwrap();
        }
        let track = || {
            Some(DecodedStereoTrack {
                sample_rate: 44_100,
                samples: vec![0.5; 8],
            })
        };
        let mut player = BgmPlayer::new(tmp.clone(), Edition::Vanilla, 44_100);
        let main = player.begin("bgm/main.wma", 100, true).unwrap();
        assert!(!player.is_playing());
        // The game asks again while the file is being read.
        assert!(player.begin("bgm/main.wma", 100, true).is_none());
        let boss = player.begin("bgm/boss1.wma", 100, true).unwrap();
        player.finish(&main, track());
        assert!(!player.is_playing());
        player.finish(&boss, track());
        assert!(player.is_playing());
        assert!(player.begin("bgm/boss1.wma", 50, true).is_none());

        let main = player.begin("bgm/main.wma", 100, true).unwrap();
        player.stop();
        player.finish(&main, track());
        assert!(!player.is_playing());

        // One that cannot be read is tried again the next time, and paused is paused.
        let broken = player.begin("bgm/main.wma", 100, true).unwrap();
        player.finish(&broken, broken.read());
        assert_eq!(player.current_path(), None);
        let again = player.begin("bgm/main.wma", 100, true).unwrap();
        player.set_paused(true);
        player.finish(&again, track());
        assert!(!player.is_playing());
        player.set_paused(false);
        assert!(player.is_playing());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolves_family_mp3_for_legacy_wma_request() {
        let tmp = std::env::temp_dir().join(format!("lf2_bgm_test_{}", std::process::id()));
        let mp3 = tmp.join("bgm/kate/main.mp3");
        std::fs::create_dir_all(mp3.parent().unwrap()).unwrap();
        std::fs::write(&mp3, b"placeholder").unwrap();

        let resolved = resolve_bgm_file(&tmp, Edition::Kate1, "bgm/main.wma");
        assert_eq!(resolved.as_deref(), Some(mp3.as_path()));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn gracefully_rejects_corrupt_mp3_bytes() {
        assert!(decode_audio_bytes(b"not-an-mp3".to_vec(), Some("mp3")).is_err());
    }

    #[test]
    #[ignore = "requires local dist/bgm/vanilla/main.mp3"]
    fn decodes_real_local_mp3_bgm_with_symphonia() {
        let dist = lf2_testkit::dist::DistDir::locate();
        let path = dist.root().join("bgm/vanilla/main.mp3");
        if !path.is_file() {
            let reason = "dist/bgm/vanilla/main.mp3 does not exist";
            lf2_testkit::report_skipped("bgm", "decoding a real MP3 soundtrack", reason);
            return;
        }
        let track = decode_audio_file(&path).expect("real MP3 decodes cleanly");
        assert_eq!(track.sample_rate, 44_100);
        assert!(track.samples.len() > 44_100 * 2 * 10);
        assert!(track.samples.iter().any(|&s| s.abs() > 0.05));
    }
}
