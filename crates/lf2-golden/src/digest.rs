//! Digests over the complete simulation state, for comparing it and for naming what differs.
//!
//! `lf2_gameplay::digest` lists the fields. It does not compile when one is missing.

use lf2_gameplay::digest::digest_outside_the_pool;
pub use lf2_gameplay::digest::{field, Digest, Hasher, Sink};
use lf2_gameplay::{ObjectPool, WorldState};
use std::fmt::Write as _;

/// Hashes a byte string, eight bytes at a time.
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = Hasher::default();
    hasher.bytes(bytes);
    hasher.finish()
}

/// Records every leaf as `(path, value)`, for naming the fields in which two states differ.
#[derive(Default)]
struct Listing {
    path: String,
    marks: Vec<usize>,
    leaves: Vec<(String, String)>,
}

impl Sink for Listing {
    fn word(&mut self, value: u64) {
        let value = value as i64;
        self.leaves.push((self.path.clone(), value.to_string()));
    }

    fn bytes(&mut self, value: &[u8]) {
        self.leaves.push((self.path.clone(), format!("{value:?}")));
    }

    fn enter(&mut self, name: &'static str) {
        self.marks.push(self.path.len());
        if !self.path.is_empty() {
            self.path.push('.');
        }
        self.path.push_str(name);
    }

    fn enter_index(&mut self, index: usize) {
        self.marks.push(self.path.len());
        let _ = write!(self.path, "[{index}]");
    }

    fn leave(&mut self) {
        if let Some(mark) = self.marks.pop() {
            self.path.truncate(mark);
        }
    }
}

/// Splits [`WorldState`] into the three parts that get separate digests.
fn visit_world(
    world: &WorldState,
    rest: &mut impl Sink,
    live: &mut impl Sink,
    residue: &mut impl Sink,
) {
    digest_outside_the_pool(world, rest);
    let ObjectPool {
        exists,
        spawned_this_tick,
        active_attackers,
        active_targets,
        slots: objects,
    } = &world.pool;
    field(live, "exists", exists);
    field(residue, "spawned_this_tick", spawned_this_tick);
    field(residue, "active_attackers", active_attackers);
    field(residue, "active_targets", active_targets);
    for (index, object) in objects.iter().enumerate() {
        if exists[index] {
            live.enter_index(index);
            object.digest(live);
            live.leave();
        } else {
            residue.enter_index(index);
            object.digest(residue);
            residue.leave();
        }
    }
}

/// Digest of a [`WorldState`], split so that a mismatch already tells which part moved.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct WorldDigest {
    /// Everything outside the object pool, including both random number generators.
    pub world: u64,
    /// Which slots are occupied and every field of the objects in them.
    pub live: u64,
    /// Leftovers in unoccupied slots and the pool's per-tick scratch lists. The engine should not
    /// depend on these, but nothing enforces that, so they are recorded as well.
    pub residue: u64,
}

impl WorldDigest {
    pub fn of(world: &WorldState) -> Self {
        let (mut rest, mut live, mut residue) =
            (Hasher::default(), Hasher::default(), Hasher::default());
        visit_world(world, &mut rest, &mut live, &mut residue);
        Self {
            world: rest.finish(),
            live: live.finish(),
            residue: residue.finish(),
        }
    }
}

/// Lists the leaves in which two worlds differ, as `part path: left != right`.
///
/// Slow, meant for failure messages. Compare [`WorldDigest`]s first.
pub fn world_differences(left: &WorldState, right: &WorldState) -> Vec<String> {
    let list = |world: &WorldState| {
        let mut parts = [Listing::default(), Listing::default(), Listing::default()];
        let [rest, live, residue] = &mut parts;
        visit_world(world, rest, live, residue);
        parts.map(|part| part.leaves)
    };
    let mut out = Vec::new();
    for ((name, left), right) in ["world", "live", "residue"]
        .into_iter()
        .zip(list(left))
        .zip(list(right))
    {
        let left: std::collections::BTreeMap<_, _> = left.into_iter().collect();
        let mut right: std::collections::BTreeMap<_, _> = right.into_iter().collect();
        for (path, value) in &left {
            match right.remove(path) {
                Some(other) if other == *value => {}
                Some(other) => out.push(format!("{name} {path}: {value} != {other}")),
                None => out.push(format!("{name} {path}: {value} != (absent)")),
            }
        }
        for (path, other) in right {
            out.push(format!("{name} {path}: (absent) != {other}"));
        }
    }
    out
}

/// Compares every field. Much faster than two `WorldDigest`s in a debug build.
pub fn identical(left: &WorldState, right: &WorldState) -> bool {
    let outside_the_pool = |world: &WorldState| {
        let mut hasher = Hasher::default();
        digest_outside_the_pool(world, &mut hasher);
        hasher.finish()
    };
    left.pool == right.pool && outside_the_pool(left) == outside_the_pool(right)
}

/// Names the first few differences, for a failure message.
pub fn describe_differences(want: &WorldState, got: &WorldState) -> String {
    let differences = world_differences(want, got);
    let shown = differences.len().min(12);
    format!(
        "{} differences\n  {}",
        differences.len(),
        differences[..shown].join("\n  ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::Edition;

    fn digest_of(value: &impl Digest) -> u64 {
        let mut hasher = Hasher::default();
        value.digest(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn floats_are_compared_by_bits_except_for_nan_payloads() {
        assert_ne!(digest_of(&0.0f64), digest_of(&-0.0f64));
        let other_nan = f64::from_bits(f64::NAN.to_bits() ^ (1 << 63) ^ 1);
        assert_eq!(digest_of(&f64::NAN), digest_of(&other_nan));
    }

    #[test]
    fn collections_do_not_run_into_each_other() {
        let split = |a: &[u32], b: &[u32]| {
            let mut hasher = Hasher::default();
            a.to_vec().digest(&mut hasher);
            b.to_vec().digest(&mut hasher);
            hasher.finish()
        };
        assert_ne!(split(&[1, 2], &[]), split(&[1], &[2]));
        assert_ne!(digest_of(&"ab\0".to_string()), digest_of(&"ab".to_string()));
    }

    #[test]
    fn each_part_of_the_world_has_its_own_digest() {
        let mut base = WorldState::new(Edition::Vanilla);
        base.pool.exists[3] = true;
        let before = WorldDigest::of(&base);
        assert!(world_differences(&base, &base.clone()).is_empty());

        let mut world = base.clone();
        world.f6_uses = 1;
        let after = WorldDigest::of(&world);
        assert_ne!(after.world, before.world);
        assert_eq!((after.live, after.residue), (before.live, before.residue));
        assert_eq!(world_differences(&base, &world), ["world f6_uses: 0 != 1"]);

        let mut world = base.clone();
        world.pool.slots[3].vrest_of_objects[399] = 7;
        let after = WorldDigest::of(&world);
        assert_ne!(after.live, before.live);
        assert_eq!((after.world, after.residue), (before.world, before.residue));

        let mut world = base.clone();
        world.pool.slots[4].hp = 1;
        let after = WorldDigest::of(&world);
        assert_ne!(after.residue, before.residue);
        assert_eq!((after.world, after.live), (before.world, before.live));
    }
}
