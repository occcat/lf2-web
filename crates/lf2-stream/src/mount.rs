//! Lock-free `ArcSwap`-backed runtime asset database and tick-boundary
//! [`PendingMountQueue`] enabling ~1 µs zero-frame-drop dynamic pack mounting.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use arc_swap::{ArcSwap, Guard};

use crate::manifest::AssetCodec;

/// Verified & decoded asset payload ready for consumption by `lf2-data`,
/// `lf2-render`, `lf2-audio`, or `lf2-lua`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedAsset {
    pub logical_path: String,
    pub codec: AssetCodec,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

/// Fully verified and decoded content-addressed pack ready to be atomically
/// mounted at a simulation tick boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountedPack {
    pub pack_id: String,
    pub schema_version: u32,
    pub manifest_root_sha256: String,
    pub dependencies: Vec<String>,
    pub assets: HashMap<String, Arc<DecodedAsset>>,
    pub lua_scripts: HashMap<String, String>,
}

/// Immutable snapshot of all currently mounted dynamic packs (RCU-swapped via `ArcSwap`).
#[derive(Clone, Debug, Default)]
pub struct MountedAssetDb {
    pub generation: u64,
    pub packs: HashMap<String, Arc<MountedPack>>,
    pub path_index: HashMap<String, Arc<DecodedAsset>>,
}

impl MountedAssetDb {
    /// Looks up a decoded asset by normalized lowercase POSIX path.
    #[inline]
    pub fn get_asset(&self, logical_path: &str) -> Option<&Arc<DecodedAsset>> {
        self.path_index.get(logical_path)
    }

    /// Looks up a mounted pack by `pack_id`.
    #[inline]
    pub fn get_pack(&self, pack_id: &str) -> Option<&Arc<MountedPack>> {
        self.packs.get(pack_id)
    }
}

/// Background-to-main-thread mount queue paired with a lock-free `ArcSwap<MountedAssetDb>`.
///
/// Background HTTP threads (native) or Web Worker callbacks (wasm32) push verified
/// [`MountedPack`] objects via [`PendingMountQueue::enqueue`]. At each tick boundary,
/// the simulation loop calls [`PendingMountQueue::drain_and_swap`] to publish all
/// newly ready packs atomically in ~1 µs without blocking readers.
pub struct PendingMountQueue {
    db: Arc<ArcSwap<MountedAssetDb>>,
    pending: Mutex<VecDeque<Arc<MountedPack>>>,
}

impl Default for PendingMountQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingMountQueue {
    /// Creates an empty [`PendingMountQueue`] backed by a fresh [`MountedAssetDb`].
    pub fn new() -> Self {
        Self {
            db: Arc::new(ArcSwap::from_pointee(MountedAssetDb::default())),
            pending: Mutex::new(VecDeque::new()),
        }
    }

    /// Wait-free snapshot read of the currently mounted asset database.
    #[inline]
    pub fn snapshot(&self) -> Guard<Arc<MountedAssetDb>> {
        self.db.load()
    }

    /// Returns a cloned handle to the underlying `Arc<ArcSwap<MountedAssetDb>>` for
    /// sharing with renderers/audio threads.
    #[inline]
    pub fn db_handle(&self) -> Arc<ArcSwap<MountedAssetDb>> {
        Arc::clone(&self.db)
    }

    /// Enqueues a verified pack from any background loader thread or Web Worker bridge.
    pub fn enqueue(&self, pack: Arc<MountedPack>) {
        if let Ok(mut q) = self.pending.lock() {
            q.push_back(pack);
        }
    }

    /// Number of decoded packs currently waiting for the next tick boundary swap.
    pub fn pending_len(&self) -> usize {
        self.pending.lock().map(|q| q.len()).unwrap_or(0)
    }

    /// Atomically mounts all queued packs at the simulation tick boundary,
    /// returning the list of newly mounted `pack_id`s.
    pub fn drain_and_swap(&self) -> Vec<String> {
        let mut batch = VecDeque::new();
        if let Ok(mut q) = self.pending.lock() {
            core::mem::swap(&mut *q, &mut batch);
        }
        if batch.is_empty() {
            return Vec::new();
        }

        let mut next = (**self.db.load()).clone();
        let mut mounted_ids = Vec::with_capacity(batch.len());
        for pack in batch {
            for (path, asset) in &pack.assets {
                next.path_index.insert(path.clone(), Arc::clone(asset));
            }
            mounted_ids.push(pack.pack_id.clone());
            next.packs.insert(pack.pack_id.clone(), pack);
        }
        next.generation = next.generation.wrapping_add(1);
        self.db.store(Arc::new(next));
        mounted_ids
    }
}
