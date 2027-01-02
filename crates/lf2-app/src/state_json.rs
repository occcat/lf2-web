//! Deterministic state JSON serializer (`_lf2_web_get_state_json`).
//!
//! Preserves 100% key compatibility with `web/index.html`, `web/online.js`, and QA harnesses
//! (`rust_engine_refactoring_plan.md` §6.2), while fixing the legacy C++ duplicate `"paused"` key
//! so every one of the top-level keys appears exactly once.

use crate::devices::Device;
use crate::scenes::{CharSlotUi, SceneId};
use lf2_core::RANDOM_ROSTER_ID;
use lf2_data::RosterEntry;
use std::fmt::Write as _;

/// Escapes quotes, backslashes, and ASCII control characters (`< 32` -> `' '`),
/// matching `main_web.cpp`'s `json_escape`.
pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 32 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HumanPlayerJson {
    pub slot: i32,
    pub label: String,
    pub team: i32,
    pub ready: bool,
    pub is_random: bool,
    pub char_id: i32,
    pub name: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OpponentJson {
    pub slot: i32,
    pub hp: i32,
    pub max_hp: i32,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FighterJson {
    pub slot: i32,
    pub id: u32,
    pub name: String,
    pub owner: u32,
    pub team: u32,
    pub hp: i32,
    pub mp: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub facing: i32,
    pub frame: u32,
    pub wtype: i32,
    pub follow: i32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SpawnedSampleJson {
    pub slot: u32,
    pub id: u32,
    pub obj_type: u32,
    pub name: String,
    pub hp: i32,
    pub x: i32,
    pub y: i32,
    pub frame: u32,
}

/// One of the two armies in battle mode. In a match these are the numbers above the picture. On the
/// setup page they are what the match will show once everybody has come in.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ArmyJson {
    /// `-1` is a custom army, `0..=6` are Zero to Full.
    pub formation: i32,
    /// `0..=2` for S, M and L.
    pub size: i32,
    /// `100..=300`
    pub defense: i32,
    /// Formation, size and defense as the match writes them.
    pub label: String,
    /// Those who still stand, with the leaders.
    pub men: i32,
    /// Without milk and beer, like `men`.
    pub reserve: i32,
    pub dead: i32,
    pub units: Vec<ArmyUnitJson>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ArmyUnitJson {
    pub id: i32,
    /// With the fallen, whose places stay taken until they are gone. Never more than `cap`.
    pub on_field: i32,
    pub alive: i32,
    pub cap: i32,
    pub reserve: i32,
}

/// Complete snapshot serialized by [`serialize_state_json`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StateJsonSnapshot {
    // Scene, cursor, keys & online (15)
    pub online: bool,
    pub local_slot: i32,
    pub online_frame: u32,
    pub online_result: i32,
    pub scene: i32,
    pub title_cursor: i32,
    pub mode_cursor: i32,
    pub char_phase: i32,
    pub net_lobby_state: i32,
    pub edition_idx: i32,
    /// See [`crate::Lf2App::set_borrowed`].
    pub borrowed: bool,
    pub p1_preset: i32,
    pub p1_up_vk: i32,
    /// Virtual keys the first four players really use: up, down, left, right, attack, jump, defend.
    pub player_keys: [[i32; 7]; 4],
    /// What the same players play with. The keys of a gamepad are 1000 more than its buttons.
    pub player_devices: [Device; 4],

    // Battle & function keys (16)
    pub in_battle: bool,
    pub paused: bool,
    pub fast_forward: bool,
    pub unlimited_mp: bool,
    pub function_locked: bool,
    pub function_unlocked: bool,
    pub stage_mode: bool,
    pub round_ending: bool,
    pub can_rematch: bool,
    pub playback: bool,
    pub hud_visible: bool,
    pub function_uses: [i32; 4],
    pub hitbox_debug: bool,
    pub sprite_smoothing: bool,
    pub ground_blend: bool,
    pub lf2net: bool,

    // Stage, survival, map, audio & stats (19)
    pub stage_id: u32,
    pub stage_phase: i32,
    pub survival_wave: i32,
    /// The match stands still until files arrive, see [`crate::on_demand`].
    pub waiting_for_files: bool,
    /// How many files the start of the match or of the stage still lacks. Online it goes on anyway.
    pub missing_files: usize,
    pub active_bg_id: i32,
    pub active_bg_name: String,
    pub active_bg_width: i32,
    pub loaded_files: usize,
    pub roster_count: usize,
    pub bg_count: usize,
    pub clean_bgm: bool,
    pub master_vol: i32,
    pub active_audio_ch: usize,
    pub loaded_sounds: usize,
    pub kate_bgm: String,
    pub wma_bgm: String,
    pub wma_playing: bool,
    pub active_objects: usize,
    pub camera_x: i32,
    pub battle_elapsed: u32,

    // Entity snapshot arrays (5)
    pub human_players: Vec<HumanPlayerJson>,
    pub opponents: Vec<OpponentJson>,
    pub fighters: Vec<FighterJson>,
    pub spawned_sample: Vec<SpawnedSampleJson>,
    /// Both armies on the setup page and in a match of battle mode, otherwise nothing.
    pub armies: Vec<ArmyJson>,
}

impl Default for StateJsonSnapshot {
    fn default() -> Self {
        Self {
            online: false,
            local_slot: -1,
            online_frame: 0,
            online_result: 0,
            scene: SceneId::Title.as_i32(),
            title_cursor: 0,
            mode_cursor: 0,
            char_phase: 0,
            net_lobby_state: 0,
            edition_idx: 0,
            borrowed: false,
            p1_preset: 0,
            p1_up_vk: b'W' as i32,
            player_keys: [[0; 7]; 4],
            player_devices: [Device::Keyboard; 4],
            in_battle: false,
            paused: false,
            fast_forward: false,
            unlimited_mp: false,
            function_locked: false,
            function_unlocked: true,
            stage_mode: false,
            round_ending: false,
            can_rematch: false,
            playback: false,
            hud_visible: true,
            function_uses: [0; 4],
            hitbox_debug: false,
            sprite_smoothing: false,
            ground_blend: false,
            lf2net: false,
            stage_id: 0,
            stage_phase: 0,
            survival_wave: 0,
            waiting_for_files: false,
            missing_files: 0,
            active_bg_id: -1,
            active_bg_name: String::new(),
            active_bg_width: 0,
            loaded_files: 0,
            roster_count: 0,
            bg_count: 0,
            clean_bgm: false,
            master_vol: 85,
            active_audio_ch: 0,
            loaded_sounds: 0,
            kate_bgm: String::new(),
            wma_bgm: String::new(),
            wma_playing: false,
            active_objects: 0,
            camera_x: 0,
            battle_elapsed: 0,
            human_players: Vec::new(),
            opponents: Vec::new(),
            fighters: Vec::new(),
            spawned_sample: Vec::new(),
            armies: Vec::new(),
        }
    }
}

/// Builds the `humanPlayers` array matching `main_web.cpp`'s scene gating (`2, 3, 4, 6, 7`)
/// and live battle-owner character resolution.
pub fn build_human_players_json(
    scene: SceneId,
    in_battle: bool,
    slots: &[CharSlotUi; 8],
    roster: &[RosterEntry],
    battle_fighters: &[FighterJson],
) -> Vec<HumanPlayerJson> {
    if !scene.tracks_human_slots() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for (p, sl) in slots.iter().enumerate() {
        if !sl.joined || !sl.is_human {
            continue;
        }

        let mut resolved_char_id = -1i32;
        let mut resolved_name = String::from("Random");
        let mut is_random = false;

        if in_battle {
            if let Some(f) = battle_fighters.iter().find(|f| f.owner == p as u32) {
                resolved_char_id = f.id as i32;
                resolved_name = f.name.clone();
            }
        }

        if resolved_char_id < 0 {
            if sl.roster_idx > 0 && sl.roster_idx < roster.len() {
                let entry = &roster[sl.roster_idx];
                if entry.id != RANDOM_ROSTER_ID {
                    resolved_char_id = entry.id as i32;
                    resolved_name = entry.name.clone();
                } else {
                    is_random = true;
                }
            } else {
                is_random = true;
            }
        }

        out.push(HumanPlayerJson {
            slot: p as i32,
            label: format!("P{}", p + 1),
            team: sl.team,
            ready: sl.is_ready,
            is_random,
            char_id: resolved_char_id,
            name: resolved_name,
        });
    }
    out
}

#[inline]
const fn bool_str(v: bool) -> &'static str {
    if v {
        "true"
    } else {
        "false"
    }
}

/// Serializes [`StateJsonSnapshot`] into the exact JSON string expected by the web UI
/// and QA test suites (zero duplicates, zero external serializer dependency in production).
pub fn serialize_state_json(s: &StateJsonSnapshot) -> String {
    let mut out = String::with_capacity(1024);
    out.push('{');
    let _ = write!(
        out,
        "\"online\":{},\"localSlot\":{},\"onlineFrame\":{},\"onlineResult\":{},\"survivalWave\":{},",
        bool_str(s.online),
        s.local_slot,
        s.online_frame,
        s.online_result,
        s.survival_wave
    );
    let _ = write!(
        out,
        "\"waitingForFiles\":{},\"missingFiles\":{},",
        bool_str(s.waiting_for_files),
        s.missing_files
    );
    let _ = write!(
        out,
        "\"scene\":{},\"modeCursor\":{},\"charPhase\":{},\"editionIdx\":{},\"borrowed\":{},\"p1Preset\":{},\"p1UpVk\":{},",
        s.scene, s.mode_cursor, s.char_phase, s.edition_idx, bool_str(s.borrowed), s.p1_preset, s.p1_up_vk
    );
    let _ = write!(
        out,
        "\"playerKeys\":{:?},\"playerDevices\":{:?},",
        s.player_keys,
        s.player_devices.map(Device::name)
    );
    let _ = write!(
        out,
        "\"inBattle\":{},\"paused\":{},\"titleCursor\":{},\"netLobbyState\":{},\"stageId\":{},\"stagePhase\":{},",
        bool_str(s.in_battle),
        bool_str(s.paused),
        s.title_cursor,
        s.net_lobby_state,
        s.stage_id,
        s.stage_phase
    );
    let _ = write!(
        out,
        "\"activeBgId\":{},\"activeBgName\":\"{}\",\"activeBgWidth\":{},\"loadedFiles\":{},\"rosterCount\":{},\"bgCount\":{},",
        s.active_bg_id,
        json_escape(&s.active_bg_name),
        s.active_bg_width,
        s.loaded_files,
        s.roster_count,
        s.bg_count
    );
    let _ = write!(
        out,
        "\"lf2net\":{},\"fastForward\":{},\"unlimitedMp\":{},\"functionLocked\":{},\"functionUnlocked\":{},\"stageMode\":{},\"roundEnding\":{},\"canRematch\":{},\"playback\":{},\"hudVisible\":{},",
        bool_str(s.lf2net),
        bool_str(s.fast_forward),
        bool_str(s.unlimited_mp),
        bool_str(s.function_locked),
        bool_str(s.function_unlocked),
        bool_str(s.stage_mode),
        bool_str(s.round_ending),
        bool_str(s.can_rematch),
        bool_str(s.playback),
        bool_str(s.hud_visible)
    );
    let _ = write!(
        out,
        "\"functionUses\":[{},{},{},{}],\"hitboxDebug\":{},\"cleanBgm\":{},\"spriteSmoothing\":{},\"groundBlend\":{},\"masterVol\":{},\"activeAudioCh\":{},\"loadedSounds\":{},",
        s.function_uses[0],
        s.function_uses[1],
        s.function_uses[2],
        s.function_uses[3],
        bool_str(s.hitbox_debug),
        bool_str(s.clean_bgm),
        bool_str(s.sprite_smoothing),
        bool_str(s.ground_blend),
        s.master_vol,
        s.active_audio_ch,
        s.loaded_sounds
    );
    let _ = write!(
        out,
        "\"kateBgm\":\"{}\",\"wmaBgm\":\"{}\",\"wmaPlaying\":{},\"activeObjects\":{},\"cameraX\":{},\"battleElapsed\":{},",
        json_escape(&s.kate_bgm),
        json_escape(&s.wma_bgm),
        bool_str(s.wma_playing),
        s.active_objects,
        s.camera_x,
        s.battle_elapsed
    );

    out.push_str("\"humanPlayers\":[");
    for (idx, hp) in s.human_players.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"slot\":{},\"label\":\"{}\",\"team\":{},\"ready\":{},\"isRandom\":{},\"charId\":{},\"name\":\"{}\"}}",
            hp.slot,
            json_escape(&hp.label),
            hp.team,
            bool_str(hp.ready),
            bool_str(hp.is_random),
            hp.char_id,
            json_escape(&hp.name)
        );
    }
    out.push_str("],\"opponents\":[");
    for (idx, opp) in s.opponents.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"slot\":{},\"hp\":{},\"maxHp\":{},\"x\":{},\"y\":{}}}",
            opp.slot, opp.hp, opp.max_hp, opp.x, opp.y
        );
    }
    out.push_str("],\"fighters\":[");
    for (idx, f) in s.fighters.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"slot\":{},\"id\":{},\"name\":\"{}\",\"owner\":{},\"team\":{},\"hp\":{},\"mp\":{},\"x\":{},\"y\":{},\"z\":{},\"facing\":{},\"frame\":{},\"wtype\":{},\"follow\":{}}}",
            f.slot,
            f.id,
            json_escape(&f.name),
            f.owner,
            f.team,
            f.hp,
            f.mp,
            f.x,
            f.y,
            f.z,
            f.facing,
            f.frame,
            f.wtype,
            f.follow
        );
    }
    out.push_str("],\"spawnedSample\":[");
    for (idx, sp) in s.spawned_sample.iter().take(25).enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"slot\":{},\"id\":{},\"type\":{},\"name\":\"{}\",\"hp\":{},\"x\":{},\"y\":{},\"frame\":{}}}",
            sp.slot,
            sp.id,
            sp.obj_type,
            json_escape(&sp.name),
            sp.hp,
            sp.x,
            sp.y,
            sp.frame
        );
    }
    out.push_str("],\"armies\":[");
    for (idx, army) in s.armies.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"formation\":{},\"size\":{},\"defense\":{},\"label\":\"{}\",\"men\":{},\"reserve\":{},\"dead\":{},\"units\":[",
            army.formation,
            army.size,
            army.defense,
            json_escape(&army.label),
            army.men,
            army.reserve,
            army.dead
        );
        for (idx, unit) in army.units.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"id\":{},\"onField\":{},\"alive\":{},\"cap\":{},\"reserve\":{}}}",
                unit.id, unit.on_field, unit.alive, unit.cap, unit.reserve
            );
        }
        out.push_str("]}");
    }
    out.push_str("]}");
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    /// Strict zero-dependency RFC 8259 JSON value used in unit tests; rejects duplicate object keys.
    #[derive(Debug, PartialEq)]
    pub(crate) enum TestJson {
        Bool(bool),
        Int(i64),
        Str(String),
        Arr(Vec<TestJson>),
        Obj(BTreeMap<String, TestJson>),
    }

    pub(crate) fn parse_strict_json(src: &str) -> Result<TestJson, String> {
        let mut p = JsonParser {
            bytes: src.as_bytes(),
            pos: 0,
        };
        let v = p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            return Err(format!("trailing bytes at {}", p.pos));
        }
        Ok(v)
    }

    struct JsonParser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> JsonParser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }

        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.pos).copied()
        }

        fn parse_value(&mut self) -> Result<TestJson, String> {
            self.skip_ws();
            match self.peek() {
                Some(b'{') => self.parse_object(),
                Some(b'[') => self.parse_array(),
                Some(b'"') => self.parse_string().map(TestJson::Str),
                Some(b't') => self.expect_lit(b"true", TestJson::Bool(true)),
                Some(b'f') => self.expect_lit(b"false", TestJson::Bool(false)),
                Some(b'-' | b'0'..=b'9') => self.parse_int(),
                other => Err(format!("unexpected byte {other:?} at {}", self.pos)),
            }
        }

        fn expect_lit(&mut self, lit: &[u8], val: TestJson) -> Result<TestJson, String> {
            if self.bytes[self.pos..].starts_with(lit) {
                self.pos += lit.len();
                Ok(val)
            } else {
                Err(format!("expected literal at {}", self.pos))
            }
        }

        fn parse_string(&mut self) -> Result<String, String> {
            if self.peek() != Some(b'"') {
                return Err(format!("expected '\"' at {}", self.pos));
            }
            self.pos += 1;
            let mut out = String::new();
            while let Some(b) = self.peek() {
                self.pos += 1;
                match b {
                    b'"' => return Ok(out),
                    b'\\' => {
                        let esc = self.peek().ok_or("eof in escape")?;
                        self.pos += 1;
                        match esc {
                            b'"' => out.push('"'),
                            b'\\' => out.push('\\'),
                            other => return Err(format!("unexpected escape \\{}", other as char)),
                        }
                    }
                    c if c < 32 => return Err(format!("unescaped control byte {c}")),
                    c => out.push(c as char),
                }
            }
            Err("unterminated string".into())
        }

        fn parse_int(&mut self) -> Result<TestJson, String> {
            let start = self.pos;
            if self.peek() == Some(b'-') {
                self.pos += 1;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| e.to_string())?;
            s.parse::<i64>()
                .map(TestJson::Int)
                .map_err(|e| format!("bad int '{s}': {e}"))
        }

        fn parse_array(&mut self) -> Result<TestJson, String> {
            self.pos += 1; // '['
            let mut items = Vec::new();
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(TestJson::Arr(items));
            }
            loop {
                items.push(self.parse_value()?);
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(TestJson::Arr(items));
                    }
                    other => return Err(format!("expected ',' or ']' got {other:?}")),
                }
            }
        }

        fn parse_object(&mut self) -> Result<TestJson, String> {
            self.pos += 1; // '{'
            let mut map = BTreeMap::new();
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(TestJson::Obj(map));
            }
            loop {
                self.skip_ws();
                let key = self.parse_string()?;
                self.skip_ws();
                if self.peek() != Some(b':') {
                    return Err(format!("expected ':' after key '{key}'"));
                }
                self.pos += 1;
                let val = self.parse_value()?;
                if map.insert(key.clone(), val).is_some() {
                    return Err(format!("duplicate JSON key '{key}'"));
                }
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(TestJson::Obj(map));
                    }
                    other => return Err(format!("expected ',' or '}}' got {other:?}")),
                }
            }
        }
    }

    const EXPECTED_KEYS: [&str; 57] = [
        // Scene, cursor, keys & online (15)
        "scene",
        "titleCursor",
        "modeCursor",
        "charPhase",
        "netLobbyState",
        "editionIdx",
        "borrowed",
        "p1Preset",
        "p1UpVk",
        "playerKeys",
        "playerDevices",
        "online",
        "localSlot",
        "onlineFrame",
        "onlineResult",
        // Files that arrive on demand (2)
        "waitingForFiles",
        "missingFiles",
        // Battle & function keys (16)
        "inBattle",
        "paused",
        "fastForward",
        "unlimitedMp",
        "functionLocked",
        "functionUnlocked",
        "stageMode",
        "roundEnding",
        "canRematch",
        "playback",
        "hudVisible",
        "functionUses",
        "hitboxDebug",
        "spriteSmoothing",
        "groundBlend",
        "lf2net",
        // Stage, survival, map, audio & stats (19)
        "stageId",
        "stagePhase",
        "survivalWave",
        "activeBgId",
        "activeBgName",
        "activeBgWidth",
        "loadedFiles",
        "rosterCount",
        "bgCount",
        "cleanBgm",
        "masterVol",
        "activeAudioCh",
        "loadedSounds",
        "kateBgm",
        "wmaBgm",
        "wmaPlaying",
        "activeObjects",
        "cameraX",
        "battleElapsed",
        // Entity snapshot arrays (5)
        "humanPlayers",
        "opponents",
        "fighters",
        "spawnedSample",
        "armies",
    ];

    #[test]
    fn serializes_exact_unique_keys_with_no_duplicate_paused() {
        let mut snap = StateJsonSnapshot {
            online: true,
            local_slot: 0,
            online_frame: 42,
            online_result: 1,
            survival_wave: 3,
            waiting_for_files: true,
            missing_files: 12,
            scene: SceneId::Battle.as_i32(),
            in_battle: true,
            paused: true,
            active_bg_name: "HK \"Coliseum\"\\\nLine".into(),
            function_uses: [1, 2, 3, 4],
            ..StateJsonSnapshot::default()
        };
        snap.human_players.push(HumanPlayerJson {
            slot: 0,
            label: "P1".into(),
            team: 1,
            ready: true,
            is_random: false,
            char_id: 11,
            name: "Davis".into(),
        });
        snap.opponents.push(OpponentJson {
            slot: 1,
            hp: 450,
            max_hp: 500,
            x: 520,
            y: 0,
        });
        snap.fighters.push(FighterJson {
            slot: 0,
            id: 11,
            name: "Davis".into(),
            owner: 0,
            team: 1,
            hp: 500,
            mp: 500,
            x: 250,
            y: 0,
            z: 300,
            facing: 0,
            frame: 0,
            wtype: 0,
            follow: 0,
        });
        snap.spawned_sample.push(SpawnedSampleJson {
            slot: 50,
            id: 207,
            obj_type: 3,
            name: "davis_ball".into(),
            hp: 500,
            x: 310,
            y: -20,
            frame: 10,
        });

        let raw = serialize_state_json(&snap);

        // Strict parser rejects any duplicate key (including legacy duplicate "paused")
        assert_eq!(raw.matches("\"paused\":").count(), 1);
        let parsed = parse_strict_json(&raw).expect("valid strict unique-key JSON");
        let TestJson::Obj(obj) = parsed else {
            panic!("expected top-level JSON object");
        };
        let actual_keys: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
        let expected_keys: BTreeSet<&str> = EXPECTED_KEYS.into_iter().collect();

        assert_eq!(actual_keys.len(), 57);
        assert_eq!(actual_keys, expected_keys);

        assert_eq!(
            obj["activeBgName"],
            TestJson::Str("HK \"Coliseum\"\\ Line".into())
        );
        assert_eq!(
            obj["functionUses"],
            TestJson::Arr(vec![
                TestJson::Int(1),
                TestJson::Int(2),
                TestJson::Int(3),
                TestJson::Int(4)
            ])
        );
        let TestJson::Arr(fighters) = &obj["fighters"] else {
            panic!("fighters array");
        };
        let TestJson::Obj(f0) = &fighters[0] else {
            panic!("fighter 0 object");
        };
        assert_eq!(f0["owner"], TestJson::Int(0));
        assert_eq!(f0["id"], TestJson::Int(11));

        let TestJson::Arr(hps) = &obj["humanPlayers"] else {
            panic!("humanPlayers array");
        };
        let TestJson::Obj(hp0) = &hps[0] else {
            panic!("hp 0");
        };
        assert_eq!(hp0["label"], TestJson::Str("P1".into()));

        let TestJson::Arr(opps) = &obj["opponents"] else {
            panic!("opponents array");
        };
        let TestJson::Obj(opp0) = &opps[0] else {
            panic!("opp 0");
        };
        assert_eq!(opp0["maxHp"], TestJson::Int(500));

        let TestJson::Arr(spawns) = &obj["spawnedSample"] else {
            panic!("spawnedSample array");
        };
        let TestJson::Obj(sp0) = &spawns[0] else {
            panic!("sp 0");
        };
        assert_eq!(sp0["type"], TestJson::Int(3));
    }

    #[test]
    fn json_escape_sanitizes_quotes_backslashes_and_controls() {
        assert_eq!(json_escape("a\"b\\c\r\n\t"), "a\\\"b\\\\c   ");
    }
}
