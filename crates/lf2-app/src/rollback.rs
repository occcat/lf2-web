//! Deterministic GGPO rollback match controller (`RollbackMatchSession`) and
//! `120/240Hz` sub-tick visual interpolation + 2-frame rollback smoothing
//! (`VisualInterpState`), keeping integer simulation hitboxes 100% untouched.

use lf2_core::{CtrlAction, MAX_OBJECTS};
use lf2_data::AssetDb;
use lf2_gameplay::{RollbackAudioTrigger, WorldRollbackSim, WorldState};
#[cfg(not(target_arch = "wasm32"))]
use lf2_net::UdpTransport;
use lf2_net::{
    DesyncCause, GgpoSession, NetError, NetTransport, PeerId, SessionConfig, TickReport,
    WasmDatagramQueue,
};

use crate::battle_render::drawn_position;
use crate::scenes::CharSlotUi;
use lf2_core::GameMode;

/// Presentation-only sub-tick (`120/240Hz`) interpolation & 2-frame rollback smoothing state.
///
/// Never mutated into `WorldState` or `state_hash64`: simulation physics and hitboxes
/// remain 100% integer-exact at 30.3 Hz.
#[derive(Clone, Debug)]
pub struct VisualInterpState {
    pub enabled: bool,
    prev_valid: [bool; MAX_OBJECTS],
    /// Which object was in the slot, see [`Object::births`](lf2_gameplay::Object::births).
    prev_births: [u32; MAX_OBJECTS],
    prev_pos: [(i32, i32, i32); MAX_OBJECTS],
    prev_camera_x: Option<i32>,
    smooth_offset: [(f32, f32); MAX_OBJECTS],
    smooth_frames: [u8; MAX_OBJECTS],
}

impl Default for VisualInterpState {
    fn default() -> Self {
        Self::new(false)
    }
}

impl VisualInterpState {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            prev_valid: [false; MAX_OBJECTS],
            prev_births: [0; MAX_OBJECTS],
            prev_pos: [(0, 0, 0); MAX_OBJECTS],
            prev_camera_x: None,
            smooth_offset: [(0.0, 0.0); MAX_OBJECTS],
            smooth_frames: [0; MAX_OBJECTS],
        }
    }

    pub fn reset(&mut self) {
        self.prev_valid = [false; MAX_OBJECTS];
        self.prev_camera_x = None;
        self.smooth_offset = [(0.0, 0.0); MAX_OBJECTS];
        self.smooth_frames = [0; MAX_OBJECTS];
    }

    /// Whether `slot` still holds the object that was captured before the tick. A slot can become
    /// free and go to a new object within one tick, which then has nothing to do with the old place.
    fn same_object(&self, world: &WorldState, slot: usize) -> bool {
        self.prev_valid[slot]
            && world.pool.exists[slot]
            && self.prev_births[slot] == world.pool.slots[slot].births
    }

    /// Captures current active positions prior to stepping a simulation tick.
    pub fn capture_prev(&mut self, db: &AssetDb, world: &WorldState) {
        self.prev_camera_x = Some(world.camera_x);
        for i in 0..MAX_OBJECTS {
            if !self.same_object(world, i) {
                self.smooth_frames[i] = 0;
                self.smooth_offset[i] = (0.0, 0.0);
            }
            self.prev_valid[i] = world.pool.exists[i];
            if self.prev_valid[i] {
                let o = &world.pool.slots[i];
                self.prev_births[i] = o.births;
                self.prev_pos[i] = drawn_position(db, o);
            }
        }
    }

    /// Records a 2-frame visual smoothing offset whenever a rollback misprediction
    /// corrects an active entity's screen position by more than `8 px`. Another object in the same
    /// slot is no correction. `before_*` belong to the tick of the last [`Self::capture_prev`].
    pub fn on_rollback_correction(
        &mut self,
        before_active: &[bool; MAX_OBJECTS],
        before_pos: &[(i32, i32); MAX_OBJECTS],
        world: &WorldState,
    ) {
        for i in 0..MAX_OBJECTS {
            if before_active[i] && self.same_object(world, i) {
                let o = &world.pool.slots[i];
                let dx = before_pos[i].0 - o.x;
                let dy = before_pos[i].1 - o.y;
                if dx.abs() > 8 || dy.abs() > 8 {
                    self.smooth_offset[i] = (dx as f32, dy as f32);
                    self.smooth_frames[i] = 2;
                }
            }
        }
    }

    /// Decays active 2-frame rollback smoothing offsets once per presented render frame.
    pub fn step_render_smoothing(&mut self) {
        for i in 0..MAX_OBJECTS {
            if self.smooth_frames[i] > 0 {
                self.smooth_frames[i] -= 1;
                if self.smooth_frames[i] == 0 {
                    self.smooth_offset[i] = (0.0, 0.0);
                } else {
                    self.smooth_offset[i].0 *= 0.5;
                    self.smooth_offset[i].1 *= 0.5;
                }
            }
        }
    }

    /// Computes interpolated `(x, y, z)` display overrides for all active slots at sub-tick `alpha` (`0.0..=1.0`).
    pub fn build_overrides(
        &self,
        db: &AssetDb,
        world: &WorldState,
        alpha: f32,
    ) -> Vec<(usize, i32, i32, i32)> {
        if !self.enabled {
            return Vec::new();
        }
        let a = alpha.clamp(0.0, 1.0);
        let mut out = Vec::with_capacity(32);
        for i in 0..MAX_OBJECTS {
            if !world.pool.exists[i] {
                continue;
            }
            let o = &world.pool.slots[i];
            let (x, y, z) = drawn_position(db, o);
            let (mut vx, mut vy, mut vz) = (x as f32, y as f32, z as f32);
            let same = self.same_object(world, i);
            if same {
                let (px, py, pz) = self.prev_pos[i];
                let dx = x - px;
                let dy = y - py;
                let dz = z - pz;
                // Skip interpolation across teleports/warps (> 96 px single-tick jump).
                if dx.abs() <= 96 && dy.abs() <= 96 && dz.abs() <= 48 {
                    vx = px as f32 + (dx as f32) * a;
                    vy = py as f32 + (dy as f32) * a;
                    vz = pz as f32 + (dz as f32) * a;
                }
            }
            if same && self.smooth_frames[i] > 0 {
                vx += self.smooth_offset[i].0;
                vy += self.smooth_offset[i].1;
            }
            out.push((i, vx.round() as i32, vy.round() as i32, vz.round() as i32));
        }
        out
    }

    /// Camera shift to add at sub-tick `alpha`, so scrolling moves in step with the entities
    /// from [`Self::build_overrides`] instead of jumping once per tick underneath them.
    pub fn camera_dx(&self, world: &WorldState, alpha: f32) -> i32 {
        match self.prev_camera_x {
            Some(prev) if self.enabled && (world.camera_x - prev).abs() <= 96 => {
                let dx = (world.camera_x - prev) as f32;
                (prev as f32 + dx * alpha.clamp(0.0, 1.0)).round() as i32 - world.camera_x
            }
            _ => 0,
        }
    }

    /// Returns remaining rollback smoothing frames for `slot` (diagnostic/test helper).
    #[inline]
    pub fn smoothing_frames_remaining(&self, slot: usize) -> u8 {
        self.smooth_frames.get(slot).copied().unwrap_or(0)
    }
}

/// Cross-platform transport backing [`RollbackMatchSession`]:
/// `WasmDatagramQueue` on WebRTC/WebTransport & tests, or non-blocking `UdpTransport` on 64-bit native.
pub enum RollbackTransport {
    Wasm(WasmDatagramQueue),
    #[cfg(not(target_arch = "wasm32"))]
    Udp(UdpTransport),
}

impl NetTransport for RollbackTransport {
    fn send_datagram(&mut self, to: PeerId, data: &[u8]) -> Result<(), NetError> {
        match self {
            Self::Wasm(q) => q.send_datagram(to, data),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Udp(u) => u.send_datagram(to, data),
        }
    }

    fn recv_datagram(&mut self, out: &mut [u8]) -> Option<(PeerId, usize)> {
        match self {
            Self::Wasm(q) => q.recv_datagram(out),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Udp(u) => u.recv_datagram(out),
        }
    }
}

/// How long a finished match stays open for a peer that has not said that it got our last inputs.
const CLOSING_TICKS: u32 = 30;

/// Shorter waits (a third of a second) pass without a notice.
const STALL_NOTICE_TICKS: u32 = 10;

/// Active GGPO rollback match state embedded inside [`crate::Lf2App`].
pub struct RollbackMatchSession {
    pub session: GgpoSession<WorldRollbackSim, RollbackTransport>,
    pub local_slot: usize,
    pub player_mask: u8,
    pub mode: i32,
    pub map: i32,
    pub difficulty: i32,
    pub seed: u32,
    pub held: u8,
    pub pressed: u8,
    pub last_report: TickReport,
    /// Sounds serving as music whose tick is not confirmed yet.
    pub(crate) held_tracks: Vec<RollbackAudioTrigger>,
    /// Ticks since the end of the match was confirmed.
    closing: Option<u32>,
    pub saved_slots: [CharSlotUi; 8],
    pub saved_mode: GameMode,
    pub saved_bg_id: i32,
    pub saved_stage_choice: i32,
    pub saved_difficulty: i32,
    /// The health for versus matches that the player had chosen, 500 until the engine notes it.
    pub saved_start_hp: i32,
    pub saved_interp: bool,
}

impl RollbackMatchSession {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sim: WorldRollbackSim,
        transport: RollbackTransport,
        config: SessionConfig,
        local_slot: usize,
        player_mask: u8,
        mode: i32,
        map: i32,
        difficulty: i32,
        seed: u32,
        saved_slots: [CharSlotUi; 8],
        saved_mode: GameMode,
        saved_bg_id: i32,
        saved_stage_choice: i32,
        saved_difficulty: i32,
        saved_interp: bool,
    ) -> Self {
        Self {
            session: GgpoSession::new(sim, transport, config),
            local_slot,
            player_mask,
            mode,
            map,
            difficulty,
            seed,
            held: 0,
            pressed: 0,
            last_report: TickReport::default(),
            held_tracks: Vec::new(),
            closing: None,
            saved_slots,
            saved_mode,
            saved_bg_id,
            saved_stage_choice,
            saved_difficulty,
            saved_start_hp: 500,
            saved_interp,
        }
    }

    /// Maps local P1 virtual-key transitions into the 7-bit LF2 packed input byte (`0x80..0x02`).
    pub fn on_local_key(&mut self, vk: u8, down: bool, p1_keys: &[i32]) {
        const BITS: [(CtrlAction, u8); 7] = [
            (CtrlAction::Up, 0x80),
            (CtrlAction::Down, 0x40),
            (CtrlAction::Left, 0x20),
            (CtrlAction::Right, 0x10),
            (CtrlAction::Attack, 0x08),
            (CtrlAction::Jump, 0x04),
            (CtrlAction::Defend, 0x02),
        ];
        for (action, bit) in BITS {
            if let Some(&bound) = p1_keys.get(action as usize) {
                if bound >= 0 && bound == i32::from(vk) {
                    if down {
                        self.held |= bit;
                        self.pressed |= bit;
                    } else {
                        self.held &= !bit;
                    }
                }
            }
        }
    }

    /// Tries to run one tick with the keys held now or tapped since the last tick that ran.
    ///
    /// While the session waits for a peer, taps are kept for the tick that ends the wait.
    pub fn advance_tick(&mut self) -> TickReport {
        let bits = self.held | self.pressed;
        let report = self.session.advance_tick(&[(self.local_slot, bits)]);
        if report.stall.is_none() {
            self.pressed = 0;
        }
        self.last_report = report.clone();
        report
    }

    /// Notes that the end of the match is confirmed.
    pub(crate) fn finish(&mut self) {
        self.closing.get_or_insert(0);
    }

    /// Whether the match has ended and the peers no longer need this session. Call once per tick.
    ///
    /// They need it until they have all our inputs: leaving earlier would have them wait forever
    /// for the tick that ends the match on their side.
    pub(crate) fn may_close(&mut self) -> bool {
        let Some(waited) = self.closing.as_mut() else {
            return false;
        };
        *waited += 1;
        *waited > CLOSING_TICKS || self.session.acknowledged_tick() >= self.last_report.tick
    }

    /// Whether Escape leaves the match: if it does not go on, and no page outside the game is in
    /// charge of the connection.
    pub(crate) fn can_leave(&self) -> bool {
        match self.session.transport {
            RollbackTransport::Wasm(_) => false,
            #[cfg(not(target_arch = "wasm32"))]
            RollbackTransport::Udp(_) => self.connection_notice().is_some(),
        }
    }

    /// What the player has to be told about the connection, with its text color (red, green, blue).
    pub fn notice(&self) -> Option<(String, [u8; 3])> {
        let (mut text, color) = self.connection_notice()?;
        if self.can_leave() {
            text.push_str(" (Esc: leave)");
        }
        Some((text, color))
    }

    fn connection_notice(&self) -> Option<(String, [u8; 3])> {
        if let Some(desync) = self.session.last_desync {
            let player = desync.peer_id.0 + 1;
            let text = match desync.cause {
                DesyncCause::OtherVersion { .. } | DesyncCause::OtherEngine => {
                    format!("Player {player} runs another version of the game!")
                }
                DesyncCause::OtherData => format!("Player {player} has other game data files!"),
                DesyncCause::StateHash { .. } | DesyncCause::RollbackOutOfReach => {
                    format!("Out of sync with player {player}! Please start a new match.")
                }
            };
            return Some((text, [255, 80, 80]));
        }
        let stall = self.last_report.stall?;
        (stall.waited_ticks >= STALL_NOTICE_TICKS).then(|| {
            let player = stall.peer_id.0 + 1;
            (format!("Waiting for player {player}..."), [255, 255, 0])
        })
    }

    /// Enqueues an incoming `48 B` datagram from WebRTC DataChannel / WebTransport.
    pub fn push_datagram(&mut self, data: &[u8]) -> bool {
        if data.len() < 2 {
            return false;
        }
        let from = PeerId(data[1] & 0x0F);
        match &mut self.session.transport {
            RollbackTransport::Wasm(q) => {
                q.push_incoming(from, data.to_vec());
                true
            }
            #[cfg(not(target_arch = "wasm32"))]
            RollbackTransport::Udp(_) => false,
        }
    }

    /// Pops the next outbound `48 B` datagram into `out`, returning byte length (`0` if none).
    pub fn pop_datagram(&mut self, out: &mut [u8]) -> usize {
        match &mut self.session.transport {
            RollbackTransport::Wasm(q) => {
                let Some((_, pkt)) = q.pop_outgoing() else {
                    return 0;
                };
                if pkt.len() > out.len() {
                    return 0;
                }
                out[..pkt.len()].copy_from_slice(&pkt);
                pkt.len()
            }
            #[cfg(not(target_arch = "wasm32"))]
            RollbackTransport::Udp(_) => 0,
        }
    }

    /// Serializes live GGPO rollback telemetry as compact JSON (`lf2_web_rollback_stats_json`).
    pub fn stats_json(&self, subtick_interp: bool) -> String {
        let r = &self.last_report;
        let h32 = self.session.sim.world.state_hash32();
        let desync = self.session.last_desync.is_some();
        let game = self.session.game();
        format!(
            "{{\"active\":true,\"localSlot\":{},\"playerMask\":{},\"tick\":{},\"confirmedTick\":{},\"rollbackDepth\":{},\"totalRollbacks\":{},\"totalResimFrames\":{},\"clockAdvantage\":{},\"pacingUs\":{},\"audioPlayed\":{},\"audioSuppressed\":{},\"audioCancelled\":{},\"desync\":{},\"stalledTicks\":{},\"stateHash32\":{},\"engine\":\"{:08x}\",\"data\":\"{:08x}\",\"subtickInterp\":{}}}",
            self.local_slot,
            self.player_mask,
            self.session.sim.world.tick_count,
            self.session.confirmed_tick(),
            r.rollback_depth,
            self.session.total_rollbacks,
            self.session.total_resim_frames,
            r.clock_advantage_frames,
            r.recommended_pacing_us,
            self.session.audio.played_count,
            self.session.audio.suppressed_count,
            self.session.audio.cancelled_count,
            desync,
            r.stall.map_or(0, |stall| stall.waited_ticks),
            h32,
            game.engine,
            game.data,
            subtick_interp
        )
    }
}
