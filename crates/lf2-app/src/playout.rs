//! When the frames of an online room are played.
//!
//! The relay sends a frame every 33 ms, but they do not arrive that evenly. Played as they come,
//! the unevenness of the network is on the screen. Here they wait in a queue for their time.
//!
//! There is one line of time for a match: frame `n` is due 33 ms after frame `n - 1`. Only where
//! the line begins changes, and only when a frame arrives:
//! - A frame that comes too late moves the line back to its arrival and is played right away. The
//!   frames after it, which come in time, then wait a little. So the queue grows by itself to what
//!   the network needs, and it is empty as long as the network is even.
//! - When every frame of the last two seconds has waited longer than necessary, the line moves
//!   forward a little with each frame, which is too little to be seen.
//! - No frame waits longer than [`LONGEST_WAIT_MS`]. After a burst the oldest ones are due at once.
//!
//! Nothing here reads a clock. The host says what time it is, in milliseconds from any beginning.

use std::collections::VecDeque;

use lf2_core::TICK_STEP_BATTLE_MS;

const STEP_MS: f64 = TICK_STEP_BATTLE_MS as f64;
/// What a frame may wait at most: two others are played in that time.
pub const LONGEST_WAIT_MS: f64 = 2.0 * STEP_MS;
/// The shortest wait of the last frames that is still left alone. A smaller one would not outlast
/// the unevenness of a good network and of the display.
pub const SPARE_MS: f64 = 10.0;
/// How much shorter a frame is while the waits are longer than that: 31 ms instead of 33.
const HURRY_MS: f64 = 2.0;
/// How many frames say how long a wait is necessary, about two seconds.
const WATCHED_FRAMES: usize = 60;

/// The buttons of the players for one frame.
type Actions = [u32; 4];

/// The frames of a match that have arrived and are not played yet.
#[derive(Clone, Debug, Default)]
pub struct Playout {
    /// Whether the frames wait for their time. Without it each is due as soon as it arrives.
    paced: bool,
    waiting: VecDeque<(u32, Actions)>,
    /// When frame 0 would have been due. Every other one follows from it, see [`Self::due_ms`].
    start_ms: Option<f64>,
    /// The latest possible `start_ms` for each of the last frames not to be late.
    arrivals: VecDeque<f64>,
    /// The last frame that was handed out.
    played: Option<u32>,
    /// The time that the host named last.
    now_ms: f64,
}

impl Playout {
    /// Makes the frames wait for their time, or lets them pass as they arrive. What is waiting
    /// when that ends is due at once.
    pub fn set_paced(&mut self, paced: bool) {
        if paced == self.paced {
            return;
        }
        self.paced = paced;
        self.start_ms = None;
        self.arrivals.clear();
        self.played = None;
    }

    /// The newest frame that is waiting.
    pub fn newest(&self) -> Option<u32> {
        self.waiting.back().map(|&(frame, _)| frame)
    }

    /// Takes a frame that arrived just now. The frames have to come in order.
    pub fn arrive(&mut self, frame: u32, actions: Actions, now_ms: f64) {
        self.waiting.push_back((frame, actions));
        if !self.paced {
            return;
        }
        let arrival = now_ms - f64::from(frame) * STEP_MS;
        if self.arrivals.len() == WATCHED_FRAMES {
            self.arrivals.pop_front();
        }
        self.arrivals.push_back(arrival);
        // Not before the frame is here, and not so late that it waits for too long.
        let mut start = self.start_ms.map_or(arrival, |start| {
            start.clamp(arrival, arrival + LONGEST_WAIT_MS)
        });
        if self.arrivals.len() == WATCHED_FRAMES {
            let latest = self.arrivals.iter().copied().fold(f64::MIN, f64::max);
            start -= (start - latest - SPARE_MS).clamp(0.0, HURRY_MS);
        }
        self.start_ms = Some(start);
    }

    /// The next frame, if its time has come. Several can be due after a burst or a break.
    pub fn take_due(&mut self, now_ms: f64) -> Option<(u32, Actions)> {
        self.now_ms = now_ms;
        let &(frame, _) = self.waiting.front()?;
        if self.due_ms(frame).is_some_and(|due| now_ms < due) {
            return None;
        }
        self.played = Some(frame);
        self.waiting.pop_front()
    }

    /// Forgets what is waiting: the match is over.
    pub fn clear(&mut self) {
        self.waiting.clear();
    }

    /// How long ago the last frame was due, for drawing the way to the next one. `None` if the
    /// frames do not wait for their time.
    pub fn since_last_ms(&self) -> Option<f64> {
        let due = self.due_ms(self.played?)?;
        Some((self.now_ms - due).clamp(0.0, STEP_MS))
    }

    /// `None` stands for any time.
    fn due_ms(&self, frame: u32) -> Option<f64> {
        Some(self.start_ms? + f64::from(frame) * STEP_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames on their way to a computer that looks for due ones every `poll` ms, and at each
    /// arrival. `late(n)` is by how much frame `n` comes later than one every 33 ms.
    fn play(playout: &mut Playout, frames: u32, poll: f64, late: impl Fn(u32) -> f64) -> Vec<Seen> {
        let mut seen = Vec::new();
        let mut take = |playout: &mut Playout, now: f64, arrived: &[f64]| {
            while let Some((frame, [mark, ..])) = playout.take_due(now) {
                assert_eq!(frame, mark, "with the buttons of that frame");
                assert_eq!(frame as usize, seen.len() + 1, "in order, and each once");
                let wait = now - arrived[frame as usize - 1];
                seen.push(Seen { at: now, wait });
            }
        };
        let (mut arrived, mut next_poll) = (Vec::new(), 0.0);
        for frame in 1..=frames {
            // A line delivers in order: a late frame holds the ones behind it up.
            let at = f64::from(frame) * STEP_MS + late(frame);
            let at = arrived.last().map_or(at, |&before: &f64| at.max(before));
            while next_poll < at {
                take(playout, next_poll, &arrived);
                next_poll += poll;
            }
            playout.arrive(frame, [frame, 0, 0, 0], at);
            arrived.push(at);
            take(playout, at, &arrived);
        }
        for _ in 0..200 {
            take(playout, next_poll, &arrived);
            next_poll += poll;
        }
        assert_eq!(seen.len(), frames as usize, "nothing is left behind");
        seen
    }

    #[derive(Copy, Clone, Debug)]
    struct Seen {
        at: f64,
        wait: f64,
    }

    fn paced() -> Playout {
        let mut playout = Playout::default();
        playout.set_paced(true);
        playout
    }

    fn gaps(seen: &[Seen]) -> Vec<f64> {
        seen.windows(2).map(|two| two[1].at - two[0].at).collect()
    }

    fn longest(values: impl IntoIterator<Item = f64>) -> f64 {
        values.into_iter().fold(0.0, f64::max)
    }

    fn deviation(values: &[f64]) -> f64 {
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        let square = |value: &f64| (value - mean).powi(2);
        (values.iter().map(square).sum::<f64>() / values.len() as f64).sqrt()
    }

    /// Something between 0 and 1 that jumps about, and is the same in every run.
    fn noise(frame: u32) -> f64 {
        f64::from(frame.wrapping_mul(0x9E37_79B1) >> 16) / 65536.0
    }

    #[test]
    fn even_frames_do_not_wait() {
        let seen = play(&mut paced(), 300, 1.0, |_| 0.0);
        assert_eq!(longest(seen.iter().map(|frame| frame.wait)), 0.0);
        assert!(gaps(&seen).iter().all(|&gap| (gap - STEP_MS).abs() < 1e-6));
    }

    #[test]
    fn jitter_is_gone_once_the_worst_of_it_was_seen() {
        let late = |frame| 60.0 * noise(frame);
        let mut playout = Playout::default();
        let as_they_come = gaps(&play(&mut playout, 900, 1.0, late));
        let seen = play(&mut paced(), 900, 1.0, late);
        let smooth = gaps(&seen);
        // A few late frames at the beginning make the queue as long as it has to be.
        let (before, after) = (deviation(&as_they_come[60..]), deviation(&smooth[60..]));
        assert!(before > 15.0, "{before}");
        assert!(after < 1.5, "{after}");
        assert!(longest(smooth[60..].iter().copied()) < STEP_MS + 5.0);
        assert!(longest(seen.iter().map(|frame| frame.wait)) <= LONGEST_WAIT_MS + 1.0);
    }

    #[test]
    fn the_wait_goes_away_after_the_jitter_without_a_jump() {
        let late = |frame| {
            if frame < 200 {
                50.0 * noise(frame)
            } else {
                0.0
            }
        };
        let seen = play(&mut paced(), 500, 1.0, late);
        let waits = |frames: std::ops::Range<usize>| {
            let waits: Vec<f64> = seen[frames].iter().map(|frame| frame.wait).collect();
            let total: f64 = waits.iter().sum();
            (total / waits.len() as f64, longest(waits))
        };
        assert!(waits(200..250).0 > 35.0, "still careful for two seconds");
        assert!(waits(300..500).1 <= SPARE_MS + 1.0, "{:?}", waits(300..500));
        // The frames in between were at most two milliseconds shorter, apart from the polling.
        let hurried = &gaps(&seen)[200..];
        assert!(hurried.iter().all(|&gap| gap > STEP_MS - HURRY_MS - 1.01));
        assert!(longest(hurried.iter().copied()) < STEP_MS + 1.01);
    }

    #[test]
    fn a_late_frame_is_played_when_it_comes_and_the_next_ones_wait_for_their_time() {
        let mut playout = paced();
        let mut arrive = |frame, at| {
            playout.arrive(frame, [0; 4], at);
            let mut due = Vec::new();
            while let Some((frame, _)) = playout.take_due(at) {
                due.push(frame);
            }
            due
        };
        assert_eq!(arrive(1, 1000.0), [1]);
        assert_eq!(arrive(2, 1033.0), [2]);
        assert_eq!(arrive(3, 1086.0), [3], "20 ms late");
        assert_eq!(arrive(4, 1099.0), [] as [u32; 0], "in time, for 1119");
        assert_eq!(playout.take_due(1118.9), None);
        assert_eq!(playout.take_due(1119.0), Some((4, [0; 4])));
        assert_eq!(playout.take_due(1119.0), None);
    }

    #[test]
    fn two_frames_are_left_of_a_burst() {
        let mut playout = paced();
        playout.arrive(1, [0; 4], 0.0);
        assert!(playout.take_due(0.0).is_some());
        // Half a second of nothing, and then everything at once.
        for frame in 2..=16 {
            playout.arrive(frame, [0; 4], 500.0);
        }
        let mut due = |now| {
            let mut frames = Vec::new();
            while let Some((frame, _)) = playout.take_due(now) {
                frames.push(frame);
            }
            frames
        };
        assert_eq!(due(500.0), (2..=14).collect::<Vec<_>>());
        assert_eq!(due(532.0), [] as [u32; 0]);
        assert_eq!(due(533.0), [15]);
        assert_eq!(due(566.0), [16]);

        // A host that did not look for a while finds what was due meanwhile.
        for frame in 17..=20 {
            playout.arrive(frame, [0; 4], 500.0 + f64::from(frame - 14) * STEP_MS);
        }
        let mut found = 0;
        while playout.take_due(700.0).is_some() {
            found += 1;
        }
        assert_eq!(found, 4);
    }

    #[test]
    fn everything_passes_at_once_without_pacing() {
        let mut playout = Playout::default();
        let seen = play(&mut playout, 100, 1.0, |frame| 60.0 * noise(frame));
        assert_eq!(longest(seen.iter().map(|frame| frame.wait)), 0.0);
        assert_eq!(playout.since_last_ms(), None);

        // What is waiting is due as soon as the pacing ends, for example in a hidden page.
        let mut playout = paced();
        for frame in 1..=3 {
            playout.arrive(frame, [0; 4], 10.0);
        }
        assert_eq!(playout.newest(), Some(3));
        assert_eq!(playout.take_due(10.0).map(|due| due.0), Some(1));
        assert_eq!(playout.take_due(10.0), None);
        playout.set_paced(false);
        assert_eq!(playout.take_due(10.0).map(|due| due.0), Some(2));
        assert_eq!(playout.take_due(10.0).map(|due| due.0), Some(3));
        assert_eq!(playout.newest(), None);

        // Afterwards the line of time begins anew: this frame is not taken for a late one.
        playout.set_paced(true);
        playout.arrive(4, [0; 4], 5000.0);
        assert_eq!(playout.take_due(5000.0).map(|due| due.0), Some(4));
        playout.arrive(5, [0; 4], 5033.0);
        assert_eq!(playout.take_due(5033.0).map(|due| due.0), Some(5));
    }

    #[test]
    fn the_way_to_the_next_frame_is_measured_from_the_time_the_last_one_was_due() {
        let mut playout = paced();
        assert_eq!(playout.since_last_ms(), None);
        playout.arrive(1, [0; 4], 100.0);
        playout.arrive(2, [0; 4], 101.0);
        let mut at = |now| {
            let _ = playout.take_due(now);
            playout.since_last_ms().unwrap()
        };
        assert_eq!(at(100.0), 0.0);
        assert_eq!(at(120.0), 20.0);
        // Drawn 7 ms after it was due, the second one is 7 ms on its way.
        assert_eq!(at(140.0), 7.0);
        assert_eq!(
            at(200.0),
            STEP_MS,
            "it stays where it is until the next one"
        );
        assert_eq!(at(130.0), 0.0, "clocks of a page can differ a little");
    }
}
