//! Scripted players.

const UP: u8 = 0x80;
const DOWN: u8 = 0x40;
const LEFT: u8 = 0x20;
const RIGHT: u8 = 0x10;
const ATTACK: u8 = 0x08;
const JUMP: u8 = 0x04;
const DEFEND: u8 = 0x02;

/// Plays plausible button sequences: walks, runs, combos, guards.
///
/// Draws from its own generator, never from the game's, so a change in how the engine consumes
/// random numbers cannot also change what the players press.
#[derive(Clone, Debug)]
pub struct Pad {
    state: u64,
    /// Buttons of the coming frames, last one first.
    pending: Vec<u8>,
}

impl Pad {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed,
            pending: Vec::new(),
        }
    }

    /// Starts by running in one direction for `frames`, before the random play begins.
    pub fn charging(seed: u64, to_the_right: bool, frames: usize) -> Self {
        let mut pad = Self::new(seed);
        pad.run(if to_the_right { RIGHT } else { LEFT }, frames);
        pad
    }

    /// Buttons for the next frame, packed like `InputState::to_packed_byte`.
    pub fn next_buttons(&mut self) -> u8 {
        while self.pending.is_empty() {
            self.plan();
        }
        self.pending.pop().unwrap_or(0)
    }

    fn random(&mut self, bound: usize) -> usize {
        // SplitMix64.
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % bound as u64) as usize
    }

    fn script(&mut self, steps: &[(u8, usize)]) {
        let frames = steps
            .iter()
            .flat_map(|&(buttons, count)| std::iter::repeat_n(buttons, count));
        self.pending.splice(0..0, frames.rev());
    }

    fn run(&mut self, forward: u8, frames: usize) {
        self.script(&[(forward, 2), (0, 2), (forward, frames)]);
    }

    fn plan(&mut self) {
        let forward = [LEFT, RIGHT][self.random(2)];
        let depth = [0, 0, UP, DOWN][self.random(4)];
        let hit = [ATTACK, ATTACK, JUMP, DEFEND][self.random(4)];
        match self.random(16) {
            0..=2 => {
                let frames = 5 + self.random(25);
                self.script(&[(forward | depth, frames)]);
            }
            3..=5 => {
                let frames = 8 + self.random(25);
                self.run(forward, frames);
                self.script(&[
                    (forward | depth | hit, 2),
                    (forward, 3),
                    (ATTACK | forward, 2),
                ]);
            }
            6..=8 => {
                for _ in 0..2 + self.random(4) {
                    self.script(&[(ATTACK, 2), (0, 3)]);
                }
            }
            9 => self.script(&[(JUMP | forward, 2), (0, 5), (ATTACK | forward, 2), (0, 9)]),
            10 => {
                let frames = 10 + self.random(20);
                self.script(&[(DEFEND, frames)]);
            }
            11..=14 => {
                let direction = [forward, UP, DOWN][self.random(3)];
                let finish = [ATTACK, JUMP][self.random(2)];
                self.script(&[
                    (DEFEND, 2),
                    (direction, 2),
                    (finish, 2),
                    (0, 8),
                    (ATTACK, 2),
                    (0, 4),
                ]);
            }
            _ => self.script(&[(DEFEND, 2), (JUMP, 2), (ATTACK, 2), (0, 12)]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_play_in_order_and_repeat_for_the_same_seed() {
        let mut pad = Pad::charging(1, true, 3);
        let start: Vec<u8> = (0..7).map(|_| pad.next_buttons()).collect();
        assert_eq!(start, [RIGHT, RIGHT, 0, 0, RIGHT, RIGHT, RIGHT]);

        let play = |seed| {
            let mut pad = Pad::new(seed);
            (0..500).map(|_| pad.next_buttons()).collect::<Vec<_>>()
        };
        assert_eq!(play(7), play(7));
        assert_ne!(play(7), play(8));
        let used = play(7).into_iter().fold(0, |all, buttons| all | buttons);
        assert_eq!(used, UP | DOWN | LEFT | RIGHT | ATTACK | JUMP | DEFEND);
    }
}
