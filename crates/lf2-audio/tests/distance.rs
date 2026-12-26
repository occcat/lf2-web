//! How loud each side plays a sound, by where it happens (`0x00416fb0`, `0x00419e60`). The ears are
//! 200 and 600 pixels from the left edge of the screen, which is 794 wide.

use lf2_audio::{
    compute_ear_volumes, AudioMixer, PcmSample, TrackedSound, FIXED_SOUND_BASE, TARGET_SAMPLE_RATE,
};

const PUNCH: u32 = 1;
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
    m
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
        let request = |(i, &x): (usize, &i32)| {
            let (left, right) = compute_ear_volumes(x, 0);
            TrackedSound {
                sound_id: PUNCH,
                tick: 7,
                voice_id: 1 + i as u32,
                catchup_ticks: 0,
                left,
                right,
            }
        };
        let sounds: Vec<_> = places.iter().enumerate().map(request).collect();
        rollback.play_tracked(7, &[], &sounds);
        assert_eq!(heard(&mut local), heard(&mut rollback), "{places:?}");
    }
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
}
