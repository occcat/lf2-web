//! Tick-boundary atomic script hot-reload manager preserving live
//! [`EntityVars`](crate::EntityVars), [`StageVars`](crate::StageVars), and
//! simulation state.

use std::collections::VecDeque;
use std::sync::Mutex;

use crate::bridge::SimWorldBridge;
use crate::sandbox::{LuaSandbox, SandboxError};

/// A queued script update submitted off-tick (e.g. by a file watcher or dev WebSocket).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingScriptReload {
    pub module_name: String,
    pub source: String,
}

/// Summary returned after draining pending hot reloads at a tick boundary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotReloadReport {
    /// Script IDs successfully compiled and atomically swapped in.
    pub reloaded_ids: Vec<String>,
    /// Failed script reloads `(module_name, error)` whose previous live definitions were preserved.
    pub failed: Vec<(String, SandboxError)>,
    /// Active entity slots whose current `frame` no longer existed in the new script and was reset to `0`.
    pub reset_frame_slots: Vec<u16>,
}

impl HotReloadReport {
    /// Returns `true` if at least one script was reloaded cleanly.
    #[inline]
    pub fn any_applied(&self) -> bool {
        !self.reloaded_ids.is_empty()
    }
}

/// Thread-safe off-tick reload queue that atomically swaps Lua script
/// definitions at deterministic simulation tick boundaries without disturbing
/// live `EntityVars`, `StageVars`, or entity kinematics/HP/MP.
#[derive(Default)]
pub struct HotReloadManager {
    queue: Mutex<VecDeque<PendingScriptReload>>,
    generation: u64,
}

impl HotReloadManager {
    /// Creates an empty [`HotReloadManager`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Monotonic reload generation counter incremented on each applied script batch.
    #[inline]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Enqueues a script reload from any background watcher thread or host event handler.
    pub fn queue_reload(&self, module_name: impl Into<String>, source: impl Into<String>) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(PendingScriptReload {
                module_name: module_name.into(),
                source: source.into(),
            });
        }
    }

    /// Number of currently queued reloads waiting for the next tick boundary.
    pub fn pending_len(&self) -> usize {
        self.queue.lock().map(|q| q.len()).unwrap_or(0)
    }

    /// Drains all queued script reloads at the tick boundary and swaps them into
    /// `sandbox` atomically, then reconciles `active_slots` on `bridge` so live
    /// `(x, y, z, vx, vy, vz, hp, mp, EntityVars, StageVars)` are preserved 100%
    /// intact (only clamping an entity's `frame` to `0` if that frame ID was
    /// deleted in the new script).
    pub fn apply_at_tick_boundary(
        &mut self,
        sandbox: &mut LuaSandbox,
        bridge: &mut dyn SimWorldBridge,
        active_slots: &[u16],
    ) -> HotReloadReport {
        let mut batch = VecDeque::new();
        if let Ok(mut q) = self.queue.lock() {
            core::mem::swap(&mut *q, &mut batch);
        }

        let mut report = HotReloadReport::default();
        if batch.is_empty() {
            return report;
        }

        for item in batch {
            match sandbox.load_script(&item.module_name, &item.source) {
                Ok(ids) => report.reloaded_ids.extend(ids),
                Err(err) => report.failed.push((item.module_name, err)),
            }
        }

        if !report.reloaded_ids.is_empty() {
            self.generation = self.generation.wrapping_add(1);
            // Reconcile live entities: keep ALL kinematics, HP/MP, EntityVars,
            // and StageVars untouched; only reset `frame` to 0 if removed.
            for &slot in active_slots {
                if let Some(snap) = bridge.entity_get(slot) {
                    if let Some(def) = sandbox.registry().get_entity(&snap.entity_id) {
                        if !def.frames.is_empty() && !def.has_frame(snap.frame) {
                            bridge.entity_set_frame(slot, 0);
                            report.reset_frame_slots.push(slot);
                        }
                    }
                }
            }
        }

        report
    }
}
