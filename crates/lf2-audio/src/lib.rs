#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! LF2 100% pure-Rust spatial audio mixer, tolerant WAV codec, BGM controller, and
//! GGPO rollback deduplication/micro-fade tracker (`#![forbid(unsafe_code)]`).

pub mod bgm;
pub mod mixer;
pub mod rollback;
pub mod sample;
pub mod stream;
pub mod wav;

pub use bgm::{
    bgm_track_filepath, bgm_track_name, wma_to_mp3_path, BgmCommand, BgmController,
    BGM_TRACK_BOSS1, BGM_TRACK_BOSS2, BGM_TRACK_MAIN, BGM_TRACK_OFF, BGM_TRACK_RANDOM,
    BGM_TRACK_STAGE1, BGM_TRACK_STAGE2, BGM_TRACK_STAGE3, BGM_TRACK_STAGE4, BGM_TRACK_STAGE5,
    DEFAULT_BGM_VOLUME,
};
pub use lf2_core::UiSoundId;
pub use mixer::{
    compute_ear_volumes, get_fixed_sound_path, get_ui_sound_path, is_kate_music_track_path,
    AudioMixer, FIXED_BATTLE_SOUND_PATHS, FIXED_SOUND_BASE, MAX_CHANNELS, MAX_FIXED_SOUNDS,
    MAX_ITEM_SOUNDS, MIX_MAX_VOLUME, NUM_FIXED_SOUNDS, UI_SOUND_BASE, UI_SOUND_PATHS,
};
pub use rollback::{
    cosine_fade_gain, AudioRollbackAction, AudioRollbackTracker, MICRO_FADE_FRAMES, MICRO_FADE_MS,
    ROLLBACK_WINDOW_TICKS,
};
pub use sample::PcmSample;
pub use stream::{
    AudioCommand, RealtimeMixer, VoiceStart, COMMAND_WORDS, LATE_LIMIT_MS, STREAM_ABI_VERSION,
    UI_LATE_LIMIT_MS,
};
pub use wav::{
    build_pcm_wav, decode_and_resample_44k, decode_wav, decode_wav_delta_pcm, encode_dp1_wav,
    encode_wav_delta_pcm, resample_to_stereo_f32, resample_to_stereo_i16, unwrap_wav_blob,
    DecodedWav, ResampledStereo, WavBuild, WavError, DP1_MAGIC, TARGET_SAMPLE_RATE,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn constant_stereo_sample(frames: usize, value: i16) -> ResampledStereo {
        ResampledStereo {
            src_sample_rate: TARGET_SAMPLE_RATE,
            src_channels: 2,
            src_bits: 16,
            stereo_i16: vec![value; frames * 2],
        }
    }

    #[test]
    fn dual_virtual_ear_panning_and_deduplication() {
        // Exact dual-ear math: left ear at 200, right ear at 600
        assert_eq!(compute_ear_volumes(200, 0), (100, 0));
        assert_eq!(compute_ear_volumes(600, 0), (0, 100));
        assert_eq!(compute_ear_volumes(400, 0), (100, 100));
        assert_eq!(compute_ear_volumes(300, 0), (100, 50));
        assert_eq!(compute_ear_volumes(500, 0), (50, 100));
        assert_eq!(compute_ear_volumes(1100, 0), (0, 0));
        assert_eq!(compute_ear_volumes(800, 200), (0, 100)); // camera_x = 200 -> screen_x = 600

        let mut mixer = AudioMixer::new();
        mixer.insert_sample(1, constant_stereo_sample(512, 16384));

        // Queue same sound twice at left ear in one tick -> deduplicated into 1 voice!
        mixer.queue_item_sound_at(200, 0, 1);
        mixer.queue_item_sound_at(200, 0, 1);
        mixer.flush_queued_sounds(None);
        assert_eq!(mixer.item_play_count(1), 1);
        assert_eq!(mixer.active_channel_count(), 1);
        assert_eq!(mixer.last_item_pan(1), -3000); // left accumulated to 200, right=0 -> ((0-200)*1500)/100

        let mut buf = [0.0f32; 256]; // 128 stereo frames (AudioWorklet quantum!)
        mixer.mix_f32(&mut buf);
        // Left channel audible (~0.5), right channel silent (0.0)
        assert!((buf[0] - 0.5).abs() < 1e-3);
        assert_eq!(buf[1], 0.0);
    }

    #[test]
    fn kate_wav_as_bgm_rules_centering_preemption_pause_and_clear() {
        assert!(is_kate_music_track_path("data/m_stage1.wav"));
        assert!(is_kate_music_track_path(r"DATA\MN_BOSS.WAV"));
        assert!(is_kate_music_track_path("data/mg_intro.wav"));
        assert!(!is_kate_music_track_path("data/m_none.wav"));
        assert!(!is_kate_music_track_path("data/m_join.wav"));
        assert!(!is_kate_music_track_path("data/m_ok.wav"));
        assert!(!is_kate_music_track_path("data/m_cancel.wav"));
        assert!(!is_kate_music_track_path("data/m_pass.wav"));
        assert!(!is_kate_music_track_path("data/m_end.wav"));
        assert!(!is_kate_music_track_path("data/001.wav"));

        let mut mixer = AudioMixer::new();
        mixer.register_sound_path(10, "data/m_kate_stage.wav");
        mixer.register_sound_path(11, "data/mg_kate_boss.wav");
        mixer.register_sound_path(12, "data/001.wav");
        mixer.insert_sample(10, constant_stereo_sample(4096, 16384));
        mixer.insert_sample(11, constant_stereo_sample(4096, 8192));
        mixer.insert_sample(12, constant_stereo_sample(4096, 4096));
        mixer.insert_sample(FIXED_SOUND_BASE, constant_stereo_sample(4096, 4096));
        mixer.insert_sample(UiSoundId::Pass as u32, constant_stereo_sample(4096, 4096));

        // Playing Kate WAV-as-BGM stops WMA BGM and forces centered L=100, R=100 even far offscreen
        assert!(mixer.bgm.play("bgm/stage1.wma"));
        mixer.bgm.take_commands();
        mixer.queue_item_sound_at(5000, 0, 10);
        mixer.flush_queued_sounds(None);
        assert!(!mixer.bgm.is_playing());
        assert_eq!(mixer.bgm.take_commands(), vec![BgmCommand::Stop]);
        assert_eq!(mixer.active_kate_bgm_path(), Some("data/m_kate_stage.wav"));

        // Verify centered L == R
        let mut buf = [0.0f32; 64];
        mixer.mix_f32(&mut buf);
        assert!((buf[0] - 0.5).abs() < 1e-3);
        assert!((buf[1] - 0.5).abs() < 1e-3);

        // Clean Kate BGM mode preempts prior Kate track when a new Kate track starts
        mixer.set_clean_kate_bgm_mode(true);
        mixer.play_sound(11, true, 64, 0, 100);
        assert_eq!(mixer.active_kate_bgm_path(), Some("data/mg_kate_boss.wav"));
        assert_eq!(mixer.active_channel_count(), 1);

        // Fill remaining 63 channels with SFX + trigger 1 more SFX -> Kate BGM MUST survive preemption!
        for _ in 0..70 {
            mixer.play_sound(12, true, MIX_MAX_VOLUME, 100, 100);
        }
        assert_eq!(mixer.active_kate_bgm_path(), Some("data/mg_kate_boss.wav"));
        assert_eq!(mixer.active_channel_count(), MAX_CHANNELS as u32);

        // Stop SFX, test F1 pause freezes Kate BGM without advancing
        mixer.stop_sound(12);
        assert_eq!(mixer.active_channel_count(), 1);
        mixer.set_kate_bgm_paused(true);
        mixer.mix_f32(&mut buf);
        assert_eq!(buf[0], 0.0);
        assert_eq!(buf[1], 0.0);
        mixer.set_kate_bgm_paused(false);
        mixer.mix_f32(&mut buf);
        assert!((buf[0] - 0.25).abs() < 1e-3);

        // clear_item_sounds clears Kate BGM & item samples (<600) while preserving fixed (600+) and UI (700+)
        mixer.play_ui_sound(UiSoundId::Pass);
        mixer.clear_item_sounds();
        assert_eq!(mixer.active_kate_bgm_path(), None);
        assert_eq!(mixer.active_channel_count(), 1); // UI sound survives!
        assert_eq!(mixer.loaded_count(), 2); // FIXED_SOUND_BASE + UiSoundId::Pass survive!
    }

    #[test]
    fn rollback_micro_fade_smoothly_silences_cancelled_voice() {
        let mut mixer = AudioMixer::new();
        mixer.insert_sample(5, constant_stereo_sample(4096, 32767));

        let act = mixer.emit_rollback_sound(10, 10, 0, 5, MIX_MAX_VOLUME, 100, 100);
        assert!(matches!(act, AudioRollbackAction::Play { .. }));
        assert_eq!(mixer.active_channel_count(), 1);

        // Rollback to tick 10 without re-emitting sound 5 -> triggers 8ms (352-frame) cosine fade-out
        mixer.rollback.begin_rollback(10);
        let cancelled = mixer.finish_rollback_and_fade(11);
        assert_eq!(cancelled.len(), 1);

        // Mix 400 stereo frames: starts near 1.0, decays smoothly through 0.5 around frame 176, hits 0.0 by frame 352!
        let mut buf = vec![0.0f32; 400 * 2];
        mixer.mix_f32(&mut buf);
        assert!(buf[0] > 0.99);
        assert!((buf[176 * 2] - 0.5).abs() < 0.02);
        assert_eq!(buf[352 * 2], 0.0);
        assert_eq!(mixer.active_channel_count(), 0);
    }
}
