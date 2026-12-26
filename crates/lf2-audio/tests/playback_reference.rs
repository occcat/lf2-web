//! Converting sounds while they play must sound like converting them in advance, which is how all
//! of them were stored before [`PcmSample`] kept the rate of the file.
//!
//! # Tolerance
//!
//! Both ways interpolate linearly between the same two source values, so they can only differ by
//! rounding, measured here in steps of 16-bit audio (LSB):
//!
//! - The old way rounded every converted value to 16 bits, at most 0.5 LSB. The new way does not.
//! - Interpolating in `f32`: the two values and their difference (below 2^16) are exact, their
//!   position is off by at most 2^-23, and the sum is rounded to 24 bits. Together below 0.02 LSB.
//!
//! That makes 0.52 LSB per voice at full volume, which is about -96 dB.

use lf2_audio::{
    build_pcm_wav, decode_wav, AudioMixer, PcmSample, FIXED_SOUND_BASE, MIX_MAX_VOLUME,
    TARGET_SAMPLE_RATE,
};

const TOLERANCE_LSB: f64 = 0.52;

/// The conversion that used to run while loading, unchanged.
fn convert_in_advance(sample: &PcmSample) -> PcmSample {
    let channels = usize::from(sample.channels());
    let values: Vec<f32> = sample
        .pcm()
        .iter()
        .map(|&s| f32::from(s) / 32768.0)
        .collect();
    let in_frames = values.len() / channels;
    let ratio = f64::from(sample.rate()) / f64::from(TARGET_SAMPLE_RATE);
    let out_frames = ((in_frames as f64) / ratio).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let src_pos = (i as f64) * ratio;
        let idx = (src_pos as usize).min(in_frames - 1);
        let next = (idx + 1).min(in_frames - 1);
        let frac = (src_pos - idx as f64) as f32;
        for side in 0..2 {
            let side = side.min(channels - 1);
            let (a, b) = (
                values[idx * channels + side],
                values[next * channels + side],
            );
            let scaled = ((a + (b - a) * frac) * 32768.0).round();
            out.push(scaled.clamp(-32768.0, 32767.0) as i32 as i16);
        }
    }
    PcmSample::new(TARGET_SAMPLE_RATE, 2, out)
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// Full-scale noise, the worst case for interpolation.
fn noise(rate: u32, channels: u16, frames: usize, seed: u32) -> PcmSample {
    let mut rng = Rng(seed | 1);
    let values = frames * usize::from(channels);
    PcmSample::new(
        rate,
        channels,
        (0..values).map(|_| rng.next() as i16).collect(),
    )
}

fn play_alone(sample: PcmSample) -> Vec<f32> {
    let mut out = vec![0.0; (sample.frame_count() + 10) * 2];
    let mut mixer = AudioMixer::new();
    mixer.insert_sample(1, sample);
    mixer.play_sound(1, false, MIX_MAX_VOLUME, 100, 100);
    for block in out.chunks_mut(256) {
        mixer.mix_f32(block);
    }
    assert_eq!(mixer.active_channel_count(), 0);
    out
}

/// Largest and root-mean-square difference in LSB.
fn difference(a: &[f32], b: &[f32]) -> (f64, f64) {
    assert_eq!(a.len(), b.len());
    let (mut largest, mut sum) = (0.0f64, 0.0f64);
    for (&a, &b) in a.iter().zip(b) {
        let d = (f64::from(a) - f64::from(b)).abs() * 32768.0;
        largest = largest.max(d);
        sum += d * d;
    }
    (largest, (sum / a.len() as f64).sqrt())
}

#[test]
fn single_sounds_differ_only_by_rounding() {
    for rate in [
        8_000, 10_989, 11_025, 16_000, 21_000, 22_000, 22_050, 22_255, 44_100, 48_000,
    ] {
        for channels in [1, 2] {
            let sample = noise(rate, channels, 7_000, rate + u32::from(channels));
            let old = convert_in_advance(&sample);
            assert_eq!(sample.frame_count(), old.frame_count(), "{rate} Hz");
            let (largest, _) = difference(&play_alone(sample), &play_alone(old));
            assert!(
                largest <= TOLERANCE_LSB,
                "{rate} Hz, {channels} channels: {largest} LSB"
            );
            if rate == TARGET_SAMPLE_RATE {
                assert_eq!(largest, 0.0);
            }
        }
    }
}

#[test]
fn a_busy_mixer_makes_the_same_decisions_and_sound() {
    // More than the mixer has channels, because each of them plays only once at a time.
    const SOUNDS: u32 = 80;
    let formats = [
        (8_000, 1),
        (22_050, 1),
        (11_025, 2),
        (44_100, 2),
        (22_255, 1),
    ];
    let (mut new, mut old) = (AudioMixer::new(), AudioMixer::new());
    new.register_sound_path(1, "data/m_stage.wav");
    old.register_sound_path(1, "data/m_stage.wav");
    for id in 1..=SOUNDS + 5 {
        let (rate, channels) = formats[id as usize % formats.len()];
        // Quiet enough that 64 voices never clip, which would hide differences.
        let loud = noise(rate, channels, 1_000 + id as usize % 15 * 300, id * 77);
        let pcm = loud.pcm().iter().map(|s| s / 64).collect();
        let sample = PcmSample::new(rate, channels, pcm);
        let id = if id > SOUNDS {
            FIXED_SOUND_BASE + id
        } else {
            id
        };
        old.insert_sample(id, convert_in_advance(&sample));
        new.insert_sample(id, sample);
    }

    let mut rng = Rng(4242);
    let mut busiest = 0;
    for step in 0..3_000 {
        let (op, a, b) = (rng.next() % 16, rng.next(), rng.next());
        for m in [&mut new, &mut old] {
            let id = 1 + a % SOUNDS;
            match op {
                0..=8 => {
                    let volume = (b % 128) as i32;
                    let (left, right) = ((b >> 8) % 101, (b >> 16) % 101);
                    m.play_sound(id, op == 0, volume, left as i32, right as i32);
                }
                9 => {
                    m.play_sound_with_voice(id, false, 100, 60, 90, 1 + b % 50, b % 5);
                }
                10 => {
                    m.cancel_voice_with_fade(1 + b % 50);
                }
                11 => m.stop_sound(id),
                12 => m.set_kate_bgm_paused(b % 2 == 0),
                13 if b % 40 == 0 => m.stop_all(),
                _ => {}
            }
        }
        // Several actions fall into the same block.
        if step % 3 != 0 {
            continue;
        }
        let size = [128, 512, 37][step / 3 % 3];
        let (mut x, mut y) = (vec![0.0; size * 2], vec![0.0; size * 2]);
        let voices = new.active_channel_count();
        new.mix_f32(&mut x);
        old.mix_f32(&mut y);
        let (largest, _) = difference(&x, &y);
        assert!(
            largest <= f64::from(voices) * TOLERANCE_LSB,
            "step {step}: {largest} LSB with {voices} voices"
        );
        assert_eq!(new.active_channel_count(), old.active_channel_count());
        assert_eq!(new.active_kate_bgm_path(), old.active_kate_bgm_path());
        busiest = busiest.max(voices);
    }
    assert!(busiest > 40, "only {busiest} voices at once");
}

#[test]
fn eight_bit_files_keep_their_values() {
    let bytes: Vec<u8> = (0..=255).collect();
    let sample = decode_wav(&build_pcm_wav(1, 8_000, 8, 16, &bytes, &[])).unwrap();
    for (byte, &value) in bytes.iter().zip(sample.pcm()) {
        assert_eq!(
            f32::from(value) / 32768.0,
            (f32::from(*byte) - 128.0) / 128.0
        );
    }
}

/// Every real sound, plus the memory each edition needs when all of its sounds are loaded.
#[test]
#[ignore = "requires local dist/ real game assets"]
fn real_sounds_differ_only_by_rounding() {
    use lf2_core::Edition;
    use lf2_testkit::dist::DistDir;
    let dist = DistDir::locate();
    let (mut worst, mut worst_rms, mut sounds) = (0.0f64, 0.0f64, 0);
    for path in dist.cas_files("wav") {
        let sample = decode_wav(&std::fs::read(&path).unwrap()).unwrap();
        let old = convert_in_advance(&sample);
        assert_eq!(sample.frame_count(), old.frame_count(), "{path:?}");
        let (largest, rms) = difference(&play_alone(sample), &play_alone(old));
        assert!(largest <= TOLERANCE_LSB, "{path:?}: {largest} LSB");
        worst = worst.max(largest);
        worst_rms = worst_rms.max(rms);
        sounds += 1;
    }
    println!("{sounds} sounds, largest difference {worst:.3} LSB, largest RMS {worst_rms:.3} LSB");
    for edition in Edition::ALL {
        let vfs = dist.load_vfs(edition, &["wav"]);
        let (mut new, mut old, mut longest) = (0, 0, 0);
        for (_, bytes) in vfs.iter() {
            let sample = decode_wav(bytes).unwrap();
            let bytes = sample.pcm().len() * 2;
            new += bytes;
            old += sample.frame_count() * 4;
            longest = longest.max(bytes);
        }
        println!(
            "{:<8} {:>6.1} MB before, {:>5.1} MB now, largest sound {:.2} MB",
            edition.as_str(),
            old as f64 / 1e6,
            new as f64 / 1e6,
            longest as f64 / 1e6
        );
    }
}
