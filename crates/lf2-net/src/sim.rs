//! Generic [`RollbackSim`] trait and zero-allocation-after-warmup 16-frame
//! compact active-slot [`SnapshotRing`].

use crate::audio::AudioRollbackTracker;

/// Power-of-two ring capacity (16 frames covers 8-frame rollback + confirmation slack).
pub const SNAPSHOT_RING_LEN: usize = 16;

/// Maximum rollback window in simulation ticks (`8` ticks @ 30.3 Hz ≈ `264 ms`).
pub const MAX_ROLLBACK_FRAMES: usize = 8;

/// Maximum concurrent player slots supported by `lf2-net` (`2..=8` players).
pub const MAX_PLAYERS: usize = 8;

/// Deterministic simulation interface implemented by `lf2-gameplay`'s `WorldState`
/// (or test harnesses) to plug cleanly into [`crate::GgpoSession`].
pub trait RollbackSim {
    /// Compact snapshot buffer type reused in-place across ticks (0 heap allocations after warmup).
    type Snapshot;

    /// Allocates one reusable snapshot buffer with initial active-slot capacity.
    fn alloc_snapshot(&self) -> Self::Snapshot;

    /// Current deterministic simulation tick counter.
    fn tick(&self) -> u32;

    /// Advances simulation by exactly one deterministic tick using up to 8 players'
    /// bitpacked input bytes (`inputs[0..8]`), emitting rollback-tracked audio via `audio`.
    fn step(
        &mut self,
        inputs: &[u8; MAX_PLAYERS],
        live_tick: u32,
        audio: &mut AudioRollbackTracker,
    );

    /// Whether the match ended with the last tick. The session then runs no further tick, unless a
    /// late input changes the last ones and the match goes on after all.
    fn is_over(&self) -> bool {
        false
    }

    /// Copies only active simulation state into `dst`, reusing existing buffer capacity.
    fn capture_snapshot(&self, dst: &mut Self::Snapshot);

    /// Restores simulation state from `src` bit-for-bit.
    fn restore_snapshot(&mut self, src: &Self::Snapshot);

    /// Computes a deterministic 64-bit FNV-1a world state checksum across all active
    /// slots, PRNG state, stage state, and POD Lua blackboards.
    fn state_hash64(&self) -> u64;

    /// Folds [`Self::state_hash64`] into a 32-bit wire checksum for [`crate::InputDatagram`].
    #[inline]
    fn fold_hash32(&self) -> u32 {
        let h = self.state_hash64();
        (h as u32) ^ ((h >> 32) as u32)
    }
}

/// Reusable compact active-slot snapshot container suitable for LF2's 400-slot
/// `ObjectPool` (stores only `exists[slot] == true` objects + aux POD state).
#[derive(Clone, Debug)]
pub struct CompactSlotSnapshot<Obj, Aux> {
    pub active_slots: Vec<u16>,
    pub dense_objects: Vec<Obj>,
    pub aux: Aux,
}

impl<Obj, Aux: Default> CompactSlotSnapshot<Obj, Aux> {
    /// Pre-allocates active-slot vectors once during warmup so subsequent saves
    /// perform zero heap allocations.
    pub fn with_capacity(active_cap: usize) -> Self {
        Self {
            active_slots: Vec::with_capacity(active_cap),
            dense_objects: Vec::with_capacity(active_cap),
            aux: Aux::default(),
        }
    }

    /// Clears stored slot slices while preserving heap capacity.
    #[inline]
    pub fn clear_preserving_capacity(&mut self) {
        self.active_slots.clear();
        self.dense_objects.clear();
    }
}

struct RingSlot<Snap> {
    tick: u32,
    valid: bool,
    hash64: u64,
    snapshot: Snap,
}

/// Fixed 16-frame ring buffer storing pre-allocated [`RollbackSim::Snapshot`] slots.
///
/// After warmup, [`SnapshotRing::save`] and [`SnapshotRing::restore`] perform
/// **zero per-tick heap allocations**.
pub struct SnapshotRing<Snap> {
    slots: Vec<RingSlot<Snap>>,
}

impl<Snap> SnapshotRing<Snap> {
    /// Allocates 16 pre-sized snapshot slots using `sim.alloc_snapshot()`.
    pub fn new_for<S: RollbackSim<Snapshot = Snap>>(sim: &S) -> Self {
        let mut slots = Vec::with_capacity(SNAPSHOT_RING_LEN);
        for _ in 0..SNAPSHOT_RING_LEN {
            slots.push(RingSlot {
                tick: 0,
                valid: false,
                hash64: 0,
                snapshot: sim.alloc_snapshot(),
            });
        }
        Self { slots }
    }

    /// Captures `sim` at `sim.tick()` in-place and returns its 64-bit state hash.
    #[inline]
    pub fn save<S: RollbackSim<Snapshot = Snap>>(&mut self, sim: &S) -> u64 {
        let tick = sim.tick();
        let idx = (tick as usize) & (SNAPSHOT_RING_LEN - 1);
        let slot = &mut self.slots[idx];
        sim.capture_snapshot(&mut slot.snapshot);
        let h64 = sim.state_hash64();
        slot.tick = tick;
        slot.valid = true;
        slot.hash64 = h64;
        h64
    }

    /// Restores `sim` to exact saved state at `tick`. Returns `false` if `tick`
    /// is no longer present in the 16-frame ring.
    #[inline]
    pub fn restore<S: RollbackSim<Snapshot = Snap>>(&self, tick: u32, sim: &mut S) -> bool {
        let idx = (tick as usize) & (SNAPSHOT_RING_LEN - 1);
        let slot = &self.slots[idx];
        if !slot.valid || slot.tick != tick {
            return false;
        }
        sim.restore_snapshot(&slot.snapshot);
        true
    }

    /// Returns the stored 64-bit state hash for `tick` if still in the ring.
    #[inline]
    pub fn hash64_at(&self, tick: u32) -> Option<u64> {
        let idx = (tick as usize) & (SNAPSHOT_RING_LEN - 1);
        let slot = &self.slots[idx];
        if slot.valid && slot.tick == tick {
            Some(slot.hash64)
        } else {
            None
        }
    }

    /// Returns the folded 32-bit state hash for `tick` if still in the ring.
    #[inline]
    pub fn hash32_at(&self, tick: u32) -> Option<u32> {
        self.hash64_at(tick)
            .map(|h| (h as u32) ^ ((h >> 32) as u32))
    }
}
