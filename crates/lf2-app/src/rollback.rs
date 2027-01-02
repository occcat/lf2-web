//! Deterministic GGPO rollback match controller (`RollbackMatchSession`) and
//! `120/240Hz` sub-tick visual interpolation + 2-frame rollback smoothing
//! (`VisualInterpState`), keeping integer simulation hitboxes 100% untouched.

use lf2_core::{CtrlAction, MAX_OBJECTS};
use lf2_data::AssetDb;
use lf2_gameplay::{RollbackAudioTrigger, WorldState};
#[cfg(not(target_arch = "wasm32"))]
use lf2_net::UdpTransport;
use lf2_net::{
    DesyncCause, GgpoSession, NetError, NetTransport, PeerId, SessionConfig, TickReport,
    WasmDatagramQueue, DATAGRAM_BYTES,
};

use crate::battle_render::drawn_position;
use crate::match_sim::{MatchSim, RoomOutcome};
use crate::online::SavedSetup;

/// Presentation-only sub-tick (`120/240Hz`) interpolation & 2-frame rollback smoothing state.
///
/// Never mutated into `WorldState` or `state_hash64`: simulation physics and hitboxes
/// remain 100% integer-exact at 30.3 Hz.
#[derive(Clone, Debug)]
pub struct VisualInterpState {
    /// Places are remembered and drawn. Whether that also happens between two logic ticks is for
    /// the player to say, see `Lf2App::set_subtick_interpolation`.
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

impl RollbackTransport {
    /// Drops what was sent and has not been handed to a network yet.
    fn forget_outgoing(&mut self) {
        match self {
            Self::Wasm(q) => q.clear_outgoing(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Udp(_) => {}
        }
    }
}

/// How long a finished match stays open for a peer that has not said that it got our last inputs.
const CLOSING_TICKS: u32 = 30;

/// Shorter waits (a third of a second) pass without a notice.
const STALL_NOTICE_TICKS: u32 = 10;

/// Where the rollback match of a room is, see [`crate::Lf2App::rollback_phase`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomPhase {
    /// There is no match.
    None = 0,
    /// It is set up and waits for the room to start it.
    Ready = 1,
    Running = 2,
    /// Its outcome is certain.
    Over = 3,
    /// The players no longer see the same match.
    Desync = 4,
}

/// Active GGPO rollback match state embedded inside [`crate::Lf2App`].
pub struct RollbackMatchSession {
    pub session: GgpoSession<MatchSim, RollbackTransport>,
    pub local_slot: usize,
    pub player_mask: u8,
    pub seed: u32,
    pub held: u8,
    pub pressed: u8,
    /// What the other devices of the player do in the next tick that runs, in the same bits.
    pub(crate) devices: Option<u8>,
    pub last_report: TickReport,
    /// Sounds serving as music whose tick is not confirmed yet.
    pub(crate) held_tracks: Vec<RollbackAudioTrigger>,
    /// Ticks since the end of the match was confirmed.
    closing: Option<u32>,
    /// The match is set up, but the room has not started it.
    held_back: bool,
    pub saved: SavedSetup,
}

impl RollbackMatchSession {
    /// `player_mask` has a bit for every seat of a human, `config` says which one is ours.
    pub fn new(
        sim: MatchSim,
        transport: RollbackTransport,
        config: SessionConfig,
        player_mask: u8,
        seed: u32,
        saved: SavedSetup,
    ) -> Self {
        Self {
            held_back: sim.is_room(),
            local_slot: usize::from(config.local_peer_id.0),
            session: GgpoSession::new(sim, transport, config),
            player_mask,
            seed,
            held: 0,
            pressed: 0,
            devices: None,
            last_report: TickReport::default(),
            held_tracks: Vec::new(),
            closing: None,
            saved,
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

    /// Lets go of all keys of the player on this computer.
    pub fn clear_input(&mut self) {
        self.held = 0;
        self.pressed = 0;
        self.devices = None;
    }

    /// Whether the match belongs to a room, which starts and ends it.
    pub fn is_room(&self) -> bool {
        self.session.sim.is_room()
    }

    /// Whether the room still has to start the match.
    pub fn is_held_back(&self) -> bool {
        self.held_back
    }

    pub(crate) fn start(&mut self) {
        self.held_back = false;
        self.clear_input();
    }

    /// How the match of a room ended, once all the inputs that led there are known.
    pub fn outcome(&self) -> Option<RoomOutcome> {
        let outcome = self.session.sim.outcome()?;
        (outcome.frame <= self.session.confirmed_tick()).then_some(outcome)
    }

    pub fn phase(&self) -> RoomPhase {
        if self.session.last_desync.is_some() {
            RoomPhase::Desync
        } else if self.held_back {
            RoomPhase::Ready
        } else if self.outcome().is_some() {
            RoomPhase::Over
        } else {
            RoomPhase::Running
        }
    }

    /// Tries to run one tick with the keys held now or tapped since the last tick that ran.
    ///
    /// While the session waits for a peer, taps are kept for the tick that ends the wait.
    pub fn advance_tick(&mut self) -> TickReport {
        if self.is_room() {
            // Whatever nobody has taken yet is contained in what follows.
            self.session.transport.forget_outgoing();
        }
        let bits = self.held | self.pressed | self.devices.unwrap_or(0);
        let report = self.session.advance_tick(&[(self.local_slot, bits)]);
        if report.stall.is_none() {
            self.pressed = 0;
            self.devices = None;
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
    /// for the tick that ends the match on their side. In a room the relay knows when that is.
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
        if self.is_room() && self.outcome().is_some() {
            return None;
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

    /// Takes in a datagram that a relay got from the player in seat `from`. `false` if it cannot be
    /// a part of this match, or claims to come from somebody else.
    pub fn receive_from(&mut self, from: PeerId, data: &[u8]) -> bool {
        let named = data.get(1).map(|flags| PeerId(flags & 0x0F));
        let is_peer = self.session.is_peer(from);
        if data.len() != DATAGRAM_BYTES || named != Some(from) || !is_peer {
            return false;
        }
        self.push_datagram(data)
    }

    /// Takes the next datagram to send, together with the seat of the player whom it is for. Nobody
    /// else can use it: it says what has arrived from that player.
    pub fn take_datagram(&mut self) -> Option<(PeerId, Vec<u8>)> {
        match &mut self.session.transport {
            RollbackTransport::Wasm(q) => q.pop_outgoing(),
            #[cfg(not(target_arch = "wasm32"))]
            RollbackTransport::Udp(_) => None,
        }
    }

    /// Pops the next outbound `48 B` datagram into `out`, returning byte length (`0` if none). It
    /// does not say whom the datagram is for, which only a match between two players can do without.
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
        let desync = self.session.last_desync;
        let desync_frame = desync.map_or(-1, |desync| i64::from(desync.tick));
        let desync = desync.is_some();
        let game = self.session.game();
        format!(
            "{{\"active\":true,\"localSlot\":{},\"playerMask\":{},\"tick\":{},\"confirmedTick\":{},\"rollbackDepth\":{},\"totalRollbacks\":{},\"totalResimFrames\":{},\"clockAdvantage\":{},\"pacingUs\":{},\"audioPlayed\":{},\"audioSuppressed\":{},\"audioCancelled\":{},\"desync\":{},\"desyncFrame\":{},\"stalledTicks\":{},\"stateHash32\":{},\"engine\":\"{:08x}\",\"data\":\"{:08x}\",\"subtickInterp\":{}}}",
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
            desync_frame,
            r.stall.map_or(0, |stall| stall.waited_ticks),
            h32,
            game.engine,
            game.data,
            subtick_interp
        )
    }
}
