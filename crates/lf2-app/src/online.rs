//! Deterministic Online Room Driver & 32-bit FNV-1a Simulation Checksum.
//!
//! 1:1 port of `tools/online/engine.inc` and `tools/online/bridge.inc`:
//! no wall clock, local key state, audio device, renderer hit sparks, or `local_slot`
//! ever enters an online simulation tick or `online_hash`.

use crate::playout::Playout;
use crate::scenes::CharSlotUi;
use crate::state_json::json_escape;
use lf2_core::{Edition, GameMode, MAX_OBJECTS};
use lf2_data::AssetDb;
use lf2_gameplay::WorldState;
use lf2_net::GameIdentity;
use std::fmt::Write as _;

/// Stands for how this crate sets a room match up, steps it and sums it up. Raise it when
/// `online_begin`, `online_step` or [`compute_online_hash`] change in a way that two clients have
/// to agree on. The rules of the battle itself are covered by `ENGINE_FINGERPRINT`.
pub const ROOM_RULES: u8 = 4;

/// Stands for how this crate runs a room match with rollback, beyond what [`ROOM_RULES`] covers.
/// Raise it when `rollback_begin_room` or `MatchSim` change in a way that two clients have to agree
/// on. The relay lets a room use rollback if everybody names the same number, and `0` means that a
/// client cannot take part, see `Lf2App::rollback_rules`.
pub const ROLLBACK_RULES: u8 = 1;

/// How long the score board of a versus match waits for the host of a room, about ten seconds.
/// After that the match is over, so that a host who is away does not keep the others there.
pub const ROOM_BOARD_WAIT: u32 = 300;

/// What everybody in a room has to have in common, in the form the relay asks for: 64 hex digits.
///
/// The relay only compares it. Every client works it out with this function, in a browser as well
/// as on a desktop, so that both can meet in one room. From the left: [`ROOM_RULES`] and the
/// edition with two digits each, then the engine and the gameplay data with eight digits each.
pub fn room_build(identity: GameIdentity) -> String {
    let GameIdentity {
        edition,
        engine,
        data,
    } = identity;
    format!(
        "{ROOM_RULES:02x}{edition:02x}{engine:08x}{data:08x}{:0<44}",
        ""
    )
}

/// A match as the relay describes it to everybody in a room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomSetup {
    /// 0 for a versus match, 1 for a stage, 2 for survival.
    pub mode: i32,
    /// The arena of a versus match, otherwise the stage.
    pub map: i32,
    pub difficulty: i32,
    pub seed: u32,
    /// The seat of this machine.
    pub local: i32,
    /// For every seat, from the right: the id of the fighter in the edition it comes from (16 bits),
    /// the team (8), whether a computer plays (1), and that edition (3), which is 0 for the one
    /// being played and `n` for guest number `n`. 0 as a whole stands for an empty seat.
    pub slots: [u32; 8],
    /// The health that the fighters of a versus match start with.
    pub start_hp: i32,
}

/// What the player had chosen before a match with others, to go back to afterwards.
#[derive(Clone, Copy, Debug)]
pub struct SavedSetup {
    pub slots: [CharSlotUi; 8],
    pub mode: GameMode,
    pub bg_id: i32,
    pub stage_choice: i32,
    pub difficulty: i32,
    pub start_hp: i32,
    pub unlock: bool,
    pub helpers: bool,
    pub debug: bool,
}

impl Default for SavedSetup {
    fn default() -> Self {
        Self {
            slots: [CharSlotUi::default(); 8],
            mode: GameMode::Vs,
            bg_id: 99,
            stage_choice: 0,
            difficulty: 1,
            start_hp: 500,
            unlock: false,
            helpers: false,
            debug: false,
        }
    }
}

/// What the tick that `world` has just run means for a room: `0` while the match goes on. A versus
/// match ends with the team that won or -1, a stage with 1 or -1.
///
/// `board_ticks` counts how long the score board has been waiting. It is part of the match: whoever
/// goes back to an earlier tick has to go back with it.
pub fn room_result(world: &WorldState, board_ticks: &mut u32) -> i32 {
    if world.mode == GameMode::Stage {
        // A chapter that was cleared leads to the next one. Only the ending ends the match.
        if world.curtain_active {
            return 1;
        } else if !world.stage_runtime.cleared && world.round_counter >= 80 {
            return -1;
        }
    } else if world.mode == GameMode::Vs {
        // The score board waits for the host, who can let the match go on. It is over when
        // the host leaves it, or says nothing for too long.
        let waiting = (144..350).contains(&world.round_counter);
        *board_ticks = if waiting { *board_ticks + 1 } else { 0 };
        if world.round_counter >= 350 || *board_ticks >= ROOM_BOARD_WAIT {
            return if world.winning_team > 0 {
                world.winning_team
            } else {
                -1
            };
        }
    }
    0
}

/// Online room match state and saved local pre-match session backup.
#[derive(Clone, Debug)]
pub struct OnlineRoomState {
    pub active: bool,
    pub local: i32,
    pub seed: u32,
    pub frame: u32,
    pub result: i32,
    /// Ticks that the score board of a versus match has waited for the host of the room.
    pub board_ticks: u32,
    pub catching_up: bool,
    pub held: u8,
    pub pressed: u8,
    pub inputs: [u8; 4],
    /// The frames of the relay that wait for their time.
    pub playout: Playout,
    /// Time since the volume display on this computer last counted down.
    pub osd_ms: f64,
    /// The health that the fighters of the next versus match of the room start with. The room
    /// names it before every match, see `Lf2App::set_online_start_hp`.
    pub next_start_hp: i32,

    /// Restored on `online_end()`.
    pub saved: SavedSetup,
}

impl Default for OnlineRoomState {
    fn default() -> Self {
        Self {
            active: false,
            local: 0,
            seed: 0,
            frame: 0,
            result: 0,
            board_ticks: 0,
            catching_up: false,
            held: 0,
            pressed: 0,
            inputs: [0; 4],
            playout: Playout::default(),
            osd_ms: 0.0,
            next_start_hp: 500,
            saved: SavedSetup::default(),
        }
    }
}

impl OnlineRoomState {
    pub fn clear_input(&mut self) {
        self.held = 0;
        self.pressed = 0;
    }

    /// Consumes latched rising-edge bits (`pressed`) combined with currently held bits (`held`).
    pub fn consume_input(&mut self) -> i32 {
        let mask = self.held | self.pressed;
        self.pressed = 0;
        i32::from(mask)
    }

    /// Whether the player can do anything in the match now.
    pub(crate) fn takes_input(&self) -> bool {
        !self.catching_up && self.result == 0
    }

    /// Records a local P1 action key transition into the 7-bit online action mask (`0x80..0x02`).
    ///
    /// Bit mapping matches `InputState::from_packed_byte` and `tools/online/engine.inc`:
    /// `action 1..=7` -> `0x100 >> action` (`Up=0x80, Down=0x40, Left=0x20, Right=0x10, A=0x08, J=0x04, D=0x02`).
    pub fn on_local_key(&mut self, vk: u8, down: bool, p1_keys: &[i32]) {
        if !self.takes_input() {
            return;
        }
        for action in 1..=7usize {
            if action >= p1_keys.len() || i32::from(vk) != p1_keys[action] {
                continue;
            }
            let bit = (0x100u32 >> action) as u8;
            if down {
                self.held |= bit;
                self.pressed |= bit;
            } else {
                self.held &= !bit;
            }
        }
    }
}

/// Serializes the online lobby catalog (`lf2_web_online_options`):
/// `{"fighters":[...],"maps":[{"id":..,"name":".."},...,{"id":99,"name":"Arena 99"}],"stages":[...]}`.
///
/// With guests there is also `"guests":["ntsd",...]`. A fighter is the number that this engine uses,
/// which is `n * GUEST_ID_SPAN` more than the one in the edition of guest number `n`, from 1 on.
pub fn build_online_options_json(db: &AssetDb) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("{\"fighters\":[");
    for (idx, entry) in db.roster.iter().skip(1).enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(out, "{}", entry.id);
    }
    out.push_str("],\"maps\":[");
    for bg in &db.backgrounds {
        let _ = write!(
            out,
            "{{\"id\":{},\"name\":\"{}\"}},",
            bg.id,
            json_escape(&bg.name)
        );
    }
    out.push_str("{\"id\":99,\"name\":\"Arena 99\"}],\"stages\":[");
    let mut first = true;
    for id in 0..50u32 {
        if db.stages.get(id).is_some_and(|st| !st.phases.is_empty()) {
            if !first {
                out.push(',');
            }
            first = false;
            let _ = write!(out, "{id}");
        }
    }
    out.push(']');
    if !db.guests.is_empty() {
        let guests = db.guests.iter().map(|guest| guest.edition.as_str());
        let guests: Vec<&str> = guests.collect();
        let _ = write!(out, ",\"guests\":[\"{}\"]", guests.join("\",\""));
    }
    out.push('}');
    out
}

/// Deterministic 32-bit FNV-1a simulation hash (`tools/online/engine.inc::online_hash`).
///
/// Never includes process pointers, `local_slot`, local key latches, `p1_preset`,
/// renderer-owned hit sparks, or audio device state.
pub fn compute_online_hash(
    edition: Edition,
    db: &AssetDb,
    online: &OnlineRoomState,
    world: &WorldState,
    ui_slots: &[CharSlotUi; 8],
    active_bg_id: i32,
) -> u32 {
    if !online.active {
        return 0;
    }

    let mut h: u32 = 2_166_136_261;
    #[inline]
    fn add(h: &mut u32, val: u32) {
        *h = (*h ^ val).wrapping_mul(16_777_619);
    }
    #[inline]
    fn add_f64(h: &mut u32, val: f64) {
        let bits = val.to_bits();
        add(h, bits as u32);
        add(h, (bits >> 32) as u32);
    }

    add(&mut h, edition.as_index() as u32);
    add(&mut h, db.data_crc as u32);
    add(&mut h, online.seed);
    add(&mut h, online.frame);
    add(&mut h, online.result as u32);
    add(&mut h, world.mode as u32);
    add(&mut h, world.difficulty as u32);
    add(&mut h, active_bg_id as u32);
    add(&mut h, world.stage_camera_bound as u32);
    add(&mut h, world.stage_player_x_bound as u32);
    add(&mut h, u32::from(world.stage_exit_open));
    add(&mut h, world.stage_banner_counter as u32);
    add(&mut h, world.stage_shutter as u32);
    add(&mut h, world.stage_fade as u32);
    add(&mut h, world.battle_elapsed);
    add(&mut h, world.input_phase as u32);
    add(&mut h, world.counter_12 as u32);
    add(&mut h, world.counter_3 as u32);
    add(&mut h, world.round_counter as u32);
    add(&mut h, world.winning_team as u32);
    add(&mut h, world.camera_x as u32);
    add(&mut h, world.camera_vx as u32);
    add(&mut h, world.rng.index_i());
    add(&mut h, world.rng.index_j());

    for slot in ui_slots {
        add(&mut h, u32::from(slot.joined));
        add(&mut h, u32::from(slot.is_human));
        add(&mut h, slot.team as u32);
        add(&mut h, slot.roster_idx as u32);
    }

    if world.mode == GameMode::Stage {
        let sr = &world.stage_runtime;
        add(&mut h, sr.current_stage_id);
        add(&mut h, sr.current_phase);
        add(&mut h, sr.phase_ticks);
        add(&mut h, u32::from(sr.cleared));
        add(&mut h, u32::from(sr.phase_spawned));
        add(&mut h, u32::from(sr.phase_clear));
        add(&mut h, sr.hero_bag_cursor as u32);
        for &hb in &sr.hero_bag {
            add(&mut h, hb);
        }
        add(&mut h, sr.active_queue.len() as u32);
        for q in &sr.active_queue {
            add(&mut h, q.unit_state.id as u32);
            add(&mut h, q.unit_state.spawned_count as u32);
            for slot in q.slots() {
                add(&mut h, slot as u32);
            }
        }
        add(&mut h, world.survival_runtime.current_wave);
    }

    for i in 0..MAX_OBJECTS {
        if !world.pool.exists[i] {
            continue;
        }
        let o = &world.pool.slots[i];
        let file_id = db.file(o.file_idx).map(|f| f.id).unwrap_or(u32::MAX);
        add(&mut h, i as u32);
        add(&mut h, file_id);
        add(&mut h, o.x as u32);
        add(&mut h, o.y as u32);
        add(&mut h, o.z as u32);
        add_f64(&mut h, o.x_position);
        add_f64(&mut h, o.y_position);
        add_f64(&mut h, o.z_position);
        add_f64(&mut h, o.x_velocity);
        add_f64(&mut h, o.y_velocity);
        add_f64(&mut h, o.z_velocity);
        add_f64(&mut h, o.pic_x_gain);
        add_f64(&mut h, o.y_accl);
        add_f64(&mut h, o.z_accl);
        add(&mut h, u32::from(o.facing));
        add(&mut h, o.frame_id1);
        add(&mut h, o.frame_id2);
        add(&mut h, o.frame_id3);
        add(&mut h, o.frame_id4);
        add(&mut h, o.wait_counter as u32);
        add(&mut h, o.hp as u32);
        add(&mut h, o.dark_hp as u32);
        add(&mut h, o.max_hp as u32);
        add(&mut h, o.mp as u32);
        add(&mut h, o.bdefend as u32);
        add(&mut h, o.fall as u32);
        add(&mut h, o.shaking as u32);
        add(&mut h, o.dash_counter as u32);
        add(&mut h, o.blink_time as u32);
        add(&mut h, o.team);
        add(&mut h, o.owner as u32);
        add(&mut h, o.weapon_type as u32);
        add(&mut h, o.weapon_id as u32);
        add(&mut h, o.holder_id as u32);
        add(&mut h, o.weapon_hp as u32);
        add(&mut h, o.uid as u32);
        add(&mut h, o.transformed_to_id as u32);
        add(&mut h, o.pic_no_gain as u32);
        add(&mut h, o.reserve as u32);
        add(&mut h, o.curing_hp as u32);
        add(&mut h, o.heal_timer as u32);
        add(&mut h, o.arest as u32);
        add(&mut h, u32::from(o.has_arest));
        add(&mut h, o.can_hit_flag as u32);
        add(&mut h, o.follow_order as u32);
        add(&mut h, o.fusion_state as u32);
        add(
            &mut h,
            o.fusion_partner.map(|s| s.0 as u32).unwrap_or(u32::MAX),
        );
        add(&mut h, o.firen_counter);
        add(&mut h, o.ai_target_x as u32);
        add(&mut h, o.ai_target_z as u32);
        let input_bits = (u32::from(o.click_up))
            | (u32::from(o.click_down) << 1)
            | (u32::from(o.click_left) << 2)
            | (u32::from(o.click_right) << 3)
            | (u32::from(o.click_attack) << 4)
            | (u32::from(o.click_jump) << 5)
            | (u32::from(o.click_defend) << 6)
            | (u32::from(o.holding_up) << 8)
            | (u32::from(o.holding_down) << 9)
            | (u32::from(o.holding_left) << 10)
            | (u32::from(o.holding_right) << 11)
            | (u32::from(o.holding_attack) << 12)
            | (u32::from(o.holding_jump) << 13)
            | (u32::from(o.holding_defend) << 14);
        add(&mut h, input_bits);
        let combo_bits = u32::from(o.click_dra)
            | (u32::from(o.click_dla) << 3)
            | (u32::from(o.click_dua) << 6)
            | (u32::from(o.click_dda) << 9)
            | (u32::from(o.click_drj) << 12)
            | (u32::from(o.click_dlj) << 15)
            | (u32::from(o.click_duj) << 18)
            | (u32::from(o.click_ddj) << 21)
            | (u32::from(o.click_dja) << 24);
        add(&mut h, combo_bits);
    }

    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_build_of_a_room_is_what_the_relay_accepts_and_tells_the_parts_apart() {
        let identity = GameIdentity {
            edition: 4,
            engine: 0xAA63_E35D,
            data: 0x0000_BEEF,
        };
        let build = room_build(identity);
        assert_eq!(build.len(), 64);
        assert!(build.starts_with("0404aa63e35d0000beef"));
        assert!(build
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
        for other in [
            GameIdentity {
                edition: 3,
                ..identity
            },
            GameIdentity {
                engine: 1,
                ..identity
            },
            GameIdentity {
                data: 1,
                ..identity
            },
        ] {
            assert_ne!(room_build(other), build);
        }
    }
}
