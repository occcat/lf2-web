//! The command stream must sound exactly like calling the mixer directly.

use lf2_audio::{
    ui_sound_id, AudioCommand, AudioMixer, PcmSample, RealtimeMixer, SampleFormat, TrackedSound,
    UiSoundId, VoiceStart, COMMAND_WORDS, FIXED_SOUND_BASE, LATE_LIMIT_MS, MAX_CHANNELS,
    MIX_MAX_VOLUME, STREAM_ABI_VERSION, UI_LATE_LIMIT_MS, UI_SOUND_BASE,
};

const BLOCK: usize = 128;
const KATE_A: u32 = 10;
const KATE_B: u32 = 11;
/// More sounds than channels, because each of them plays only once at a time.
const CROWD: std::ops::Range<u32> = 100..100 + MAX_CHANNELS as u32 + 6;

struct Rng(u32);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % n
    }
}

/// Distinct content and format per sound so that a wrong channel, cursor or gain changes the
/// output. It lasts about `frames` frames of 44.1 kHz.
fn sample(seed: u32, frames: usize) -> PcmSample {
    let mut rng = Rng(seed.wrapping_mul(2_654_435_761) | 1);
    let rate = [44_100, 22_050, 8_000, 11_025][seed as usize % 4];
    let channels = 1 + seed as u16 / 4 % 2;
    let values = frames * rate as usize / 44_100 * usize::from(channels);
    let pcm = (0..values).map(|_| rng.below(4000) as i16 - 2000).collect();
    PcmSample::new(rate, channels, pcm)
}

fn load_items(m: &mut AudioMixer) {
    for id in 1..=9 {
        m.insert_sample(id, sample(id, 300 + id as usize * 700));
    }
    m.insert_sample(KATE_A, sample(KATE_A, 40_000));
    m.insert_sample(KATE_B, sample(KATE_B, 30_000));
    for id in CROWD {
        m.insert_sample(id, sample(id, 300 + id as usize % 9 * 700));
    }
}

fn new_mixer() -> AudioMixer {
    let mut m = AudioMixer::new();
    m.register_sound_path(KATE_A, "data/m_stage.wav");
    m.register_sound_path(KATE_B, "data/mg_boss.wav");
    load_items(&mut m);
    for i in 0..4 {
        m.insert_sample(FIXED_SOUND_BASE + i, sample(FIXED_SOUND_BASE + i, 2_000));
    }
    let ok = ui_sound_id(UiSoundId::Ok);
    m.insert_sample(ok, sample(ok, 1_500));
    m
}

/// One random game-side action, applied to a mixer exactly as the engine would.
fn act(m: &mut AudioMixer, op: u32, a: u32, b: u32) {
    let x = b as i32 * 12;
    match op {
        0..=7 => {
            m.queue_item_sound_at(x, 0, 1 + (a % 9) as i32);
            m.queue_item_sound_at(x + 90, 0, 1 + (b % 9) as i32);
            m.queue_fixed_sound_at(x, 0, (a % 4) as i32);
            m.flush_queued_sounds(None);
        }
        8 => {
            m.play_ui_sound(UiSoundId::Ok);
        }
        9 => m.set_master_volume_pct((a % 101) as i32),
        10 => m.set_kate_bgm_paused(a.is_multiple_of(2)),
        11 => m.set_mute(a.is_multiple_of(4)),
        12 => {
            m.queue_item_sound_at(0, 0, (KATE_A + a % 2) as i32);
            m.flush_queued_sounds(None);
        }
        13 => {
            let voice = 1 + a % 20;
            m.play_sound_with_voice(1 + b % 9, false, MIX_MAX_VOLUME, 100, 40, voice, a % 3);
        }
        14 => {
            m.cancel_voice_with_fade(1 + a % 20);
        }
        15 => m.stop_sound(1 + a % 9),
        16 if a.is_multiple_of(8) => m.stop_all(),
        17 if a.is_multiple_of(8) => m.stop_kate_bgm(),
        18 if a.is_multiple_of(8) => {
            m.clear_item_sounds();
            load_items(m);
        }
        19 => m.set_clean_kate_bgm_mode(a.is_multiple_of(2)),
        20 => {
            // More voices than channels: exercises preemption and Kate immunity.
            for id in CROWD {
                m.play_sound(id, (a + id).is_multiple_of(11), 40, 60, 90);
            }
        }
        21 => {
            let sound = TrackedSound {
                sound_id: 1 + b % 9,
                tick: a % 20,
                voice_id: 1 + a % 20,
                catchup_ticks: a % 3,
                left: 100,
                right: 40,
            };
            m.play_tracked(20, &[1 + b % 20], &[sound]);
        }
        _ => {}
    }
}

/// Moves pending commands (through their wire format) and PCM from `game` to `rt`.
fn pump(game: &mut AudioMixer, rt: &mut RealtimeMixer, late_ms: u32) {
    let words = game.drain_stream_words(false).to_vec();
    for w in words.chunks_exact(COMMAND_WORDS) {
        let command = AudioCommand::decode(w.try_into().unwrap()).expect("known opcode");
        if let AudioCommand::LoadSample { sound_id, .. } = command {
            if let Some(pcm) = game.take_sample(sound_id) {
                rt.insert_sample(sound_id, pcm);
            }
        } else {
            rt.apply(command, late_ms);
        }
    }
}

fn mix(m: &mut AudioMixer) -> Vec<f32> {
    let mut out = vec![0.0; BLOCK * 2];
    m.mix_f32(&mut out);
    out
}

fn render(rt: &mut RealtimeMixer) -> Vec<f32> {
    let mut out = vec![0.0; BLOCK * 2];
    rt.render(&mut out);
    out
}

#[test]
fn streamed_mixer_matches_direct_mixer_sample_for_sample() {
    for seed in 1..=6u32 {
        let mut rng = Rng(seed * 7919);
        let mut direct = new_mixer();
        let mut game = new_mixer();
        let mut rt = RealtimeMixer::new();

        // The stream opens and closes while voices are playing, as it does in the browser.
        for block in 0..750 {
            if block == 150 {
                game.begin_stream();
            }
            if block == 600 {
                for (id, path) in game.end_stream() {
                    assert!(path.starts_with("data/"));
                    let pcm = if id >= FIXED_SOUND_BASE {
                        let frames = if id < UI_SOUND_BASE { 2_000 } else { 1_500 };
                        sample(id, frames)
                    } else {
                        sample(id, direct.sample_frames(id).unwrap())
                    };
                    game.insert_sample(id, pcm);
                }
                for id in (1..=KATE_B).chain(CROWD) {
                    if !game.has_sample(id) {
                        game.insert_sample(id, sample(id, direct.sample_frames(id).unwrap()));
                    }
                }
            }
            if rng.below(3) == 0 {
                let (op, a, b) = (rng.below(22), rng.below(1000), rng.below(100));
                act(&mut direct, op, a, b);
                act(&mut game, op, a, b);
            }
            let expected = mix(&mut direct);
            let actual = if game.is_streaming() {
                pump(&mut game, &mut rt, 0);
                let out = render(&mut rt);
                game.advance_stream(BLOCK);
                assert_eq!(
                    rt.active_channel_count(),
                    direct.active_channel_count(),
                    "seed {seed}, block {block}"
                );
                out
            } else {
                mix(&mut game)
            };
            assert_eq!(actual, expected, "seed {seed}, block {block}");
            assert_eq!(game.active_channel_count(), direct.active_channel_count());
            assert_eq!(game.active_kate_bgm_path(), direct.active_kate_bgm_path());
            assert_eq!(game.loaded_count(), direct.loaded_count());
        }
    }
}

#[test]
fn late_triggers_expire_but_state_changes_and_music_do_not() {
    let mut game = new_mixer();
    game.begin_stream();
    let mut rt = RealtimeMixer::new();
    pump(&mut game, &mut rt, 0);

    game.play_sound(1, false, MIX_MAX_VOLUME, 100, 100);
    pump(&mut game, &mut rt, LATE_LIMIT_MS);
    assert_eq!((rt.active_channel_count(), rt.late_dropped()), (1, 0));

    // A pile of battle sounds held up for a second must not start all at once.
    for id in 1..=9 {
        game.play_sound(id, false, MIX_MAX_VOLUME, 100, 100);
    }
    pump(&mut game, &mut rt, LATE_LIMIT_MS + 1);
    assert_eq!((rt.active_channel_count(), rt.late_dropped()), (1, 9));

    // The click that unlocks audio still gets its sound, and music starts whenever it can.
    game.play_ui_sound(UiSoundId::Ok);
    pump(&mut game, &mut rt, UI_LATE_LIMIT_MS);
    game.play_sound(KATE_A, false, MIX_MAX_VOLUME, 100, 100);
    pump(&mut game, &mut rt, 60_000);
    assert_eq!(rt.active_channel_count(), 3);
    game.play_ui_sound(UiSoundId::Ok);
    pump(&mut game, &mut rt, UI_LATE_LIMIT_MS + 1);
    assert_eq!((rt.active_channel_count(), rt.late_dropped()), (3, 10));

    game.set_master_volume(0);
    game.stop_all();
    pump(&mut game, &mut rt, 60_000);
    assert_eq!(rt.active_channel_count(), 0);
    game.play_sound(1, false, MIX_MAX_VOLUME, 100, 100);
    pump(&mut game, &mut rt, 0);
    assert!(render(&mut rt).iter().all(|&s| s == 0.0), "volume applied");
}

#[test]
fn out_of_order_commands_are_harmless() {
    let mut rt = RealtimeMixer::new();
    let play = |sound_id| {
        AudioCommand::Play(VoiceStart {
            sound_id,
            volume: MIX_MAX_VOLUME,
            left_gain: 100,
            right_gain: 100,
            voice_id: 7,
            ..VoiceStart::default()
        })
    };
    // Trigger before its sample, cancel before its voice, stop of something unknown.
    rt.apply(play(3), 0);
    rt.apply(AudioCommand::CancelVoice { voice_id: 7 }, 0);
    rt.apply(AudioCommand::StopSound { sound_id: 99 }, 0);
    assert!(!rt.append_sample(3, &[1, 1]));
    assert_eq!(rt.active_channel_count(), 0);

    // An announced sample without any PCM yet is not playable either.
    rt.apply(
        AudioCommand::LoadSample {
            sound_id: 3,
            format: SampleFormat {
                rate: 44_100,
                channels: 2,
                values: 1_000,
            },
        },
        0,
    );
    rt.apply(play(3), 0);
    assert_eq!(rt.active_channel_count(), 0);
    assert!(rt.append_sample(3, &[9_000; 1_000]));
    rt.apply(play(3), 0);
    assert_eq!(rt.active_channel_count(), 1);
    assert!(render(&mut rt).iter().any(|&s| s > 0.2));
    assert_eq!(AudioCommand::decode([77, 0, 0, 0, 0, 0, 0, 0]), None);
}

#[test]
fn voices_keep_channel_and_fade_when_the_audio_thread_takes_over() {
    // Closing the gap that voice 9 leaves would make a full mixer preempt a different voice later.
    let mut direct = new_mixer();
    let mut game = new_mixer();
    let mut rt = RealtimeMixer::new();
    for m in [&mut direct, &mut game] {
        m.play_sound(9, false, MIX_MAX_VOLUME, 100, 100);
        m.play_sound(8, true, MIX_MAX_VOLUME, 100, 20);
        m.play_sound(7, true, MIX_MAX_VOLUME, 20, 100);
        m.play_sound_with_voice(6, false, MIX_MAX_VOLUME, 100, 100, 3, 0);
        m.stop_sound(9);
        m.cancel_voice_with_fade(3);
    }
    // Hand over in the middle of that voice's 8 ms fade.
    assert_eq!(mix(&mut game), mix(&mut direct));
    game.begin_stream();
    for m in [&mut direct, &mut game] {
        for id in CROWD.take(MAX_CHANNELS) {
            m.play_sound(id, true, 10, 50, 50);
        }
    }
    for _ in 0..4 {
        pump(&mut game, &mut rt, 0);
        assert_eq!(render(&mut rt), mix(&mut direct));
    }
}

#[test]
fn a_sound_decoded_again_after_a_clear_reaches_the_audio_thread() {
    // An edition switch can clear and reload a sound before its first upload was handed over.
    let mut direct = new_mixer();
    let mut game = new_mixer();
    let mut rt = RealtimeMixer::new();
    game.begin_stream();
    pump(&mut game, &mut rt, 0);
    for m in [&mut direct, &mut game] {
        m.insert_sample(5, sample(55, 900));
        m.clear_item_sounds();
        m.insert_sample(5, sample(66, 2_000));
        m.play_sound(5, false, MIX_MAX_VOLUME, 100, 100);
    }
    pump(&mut game, &mut rt, 0);
    let expected = mix(&mut direct);
    assert!(expected.iter().any(|&v| v != 0.0));
    assert_eq!(render(&mut rt), expected);
}

#[test]
fn sample_delivered_in_parts_plays_like_a_whole_one() {
    // Between them these have every rate and channel count that `sample` produces.
    for id in 0..8 {
        let sound = sample(id, 20_000);
        let voice = AudioCommand::Play(VoiceStart {
            sound_id: id,
            volume: 100,
            left_gain: 80,
            right_gain: 100,
            frame_cursor: 300,
            ..VoiceStart::default()
        });
        let mut whole = RealtimeMixer::new();
        whole.insert_sample(id, sound.clone());
        whole.apply(voice, 0);

        let mut parts = RealtimeMixer::new();
        let mut chunks = sound.pcm().chunks(1_000);
        assert!(!parts.begin_sample(id, SampleFormat::from(&sound)));
        parts.append_sample(id, chunks.next().unwrap());
        parts.apply(voice, 0);
        for _ in 0..200 {
            if let Some(chunk) = chunks.next() {
                parts.append_sample(id, chunk);
            }
            assert_eq!(render(&mut parts), render(&mut whole), "sound {id}");
        }
        assert_eq!(parts.active_channel_count(), 0);
    }
}

#[test]
fn hold_silences_output_without_advancing_voices() {
    let mut game = new_mixer();
    game.begin_stream();
    let mut rt = RealtimeMixer::new();
    game.play_sound(2, false, MIX_MAX_VOLUME, 100, 100);
    pump(&mut game, &mut rt, 0);
    for command in game.take_stream_commands(true) {
        rt.apply(command, 0);
    }
    for _ in 0..100 {
        assert!(render(&mut rt).iter().all(|&s| s == 0.0));
        game.advance_stream(BLOCK);
    }
    assert_eq!(rt.active_channel_count(), 1);
    assert_eq!(game.active_channel_count(), 1);
    pump(&mut game, &mut rt, 0);
    assert!(render(&mut rt).iter().any(|&s| s != 0.0));
}

#[test]
fn commands_survive_the_wire_format() {
    let voice = VoiceStart {
        sound_id: 511,
        looping: true,
        volume: 128,
        left_gain: 100,
        right_gain: 3,
        voice_id: u32::MAX,
        frame_cursor: 9_000_000,
        channel: None,
        fade_step: None,
    };
    for command in [
        AudioCommand::Reset,
        AudioCommand::KateTrack {
            sound_id: 4,
            kate: true,
        },
        AudioCommand::LoadSample {
            sound_id: 704,
            format: SampleFormat {
                rate: 22_255,
                channels: 2,
                values: 12_345_678,
            },
        },
        AudioCommand::ClearItemSounds,
        AudioCommand::Play(voice),
        AudioCommand::Play(VoiceStart {
            looping: false,
            channel: Some(0),
            ..voice
        }),
        AudioCommand::Play(VoiceStart {
            channel: Some(MAX_CHANNELS as u8 - 1),
            fade_step: Some(0),
            ..voice
        }),
        AudioCommand::Play(VoiceStart {
            fade_step: Some(352),
            ..voice
        }),
        AudioCommand::StopSound { sound_id: 617 },
        AudioCommand::StopAll,
        AudioCommand::StopKateVoices,
        AudioCommand::CancelVoice { voice_id: u32::MAX },
        AudioCommand::MasterVolume(108),
        AudioCommand::Mute(true),
        AudioCommand::KateBgmPaused(true),
        AudioCommand::Hold(true),
    ] {
        assert_eq!(AudioCommand::decode(command.encode()), Some(command));
    }
}

/// The loader routes PCM by opcode, so its constants have to match this crate.
#[test]
fn loader_constants_match() {
    use lf2_audio::stream::{OP_CLEAR_ITEM_SOUNDS, OP_LOAD_SAMPLE, OP_PLAY, OP_RESET};
    let loader = include_str!("../../../web/lf2_loader.js");
    for (name, value) in [
        ("AUDIO_ABI", STREAM_ABI_VERSION),
        ("COMMAND_WORDS", COMMAND_WORDS as i32),
        ("OP_RESET", OP_RESET),
        ("OP_LOAD_SAMPLE", OP_LOAD_SAMPLE),
        ("OP_CLEAR_ITEM_SOUNDS", OP_CLEAR_ITEM_SOUNDS),
        ("OP_PLAY", OP_PLAY),
        ("FIRST_FIXED_SOUND", FIXED_SOUND_BASE as i32),
    ] {
        let line = format!("var {name} = {value};");
        assert!(loader.contains(&line), "web/lf2_loader.js lacks `{line}`");
    }
}
