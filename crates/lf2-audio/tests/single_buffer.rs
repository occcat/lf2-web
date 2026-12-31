//! Every sound of the original has a single buffer, which it stops before it plays it again
//! (`0x00401a30`). So a sound never plays over itself, whoever asks for it.

use lf2_audio::{
    ui_sound_id, AudioMixer, AudioRollbackAction, AudioRollbackTracker, PcmSample, TrackedSound,
    UiSoundId, FIXED_SOUND_BASE, MICRO_FADE_FRAMES, MIX_MAX_VOLUME, TARGET_SAMPLE_RATE,
};

const TICK: usize = TARGET_SAMPLE_RATE as usize / 30;
const PUNCH: u32 = 1;
const KICK: u32 = 2;
const THEME: u32 = 10;
const BOSS_THEME: u32 = 11;

/// A ramp, so that a wrong position shows.
fn ramp(ticks: usize, step: i16) -> PcmSample {
    let frames = 0..(ticks * TICK) as i16;
    let pcm = frames.flat_map(|i| [i % 4_000 * step; 2]).collect();
    PcmSample::new(TARGET_SAMPLE_RATE, 2, pcm)
}

fn mixer() -> AudioMixer {
    let mut m = AudioMixer::new();
    m.register_sound_path(THEME, "data/m_1.wav");
    m.register_sound_path(BOSS_THEME, "data/mg1.wav");
    for id in [PUNCH, FIXED_SOUND_BASE, ui_sound_id(UiSoundId::Pass), THEME] {
        m.insert_sample(id, ramp(20, 1));
    }
    m.insert_sample(KICK, ramp(20, 2));
    m.insert_sample(BOSS_THEME, ramp(20, 2));
    m
}

fn mix(m: &mut AudioMixer, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    m.mix_f32(&mut out);
    out
}

fn play(m: &mut AudioMixer, id: u32) {
    m.play_sound(id, false, MIX_MAX_VOLUME, 100, 100);
}

#[test]
fn a_sound_starts_again_instead_of_playing_over_itself() {
    for id in [PUNCH, FIXED_SOUND_BASE, ui_sound_id(UiSoundId::Pass), THEME] {
        let (mut m, mut fresh) = (mixer(), mixer());
        // "GO" blinks three times, 20 ticks apart. The sound lasts longer in the Kate editions.
        for _ in 0..3 {
            play(&mut m, id);
            mix(&mut m, 3 * TICK);
        }
        play(&mut m, id);
        play(&mut fresh, id);
        assert_eq!(m.active_channel_count(), 1, "sound {id}");
        assert_eq!(mix(&mut m, TICK), mix(&mut fresh, TICK), "sound {id}");
    }
}

#[test]
fn other_sounds_go_on() {
    let (mut m, mut fresh) = (mixer(), mixer());
    play(&mut m, KICK);
    play(&mut fresh, KICK);
    mix(&mut m, 5 * TICK);
    mix(&mut fresh, 5 * TICK);
    play(&mut m, PUNCH);
    mix(&mut m, TICK);
    mix(&mut fresh, TICK);
    m.stop_sound(PUNCH);
    assert_eq!(mix(&mut m, TICK), mix(&mut fresh, TICK));
}

#[test]
fn one_tick_starts_a_sound_once() {
    let mut m = mixer();
    // A stage of the Kate editions brings several objects that play its music.
    for x in [400, 1_100, 1_800, 2_500] {
        m.queue_item_sound_at(x, 0, THEME as i32);
        m.queue_item_sound_at(x, 0, PUNCH as i32);
        m.queue_fixed_sound_at(x, 0, 0);
    }
    m.flush_queued_sounds(None);
    assert_eq!(m.item_play_count(THEME as i32), 1);
    assert_eq!(m.item_play_count(PUNCH as i32), 1);
    assert_eq!(m.fixed_play_count(0), 1);
    assert_eq!(m.active_channel_count(), 3);
}

/// `0x00419e60` skips such a request before it touches the buffer.
#[test]
fn a_request_out_of_earshot_leaves_the_sound_alone() {
    let (mut m, mut fresh) = (mixer(), mixer());
    for m in [&mut m, &mut fresh] {
        play(m, PUNCH);
        mix(m, 2 * TICK);
    }
    m.queue_item_sound_at(5_000, 0, PUNCH as i32);
    m.flush_queued_sounds(None);
    assert_eq!(mix(&mut m, TICK), mix(&mut fresh, TICK));
}

/// The switch of the web page decides only what happens to another tune.
#[test]
fn music_never_plays_over_itself_even_if_tunes_may_overlap() {
    for clean in [true, false] {
        let mut m = mixer();
        m.set_clean_kate_bgm_mode(clean);
        play(&mut m, THEME);
        mix(&mut m, TICK);
        play(&mut m, THEME);
        assert_eq!(m.active_channel_count(), 1);
        play(&mut m, BOSS_THEME);
        assert_eq!(m.active_channel_count(), if clean { 1 } else { 2 });
    }
}

/// Plays a match whose ticks are first guessed and then corrected, as the engine does.
struct Match {
    mixer: AudioMixer,
    tracker: AudioRollbackTracker,
}

type Requests = Vec<(u16, u32)>;

impl Match {
    fn new() -> Self {
        Self {
            mixer: mixer(),
            tracker: AudioRollbackTracker::new(),
        }
    }

    /// Simulates the ticks from `first` on, the last of them for the first time.
    fn step(&mut self, first: u32, ticks: &[Requests]) -> bool {
        let live = first + ticks.len() as u32 - 1;
        self.tracker.begin_rollback(first);
        let mut sounds = Vec::new();
        for (tick, requests) in (first..).zip(ticks) {
            for &(slot, sound_id) in requests {
                let action = self.tracker.emit(tick, live, slot, sound_id as u16);
                if let AudioRollbackAction::Play {
                    voice_id,
                    catchup_ticks,
                } = action
                {
                    sounds.push(TrackedSound {
                        sound_id,
                        tick,
                        voice_id,
                        catchup_ticks,
                        left: 100,
                        right: 100,
                    });
                }
            }
        }
        let cancelled = self.tracker.finish_rollback(live);
        self.mixer.play_tracked(live, &cancelled, &sounds);
        !cancelled.is_empty()
    }
}

#[test]
fn a_tick_simulated_again_keeps_its_voice() {
    let (mut a, mut b) = (Match::new(), Match::new());
    for m in [&mut a, &mut b] {
        m.step(10, &[vec![(0, PUNCH)]]);
        mix(&mut m.mixer, TICK);
    }
    a.step(10, &[vec![(0, PUNCH)], vec![]]);
    b.step(11, &[vec![]]);
    assert_eq!(a.mixer.active_channel_count(), 1);
    assert_eq!(mix(&mut a.mixer, TICK), mix(&mut b.mixer, TICK));
}

#[test]
fn a_wrong_guess_does_not_silence_the_sound_before_it() {
    let (mut a, mut b) = (Match::new(), Match::new());
    for m in [&mut a, &mut b] {
        m.step(10, &[vec![(0, PUNCH)]]);
        mix(&mut m.mixer, TICK);
    }
    // Only the first of them believes that somebody else punched as well.
    a.step(11, &[vec![(1, PUNCH)]]);
    b.step(11, &[vec![]]);
    assert_eq!(a.mixer.active_channel_count(), 1);
    assert_ne!(mix(&mut a.mixer, TICK), mix(&mut b.mixer, TICK));
    for m in [&mut a, &mut b] {
        m.step(11, &[vec![], vec![]]);
    }
    let fade = MICRO_FADE_FRAMES * 2;
    let (a, b) = (mix(&mut a.mixer, TICK), mix(&mut b.mixer, TICK));
    assert!(a[..fade] != b[..fade] && a[fade..] == b[fade..]);
}

#[test]
fn a_sound_stays_while_one_of_its_requests_was_right() {
    let mut m = Match::new();
    m.step(10, &[vec![(0, PUNCH), (1, PUNCH)]]);
    assert_eq!(m.mixer.active_channel_count(), 1);
    mix(&mut m.mixer, TICK);
    // Whichever of the two goes, the other one is still a reason to play.
    m.step(10, &[vec![(1, PUNCH)], vec![]]);
    let heard = mix(&mut m.mixer, TICK);
    let mut fresh = mixer();
    play(&mut fresh, PUNCH);
    mix(&mut fresh, TICK);
    assert_eq!(heard, mix(&mut fresh, TICK));
}

#[test]
fn a_late_sound_does_not_cut_off_a_newer_one() {
    let (mut a, mut b) = (Match::new(), Match::new());
    a.step(10, &[vec![]]);
    b.step(10, &[vec![(0, PUNCH)]]);
    for m in [&mut a, &mut b] {
        mix(&mut m.mixer, TICK);
        m.step(11, &[vec![(1, PUNCH)]]);
        mix(&mut m.mixer, TICK);
    }
    a.step(10, &[vec![(0, PUNCH)], vec![(1, PUNCH)], vec![]]);
    b.step(12, &[vec![]]);
    assert_eq!(a.mixer.active_channel_count(), 1);
    assert_eq!(mix(&mut a.mixer, TICK), mix(&mut b.mixer, TICK));
}

/// Whatever was guessed: once every tick is right, it sounds as if it always had been.
#[test]
fn corrections_lead_to_the_sound_of_the_true_match() {
    let (mut settled, mut corrected) = (0, 0);
    for seed in 1..=20u32 {
        let mut state = seed.wrapping_mul(2_654_435_761) | 1;
        let mut below = |n: u32| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state % n
        };
        let mut requests = |odds: u32| -> Requests {
            let slots = 0..2u16;
            let sounds = slots.map(|slot| (below(odds) == 0, slot, 1 + below(2)));
            sounds
                .filter(|s| s.0)
                .map(|(_, slot, id)| (slot, id))
                .collect()
        };
        let truth: Vec<Requests> = (0..300).map(|_| requests(6)).collect();
        let guesses: Vec<Requests> = (0..300).map(|_| requests(4)).collect();
        let (mut guessed, mut known) = (Match::new(), Match::new());
        // The first tick that is not confirmed yet. At most 8 ticks may be a guess.
        let mut open = 0;
        for tick in 0..300usize {
            known.step(tick as u32, &truth[tick..=tick]);
            let late = (tick * 7 + seed as usize) % 9;
            let faded = if tick - open >= 8 || late == 0 {
                let faded = guessed.step(open as u32, &truth[open..=tick]);
                open = tick + 1;
                faded
            } else {
                guessed.step(tick as u32, &guesses[tick..=tick])
            };
            let (a, b) = (mix(&mut guessed.mixer, TICK), mix(&mut known.mixer, TICK));
            if open > tick {
                let from = if faded { MICRO_FADE_FRAMES * 2 } else { 0 };
                assert!(a[from..] == b[from..], "seed {seed}, tick {tick}");
                settled += 1;
                corrected += u32::from(faded);
            }
        }
    }
    assert!(settled > 500 && corrected > 250, "{settled} {corrected}");
}
