//! Presentation-only state that lives inside [`WorldState`] but never feeds back into the
//! simulation: hit-spark animation. It is advanced once per simulated tick, so its speed does
//! not depend on how often a host renders, and rendering can take `&WorldState`.

use crate::events::HitSpark;
use crate::world::WorldState;
use lf2_core::MAX_OBJECTS;

impl HitSpark {
    /// Whether `kind` still maps to a `SPARK.bmp` cell. A spark whose last cell has been shown
    /// moves past the end of its range and becomes blank.
    #[inline]
    pub const fn is_visible(&self) -> bool {
        matches!(self.kind, 0..=4 | 10..=14 | 20..=28 | 30..=38)
    }
}

impl WorldState {
    /// Whether the next `step_battle_frame` call runs a simulation tick, i.e. is not held by the
    /// F1 pause latch. Mirrors the latch at the top of `step_battle_frame`: pause requests take
    /// effect only when the two-frame input phase returns to 0.
    #[inline]
    pub fn next_tick_simulates(&self) -> bool {
        let next_phase = (self.input_phase + 1) & 1;
        let next_pause_state = if next_phase == 0 {
            self.pause_req
        } else {
            self.pause_state
        };
        next_pause_state != 1
    }

    /// Moves every hit spark to its next cell (`app.cpp:4196-4208`).
    ///
    /// Call right before `step_battle_frame`: sparks shown with the previous tick advance, while
    /// sparks emitted by the coming tick are still shown from their first cell. Nothing moves
    /// while the match is paused, and each F2 single-stepped tick advances once.
    pub fn advance_hit_sparks(&mut self) {
        if !self.next_tick_simulates() {
            return;
        }
        for i in 0..MAX_OBJECTS {
            if !self.pool.exists[i] {
                continue;
            }
            let obj = &mut self.pool.slots[i];
            let count = obj.spark_count.min(obj.sparks.len());
            let live = &mut obj.sparks[..count];
            let drop_last = live.last().is_some_and(|spark| !spark.is_visible());
            for spark in live.iter_mut().filter(|spark| spark.is_visible()) {
                spark.kind += 1;
            }
            // Like the original, only the newest slot is reclaimed, at most one per tick.
            if drop_last {
                obj.spark_count = count - 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::FrameInput;
    use lf2_core::{Edition, VirtualKey};
    use lf2_data::AssetDb;

    fn world_with_sparks(kinds: &[i32]) -> WorldState {
        let mut world = WorldState::new(Edition::Vanilla);
        world.pool.exists[0] = true;
        let obj = &mut world.pool.slots[0];
        for (i, &kind) in kinds.iter().enumerate() {
            obj.sparks[i].kind = kind;
        }
        obj.spark_count = kinds.len();
        world
    }

    fn kinds(world: &WorldState) -> Vec<i32> {
        let obj = &world.pool.slots[0];
        obj.sparks[..obj.spark_count]
            .iter()
            .map(|s| s.kind)
            .collect()
    }

    #[test]
    fn sparks_play_every_cell_then_free_the_newest_slot() {
        let mut world = world_with_sparks(&[3, 13]);
        let mut seen = Vec::new();
        for _ in 0..5 {
            world.advance_hit_sparks();
            seen.push(kinds(&world));
        }
        // The older spark stays blank until the newer one behind it is reclaimed.
        assert_eq!(
            seen,
            [vec![4, 14], vec![5, 15], vec![5], vec![], vec![]] as [Vec<i32>; 5]
        );
    }

    #[test]
    fn pause_prediction_matches_the_real_latch_for_any_f1_f2_timing() {
        let db = AssetDb::empty(Edition::Vanilla);
        let mut world = WorldState::new(Edition::Vanilla);
        let mut state = 0x9E37_79B9u32;
        let (mut simulated, mut held) = (0, 0);
        for _ in 0..4000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let fkeys = match state >> 28 {
                0 | 1 => vec![VirtualKey::F1 as u8],
                2 | 3 => vec![VirtualKey::F2 as u8],
                4 => vec![VirtualKey::F2 as u8, VirtualKey::F1 as u8],
                _ => Vec::new(),
            };
            let predicted = world.next_tick_simulates();
            let before = world.tick_count;
            let input = FrameInput {
                fkeys,
                ..Default::default()
            };
            world.step_frame(&db, &input);
            assert_eq!(predicted, world.tick_count == before + 1);
            if predicted {
                simulated += 1;
            } else {
                held += 1;
            }
        }
        assert!(simulated > 500 && held > 500, "{simulated} / {held}");
    }
}
