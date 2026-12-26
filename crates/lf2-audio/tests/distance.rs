//! How loud each side plays a sound, by where it happens (`0x00416fb0`, `0x00419e60`). The ears are
//! 200 and 600 pixels from the left edge of the screen, which is 794 wide.

use lf2_audio::{
    compute_ear_volumes, AudioMixer, PcmSample, TrackedSound, FIXED_SOUND_BASE, MICRO_FADE_FRAMES,
    TARGET_SAMPLE_RATE,
};

const TICK: usize = TARGET_SAMPLE_RATE as usize / 30;
const PUNCH: u32 = 1;
/// Never the same twice, so that a wrong position shows.
const RAMP: u32 = 2;
const THEME: u32 = 10;

fn mixer() -> AudioMixer {
    let mut m = AudioMixer::new();
    m.register_sound_path(THEME, "data/m_1.wav");
    for id in [PUNCH, FIXED_SOUND_BASE, THEME] {
        m.insert_sample(
            id,
            PcmSample::new(TARGET_SAMPLE_RATE, 2, vec![16_384; 20_000]),
        );
    }
    let ramp = (0..10_000).flat_map(|i| [i + 1; 2]).collect();
    m.insert_sample(RAMP, PcmSample::new(TARGET_SAMPLE_RATE, 2, ramp));
    m
}

fn mix(m: &mut AudioMixer, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    m.mix_f32(&mut out);
    out
}

/// How many decibels each side is below the full volume.
fn heard(m: &mut AudioMixer) -> Option<[f32; 2]> {
    let mut out = [0.0; 128];
    m.mix_f32(&mut out);
    (out[0] != 0.0 || out[1] != 0.0)
        .then(|| [out[0], out[1]].map(|side| -20.0 * (side / 0.5).log10()))
}

#[track_caller]
fn assert_near(heard: Option<[f32; 2]>, expected: [f32; 2]) {
    let heard = heard.expect("silence");
    let close = (0..2).all(|side| (heard[side] - expected[side]).abs() < 0.5);
    assert!(close, "{heard:?} dB instead of {expected:?}");
}

/// Position on the screen and how many decibels quieter it is on the left and on the right.
const PLACES: [(i32, [f32; 2]); 9] = [
    (400, [0.0, 0.0]),
    (300, [0.0, 7.5]),
    (500, [7.5, 0.0]),
    (200, [0.0, 15.0]),
    (600, [15.0, 0.0]),
    (0, [0.0, 15.0]),
    (800, [15.0, 0.0]),
    (-100, [10.0, 17.5]),
    (900, [17.5, 10.0]),
];

/// The two numbers the original hands to DirectSound, in hundredths of a decibel: the volume, and
/// the pan, which makes the left side quieter if it is above 0 and the right side if it is below.
/// Written down from the decompiled `0x00416fb0` and `0x00419e60`, with their constants.
fn volume_and_pan_of_the_original(places: &[i32]) -> Option<(i32, i32)> {
    let ear = |at: i32| -> i32 {
        let heard = places.iter().map(|x| match (x - at).abs() {
            far if far < 200 => 100,
            far if far < 400 => (400 - far) * 100 / 200,
            _ => 0,
        });
        heard.sum()
    };
    let (left, right, master) = (ear(200), ear(600), 100);
    let strength = if left + right < 0x65 {
        left + right
    } else {
        100
    };
    (strength >= 1).then_some((
        ((master - 100) * 0xed8) / 100 + ((strength - 100) * 2000) / 100,
        ((right - left) * 0x5dc) / 100,
    ))
}

#[test]
fn every_place_on_the_screen_sounds_as_in_the_original() {
    let (mut furthest_left, mut furthest_right) = (0, 0);
    for x in -300..=1_100 {
        for places in [&[x][..], &[x, 250], &[x, x, 700]] {
            let expected = volume_and_pan_of_the_original(places);
            let mut item = mixer();
            let mut fixed = mixer();
            for &x in places {
                item.queue_item_sound_at(x, 0, PUNCH as i32);
                fixed.queue_fixed_sound_at(x, 0, 0);
            }
            item.flush_queued_sounds(None);
            fixed.flush_queued_sounds(None);
            let Some((volume, pan)) = expected else {
                assert_eq!((heard(&mut item), heard(&mut fixed)), (None, None), "{x}");
                continue;
            };
            let id = PUNCH as i32;
            assert_eq!(
                (item.last_item_vol(id), item.last_item_pan(id)),
                (volume, pan)
            );
            assert_eq!(
                (fixed.last_fixed_vol(0), fixed.last_fixed_pan(0)),
                (volume, pan)
            );
            if places.len() == 1 {
                furthest_left = furthest_left.min(pan);
                furthest_right = furthest_right.max(pan);
                let quieter = |by: i32| (by - volume) as f32 / 100.0;
                let sides = [quieter(pan.max(0)), quieter((-pan).max(0))];
                assert_near(heard(&mut item), sides);
                assert_near(heard(&mut fixed), sides);
            }
        }
    }
    // One sound alone never shifts further than 15 decibels.
    assert_eq!((furthest_left, furthest_right), (-1_500, 1_500));
}

#[test]
fn both_sides_are_the_same_in_the_middle() {
    for x in [390, 400, 410] {
        let mut m = mixer();
        m.queue_item_sound_at(x, 0, PUNCH as i32);
        m.flush_queued_sounds(None);
        let [left, right] = heard(&mut m).expect("silence");
        assert_eq!(left == right, x == 400, "at {x}: {left} and {right} dB");
    }
}

#[test]
fn a_sound_on_one_side_is_only_quieter_on_the_other() {
    for camera in [0, 1_000] {
        for (x, expected) in PLACES {
            let mut m = mixer();
            m.queue_item_sound_at(camera + x, camera, PUNCH as i32);
            m.flush_queued_sounds(None);
            assert_near(heard(&mut m), expected);

            let mut m = mixer();
            m.queue_fixed_sound_at(camera + x, camera, 0);
            m.flush_queued_sounds(None);
            assert_near(heard(&mut m), expected);
        }
    }
}

#[test]
fn nobody_hears_what_is_far_away() {
    for x in [-200, 1_000, 5_000] {
        let mut m = mixer();
        m.queue_item_sound_at(x, 0, PUNCH as i32);
        m.flush_queued_sounds(None);
        assert_eq!(heard(&mut m), None, "at {x}");
    }
}

/// The ears add up what several objects ask for in one tick, the loudness stops at its maximum.
#[test]
fn several_in_one_tick_shift_the_sound_together() {
    for (places, expected) in [
        (&[200, 200][..], [0.0, 30.0]),
        (&[200, 600], [0.0, 0.0]),
        (&[-100, -100], [0.0, 15.0]),
    ] {
        let mut m = mixer();
        for &x in places {
            m.queue_item_sound_at(x, 0, PUNCH as i32);
        }
        m.flush_queued_sounds(None);
        assert_near(heard(&mut m), expected);
    }
}

fn request(sound_id: u32, x: i32, tick: u32, voice_id: u32, catchup_ticks: u32) -> TrackedSound {
    let (left, right) = compute_ear_volumes(x, 0);
    TrackedSound {
        sound_id,
        tick,
        voice_id,
        catchup_ticks,
        left,
        right,
    }
}

#[test]
fn a_rollback_match_sounds_the_same() {
    for places in [
        &[400][..],
        &[300],
        &[600],
        &[-100],
        &[900],
        &[200, 200],
        &[0, 500],
    ] {
        let (mut local, mut rollback) = (mixer(), mixer());
        for &x in places {
            local.queue_item_sound_at(x, 0, PUNCH as i32);
        }
        local.flush_queued_sounds(None);
        let sounds: Vec<_> = (1..)
            .zip(places)
            .map(|(voice_id, &x)| request(PUNCH, x, 7, voice_id, 0))
            .collect();
        rollback.play_tracked(7, &[], &sounds);
        assert_eq!(heard(&mut local), heard(&mut rollback), "{places:?}");
    }
}

/// It starts in the middle of the sound, with the same shift to the side.
#[test]
fn a_sound_known_too_late_goes_on_where_it_would_be() {
    for x in [-100, 100, 300, 400, 600, 900] {
        let (mut local, mut rollback) = (mixer(), mixer());
        local.queue_item_sound_at(x, 0, RAMP as i32);
        local.flush_queued_sounds(None);
        mix(&mut local, 2 * TICK);
        mix(&mut rollback, 2 * TICK);
        rollback.play_tracked(12, &[], &[request(RAMP, x, 10, 1, 2)]);
        let (a, b) = (mix(&mut local, TICK), mix(&mut rollback, TICK));
        assert!(a == b && a.iter().any(|&v| v != 0.0), "at {x}");
    }
}

/// A wrong guess on the right fades out on both sides at once. The sound on the left that it had
/// stopped goes on, as far to the left as before.
#[test]
fn a_wrong_guess_fades_out_on_both_sides() {
    let (mut guessed, mut known) = (mixer(), mixer());
    for m in [&mut guessed, &mut known] {
        m.play_tracked(10, &[], &[request(RAMP, 100, 10, 1, 0)]);
        mix(m, TICK);
    }
    guessed.play_tracked(11, &[], &[request(RAMP, 700, 11, 2, 0)]);
    known.play_tracked(11, &[], &[]);
    mix(&mut guessed, TICK);
    mix(&mut known, TICK);
    guessed.play_tracked(12, &[2], &[]);
    known.play_tracked(12, &[], &[]);
    let (a, b) = (mix(&mut guessed, TICK), mix(&mut known, TICK));
    let (fading, after) = (MICRO_FADE_FRAMES * 2, TICK * 2);
    assert_eq!(a[fading..after], b[fading..after]);
    // What is left of the wrong guess stays 15 decibels apart until it is gone.
    let wrong = |frame: usize| [0, 1].map(|side| a[frame * 2 + side] - b[frame * 2 + side]);
    for frame in 0..MICRO_FADE_FRAMES {
        let [left, right] = wrong(frame);
        assert!((left - 0.18 * right).abs() < 1e-6, "frame {frame}");
    }
    let [first, last] = [0, MICRO_FADE_FRAMES - 1].map(|frame| wrong(frame)[1]);
    assert!(first > 0.03 && last < 0.001, "{first} to {last}");
}

/// The port keeps the music of a stage in the middle, the original does not.
#[test]
fn music_stays_in_the_middle() {
    for x in [-5_000, 200, 900] {
        let mut m = mixer();
        m.queue_item_sound_at(x, 0, THEME as i32);
        m.flush_queued_sounds(None);
        assert_near(heard(&mut m), [0.0, 0.0]);
    }
    // The same in a rollback match, however loud it is said to be.
    for (left, right) in [(100, 100), (200, 200), (100, 0), (10, 30)] {
        let mut m = mixer();
        let theme = TrackedSound {
            left,
            right,
            ..request(THEME, 400, 7, 1, 0)
        };
        m.play_tracked(7, &[], &[theme]);
        assert_eq!(heard(&mut m), Some([0.0, 0.0]), "{left} and {right}");
    }
}
