//! Decoded sounds the way the mixer keeps them: 16-bit PCM at the rate and channel count of the
//! file. Conversion to 44.1 kHz stereo happens while a sound plays.
//!
//! Most minutes of game audio are 8 kHz mono speech and music, which would take eleven times the
//! memory after conversion.

use crate::wav::TARGET_SAMPLE_RATE;

/// One decoded sound. Positions and lengths are counted in 44.1 kHz frames everywhere outside this
/// type, so voices, fades and the audio-thread protocol do not depend on the rate of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcmSample {
    rate: u32,
    channels: usize,
    /// Interleaved if there are two channels.
    pcm: Vec<i16>,
}

impl PcmSample {
    /// `channels` is 1 or 2. Values outside of what [`crate::decode_wav`] accepts are moved into
    /// range instead of failing, because this also runs in the audio callback.
    pub fn new(rate: u32, channels: u16, pcm: Vec<i16>) -> Self {
        Self {
            rate: rate.max(1),
            channels: usize::from(channels).clamp(1, 2),
            pcm,
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> u16 {
        self.channels as u16
    }

    pub fn pcm(&self) -> &[i16] {
        &self.pcm
    }

    /// Appends the next part of a sound that arrives in pieces.
    pub fn extend(&mut self, pcm: &[i16]) {
        self.pcm.extend_from_slice(pcm);
    }

    fn source_frames(&self) -> usize {
        self.pcm.len() / self.channels
    }

    /// Length in 44.1 kHz frames.
    pub fn frame_count(&self) -> usize {
        let frames = self.source_frames() as u64 * u64::from(TARGET_SAMPLE_RATE);
        frames.div_ceil(u64::from(self.rate)) as usize
    }

    /// Adds the 44.1 kHz frames from `cursor` on to interleaved stereo `out`, scaled by `gain` for
    /// left and right and by `envelope`, which gets the index of the frame within `out`.
    ///
    /// Values between two source frames are interpolated linearly. The last source frame is held.
    /// `out` must not reach beyond [`Self::frame_count`].
    pub fn mix_into(
        &self,
        cursor: usize,
        out: &mut [f32],
        gain: [f32; 2],
        envelope: impl Fn(usize) -> f32,
    ) {
        let Some(last) = self.source_frames().checked_sub(1) else {
            return;
        };
        let pcm = self.pcm.as_slice();
        let mut steps = SourceSteps::new(self.rate, cursor);
        let value = |i: usize| f32::from(pcm[i]);
        // A loop of its own for each case keeps all of this out of the inner loop.
        match (self.channels, self.rate == TARGET_SAMPLE_RATE) {
            (1, true) => {
                let frames = pcm[cursor..].iter().map(|&s| [f32::from(s); 2]);
                for ((i, out), frame) in out.chunks_exact_mut(2).enumerate().zip(frames) {
                    add_frame(out, frame, gain, envelope(i));
                }
            }
            (_, true) => {
                let frames = pcm[cursor * 2..].chunks_exact(2);
                for ((i, out), s) in out.chunks_exact_mut(2).enumerate().zip(frames) {
                    add_frame(out, [f32::from(s[0]), f32::from(s[1])], gain, envelope(i));
                }
            }
            (1, false) => {
                for (i, out) in out.chunks_exact_mut(2).enumerate() {
                    let (at, part) = steps.next();
                    let (a, b) = (value(at.min(last)), value((at + 1).min(last)));
                    add_frame(out, [a + (b - a) * part; 2], gain, envelope(i));
                }
            }
            (_, false) => {
                for (i, out) in out.chunks_exact_mut(2).enumerate() {
                    let (at, part) = steps.next();
                    let (a, b) = (at.min(last) * 2, (at + 1).min(last) * 2);
                    let mix = |side| value(a + side) + (value(b + side) - value(a + side)) * part;
                    add_frame(out, [mix(0), mix(1)], gain, envelope(i));
                }
            }
        }
    }
}

#[inline(always)]
fn add_frame(out: &mut [f32], [left, right]: [f32; 2], gain: [f32; 2], level: f32) {
    out[0] += left * gain[0] * level;
    out[1] += right * gain[1] * level;
}

/// Walks through the source positions of consecutive 44.1 kHz frames. The position is kept as a
/// whole number and a remainder, so it stays exact however long the sound is and wherever a block
/// starts.
struct SourceSteps {
    at: usize,
    remainder: u32,
    step: usize,
    step_remainder: u32,
}

impl SourceSteps {
    fn new(rate: u32, cursor: usize) -> Self {
        let position = cursor as u64 * u64::from(rate);
        let target = u64::from(TARGET_SAMPLE_RATE);
        Self {
            at: (position / target) as usize,
            remainder: (position % target) as u32,
            step: (rate / TARGET_SAMPLE_RATE) as usize,
            step_remainder: rate % TARGET_SAMPLE_RATE,
        }
    }

    /// The source frame at or before the current position and how far the position is past it.
    #[inline(always)]
    fn next(&mut self) -> (usize, f32) {
        let current = (
            self.at,
            self.remainder as f32 * (1.0 / TARGET_SAMPLE_RATE as f32),
        );
        self.at += self.step;
        self.remainder += self.step_remainder;
        if self.remainder >= TARGET_SAMPLE_RATE {
            self.remainder -= TARGET_SAMPLE_RATE;
            self.at += 1;
        }
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(sample: &PcmSample, from: usize, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        sample.mix_into(from, &mut out, [1.0, 1.0], |_| 1.0);
        out
    }

    #[test]
    fn plays_source_frames_exactly_and_interpolates_between_them() {
        let half = PcmSample::new(22_050, 1, vec![100, 300, -500]);
        assert_eq!(half.frame_count(), 6);
        let left: Vec<f32> = render(&half, 0, 6).into_iter().step_by(2).collect();
        assert_eq!(left, [100.0, 200.0, 300.0, -100.0, -500.0, -500.0]);

        let stereo = PcmSample::new(22_050, 2, vec![0, 1000, 10, 3000]);
        assert_eq!(
            render(&stereo, 0, 4),
            [0.0, 1000.0, 5.0, 2000.0, 10.0, 3000.0, 10.0, 3000.0]
        );
        let direct = PcmSample::new(TARGET_SAMPLE_RATE, 2, vec![1, 2, 3, 4]);
        assert_eq!(render(&direct, 1, 1), [3.0, 4.0]);
    }

    #[test]
    fn block_boundaries_do_not_show() {
        for rate in [8_000, 11_025, 21_000, 22_050, 22_255, 44_100, 48_000] {
            for channels in [1, 2] {
                let pcm = (0..6_000i32).map(|i| (i * 7_919 % 60_001 - 30_000) as i16);
                let sample = PcmSample::new(rate, channels, pcm.collect());
                let frames = sample.frame_count();
                let whole = render(&sample, 0, frames);
                let mut parts = Vec::new();
                for (n, size) in (0..).zip([1, 128, 511, 77].into_iter().cycle()) {
                    let at = parts.len() / 2;
                    if at == frames {
                        assert!(n > 4);
                        break;
                    }
                    parts.extend(render(&sample, at, size.min(frames - at)));
                }
                assert_eq!(parts, whole, "{rate} Hz, {channels} channels");
            }
        }
    }

    #[test]
    fn an_hour_long_sound_keeps_exact_time() {
        // One hour in, the position of a 44,100-frame second is a whole source frame again.
        let mut steps = SourceSteps::new(22_255, 0);
        for _ in 0..TARGET_SAMPLE_RATE {
            steps.next();
        }
        assert_eq!((steps.at, steps.remainder), (22_255, 0));
        let hour = SourceSteps::new(22_255, 3_600 * TARGET_SAMPLE_RATE as usize);
        assert_eq!((hour.at, hour.remainder), (3_600 * 22_255, 0));
    }

    #[test]
    fn gain_envelope_and_empty_sounds() {
        let sample = PcmSample::new(TARGET_SAMPLE_RATE, 1, vec![8; 4]);
        let mut out = vec![1.0; 8];
        sample.mix_into(0, &mut out, [0.5, 0.25], |i| i as f32);
        assert_eq!(out, [1.0, 1.0, 5.0, 3.0, 9.0, 5.0, 13.0, 7.0]);

        let empty = PcmSample::new(8_000, 1, Vec::new());
        assert_eq!(empty.frame_count(), 0);
        assert_eq!(render(&empty, 0, 2), [0.0; 4]);
    }
}
