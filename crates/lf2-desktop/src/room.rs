//! A seat in an online room of the relay, next to the players of the web page.
//!
//! This is the desktop side of `web/online.js` and speaks the same messages, over the relay's TCP
//! port. There are two ways to play the same match on every computer, and the relay says at its
//! start which one it is:
//!
//! - In lockstep the relay orders the inputs of all players into frames. Every client steps the
//!   match with them through the `online_*` functions of [`Lf2App`], and compares its state with
//!   the others every 60 frames and at the end.
//! - With rollback every client runs ahead on its own clock and corrects itself when the inputs of
//!   the others arrive. The relay passes the datagrams of the `rollback_*` functions on.
//!
//! A match outlives a broken line for as long as the relay keeps the seat. In lockstep the relay
//! hands out the frames that were missed. With rollback the engine keeps the match and sends again
//! what the others have not got, so there is only the last thing to repeat that the relay was told.

use std::collections::VecDeque;

use lf2_app::asset_query::BattleQuery;
use lf2_app::{
    Lf2App, RoomItem, RoomPhase, RoomRow, RoomSeat, RoomSeatState, RoomSetup, RoomView, SceneId,
    SeatWay, START_HP_CHOICES,
};
use lf2_core::constants::Edition;
use lf2_core::{GameMode, ObjectKey};
use lf2_stream::ShareSet;
use serde_json::{json, Value};

use crate::borrow::Progress;
use crate::direct::{Direct, RTC};
use crate::library::usual_guest;
use crate::room_link::{LinkEvent, RoomLine, TcpLine};

const PROTOCOL: u32 = 1;
/// How this client comes back to a match with rollback after the line was gone: it still has the
/// match and names it. The relay ends the match at once if it loses a player who says no such thing.
const HOLD: u32 = 1;
/// The version of the messages about files for the others.
const FILES: u32 = 1;
/// How many digits of a build stand for the program and the edition. The others are for the data.
const PROGRAM_DIGITS: usize = 12;
/// Often enough to see how even the line is. The relay drops one that was silent for 15 seconds.
const PING_EVERY_MS: f64 = 500.0;
/// How many round trips say how good the line is, about 20 seconds.
const WATCHED_TRIPS: usize = 40;
/// The longest round trip that a player can report.
const LONGEST_TRIP_MS: u32 = 9999;
/// From this one on, the relay does not wait for the comparison of the states, so that frames can
/// be played later than they arrive. It also finds an input delay by itself.
const PACED_REV: u64 = 2;
/// From this one on, the relay can run a match with rollback.
const ROLLBACK_REV: u64 = 3;
/// From this one on, a room can bring the fighters of other editions together.
const GUESTS_REV: u64 = 4;
/// So many datagrams go into one message, as on the web page. The relay takes 16, in up to 4096
/// bytes, and 14 of them fit into the 1232 bytes that a relayed UDP packet may have.
const MOST_DATAGRAMS: usize = 12;
/// Without any message for this long, the line counts as lost.
const SILENCE_MS: f64 = 9000.0;
/// Without any message for this long, datagrams are not sent either. They would pile up and arrive
/// all at once, which is more than the relay takes, and the next one contains what they said.
const QUIET_MS: f64 = 2000.0;
/// How long the relay keeps the seat of a player who lost the connection.
const RESUME_FOR_MS: f64 = 45_000.0;
const RETRY_AFTER_MS: f64 = 1200.0;
const LEAVE_WITHIN_MS: f64 = 3500.0;
/// The others do not wait longer for this computer to load a battle.
const LOAD_WITHIN_MS: f64 = 30_000.0;
const REPLAY_AFTER_MS: f64 = 10.0;
/// A second Escape within this time leaves a running match.
const ESCAPE_TWICE_MS: f64 = 3000.0;
const MODES: [&str; 3] = ["Versus", "Stage", "Survival"];
/// As the web page orders them, from easy to crazy.
const DIFFICULTIES: [(i64, &str); 4] =
    [(2, "Easy"), (1, "Normal"), (0, "Difficult"), (-1, "Crazy")];
const TEAMS: [&str; 5] = ["", "Red", "Blue", "Green", "Yellow"];
/// The bit of Attack in the buttons that a client sends for a frame.
const ATTACK_KEY: u8 = 0x08;
/// What the fighters of a versus match start with unless the host of the room says otherwise.
const DEFAULT_HP: i64 = START_HP_CHOICES[0] as i64;
const WHITE: [u8; 3] = [255, 255, 255];
const YELLOW: [u8; 3] = [255, 255, 0];

/// Opens a line to the relay at an address.
pub type Connect = Box<dyn FnMut(&str) -> Box<dyn RoomLine>>;

/// Why a [`RoomClient`] has nothing more to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomEnd {
    /// The player left, and the relay knows.
    Left,
    /// There is no seat (any more), with the reason for the player.
    Failed(String),
}

/// How the last match of the room ended on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchEnd {
    /// The last frame that ran here.
    pub frame: u32,
    /// The state that this computer last sent to the relay for comparison.
    pub hash: u32,
    /// The winning team, `-1` for none, or what a stage match ended with. Without a result the
    /// match was stopped, and `reason` says why.
    pub result: Option<i64>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Bot {
    fighter: ObjectKey,
    team: i64,
}

/// The fighter of a seat. `edition` is the one of the room, and the relay only names the home of
/// those who come from another one.
fn read_fighter(seat: &Value, edition: Edition) -> Option<ObjectKey> {
    let home = match seat.get("home") {
        Some(home) => Edition::from_key(home.as_str()?)?,
        None => edition,
    };
    let id = u32::try_from(seat.get("fighter")?.as_u64()?).ok()?;
    Some(ObjectKey { edition: home, id })
}

fn write_fighter(fighter: ObjectKey, team: i64, edition: Edition) -> Value {
    let mut seat = json!({"fighter": fighter.id, "team": team});
    if fighter.edition != edition {
        seat["home"] = fighter.edition.as_str().into();
    }
    seat
}

/// The editions whose fighters play along in a room. The relay leaves them out if there are none.
/// `None` stands for one that this version does not know.
fn read_guests(m: &Value) -> Option<Vec<Edition>> {
    let guests = m.get("guests").and_then(Value::as_array);
    let guests = guests.into_iter().flatten();
    guests.map(|key| Edition::from_key(key.as_str()?)).collect()
}

/// The rules of a room. The relay takes and gives them as a whole.
#[derive(Clone, Debug, PartialEq)]
struct Rules {
    mode: i64,
    map: i64,
    difficulty: i64,
    delay: i64,
    /// The relay sets `delay` when a match begins, by the round trips that the players report.
    auto: bool,
    /// The health that the fighters of a versus match start with. A relay older than the choice
    /// names none, which means the original's 500.
    hp: i64,
    /// Whether a versus match uses rollback, if everybody in the room can. A relay that knows
    /// nothing of it does not say so.
    rollback: bool,
    bots: Vec<Bot>,
}

impl Rules {
    fn read(value: &Value, edition: Edition) -> Option<Self> {
        let bots = value.get("bots")?.as_array()?.iter().map(|bot| {
            Some(Bot {
                fighter: read_fighter(bot, edition)?,
                team: bot.get("team")?.as_i64()?,
            })
        });
        Some(Self {
            mode: value.get("mode")?.as_i64()?,
            map: value.get("map")?.as_i64()?,
            difficulty: value.get("difficulty")?.as_i64()?,
            delay: value.get("delay")?.as_i64()?,
            auto: value.get("auto").and_then(Value::as_bool) == Some(true),
            hp: match value.get("hp") {
                Some(hp) => hp.as_i64()?,
                None => DEFAULT_HP,
            },
            rollback: value.get("rollback").and_then(Value::as_bool) == Some(true),
            bots: bots.collect::<Option<_>>()?,
        })
    }

    fn write(&self, edition: Edition) -> Value {
        let bot = |bot: &Bot| write_fighter(bot.fighter, bot.team, edition);
        let mut rules = json!({
            "mode": self.mode, "map": self.map, "difficulty": self.difficulty, "delay": self.delay,
            "auto": self.auto, "hp": self.hp,
            "bots": self.bots.iter().map(bot).collect::<Vec<_>>(),
        });
        if self.rollback {
            // The relay does not name it either when it is off.
            rules["rollback"] = true.into();
        }
        rules
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Seat {
    name: String,
    team: i64,
    fighter: ObjectKey,
    ready: bool,
    connected: bool,
    /// The version of the rules by which this player's game does rollback, 0 for none.
    rollback: u64,
    /// What the relay calls this player when it is about files.
    id: Option<u64>,
    /// What the others can have from this player.
    share: Vec<ShareSet>,
    /// How this player can be reached without the relay, 0 for not at all.
    rtc: u64,
    /// This player's game has not loaded what the room plays.
    stale: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Phase {
    Lobby,
    /// A match was set up, and the relay waits for everybody to check in.
    Sync,
    Playing,
    /// A match stands still until a player is back.
    Waiting,
}

#[derive(Clone, Debug, PartialEq)]
struct Room {
    code: String,
    phase: Phase,
    rules: Rules,
    guests: Vec<Edition>,
    /// What the others have to have loaded, if the relay tells.
    build: Option<String>,
    seats: Vec<Seat>,
    /// The seat of this computer.
    slot: usize,
}

impl Room {
    fn read(m: &Value, edition: Edition) -> Option<Self> {
        let seats = m.get("players")?.as_array()?.iter().map(|seat| {
            Some(Seat {
                name: seat.get("name")?.as_str()?.to_string(),
                team: seat.get("team")?.as_i64()?,
                fighter: read_fighter(seat, edition)?,
                ready: seat.get("ready")?.as_bool()?,
                connected: seat.get("connected")?.as_bool()?,
                rollback: seat.get("rb").and_then(Value::as_u64).unwrap_or(0),
                id: seat.get("id").and_then(Value::as_u64),
                share: read_share(seat),
                rtc: seat.get("rtc").and_then(Value::as_u64).unwrap_or(0),
                stale: seat.get("stale") == Some(&Value::Bool(true)),
            })
        });
        let room = Self {
            build: read_build(m),
            code: m.get("code")?.as_str()?.to_string(),
            phase: match m.get("phase")?.as_str()? {
                "lobby" => Phase::Lobby,
                "sync" => Phase::Sync,
                "playing" => Phase::Playing,
                "waiting" => Phase::Waiting,
                _ => return None,
            },
            rules: Rules::read(m.get("config")?, edition)?,
            guests: read_guests(m)?,
            seats: seats.collect::<Option<_>>()?,
            slot: m.get("slot")?.as_u64()? as usize,
        };
        (room.slot < room.seats.len()).then_some(room)
    }

    /// Whether the next match uses rollback, or else why not if somebody may wonder. The relay
    /// decides when the match begins, by the same rules. `rev` is what it said of itself. A player
    /// is called by the number at the seat, and the text fits next to the rule, 27 letters.
    fn way_of_syncing(&self, rev: u64) -> Result<(), String> {
        let mine = self.seats[self.slot].rollback;
        let without = self.seats.iter().enumerate();
        let without = without.filter(|(_, seat)| seat.rollback == 0);
        let without: Vec<_> = without.map(|(i, _)| format!("P{}", i + 1)).collect();
        Err(if self.rules.mode != 0 {
            "Rollback: Versus only".into()
        } else if rev < ROLLBACK_REV {
            "Lockstep: old room service".into()
        } else if !self.rules.rollback {
            String::new()
        } else if let [one] = without.as_slice() {
            format!("Lockstep: {one} lacks Rollback")
        } else if !without.is_empty() {
            format!("Lockstep: {} lack it", without.join(" "))
        } else if self.seats.iter().any(|seat| seat.rollback != mine) {
            "Lockstep: versions differ".into()
        } else {
            return Ok(());
        })
    }
}

/// A fighter that can be chosen.
#[derive(Clone, Debug)]
struct Choice {
    /// What the room calls the fighter.
    key: ObjectKey,
    /// What this game calls the fighter while the same editions are loaded.
    id: u32,
    name: String,
}

/// What can be chosen in this edition and with its guests, with names that the game can draw.
#[derive(Clone, Debug)]
struct Catalog {
    edition: Edition,
    /// Those of the edition itself come first.
    fighters: Vec<Choice>,
    maps: Vec<(i64, String)>,
    stages: Vec<i64>,
}

impl Catalog {
    fn read(app: &Lf2App) -> Option<Self> {
        let options: Value = serde_json::from_str(&app.online_options_json()).ok()?;
        let edition = app.edition();
        let fighters = options.get("fighters")?.as_array()?.iter();
        let fighters = fighters.filter_map(|id| {
            let id = u32::try_from(id.as_u64()?).ok()?;
            let entry = app.roster().iter().find(|entry| entry.id == id)?;
            let key = app.db.as_ref().and_then(|db| db.roster_key(entry));
            Some(Choice {
                key: key.unwrap_or(ObjectKey { edition, id }),
                id,
                name: drawable(&entry.name),
            })
        });
        let maps = options.get("maps")?.as_array()?.iter().filter_map(|map| {
            let id = map.get("id")?.as_i64()?;
            let name = map.get("name").and_then(Value::as_str).unwrap_or_default();
            let name = if name.is_empty() {
                format!("Map {id}")
            } else {
                drawable(name)
            };
            Some((id, name))
        });
        let stages = options.get("stages")?.as_array()?.iter();
        let catalog = Self {
            edition,
            fighters: fighters.collect(),
            maps: maps.collect(),
            stages: stages.filter_map(Value::as_i64).collect(),
        };
        (!catalog.fighters.is_empty()).then_some(catalog)
    }

    /// The maps or stages that a mode is played on.
    fn places(&self, mode: i64) -> Vec<i64> {
        match mode {
            0 => self.maps.iter().map(|&(id, _)| id).collect(),
            1 => self.stages.clone(),
            _ => vec![50],
        }
    }

    /// Where a room starts in a mode, as on the web page.
    fn first_place(&self, mode: i64) -> i64 {
        let places = self.places(mode);
        let preferred = (mode == 0 && places.contains(&2)).then_some(2);
        preferred.or_else(|| places.first().copied()).unwrap_or(0)
    }

    fn place_name(&self, mode: i64, id: i64) -> String {
        match mode {
            0 => (self.maps.iter().find(|map| map.0 == id))
                .map_or_else(|| format!("Map {id}"), |map| map.1.clone()),
            1 => format!("Stage {}-{}", id / 10 + 1, id % 10 + 1),
            _ => "Endless waves".into(),
        }
    }

    fn find(&self, fighter: ObjectKey) -> Option<&Choice> {
        self.fighters.iter().find(|choice| choice.key == fighter)
    }

    fn fighter_name(&self, fighter: ObjectKey) -> String {
        match self.find(fighter) {
            Some(choice) => choice.name.clone(),
            None if fighter.edition == self.edition => format!("Fighter {}", fighter.id),
            None => fighter.to_string(),
        }
    }
}

fn write_guests(guests: &[Edition]) -> Value {
    guests.iter().map(|guest| guest.as_str()).collect()
}

fn names(editions: &[Edition], between: &str) -> String {
    let names: Vec<&str> = editions.iter().map(|edition| edition.as_str()).collect();
    names.join(between)
}

/// `text` with a question mark for everything outside the font of the game.
fn drawable(text: &str) -> String {
    let drawn = |c: char| {
        if c.is_ascii_graphic() || c == ' ' {
            c
        } else {
            '?'
        }
    };
    text.chars().map(drawn).collect()
}

/// The value `steps` places after `current` in `values`, going around.
fn cycle<T: Clone + PartialEq>(values: &[T], current: T, steps: i32) -> Option<T> {
    let count = values.len() as i32;
    let at = values.iter().position(|value| *value == current);
    let next = at.map_or(0, |at| (at as i32 + steps).rem_euclid(count.max(1)));
    values.get(next as usize).cloned()
}

/// What the relay says in its own language, for a screen that only shows ASCII. Each text fits
/// below the choices of the lobby, which holds 50 characters.
fn relay_text(original: &str) -> String {
    let known = match original {
        "联机协议不匹配，请更新游戏" => "The room service speaks another protocol.",
        "房间已过期，或当前游戏版本不一致" => {
            "The room is gone, or the game is another now."
        }
        "找不到这个房间" => "There is no room with this number.",
        "请检查昵称、角色和版本" => "The service refused name, fighter or edition.",
        "房间规则无效" => "The service refused the rules of the room.",
        "房间已满，请稍后重试" => "The service has no room left. Try again later.",
        "游戏版本、引擎或玩法资源不一致" => {
            "Other edition, program version or game data."
        }
        "房间正在对局中" => "The room is in the middle of a match.",
        "房间没有空位" => "The room is full.",
        "选角或队伍无效" => "The service refused the fighter or the team.",
        "请检查地图和电脑席位" => "The service refused the map or the computers.",
        "至少需要两名玩家，且所有人都要准备" => {
            "Needs two players, and everybody ready."
        }
        "对战至少需要两支队伍" => "A versus match needs two teams.",
        "当前操作不可用" => "This cannot be done now.",
        "有人的游戏版本较旧，不能在准备区更换客方" => {
            "Somebody's game is too old for other guests."
        }
        "无效消息" => "The room service did not understand.",
        "玩家已离开，重新准备后可开局" => {
            "A player left. Get ready for the next match."
        }
        "对局结束" => "The match is over.",
        "有玩家断线，本局已结束" => "A player lost the connection. The match is over.",
        "本局已取消，回到准备区" => "The match was called off.",
        "等待玩家超时，请重新准备" => "Waited too long for a player. Get ready again.",
        "达到本局时长上限" => "The match reached its time limit.",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    // "第 N 帧状态不一致，本局已停止"
    let frame = original
        .strip_prefix("第 ")
        .and_then(|rest| rest.split(' ').next());
    match frame.filter(|_| original.contains("状态不一致")) {
        Some(frame) => format!("Out of sync at frame {frame}. The match was stopped."),
        None => {
            eprintln!("[lf2-desktop] the room service says: {original}");
            "The room service said something unknown (see log).".into()
        }
    }
}

/// How long half of the round trips take at most, and how long 19 of 20.
fn spread(trips: &VecDeque<u32>) -> Option<(u32, u32)> {
    let mut sorted: Vec<u32> = trips.iter().copied().collect();
    sorted.sort_unstable();
    let within = |percent: usize| sorted.get((sorted.len() * percent).div_ceil(100).max(1) - 1);
    Some((*within(50)?, *within(95)?))
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|&c| c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            // The relay passes on datagrams in either alphabet.
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

fn encode_base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let byte = |i: usize| u32::from(part.get(i).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            let letter = LETTERS[(bits >> (18 - 6 * i)) as usize & 63];
            out.push(if i <= part.len() { letter } else { b'=' } as char);
        }
    }
    out
}

/// What the relay is asked to pass on, for datagrams together with the seats that they are for.
fn dgram_messages(datagrams: Vec<(u8, Vec<u8>)>) -> impl Iterator<Item = Value> {
    let item = |(to, data): (u8, Vec<u8>)| json!([to, encode_base64(&data)]);
    let mut items = datagrams.into_iter().map(item);
    std::iter::from_fn(move || {
        let out: Vec<Value> = items.by_ref().take(MOST_DATAGRAMS).collect();
        (!out.is_empty()).then(|| json!({"out": out}))
    })
}

/// What the relay says that somebody lends. Names from a later version are left out.
fn read_share(m: &Value) -> Vec<ShareSet> {
    let share = m.get("share").and_then(Value::as_array);
    let share = share.into_iter().flatten().filter_map(Value::as_str);
    share.filter_map(|set| set.parse().ok()).collect()
}

/// The build of the room. Older relays do not tell it.
fn read_build(m: &Value) -> Option<String> {
    let build = m.get("build").and_then(Value::as_str);
    let build = build.filter(|build| build.len() == 64 && build.is_ascii());
    build.map(str::to_owned)
}

fn written(share: &[ShareSet]) -> Value {
    share.iter().map(ShareSet::to_string).collect()
}

/// What this computer says of itself in a room that plays `edition`, while it has no data for that.
fn blank_build(app: &Lf2App, edition: Edition) -> String {
    let mut build = app.online_build();
    build.truncate(PROGRAM_DIGITS);
    build.replace_range(2..4, &format!("{:02x}", edition.as_index()));
    format!("{build:0<64}")
}

/// About how much there is to transfer for `set`, in MB.
fn size_of(set: &ShareSet) -> u32 {
    match (Edition::from_key(set.edition()), set) {
        (Some(Edition::Vanilla), ShareSet::Edition(_)) => 12,
        (Some(Edition::Vanilla), ShareSet::Guest(_)) => 9,
        (Some(Edition::Kate1), ShareSet::Edition(_)) => 21,
        (Some(Edition::Kate2), ShareSet::Edition(_)) => 25,
        (Some(Edition::Kate3), ShareSet::Edition(_)) => 27,
        (Some(Edition::Ntsd), ShareSet::Edition(_)) => 30,
        (Some(Edition::Ntsd), ShareSet::Guest(_)) => 21,
        _ => 14,
    }
}

/// What everybody in a room has loaded: an edition, and those whose fighters play along with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub edition: Edition,
    pub guests: Vec<Edition>,
}

impl Setup {
    /// The files that it takes.
    pub fn sets(&self) -> impl Iterator<Item = ShareSet> + '_ {
        let name = |edition: &Edition| edition.as_str().to_owned();
        let guests = self.guests.iter().map(name).map(ShareSet::Guest);
        std::iter::once(ShareSet::Edition(name(&self.edition))).chain(guests)
    }
}

/// Whether files that are missing may come from the others in the room.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Fetching {
    /// Nobody is there to ask.
    Never,
    #[default]
    Ask,
    Always,
}

/// The files that this computer needs before it can play what the room plays.
struct Lack {
    setup: Setup,
    sets: Vec<ShareSet>,
    /// The player wants to have them.
    agreed: bool,
    progress: Progress,
}

/// Files that are still on their way while the room is loaded already.
struct Coming {
    sets: Vec<ShareSet>,
    progress: Progress,
    /// The same for those that the next match cannot do without, unless they are all here.
    next: Option<Progress>,
}

impl Coming {
    /// How far they are, for the player.
    fn text(&self) -> Option<String> {
        let about = self.next.as_ref().unwrap_or(&self.progress);
        if !about.trouble.is_empty() {
            return Some(about.trouble.clone());
        }
        let left = about
            .seconds_left()
            .map_or_else(String::new, |left| format!(", {}", time_text(left)));
        match &self.next {
            Some(next) => Some(format!("Files for this match: {}%{left}", percent(next))),
            None if about.all == 0 => None,
            None => Some(format!("More files: {}{left}", size_text(about))),
        }
    }
}

fn percent(progress: &Progress) -> usize {
    progress.have * 100 / progress.all.max(1)
}

fn size_text(progress: &Progress) -> String {
    let mb = |bytes: usize| bytes as f64 / 1e6;
    format!("{:.1} of {:.1} MB", mb(progress.have), mb(progress.all))
}

fn time_text(seconds: f64) -> String {
    if seconds < 90.0 {
        format!("about {} s", seconds.ceil())
    } else {
        format!("about {} min", (seconds / 60.0).ceil())
    }
}

/// The match that the relay is running, as far as this computer has to know.
#[derive(Clone, Debug)]
struct Game {
    id: String,
    /// Changes when a match goes on after a break. Messages of older ones are ignored.
    epoch: i64,
    /// The frame that everybody has to be at before the match goes on.
    target: u32,
    /// How many frames ahead the players send their buttons.
    delay: u32,
    /// The players stay in step by rollback instead of lockstep.
    rollback: bool,
}

/// What the player changed and the relay has not answered yet. It goes before what the room says,
/// so that the next change does not undo the last one. See `change` in `web/online.js`.
#[derive(Clone, Debug, Default)]
struct Draft {
    rules: Option<Rules>,
    /// Fighter and team.
    select: Option<(ObjectKey, i64)>,
    /// The ping that the relay answers once it is done with the changes.
    until: u32,
}

enum Goal {
    Create,
    Join(String),
    /// Take the seat again that the ticket stands for.
    Resume,
}

/// Whether whoever gives `share` has `set`. The files for guests are among those of the edition.
fn gives(share: &[ShareSet], set: &ShareSet) -> bool {
    share.contains(set) || share.contains(&ShareSet::Edition(set.edition().to_owned()))
}

/// A seat in an online room, or the attempt to get one.
pub struct RoomClient {
    server: String,
    name: String,
    edition: Edition,
    /// The editions whose fighters play along in this game. A room has to have the same.
    guests: Vec<Edition>,
    build: String,
    catalog: Catalog,
    connect: Connect,
    line: Option<Box<dyn RoomLine>>,
    open: bool,
    goal: Goal,
    /// What the room plays, while something else is loaded here.
    wanted: Option<Setup>,
    /// The build of the room, if the relay told it.
    room_build: Option<String>,
    /// The guests are about to be others because the host, who is at this computer, wants that.
    changing: bool,
    /// The ping that the relay answers once it has heard of them.
    guests_until: u32,
    /// The guests that the player brought along into a new room.
    brought: Vec<Edition>,
    /// What can be had from those in the room, before there is a seat.
    found_share: Vec<ShareSet>,
    fetching: Fetching,
    lack: Option<Lack>,
    coming: Option<Coming>,
    /// The player wants to be ready as soon as the files of the next match are here.
    eager: bool,
    /// What came from the others since the room was entered. Once is enough.
    fetched: Vec<ShareSet>,
    /// What the others can have from here.
    share: Vec<ShareSet>,
    /// Stands for the seat where files are passed on. Only relays that do so give one.
    pass: Option<String>,
    /// What the relay wants to have given, by the names it has for that.
    gives: Vec<String>,
    direct: Direct,
    /// No seat yet, or it has to be taken again.
    entering: bool,
    room: Option<Room>,
    /// Stands for the seat when the connection has to be made again.
    ticket: Option<String>,
    draft: Draft,
    pings: u32,
    pongs: u32,
    game: Option<Game>,
    /// The last frame of the match that ran here.
    frame: u32,
    /// The engine has the result and stays at that frame. With rollback others may still miss the
    /// last inputs of this computer, so the datagrams go on.
    over: bool,
    /// Nothing more is sent or played.
    finished: bool,
    /// What the relay was last told about the running match with rollback, other than datagrams. It
    /// may have been lost with the line, so it is told again after that.
    told: Option<Value>,
    last_hash: u32,
    now_ms: f64,
    last_message_ms: f64,
    next_ping_ms: f64,
    retry_at: Option<f64>,
    resume_until: Option<f64>,
    leave_until: Option<f64>,
    replay_at: Option<f64>,
    loading_since: Option<f64>,
    escape_at: Option<f64>,
    /// What the relay said when it gave the seat, see [`PACED_REV`].
    rev: u64,
    /// The last round trips of this computer.
    trips: VecDeque<u32>,
    /// The round trip that each player reported, by seat.
    reported: Vec<Option<u32>>,
    notice: String,
    notice_is_error: bool,
    /// What to say first once there is a seat.
    welcome: String,
    /// Why this computer had to call the match off. The relay only says that somebody did.
    broken: Option<String>,
    /// Gets ready without being asked, and starts the match as the host.
    unattended: bool,
    /// The fighter and the team to take once there is a seat, where they are not the usual ones.
    choice: Option<(Option<ObjectKey>, Option<i64>)>,
    last_match: Option<MatchEnd>,
    end: Option<RoomEnd>,
}

impl RoomClient {
    /// Asks the relay at `server` for a seat in room `code`, or in a new room if that is empty.
    pub fn enter(app: &Lf2App, server: &str, code: &str, name: &str) -> Result<Self, String> {
        let connect: Connect = Box::new(|address| Box::new(TcpLine::open(address)));
        Self::enter_through(app, server, code, name, connect)
    }

    pub(crate) fn enter_through(
        app: &Lf2App,
        server: &str,
        code: &str,
        name: &str,
        connect: Connect,
    ) -> Result<Self, String> {
        let catalog = Catalog::read(app).ok_or("There are no game data for a room.")?;
        let build = app.online_build();
        // Players who are refused can compare this with what the others have.
        eprintln!("[lf2-desktop] room build {build}");
        let mut client = Self {
            server: server.to_string(),
            name: name.to_string(),
            edition: app.edition(),
            guests: app.guests().collect(),
            build,
            catalog,
            connect,
            line: None,
            open: false,
            goal: if code.is_empty() {
                Goal::Create
            } else {
                Goal::Join(code.to_string())
            },
            wanted: None,
            room_build: None,
            changing: false,
            guests_until: 0,
            brought: if code.is_empty() {
                app.guests().collect()
            } else {
                Vec::new()
            },
            found_share: Vec::new(),
            fetching: Fetching::default(),
            lack: None,
            coming: None,
            eager: false,
            fetched: Vec::new(),
            share: Vec::new(),
            pass: None,
            gives: Vec::new(),
            direct: Direct::default(),
            entering: true,
            room: None,
            ticket: None,
            draft: Draft::default(),
            pings: 0,
            pongs: 0,
            game: None,
            frame: 0,
            over: false,
            finished: false,
            told: None,
            last_hash: 0,
            now_ms: 0.0,
            last_message_ms: 0.0,
            next_ping_ms: 0.0,
            retry_at: None,
            resume_until: None,
            leave_until: None,
            replay_at: None,
            loading_since: None,
            escape_at: None,
            rev: 1,
            trips: VecDeque::new(),
            reported: Vec::new(),
            notice: String::new(),
            notice_is_error: false,
            welcome: String::new(),
            broken: None,
            unattended: false,
            choice: None,
            last_match: None,
            end: None,
        };
        client.dial();
        Ok(client)
    }

    /// Gets ready as soon as there is a seat and, as the host, starts once everybody is ready.
    pub fn set_unattended(&mut self, unattended: bool) {
        self.unattended = unattended;
    }

    /// Takes this fighter and this team as soon as there is a seat. `None` leaves what the relay
    /// gave: the first fighter of the edition, and a team of one's own.
    pub fn set_choice(&mut self, fighter: Option<ObjectKey>, team: Option<u32>) {
        self.choice = Some((fighter, team.map(i64::from)));
    }

    /// What the room plays, if something else is loaded. This client takes no seat before that is
    /// loaded and [`Self::setup_is_loaded`] was called, or [`Self::fail`] if it is not possible.
    pub fn wanted_setup(&self) -> Option<&Setup> {
        self.wanted.as_ref()
    }

    /// Whether the game data that `app` has loaded are those of the room, as far as that is known.
    pub fn has_data_of(&self, app: &Lf2App) -> bool {
        let build = self.room_build.as_ref();
        self.changing || build.is_none_or(|build| *build == app.online_build())
    }

    /// Another edition was loaded, or the same with other guests, so everything about the game is new.
    pub fn setup_is_loaded(&mut self, app: &mut Lf2App) {
        let setup = self.wanted.take();
        let lack = self.lack.take();
        self.coming.take_if(|coming| {
            let is_used =
                |set: &ShareSet| setup.iter().any(|setup| setup.sets().any(|s| s == *set));
            coming.sets.retain(is_used);
            coming.sets.is_empty()
        });
        let is_back = self.edition == app.edition() && self.build == app.online_build();
        if self.room.is_some() && lack.is_none() && is_back && !self.changing {
            return; // As it was before the host wanted something else.
        }
        let Some(catalog) = Catalog::read(app) else {
            return self.fail(app, "There are no game data for a room.");
        };
        let is_other = self.catalog.edition != app.edition();
        self.catalog = catalog;
        self.edition = app.edition();
        self.guests = app.guests().collect();
        self.build = app.online_build();
        eprintln!("[lf2-desktop] room build {}", self.build);
        let mut loaded = self.guests.clone();
        if is_other {
            loaded.insert(0, self.edition);
        }
        let welcome = if loaded.is_empty() {
            "This room plays without guest fighters.".into()
        } else {
            format!("Loaded for this room: {}.", names(&loaded, ", "))
        };
        let Some(mine) = self.room.as_ref().map(|room| room.seats[room.slot].clone()) else {
            self.welcome = welcome;
            return self.join(app);
        };
        let first = self.catalog.fighters[0].key;
        if std::mem::take(&mut self.changing) {
            let rules = self.shown().map(|room| room.rules.write(self.edition));
            self.send(json!({
                "type": "guests", "guests": write_guests(&self.guests), "build": self.build,
                "config": rules, "fighter": first.id,
            }));
            self.room_build = Some(self.build.clone());
            self.draft = Draft::default();
            self.ping();
            self.guests_until = self.pings;
            return self.greet(welcome);
        }
        // Everybody begins with the first fighter. Nobody here could say which one that is before.
        let known = lack.is_none() && self.catalog.find(mine.fighter).is_some();
        if !known && mine.fighter != first {
            self.change_seat(first, mine.team);
        }
        self.send(json!({"type": "build", "build": self.build}));
        if !self.notice_is_error {
            self.greet(welcome);
        }
    }

    /// Says what was loaded. As long as more of it comes, the player sees how far that is instead.
    fn greet(&mut self, welcome: String) {
        let is_done = self.coming.is_none();
        self.say(if is_done { welcome } else { String::new() }, false);
    }

    /// Whether the files that are missing may come from the others. Asks the player otherwise.
    pub fn set_fetching(&mut self, fetching: Fetching) {
        self.fetching = fetching;
    }

    /// `sets` of what the room wants are not here, or not as the room has them. The others may have
    /// them. So this takes a seat first, and then gets them if the player wants to.
    pub fn lack(&mut self, app: &mut Lf2App, sets: Vec<ShareSet>) {
        let Some(setup) = self.wanted.take() else {
            return;
        };
        let seats = self.room.as_ref().map(|room| room.seats.as_slice());
        let in_sight = |set: &ShareSet| match seats {
            None => gives(&self.found_share, set),
            Some(seats) if self.changing => seats.iter().any(|seat| gives(&seat.share, set)),
            // Whoever has them may still be on the way to saying so.
            Some(_) => true,
        };
        let missing = sets.iter().find(|set| !in_sight(set));
        let build = blank_build(app, setup.edition);
        let program = &build[..PROGRAM_DIGITS];
        let same_program = |room: &String| room.starts_with(program);
        let is_old = seats.is_none() && self.room_build.is_none();
        let coming = self.coming.iter().flat_map(|coming| &coming.sets);
        let has_come = |set| self.fetched.contains(set) || coming.clone().any(|other| other == set);
        let none = || {
            Some(format!(
                "No files of {} here, for this room.",
                sets[0].edition()
            ))
        };
        let problem = if !self.room_build.as_ref().is_none_or(same_program) {
            Some("This room runs another version of the game.".into())
        } else if sets.iter().all(has_come) {
            Some("Your game data are not those of this room.".into())
        } else if is_old || self.fetching == Fetching::Never {
            none()
        } else {
            missing.map(|set| format!("Nobody in the room has the files of {}.", set.edition()))
        };
        if let Some(problem) = problem {
            return self.give_up(app, problem);
        }
        if !self.changing {
            (self.edition, self.guests) = (setup.edition, setup.guests.clone());
            self.build = build;
        }
        self.lack = Some(Lack {
            setup,
            sets,
            agreed: self.fetching == Fetching::Always,
            progress: Progress::default(),
        });
        if self.room.is_none() {
            self.join(app);
        } else {
            self.say("", false);
        }
    }

    /// What the room plays cannot be loaded here. The host stays with the guests there are.
    pub fn give_up(&mut self, app: &mut Lf2App, reason: impl Into<String>) {
        if !self.changing {
            return self.fail(app, reason);
        }
        self.say(reason, true);
        self.keep_guests();
    }

    /// The host does without other guests after all.
    fn keep_guests(&mut self) {
        self.changing = false;
        self.lack = None;
        // Part of the others may have been loaded.
        self.wanted = Some(Setup {
            edition: self.edition,
            guests: self.guests.clone(),
        });
    }

    /// Loads what the room plays by now if that is something else than before.
    fn follow_room(&mut self) {
        let Some(room) = self.room.as_ref() else {
            return;
        };
        let is_open = self.pass.is_some() && room.phase == Phase::Lobby;
        if !is_open || self.changing || self.pongs < self.guests_until {
            return;
        }
        // Somebody without the files has nothing that could be compared.
        let mut build = room.build.iter().filter(|_| self.lack.is_none());
        if room.guests != self.guests || build.any(|build| *build != self.build) {
            self.room_build = room.build.clone();
            self.draft = Draft::default();
            self.wanted = Some(Setup {
                edition: self.edition,
                guests: room.guests.clone(),
            });
        }
    }

    /// What the host can choose from: nobody, those who usually play along, and those who were
    /// there before.
    fn guest_choices(&self) -> Vec<Vec<Edition>> {
        let usual = usual_guest(self.edition).into_iter().collect();
        let mut choices = vec![Vec::new()];
        for guests in [usual, self.brought.clone(), self.guests.clone()] {
            if !choices.contains(&guests) && !guests.contains(&self.edition) {
                choices.push(guests);
            }
        }
        choices
    }

    /// What has to come from the others now, and who of them does not have it.
    pub fn order(&self) -> (Vec<ShareSet>, Vec<u64>) {
        let lack = self.lack.iter().filter(|lack| lack.agreed);
        let coming = self.coming.iter().flat_map(|coming| &coming.sets);
        let mut sets: Vec<ShareSet> = Vec::new();
        for set in lack.flat_map(|lack| &lack.sets).chain(coming) {
            if !sets.contains(set) {
                sets.push(set.clone());
            }
        }
        let seats = self.room.iter().flat_map(|room| &room.seats);
        let strangers = seats.filter(|seat| seat.stale);
        (sets, strangers.filter_map(|seat| seat.id).collect())
    }

    /// Stands for the seat where files are passed on, if this relay does so.
    pub fn pass(&self) -> Option<&str> {
        self.pass.as_deref()
    }

    /// The game data of what was missing are here, so the room can be loaded. The other files may
    /// come while it is played.
    pub fn data_are_here(&mut self) {
        let sets = self.order().0;
        if let Some(lack) = self.lack.as_ref().filter(|lack| lack.agreed) {
            self.wanted = Some(lack.setup.clone());
            self.coming = Some(Coming {
                sets,
                progress: Progress::default(),
                next: None,
            });
        }
    }

    /// What has to be drawn and heard in the next match, as far as the room knows it by now.
    pub fn next_match(&self) -> Option<BattleQuery> {
        if self.lack.is_some() || self.wanted.is_some() {
            return None;
        }
        let Room { seats, rules, .. } = self.shown()?;
        let fighters = seats.iter().map(|seat| seat.fighter);
        let fighters = fighters.chain(rules.bots.iter().map(|bot| bot.fighter));
        let known = fighters.filter_map(|fighter| self.catalog.find(fighter));
        let is_versus = rules.mode == 0;
        Some(BattleQuery {
            objects: known.map(|choice| choice.id).collect(),
            arena: i32::try_from(rules.map).ok().filter(|_| is_versus),
            stage: u32::try_from(rules.map).ok().filter(|_| !is_versus),
            first_wave: 0,
        })
    }

    /// How far the files are, and those among them that the next match cannot do without.
    pub fn show_progress(&mut self, progress: Progress, next: Option<Progress>) {
        if let Some(lack) = self.lack.as_mut().filter(|lack| lack.agreed) {
            lack.progress = progress;
        } else if let Some(coming) = self.coming.as_mut() {
            (coming.progress, coming.next) = (progress, next);
        }
        self.keep_ready();
    }

    /// Everything is here that was on its way.
    pub fn files_are_here(&mut self) {
        if let Some(coming) = self.coming.take() {
            self.fetched.extend(coming.sets);
        }
        self.keep_ready();
    }

    /// Nobody gives what is missing. The player can try it again.
    pub fn files_do_not_come(&mut self, reason: String) {
        if let Some(lack) = self.lack.as_mut() {
            lack.agreed = false;
            lack.progress = Progress::default();
        }
        self.say(reason, true);
    }

    /// Whether files are missing without which the next match should not begin. It would not wait
    /// for them, so somebody would be invisible.
    fn awaits_files(&self) -> bool {
        (self.coming.as_ref()).is_some_and(|coming| coming.next.is_some())
    }

    /// Lets the relay know that the player is ready as soon as the files allow it. Takes that back if
    /// there are others to wait for by now, for example because somebody chose another fighter.
    fn keep_ready(&mut self) {
        let awaits_files = self.awaits_files();
        let room = self.room.as_mut().filter(|_| self.open);
        let Some(room) = room.filter(|room| room.phase == Phase::Lobby) else {
            return;
        };
        let seat = &mut room.seats[room.slot];
        let is_due = match seat.ready {
            true => awaits_files,
            false => self.eager && !awaits_files && !seat.stale,
        };
        if is_due {
            seat.ready ^= true;
            self.eager = !seat.ready;
            let ready = seat.ready;
            self.send(json!({"type": "ready", "ready": ready}));
        }
    }

    /// Tells the others what they can have from here.
    pub fn lend(&mut self, share: &[ShareSet]) {
        if self.share != share && self.pass.is_some() && self.room.is_some() {
            self.share = share.to_vec();
            self.send(json!({"type": "share", "share": written(share)}));
        }
    }

    /// What the relay wants to have given since the last call.
    pub fn take_gives(&mut self) -> Vec<String> {
        std::mem::take(&mut self.gives)
    }

    /// The ways to the others that do without the relay. Whether there are any has to be settled
    /// before there is a seat.
    pub fn direct(&self) -> &Direct {
        &self.direct
    }

    pub fn direct_mut(&mut self) -> &mut Direct {
        &mut self.direct
    }

    /// Finds the others to whom there can be a direct way for files. As long as somebody plays, the
    /// line is needed for the match.
    fn look_around(&mut self) {
        let room = self.room.as_ref().filter(|_| self.pass.is_some());
        let room = room.filter(|room| room.phase == Phase::Lobby && self.game.is_none());
        let mine = room.map(|room| &room.seats[room.slot]);
        // The relay may be one that does not tell the others about this computer.
        let mine = mine.filter(|seat| seat.rtc == RTC).and_then(|seat| seat.id);
        let (Some(room), Some(mine)) = (room, mine) else {
            return self.direct.part();
        };
        let sets = self.order().0;
        let others = room.seats.iter().filter(|seat| seat.rtc == RTC);
        let others = others.filter_map(|seat| Some((seat.id.filter(|id| *id != mine)?, seat)));
        let holders = others.clone().filter_map(|(id, seat)| {
            let sets = sets.iter().filter(|set| gives(&seat.share, set));
            let sets: Vec<String> = sets.map(ToString::to_string).collect();
            (!sets.is_empty()).then_some((id, sets))
        });
        let (present, holders) = (
            others.clone().map(|(id, _)| id).collect(),
            holders.collect(),
        );
        self.direct.meet(present, holders);
    }

    /// Calls those again who were away, in the room as it was. `is_back` is for this computer: what
    /// the others have said in the meantime is lost.
    fn find_returned(&self, old: Option<Room>, is_back: bool) {
        if self.uses_rollback() {
            let seats = self.room.iter().flat_map(|room| &room.seats);
            for (seat, _) in seats.enumerate().filter(|(_, player)| player.connected) {
                let before = old.as_ref().and_then(|old| old.seats.get(seat));
                if is_back || !before.is_some_and(|before| before.connected) {
                    self.direct.again_in_match(seat as u64);
                }
            }
        }
        let was_here = |id: u64| {
            let mut seats = old.iter().flat_map(|old| &old.seats);
            seats.any(|seat| seat.id == Some(id) && seat.connected)
        };
        let here = self.room.iter().flat_map(|room| &room.seats);
        let here = here
            .filter(|seat| seat.connected)
            .filter_map(|seat| seat.id);
        for id in here.filter(|id| !was_here(*id)) {
            self.direct.again(id);
        }
    }

    /// Looks for ways straight to the others for the match that has been set up.
    fn connect_directly(&mut self, slot: u64) {
        let seats = self.room.iter().flat_map(|room| &room.seats);
        let seats: Vec<(u64, u64)> = (0..).zip(seats.map(|seat| seat.rtc)).collect();
        // The relay may be one that does not tell the others about this computer.
        let can_it = |seat: u64| seats.contains(&(seat, RTC));
        let others = seats.iter().map(|(seat, _)| *seat);
        let others = others.filter(|seat| *seat != slot);
        let direct = others.clone().filter(|seat| can_it(slot) && can_it(*seat));
        let direct: Vec<u64> = direct.collect();
        self.direct.begin(slot, others, &direct);
    }

    /// Passes on what is needed to get through to the others.
    fn speak(&mut self) {
        for (to, text) in self.direct.said() {
            self.send(json!({"type": "signal", "to": to, "data": text}));
        }
        for (to, text) in self.direct.said_in_match() {
            self.post("signal", json!({"to": to, "data": text}));
        }
    }

    /// Gives up, with the reason for the player.
    pub fn fail(&mut self, app: &mut Lf2App, reason: impl Into<String>) {
        if self.room.is_some() || self.ticket.is_some() {
            self.send(json!({"type": "leave"}));
        }
        self.close(app, RoomEnd::Failed(reason.into()));
    }

    /// Why there is nothing more to do, once that is so. The client can be dropped then.
    pub fn end(&self) -> Option<&RoomEnd> {
        self.end.as_ref()
    }

    /// How the last match ended, if one did since the seat was taken.
    pub fn last_match(&self) -> Option<&MatchEnd> {
        self.last_match.as_ref()
    }

    pub fn in_match(&self) -> bool {
        self.game.is_some()
    }

    /// Where the relay is, as the player typed it.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// The number of the room, once there is a seat in it.
    pub fn code(&self) -> Option<&str> {
        self.room.as_ref().map(|room| room.code.as_str())
    }

    // --- the line ---

    fn dial(&mut self) {
        self.hang_up();
        self.line = Some((self.connect)(&self.server));
        self.last_message_ms = self.now_ms;
        self.next_ping_ms = self.now_ms + PING_EVERY_MS;
    }

    fn hang_up(&mut self) {
        self.line = None;
        self.gives.clear();
        self.guests_until = 0;
        self.open = false;
        self.retry_at = None;
        self.leave_until = None;
        self.trips.clear();
        self.reported.clear();
        self.draft = Draft::default();
        (self.pings, self.pongs) = (0, 0);
    }

    fn send(&mut self, message: Value) {
        if let Some(line) = self.line.as_mut().filter(|_| self.open) {
            line.send(&message);
        }
    }

    /// Sends something about the running match.
    fn post(&mut self, kind: &str, mut fields: Value) {
        let Some(game) = &self.game else {
            return;
        };
        fields["type"] = kind.into();
        fields["game"] = game.id.as_str().into();
        fields["epoch"] = game.epoch.into();
        if game.rollback && !matches!(kind, "dgram" | "signal") {
            self.told = Some(fields.clone());
        }
        self.send(fields);
    }

    /// The relay answers in order: the pong tells that everything sent before is done with.
    fn ping(&mut self) {
        self.pings += 1;
        let mut ping = json!({"type": "ping", "time": self.now_ms as u32});
        if let Some((_, most)) = spread(&self.trips) {
            ping["rtt"] = most.min(LONGEST_TRIP_MS).into();
        }
        self.send(ping);
    }

    fn hello(&self, app: &Lf2App, kind: &str) -> Value {
        // Without the files of the room nobody here knows its fighters.
        let fighter = match self.lack {
            Some(_) => 1,
            None => self.catalog.fighters[0].key.id,
        };
        let mut hello = json!({
            "v": PROTOCOL, "type": kind, "edition": self.edition.as_str(), "build": self.build,
            "name": self.name, "fighter": fighter, "hold": HOLD, "files": FILES,
        });
        if !self.share.is_empty() {
            hello["share"] = written(&self.share);
        }
        // A mod can take the ability away while the game runs, so it is asked every time.
        let rollback = app.rollback_rules();
        if rollback != 0 {
            hello["rb"] = rollback.into();
        }
        if self.direct.is_on {
            hello["rtc"] = RTC.into();
        }
        hello
    }

    /// Asks for a seat in the room that was found.
    fn join(&mut self, app: &Lf2App) {
        if let Goal::Join(code) = &self.goal {
            let mut join = self.hello(app, "join");
            join["code"] = code.as_str().into();
            self.send(join);
        }
    }

    fn on_open(&mut self, app: &Lf2App) {
        self.open = true;
        self.ping();
        match &self.goal {
            // The room says which edition it plays before this one asks for a seat.
            Goal::Join(code) => self.send(json!({"v": PROTOCOL, "type": "lookup", "code": code})),
            Goal::Create => {
                let rules = Rules {
                    mode: 0,
                    map: self.catalog.first_place(0),
                    difficulty: 1,
                    delay: 3,
                    auto: true,
                    hp: DEFAULT_HP,
                    // An older relay drops it.
                    rollback: true,
                    bots: Vec::new(),
                };
                let mut create = self.hello(app, "create");
                create["config"] = rules.write(self.edition);
                if !self.guests.is_empty() {
                    create["guests"] = write_guests(&self.guests);
                }
                self.send(create);
            }
            Goal::Resume => {
                let mut resume = self.hello(app, "resume");
                resume["ticket"] = self.ticket.clone().into();
                if let Some(game) = self.game.as_ref().filter(|game| game.rollback) {
                    resume["game"] = game.id.as_str().into();
                }
                self.send(resume);
            }
        }
    }

    /// The line is gone without the player asking for it.
    fn on_lost(&mut self, app: &mut Lf2App) {
        self.hang_up();
        if !self.uses_rollback() {
            // With rollback the match goes on by itself, and so does what the player is doing.
            self.clear_input(app);
        }
        if self.ticket.is_none() {
            let text = format!("No room service answers at {}.", drawable(&self.server));
            return self.close(app, RoomEnd::Failed(text));
        }
        let until = *self.resume_until.get_or_insert(self.now_ms + RESUME_FOR_MS);
        if self.now_ms >= until {
            let text = "The connection was lost for too long.".into();
            return self.close(app, RoomEnd::Failed(text));
        }
        self.goal = Goal::Resume;
        self.entering = true;
        self.retry_at = Some(self.now_ms + RETRY_AFTER_MS);
    }

    fn close(&mut self, app: &mut Lf2App, end: RoomEnd) {
        self.hang_up();
        self.stop_match(app);
        app.room_notice = None;
        app.room_ways = Default::default();
        self.room = None;
        self.ticket = None;
        self.direct.part();
        self.end.get_or_insert(end);
    }

    // --- the room ---

    fn say(&mut self, text: impl Into<String>, is_error: bool) {
        self.notice = text.into();
        self.notice_is_error = is_error;
    }

    /// The room with what the player changed and the relay has not answered yet.
    fn shown(&self) -> Option<Room> {
        let mut room = self.room.clone()?;
        if let Some(rules) = &self.draft.rules {
            room.rules = rules.clone();
        }
        if let Some((fighter, team)) = self.draft.select {
            let seat = &mut room.seats[room.slot];
            (seat.fighter, seat.team) = (fighter, team);
        }
        Some(room)
    }

    fn change_rules(&mut self, rules: Rules) {
        self.send(json!({"type": "config", "config": rules.write(self.edition)}));
        self.draft.rules = Some(rules);
        self.ping();
        self.draft.until = self.pings;
    }

    fn change_seat(&mut self, fighter: ObjectKey, team: i64) {
        let mut select = write_fighter(fighter, team, self.edition);
        select["type"] = "select".into();
        self.send(select);
        self.eager = false; // The relay takes the readiness back as well.
        self.draft.select = Some((fighter, team));
        self.ping();
        self.draft.until = self.pings;
    }

    /// Does what the player asked for in the lobby of the room.
    pub fn command(&mut self, app: &mut Lf2App, item: RoomItem, step: i32) {
        let Some(room) = self.shown().filter(|room| room.phase == Phase::Lobby) else {
            return;
        };
        if let Some(lack) = self.lack.as_mut() {
            match item {
                RoomItem::Fetch => {
                    lack.agreed = true;
                    self.say("", false);
                }
                RoomItem::Cancel if self.changing => {
                    self.say("", false);
                    self.keep_guests();
                }
                RoomItem::Leave => self.leave(app),
                _ => {}
            }
            return;
        }
        let (host, seat, rules) = (room.slot == 0, &room.seats[room.slot], &room.rules);
        let seats = (room.seats.len() + rules.bots.len()) as i64;
        match item {
            RoomItem::Leave => self.leave(app),
            RoomItem::Ready => {
                // Not what is shown: the relay alone says who is ready.
                let ready = self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.seats[room.slot].ready);
                self.say("", false);
                if self.awaits_files() && !ready {
                    self.eager ^= true;
                } else {
                    self.send(json!({"type": "ready", "ready": !ready}));
                }
            }
            RoomItem::Start if host => self.send(json!({"type": "start"})),
            RoomItem::Fighter => {
                let fighters = self.catalog.fighters.iter().map(|choice| choice.key);
                let fighters: Vec<ObjectKey> = fighters.collect();
                if let Some(fighter) = cycle(&fighters, seat.fighter, step) {
                    self.change_seat(fighter, seat.team);
                }
            }
            RoomItem::Team if rules.mode == 0 => {
                if let Some(team) = cycle(&[1, 2, 3, 4], seat.team, step) {
                    self.change_seat(seat.fighter, team);
                }
            }
            _ if !host => {}
            RoomItem::Mode => {
                if let Some(mode) = cycle(&[0, 1, 2], rules.mode, step) {
                    let map = self.catalog.first_place(mode);
                    self.change_rules(Rules {
                        mode,
                        map,
                        ..rules.clone()
                    });
                }
            }
            RoomItem::Map => {
                let places = self.catalog.places(rules.mode);
                if let Some(map) = cycle(&places, rules.map, step).filter(|&map| map != rules.map) {
                    self.change_rules(Rules {
                        map,
                        ..rules.clone()
                    });
                }
            }
            RoomItem::Difficulty => {
                let values = DIFFICULTIES.map(|(value, _)| value);
                if let Some(difficulty) = cycle(&values, rules.difficulty, step) {
                    self.change_rules(Rules {
                        difficulty,
                        ..rules.clone()
                    });
                }
            }
            RoomItem::Hp => {
                let values = START_HP_CHOICES.map(i64::from);
                if let Some(hp) = cycle(&values, rules.hp, step) {
                    self.change_rules(Rules {
                        hp,
                        ..rules.clone()
                    });
                }
            }
            RoomItem::Delay => {
                // `Auto` comes before 1, where the relay can do it.
                let first = i64::from(self.rev < PACED_REV);
                let current = if rules.auto { 0 } else { rules.delay };
                let chosen = (current + i64::from(step)).clamp(first, 8);
                if chosen != current {
                    let auto = chosen == 0;
                    self.change_rules(Rules {
                        auto,
                        delay: if auto { rules.delay } else { chosen },
                        ..rules.clone()
                    });
                }
            }
            RoomItem::Sync if rules.mode == 0 && self.rev >= ROLLBACK_REV => {
                self.change_rules(Rules {
                    rollback: !rules.rollback,
                    ..rules.clone()
                });
            }
            RoomItem::Guests if self.pass.is_some() => {
                let old = room.seats.iter().position(|seat| seat.id.is_none());
                let guests = cycle(&self.guest_choices(), self.guests.clone(), step);
                if let Some(player) = old {
                    let text = format!("The game of player {} is too old for that.", player + 1);
                    self.say(text, true);
                } else if let Some(guests) = guests {
                    let edition = self.edition;
                    self.changing = true;
                    self.wanted = Some(Setup { edition, guests });
                    self.say("", false);
                }
            }
            RoomItem::Computers => {
                let mut bots = rules.bots.clone();
                if step > 0 && seats < 8 && bots.len() < 6 {
                    let team = if rules.mode == 0 { 2 } else { 1 };
                    let fighter = self.catalog.fighters[0].key;
                    bots.push(Bot { fighter, team });
                } else if step < 0 && bots.pop().is_some() {
                } else {
                    return;
                }
                self.change_rules(Rules {
                    bots,
                    ..rules.clone()
                });
            }
            _ => {}
        }
    }

    /// Gives the seat up. The relay confirms it, so that the others are not left waiting for it.
    pub fn leave(&mut self, app: &mut Lf2App) {
        if self.room.is_none() || !self.open {
            return self.close(app, RoomEnd::Left);
        }
        if self.leave_until.is_none() {
            self.say("Leaving the room...", false);
            self.leave_until = Some(self.now_ms + LEAVE_WITHIN_MS);
            self.send(json!({"type": "leave"}));
        }
    }

    /// Escape during a match: the second one in a row leaves the room, which ends the match for
    /// everybody.
    pub fn escape(&mut self, app: &mut Lf2App) {
        if !self.in_match() {
            return;
        }
        if self.escape_at.take().is_some() {
            self.leave(app);
        } else {
            self.escape_at = Some(self.now_ms);
        }
    }

    // --- the match ---

    /// Whether the running match stays in step by rollback.
    fn uses_rollback(&self) -> bool {
        self.game.as_ref().is_some_and(|game| game.rollback)
    }

    /// Lets go of all keys of the player, because nobody is at them.
    pub fn clear_input(&self, app: &mut Lf2App) {
        app.online_clear_input();
        app.rollback_clear_input();
    }

    fn stop_match(&mut self, app: &mut Lf2App) {
        if let Some(game) = self.game.take() {
            if game.rollback {
                eprintln!("[lf2-desktop] rollback {}", app.rollback_stats_json());
                self.direct.end();
                app.rollback_end();
            } else {
                app.online_end();
            }
            // The lobby of the room instead of the title screen.
            app.router.change_scene(SceneId::NetLobby, None);
            app.router.net_lobby.show_room();
            app.request_redraw();
        }
        self.frame = 0;
        (self.over, self.finished) = (false, false);
        self.told = None;
        (self.replay_at, self.loading_since, self.escape_at) = (None, None, None);
    }

    /// Sends the state of this computer for comparison with the others, who are at `frame`.
    fn check(&mut self, app: &Lf2App, frame: u32) {
        self.last_hash = if self.uses_rollback() {
            app.rollback_start_hash()
        } else {
            app.online_hash()
        };
        self.post("check", json!({"frame": frame, "hash": self.last_hash}));
    }

    /// Sends the result, and the state that belongs to it.
    fn finish(&mut self, app: &Lf2App) {
        self.finished = true;
        self.last_hash = app.online_hash();
        let result = app.online.result;
        self.post(
            "finish",
            json!({"frame": self.frame, "hash": self.last_hash, "result": result}),
        );
    }

    /// The score board of a versus match waits for its host to say what follows. Nobody sits at an
    /// unattended client, so it leaves, which ends the match if it is the host.
    fn leaves_score_board(&self, app: &Lf2App) -> bool {
        self.unattended && app.world.mode == GameMode::Vs && app.world.round_counter >= 144
    }

    /// Sends the buttons that this player holds for `frame`.
    fn input(&mut self, app: &mut Lf2App, frame: u32) {
        let mut keys = app.online_input();
        if self.leaves_score_board(app) {
            keys |= i32::from(ATTACK_KEY);
        }
        self.post("input", json!({"frame": frame, "keys": keys}));
    }

    fn advance(&mut self, app: &mut Lf2App, frame: u32, keys: [u32; 4]) -> Result<(), String> {
        if frame != self.frame + 1 {
            return Err("The frames of the match came out of order.".into());
        }
        let result = app.online_step(frame, keys);
        if result == 0 {
            return Err("The match cannot go on with these inputs.".into());
        }
        self.frame = frame;
        self.over = result == 2;
        Ok(())
    }

    /// Whether the frames are played evenly instead of as they arrive. Nobody watches an unattended
    /// client.
    fn set_pace(&mut self, app: &mut Lf2App) {
        app.online_pace(self.rev >= PACED_REV && !self.unattended);
    }

    /// Plays the frames whose time has come. The state is compared right after the frame that it
    /// belongs to.
    fn play(&mut self, app: &mut Lf2App) -> Result<(), String> {
        while self.in_match() && !self.uses_rollback() && !self.finished {
            match app.online_play(self.now_ms) {
                0 => break,
                result @ 1.. => {
                    self.frame += 1;
                    self.over = result == 2;
                    if self.over {
                        self.finish(app);
                    } else if self.frame.is_multiple_of(60) {
                        self.check(app, self.frame);
                    }
                }
                _ => return Err("The match cannot go on with these inputs.".into()),
            }
        }
        Ok(())
    }

    /// Passes on what the others have to know of a match with rollback, right after the engine has
    /// run the frames whose time had come. The relay is told once how the match went. Even then the
    /// others may still miss the last inputs of this computer, so this goes on until the relay ends
    /// the match.
    pub fn exchange(&mut self, app: &mut Lf2App) {
        if !self.uses_rollback() || self.finished {
            return;
        }
        let datagrams: Vec<_> = std::iter::from_fn(|| app.rollback_take_datagram()).collect();
        // They take every way there is, and the first one to arrive counts.
        let relay_answers = self.open && self.now_ms - self.last_message_ms < QUIET_MS;
        for (to, datagram) in &datagrams {
            self.direct.send(u64::from(*to), datagram);
            if relay_answers {
                self.direct.went_by_relay(u64::from(*to), datagram.len());
            }
        }
        if relay_answers {
            for message in dgram_messages(datagrams) {
                self.post("dgram", message);
            }
        }
        match app.rollback_phase() {
            RoomPhase::Desync => {
                self.finished = true;
                let stats: Value =
                    serde_json::from_str(&app.rollback_stats_json()).unwrap_or_default();
                self.post("desync", json!({"frame": stats["desyncFrame"]}));
            }
            RoomPhase::Over if !self.over => {
                let Some(outcome) = app.rollback_outcome() else {
                    return;
                };
                self.over = true;
                (self.frame, self.last_hash) = (outcome.frame, outcome.hash);
                let (frame, hash, result) = (outcome.frame, outcome.hash, outcome.result);
                self.post(
                    "finish",
                    json!({"frame": frame, "hash": hash, "result": result}),
                );
            }
            _ if !self.over => self.frame = app.world.tick_count as u32,
            _ => {}
        }
    }

    /// How far the match has to be caught up with, if it has to.
    ///
    /// The relay may have been ahead of the result when the line broke. Nothing can be played after
    /// it, so the state there is what everybody has in common, and the result is told again once
    /// the match goes on.
    fn missing(&self) -> Option<u32> {
        let target = self.game.as_ref()?.target;
        (self.frame < target && !self.over).then_some(target)
    }

    /// Catches up with the match, or tells the relay that this computer is ready for it.
    fn sync(&mut self, app: &mut Lf2App) {
        if self.missing().is_some() {
            self.replay_at = Some(self.now_ms + REPLAY_AFTER_MS);
        } else {
            app.online_catchup(false);
            app.online_clear_input();
            // The match goes on once everybody has checked in, so do that with the battle loaded.
            self.loading_since = Some(self.now_ms);
        }
    }

    fn prepare(&mut self, app: &mut Lf2App, m: &Value) -> Result<(), String> {
        let invalid = || "The room service sent a match that cannot be set up.".to_string();
        let int = |value: Option<&Value>| value.and_then(Value::as_i64);
        let rules = m.get("config");
        let rules = rules.and_then(|rules| Rules::read(rules, self.edition));
        let rules = rules.ok_or_else(invalid)?;
        let seats = m
            .get("slots")
            .and_then(Value::as_array)
            .ok_or_else(invalid)?;
        if !(1..=8).contains(&rules.delay) || !(2..=8).contains(&seats.len()) {
            return Err(invalid());
        }
        let mut slots = [0u32; 8];
        for (slot, seat) in slots.iter_mut().zip(seats) {
            *slot = seat.as_u64().ok_or_else(invalid)? as u32;
        }
        let id = m.get("game").and_then(Value::as_str).ok_or_else(invalid)?;
        let target = int(m.get("frame")).ok_or_else(invalid)? as u32;
        let seed = int(m.get("seed")).ok_or_else(invalid)? as u32;
        let local = int(m.get("slot")).ok_or_else(invalid)? as i32;
        // The relay decides, not the rules of the room: somebody may not be able to do it.
        let rollback = m.get("rollback").and_then(Value::as_u64).unwrap_or(0);
        if self.uses_rollback() {
            self.stop_match(app);
        }
        // What is still waiting belongs to the time before the break.
        app.online_pace(false);
        self.play(app)?;
        let restart = (self.finished && !self.over)
            || self.frame > target
            || self.game.as_ref().is_none_or(|game| game.id != id);
        self.game = Some(Game {
            id: id.to_string(),
            epoch: int(m.get("epoch")).ok_or_else(invalid)?,
            target,
            delay: rules.delay as u32,
            rollback: rollback != 0,
        });
        self.escape_at = None;
        self.broken = None;
        if read_guests(m).as_ref() != Some(&self.guests) {
            return Err("The match has other guests than this game.".into());
        }
        if restart || rollback != 0 {
            (self.over, self.finished) = (false, false);
            self.frame = 0;
            let (mode, map, difficulty) = (rules.mode, rules.map, rules.difficulty);
            // The room names the health for every match. The engine knows the same choices.
            let hp = i32::try_from(rules.hp).unwrap_or(0);
            let known = if rollback != 0 {
                START_HP_CHOICES.contains(&hp)
            } else {
                app.set_online_start_hp(hp)
            };
            if !known {
                return Err("This build cannot start with that much health.".into());
            }
            let begun = if rollback != 0 {
                if rollback != u64::from(app.rollback_rules()) {
                    return Err("This game cannot play with Rollback now.".into());
                }
                app.rollback_begin_room(&RoomSetup {
                    mode: mode as i32,
                    map: map as i32,
                    difficulty: difficulty as i32,
                    seed,
                    local,
                    slots,
                    start_hp: hp,
                })
            } else {
                app.online_begin(
                    mode as i32,
                    map as i32,
                    difficulty as i32,
                    seed,
                    local,
                    slots,
                )
            };
            if !begun {
                let stranger = self.unknown_fighter(&rules);
                return Err(stranger.unwrap_or_else(|| {
                    "This version cannot play that map, stage or fighter.".into()
                }));
            }
            let way = if rollback != 0 {
                "rollback"
            } else {
                "lockstep"
            };
            eprintln!(
                "[lf2-desktop] room match started as player {} (seed {seed:#x}, {way})",
                local + 1
            );
            if rollback != 0 {
                self.connect_directly(local as u64);
            }
            let is_music = lf2_audio::is_kate_music_track_path;
            let late: Vec<&str> = app.missing_files().filter(|path| !is_music(path)).collect();
            if !late.is_empty() {
                eprintln!("[lf2-desktop] it began without {}", late.join(", "));
            }
        }
        if self.missing().is_some() {
            app.online_catchup(true);
        }
        self.sync(app);
        Ok(())
    }

    /// Who of the room plays somebody that is not in this game. The relay does not know the
    /// fighters, so it lets that happen.
    fn unknown_fighter(&self, rules: &Rules) -> Option<String> {
        let seats = self.room.iter().flat_map(|room| &room.seats).enumerate();
        let players = seats.map(|(i, seat)| (format!("P{}", i + 1), seat.fighter));
        let bots = rules.bots.iter().map(|bot| ("AI".into(), bot.fighter));
        let mut all = players.chain(bots);
        let (who, fighter) = all.find(|&(_, fighter)| self.catalog.find(fighter).is_none())?;
        Some(format!("{who} has a fighter unknown here: {fighter}."))
    }

    /// Whether `m` belongs to the match as it is running now.
    fn is_current(&self, m: &Value) -> bool {
        self.game.as_ref().is_some_and(|game| {
            m.get("game").and_then(Value::as_str) == Some(&game.id)
                && m.get("epoch").and_then(Value::as_i64) == Some(game.epoch)
        })
    }

    fn receive(&mut self, app: &mut Lf2App, m: &Value) -> Result<(), String> {
        let text = |key: &str| m.get(key).and_then(Value::as_str).unwrap_or_default();
        let number = |key: &str| m.get(key).and_then(Value::as_u64).unwrap_or_default() as u32;
        match text("type") {
            "pong" => {
                if self.trips.len() == WATCHED_TRIPS {
                    self.trips.pop_front();
                }
                let trip = (self.now_ms as u32).wrapping_sub(number("time"));
                self.trips.push_back(trip);
                if let Some(trips) = m.get("rtts").and_then(Value::as_array) {
                    let trip =
                        |trip: &Value| Some(trip.as_u64()?.min(LONGEST_TRIP_MS.into()) as u32);
                    self.reported = trips.iter().map(trip).collect();
                }
                self.pongs += 1;
                if self.pongs == self.draft.until {
                    self.draft = Draft::default();
                }
                if self.pongs == self.guests_until {
                    self.follow_room(); // The relay may have said no.
                }
            }
            "error" => {
                let error = relay_text(text("error"));
                if self.entering {
                    self.close(app, RoomEnd::Failed(error));
                } else {
                    self.say(error, true);
                }
            }
            "found" => {
                if !matches!(&self.goal, Goal::Join(code) if code == text("code")) {
                    return Ok(());
                }
                let setup = (Edition::from_key(text("edition"))).zip(read_guests(m));
                self.room_build = read_build(m);
                self.found_share = read_share(m);
                match setup.map(|(edition, guests)| Setup { edition, guests }) {
                    Some(theirs)
                        if theirs.edition == self.edition
                            && theirs.guests == self.guests
                            && self
                                .room_build
                                .as_ref()
                                .is_none_or(|build| *build == self.build) =>
                    {
                        self.join(app);
                    }
                    Some(theirs) => self.wanted = Some(theirs),
                    None => {
                        let error = "This version does not know the room's edition.";
                        self.close(app, RoomEnd::Failed(error.into()));
                    }
                }
            }
            "seat" => {
                eprintln!("[lf2-desktop] seated in room {}", drawable(text("code")));
                self.ticket = Some(text("ticket").to_string());
                self.rev = m.get("rev").and_then(Value::as_u64).unwrap_or(1);
                self.pass = m.get("pass").and_then(Value::as_str).map(str::to_owned);
                let stun = m.get("stun").and_then(Value::as_u64);
                let stun = stun.and_then(|port| u16::try_from(port).ok());
                let relay = self.line.as_ref().and_then(|line| line.peer());
                self.direct.set_relay(relay, stun);
                if self.pass.is_none() && self.lack.is_some() {
                    self.fail(app, "This room service does not pass files on.");
                    return Ok(());
                }
                // Summing up the build and the data for the relay held those answers up.
                self.trips.clear();
                self.resume_until = None;
                let welcome = std::mem::take(&mut self.welcome);
                self.say(welcome, false);
            }
            "left" => self.close(app, RoomEnd::Left),
            "room" => {
                let room = Room::read(m, self.edition)
                    .ok_or("The room service sent a room that makes no sense.")?;
                // The host may change them in the lobby.
                let may_change = self.pass.is_some() && room.phase == Phase::Lobby;
                if room.guests != self.guests && !may_change {
                    let is_old = self.rev < GUESTS_REV && room.guests.is_empty();
                    self.fail(
                        app,
                        if is_old {
                            "This room service cannot mix editions."
                        } else {
                            "The room has other guests than this game."
                        },
                    );
                    return Ok(());
                }
                let grown =
                    (self.room.as_ref()).is_some_and(|old| old.seats.len() < room.seats.len());
                if grown {
                    self.say("", false);
                }
                if (self.room.as_ref()).is_none_or(|old| old.seats.len() != room.seats.len()) {
                    self.reported.clear(); // The seats have moved up.
                }
                // As for those who are ready: it is another match now.
                let is_same =
                    |old: &Room| old.rules == room.rules && old.seats.len() == room.seats.len();
                self.eager &= self.room.as_ref().is_some_and(is_same);
                let phase = room.phase;
                let old = self.room.replace(room);
                let entered = std::mem::take(&mut self.entering);
                self.find_returned(old, entered);
                self.follow_room();
                if entered && !self.in_match() {
                    app.router.net_lobby.show_room();
                }
                // A match may have ended while this computer was away.
                if phase == Phase::Lobby {
                    if self.uses_rollback() {
                        // An older relay ends it at once, and does not say how it went.
                        self.say("The connection was lost. The match is over.", true);
                    }
                    self.stop_match(app);
                    self.attend_unasked();
                } else if phase == Phase::Waiting {
                    self.clear_input(app);
                }
                if let Some(told) = self.told.clone().filter(|_| entered) {
                    self.send(told); // The relay counts it only once.
                }
            }
            "give" => self.gives.push(text("id").to_string()),
            "signal" if m.get("game").is_none() => {
                // Whoever says it may have come with the last message.
                self.look_around();
                if let Some(from) = m.get("from").and_then(Value::as_u64) {
                    self.direct.hear(from, text("data"));
                }
            }
            "signal" if self.is_current(m) => {
                if let Some(from) = m.get("from").and_then(Value::as_u64) {
                    self.direct.hear_in_match(from, text("data"));
                }
            }
            "prepare" => self.prepare(app, m)?,
            "ended" => {
                let result = m.get("result").and_then(Value::as_i64);
                let mode = self.room.as_ref().map_or(0, |room| room.rules.mode);
                // A page that was closed or loaded again. The relay says at which seat it was.
                let seats = self.room.as_ref().map_or(0, |room| room.seats.len());
                let gone = m.get("from").and_then(Value::as_u64);
                let gone = gone.filter(|seat| *seat < seats as u64);
                let reason = match result {
                    None => match (self.broken.take(), gone) {
                        (Some(own), _) => own,
                        (None, Some(seat)) => {
                            format!("Player {} left the match. The match is over.", seat + 1)
                        }
                        (None, None) => relay_text(text("reason")),
                    },
                    Some(1) if mode != 0 => "The stage is cleared.".into(),
                    Some(_) if mode != 0 => "The challenge is over.".into(),
                    Some(team @ 1..=4) => format!("{} team wins.", TEAMS[team as usize]),
                    Some(_) => "Nobody wins.".into(),
                };
                if self.in_match() {
                    let (frame, hash) = (self.frame, self.last_hash);
                    self.last_match = Some(MatchEnd {
                        frame,
                        hash,
                        result,
                        reason: reason.clone(),
                    });
                }
                eprintln!(
                    "[lf2-desktop] room match over at frame {}: {reason}",
                    self.frame
                );
                self.stop_match(app);
                self.say(reason, result.is_none());
                // Whoever watches now decides about the next match.
                self.unattended = false;
            }
            "history" if self.is_current(m) => {
                let target = self.game.as_ref().map_or(0, |game| game.target);
                let inputs = decode_base64(text("data")).unwrap_or_default();
                let frames = (inputs.len() / 4) as u32;
                if inputs.is_empty()
                    || !inputs.len().is_multiple_of(4)
                    || number("from") != self.frame + 1
                    || self.frame + frames > target
                {
                    return Err("The record of the match is incomplete.".into());
                }
                for keys in inputs.chunks_exact(4) {
                    if self.over {
                        break;
                    }
                    let keys = [keys[0], keys[1], keys[2], keys[3]].map(u32::from);
                    self.advance(app, self.frame + 1, keys)?;
                }
                self.sync(app);
            }
            "go" if self.is_current(m) && self.uses_rollback() => {
                // Whoever comes back hears it again, and has gone on playing.
                if app.rollback_start() {
                    self.say("", false);
                    self.told = None;
                }
            }
            // Also before the match goes on: somebody else may have been told a little earlier.
            "dgram" if self.is_current(m) && self.uses_rollback() => {
                let data = m.get("data").and_then(Value::as_array);
                for datagram in data.into_iter().flatten().filter_map(Value::as_str) {
                    // The engine leaves out what is not for this match.
                    let datagram = decode_base64(datagram).unwrap_or_default();
                    let from = number("from");
                    self.direct.came_by_relay(from.into(), datagram.len());
                    app.rollback_receive(from, &datagram);
                }
            }
            "go" if self.is_current(m) => {
                self.say("", false);
                self.set_pace(app);
                if self.over {
                    self.finish(app);
                } else {
                    let delay = self.game.as_ref().map_or(0, |game| game.delay);
                    for ahead in 1..=delay {
                        self.input(app, self.frame + ahead);
                    }
                }
            }
            "frame" if self.is_current(m) && !self.finished => {
                let mut keys = [0u32; 4];
                let sent = m.get("keys").and_then(Value::as_array);
                for (key, sent) in keys.iter_mut().zip(sent.into_iter().flatten()) {
                    *key = sent.as_u64().unwrap_or_default() as u32;
                }
                let frame = number("frame");
                if !app.online_receive(frame, keys, self.now_ms) {
                    return Err("The frames of the match came out of order.".into());
                }
                self.play(app)?;
                // The input does not wait for its frame to be played. That would make the way to
                // the relay longer.
                if !self.finished {
                    let delay = self.game.as_ref().map_or(0, |game| game.delay);
                    self.input(app, frame + delay);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// What the command line asked for: takes the fighter and the team that it named. Without a
    /// player at the keys it also gets ready, and starts the match as the host.
    fn attend_unasked(&mut self) {
        let Some(seat) = self.room.as_ref().map(|room| room.seats[room.slot].clone()) else {
            return;
        };
        if self.lack.is_some() || self.wanted.is_some() {
            return; // Its fighters are not known yet.
        }
        if let Some((fighter, team)) = self.choice.take() {
            let known = |fighter: &ObjectKey| self.catalog.find(*fighter).is_some();
            if let Some(stranger) = fighter.filter(|fighter| !known(fighter)) {
                eprintln!("[lf2-desktop] nobody in this room can be {stranger}");
            }
            let fighter = fighter.filter(known).unwrap_or(seat.fighter);
            let team = team.unwrap_or(seat.team);
            if (fighter, team) != (seat.fighter, seat.team) {
                // The relay takes the readiness back with it, and hears of the new one after it.
                self.change_seat(fighter, team);
            }
        }
        let Some(room) = self.room.as_ref().filter(|_| self.unattended) else {
            return;
        };
        if seat.stale {
            // It is no use before the relay knows that everything is here.
        } else if !seat.ready {
            self.eager = true;
            self.keep_ready();
        } else if room.slot == 0
            && room.seats.len() >= 2
            && room.seats.iter().all(|seat| seat.ready && seat.connected)
        {
            self.send(json!({"type": "start"}));
        }
    }

    /// Lets `dt_ms` pass: takes what the relay sent, steps the match with it and answers. Returns
    /// whether there is still something to do, see [`Self::end`]. Once the game has had the same
    /// time, [`Self::exchange`] is due.
    pub fn tick(&mut self, app: &mut Lf2App, dt_ms: f64) -> bool {
        self.now_ms += dt_ms.max(0.0);
        while self.end.is_none() {
            let Some(event) = self.line.as_mut().and_then(|line| line.poll()) else {
                break;
            };
            match event {
                LinkEvent::Open => self.on_open(app),
                LinkEvent::Closed if self.leave_until.is_some() => self.close(app, RoomEnd::Left),
                LinkEvent::Closed => self.on_lost(app),
                LinkEvent::Message(m) => {
                    self.last_message_ms = self.now_ms;
                    let received = self.receive(app, &m);
                    self.stop_on_error(app, received);
                }
            }
        }
        for (from, datagram) in self.direct.arrived() {
            app.rollback_receive(from as u32, &datagram);
        }
        let played = self.play(app);
        self.stop_on_error(app, played);
        if self.leaves_score_board(app) {
            if let Some(rollback) = app.rollback.as_mut() {
                rollback.pressed |= ATTACK_KEY;
            }
        }
        self.run_timers(app);
        self.look_around();
        self.speak();
        if self.end.is_none() {
            self.show(app);
        }
        self.end.is_none()
    }

    fn stop_on_error(&mut self, app: &mut Lf2App, outcome: Result<(), String>) {
        let Err(error) = outcome else {
            return;
        };
        eprintln!("[lf2-desktop] room: {error}");
        if self.in_match() {
            self.post("abort", json!({}));
            // Nothing more of it is played until the relay has ended it.
            self.finished = true;
            self.broken = Some(error.clone());
        } else {
            self.leave(app);
        }
        self.say(error, true);
    }

    fn run_timers(&mut self, app: &mut Lf2App) {
        let now = self.now_ms;
        let due = |at: &mut Option<f64>| at.is_some_and(|at| now >= at) && at.take().is_some();
        if self.end.is_some() {
            return;
        }
        if due(&mut self.leave_until) {
            // The relay frees the seat by itself when the line is gone.
            return self.close(app, RoomEnd::Left);
        }
        if due(&mut self.retry_at) {
            self.dial();
        }
        if self.line.is_some() && now >= self.next_ping_ms {
            self.next_ping_ms = now + PING_EVERY_MS;
            if now - self.last_message_ms > SILENCE_MS {
                return self.on_lost(app);
            }
            self.ping();
        }
        if due(&mut self.replay_at) && self.room.as_ref().is_some_and(|r| r.phase == Phase::Sync) {
            self.post("replay", json!({"from": self.frame + 1}));
        }
        if let Some(since) = self.loading_since {
            if !app.is_prewarming() || now - since > LOAD_WITHIN_MS {
                self.loading_since = None;
                let target = self.game.as_ref().map_or(0, |game| game.target);
                self.check(app, target);
            }
        }
        if self.escape_at.is_some_and(|at| now - at > ESCAPE_TWICE_MS) {
            self.escape_at = None;
        }
    }

    // --- the screen ---

    /// The others who have lost the connection, by the numbers at their seats.
    fn away(&self) -> Option<String> {
        let seats = self.room.iter().flat_map(|room| &room.seats).enumerate();
        let away = seats.filter(|(_, seat)| !seat.connected);
        let away: Vec<_> = away.map(|(i, _)| (i + 1).to_string()).collect();
        match away.as_slice() {
            [] => None,
            [one] => Some(format!("Player {one}")),
            [others @ .., last] => Some(format!("Players {} and {last}", others.join(", "))),
        }
    }

    /// What the player has to know during a match, above the battle.
    fn match_notice(&self) -> Option<(String, [u8; 3])> {
        if !self.in_match() {
            return None;
        }
        let phase = self.room.as_ref().map(|room| room.phase);
        let left = |until: Option<f64>| {
            until
                .map_or(0.0, |until| (until - self.now_ms) / 1000.0)
                .ceil()
        };
        let text = if self.escape_at.is_some() {
            "Press Esc again to leave the room. This ends the match.".to_string()
        } else if self.leave_until.is_some() {
            "Leaving the room...".into()
        } else if self.resume_until.is_some() {
            format!(
                "Connection lost. Trying again for {} s...",
                left(self.resume_until)
            )
        } else if let Some(away) = self.away().filter(|_| self.uses_rollback()) {
            format!("{away} lost the connection. Waiting up to 45 s...")
        } else if phase == Some(Phase::Waiting) {
            "A player lost the connection. Waiting up to 45 s...".into()
        } else if let Some(target) = self.missing() {
            format!("Catching up: frame {} of {target}", self.frame)
        } else if phase == Some(Phase::Sync) {
            "Waiting for the other players...".into()
        } else {
            return None;
        };
        let color = if self.escape_at.is_some() {
            WHITE
        } else {
            YELLOW
        };
        Some((text, color))
    }

    fn view(&self, old: &RoomView) -> Option<RoomView> {
        let room = self.shown()?;
        let (rules, mine) = (&room.rules, &room.seats[room.slot]);
        let (host, lobby, versus) = (room.slot == 0, room.phase == Phase::Lobby, rules.mode == 0);
        let team = |team: i64| match TEAMS.get(team as usize) {
            Some(name) if versus && team > 0 => (team as u8, format!("{name} team")),
            _ => (0, "Same team".into()),
        };
        let seat = |name: &str, fighter: ObjectKey, side: i64, state| {
            let (team, team_name) = team(side);
            RoomSeat {
                name: drawable(name),
                // An id that nobody has stands for the picture of somebody unknown.
                fighter: self
                    .catalog
                    .find(fighter)
                    .map_or(u32::MAX, |known| known.id),
                fighter_name: self.catalog.fighter_name(fighter),
                team,
                team_name,
                state,
                ..RoomSeat::default()
            }
        };
        let reported = |seat: usize| self.reported.get(seat).copied().flatten();
        let wanted = self.order().0;
        let players = room.seats.iter().enumerate().map(|(i, player)| {
            let state = match player {
                Seat {
                    connected: false, ..
                } => RoomSeatState::Offline,
                Seat { stale: true, .. } => RoomSeatState::Fetching,
                Seat { ready: true, .. } => RoomSeatState::Ready,
                _ => RoomSeatState::NotReady,
            };
            let is_direct = player.id.is_some_and(|id| self.direct.is_open(id));
            let gives_some = wanted.iter().any(|set| gives(&player.share, set));
            let way = match i != room.slot && player.connected {
                true if is_direct => Some(SeatWay::Direct),
                true if gives_some => Some(SeatWay::Relay),
                _ => None,
            };
            RoomSeat {
                round_trip_ms: reported(i),
                way,
                is_host: i == 0,
                is_mine: i == room.slot,
                ..seat(&player.name, player.fighter, player.team, state)
            }
        });
        let bots = (rules.bots.iter())
            .map(|bot| seat("Computer", bot.fighter, bot.team, RoomSeatState::Computer));
        let seats = players.chain(bots).collect();

        let mode = MODES.get(rules.mode as usize).copied().unwrap_or("?");
        let place = self.catalog.place_name(rules.mode, rules.map);
        let difficulty = DIFFICULTIES.iter().find(|d| d.0 == rules.difficulty);
        let difficulty = difficulty.map_or("?", |d| d.1);
        // Everybody sees everything. `open` is what this player may do something with.
        let row = |item, label: &str, value: &str, adjustable, open: bool| RoomRow {
            item,
            label: label.into(),
            value: value.into(),
            adjustable,
            locked: !(open && lobby),
        };
        let rule = |item, label, value: &str, open| row(item, label, value, true, host && open);
        // Not what is shown: the relay alone says who is ready.
        let ready = (self.room.as_ref()).is_some_and(|room| room.seats[room.slot].ready);
        let awaited = self.coming.as_ref().and_then(|coming| coming.next.as_ref());
        let ready = match awaited {
            _ if ready => "Yes".into(),
            None => "No".into(),
            Some(next) => {
                let when = if self.eager { "Soon" } else { "No" };
                format!("{when} ({}%)", percent(next))
            }
        };
        let fighter = self.catalog.fighter_name(mine.fighter);
        let place_label = if versus { "Map" } else { "Stage" };
        let way = room.way_of_syncing(self.rev);
        let rollback = way.is_ok();
        let delay = if rollback {
            // Everybody sees their own keys at once.
            "not used".into()
        } else if rules.auto {
            format!("Auto ({} frames)", rules.delay)
        } else {
            format!("{} frames", rules.delay)
        };
        let both = |english: &str, chinese: &str| self.both(english, chinese);
        let may_choose = versus && self.rev >= ROLLBACK_REV;
        let sync = if rules.rollback && may_choose {
            both("Rollback", "回滾")
        } else {
            both("Lockstep", "鎖步")
        };
        let sync_label = both("Sync", "同步方式");
        let computers = rules.bots.len().to_string();
        let guests = match room.guests.as_slice() {
            [] => both("none", "無"),
            [guest] => guest.as_str().into(),
            // Their names are at the top. There is no room for them here.
            guests => guests.len().to_string(),
        };
        let may_invite = self.pass.is_some() && self.guest_choices().len() > 1;
        let hp = rules.hp.to_string();
        let mut rows = vec![
            row(RoomItem::Fighter, "Fighter", &fighter, true, true),
            row(RoomItem::Team, "Team", &team(mine.team).1, versus, versus),
            row(RoomItem::Ready, "Ready", &ready, false, true),
            row(RoomItem::Start, "Start the match", "", false, true),
            RoomRow {
                // Always possible.
                locked: false,
                ..row(RoomItem::Leave, "Leave the room", "", false, true)
            },
            // Below the others on the left. The columns for the rules are full.
            rule(RoomItem::Computers, "Computers", &computers, true),
            rule(RoomItem::Mode, "Mode", mode, true),
            rule(RoomItem::Map, place_label, &place, rules.mode != 2),
            // The first four have the most room, which `Auto` needs.
            rule(RoomItem::Delay, "Input delay", &delay, !rollback),
            // On the last line of its column, next to which `sync_note` is.
            rule(RoomItem::Sync, &sync_label, &sync, may_choose),
            rule(RoomItem::Difficulty, "Difficulty", difficulty, true),
            rule(RoomItem::Hp, "Starting HP", &hp, true),
            rule(
                RoomItem::Guests,
                &both("Guests", "客方"),
                &guests,
                may_invite,
            ),
        ];
        rows.retain(|row| host || row.item != RoomItem::Start);
        // Only a versus match looks at the health.
        rows.retain(|row| versus || row.item != RoomItem::Hp);
        if let Some(lack) = &self.lack {
            rows = self.rows_about(lack);
        }

        let everybody = room.seats.len() >= 2 && room.seats.iter().all(|s| s.ready && s.connected);
        let mut others = room.seats.iter().enumerate();
        let stale = others.find(|(i, seat)| seat.stale && *i != room.slot);
        let hint = if !self.open {
            let left = self
                .resume_until
                .map_or(0.0, |until| (until - self.now_ms) / 1000.0);
            format!("Connection lost. Trying again for {} s...", left.ceil())
        } else if let Some(lack) = &self.lack {
            match lack.agreed {
                true if lack.progress.trouble.is_empty() => "Getting the files...".into(),
                true => lack.progress.trouble.clone(),
                false if self.changing => "You need these files to bring them along.".into(),
                false => "You need these files to play here.".into(),
            }
        } else if !lobby {
            "A match is running.".into()
        } else if let Some(text) = self.coming.as_ref().and_then(Coming::text) {
            text
        } else if room.seats.len() < 2 {
            "Tell your friends the room number and the address.".into()
        } else if let Some((seat, _)) = stale {
            format!("Player {} has to get files first.", seat + 1)
        } else if !everybody {
            "Everybody has to get ready. Changed rules undo it.".into()
        } else if host {
            "Everybody is ready.".into()
        } else {
            "Waiting for the host to start.".into()
        };
        let editions: Vec<Edition> = [self.edition].into_iter().chain(room.guests).collect();
        let round_trip = match spread(&self.trips) {
            Some((middle, most)) if middle < most => format!("  {middle}-{most} ms"),
            Some((middle, _)) => format!("  {middle} ms"),
            None => String::new(),
        };
        let (notice, notice_is_error) = if self.notice.is_empty() || !self.open {
            (hint, false)
        } else {
            (self.notice.clone(), self.notice_is_error)
        };
        Some(RoomView {
            title: format!("ROOM {}", room.code),
            detail: format!("{}{round_trip}", names(&editions, " + ")),
            seats,
            rows,
            cursor: old.cursor,
            sync_note: match self.lack {
                Some(_) => String::new(),
                None => way.err().unwrap_or_default(),
            },
            progress: (self.lack.as_ref()).and_then(|lack| {
                let Progress { have, all, .. } = lack.progress;
                (lack.agreed && all > 0).then(|| (have as u64 * 1000 / all as u64) as u32)
            }),
            notice,
            notice_is_error,
        })
    }

    /// A label in both languages, as on the page above, unless the sheets of the edition are
    /// English.
    fn both(&self, english: &str, chinese: &str) -> String {
        if self.catalog.edition == Edition::Ntsd {
            english.to_string()
        } else {
            format!("{english} ({chinese})")
        }
    }

    /// What there is to do and to see as long as the room cannot be loaded.
    fn rows_about(&self, lack: &Lack) -> Vec<RoomRow> {
        let row = |item, label: String, value: String| RoomRow {
            item,
            label,
            value,
            adjustable: false,
            locked: !matches!(item, RoomItem::Fetch | RoomItem::Cancel | RoomItem::Leave),
        };
        let sets = lack.sets.iter().map(|set| match set {
            ShareSet::Edition(edition) => edition.clone(),
            ShareSet::Guest(edition) => format!("{edition} fighters"),
        });
        let sets: Vec<String> = sets.collect();
        let missing = row(
            RoomItem::Missing,
            self.both("Missing", "缺少"),
            sets.join(", "),
        );
        let cancel = row(RoomItem::Cancel, "Do without them".into(), String::new());
        let leave = row(RoomItem::Leave, "Leave the room".into(), String::new());
        // Only the host has the choice. The others play what the room plays.
        let actions = self.changing.then_some(cancel).into_iter().chain([leave]);
        let progress = self.both("Progress", "進度");
        if !lack.agreed {
            let size: u32 = lack.sets.iter().map(size_of).sum();
            let fetch = row(
                RoomItem::Fetch,
                self.both("Get files", "取得檔案"),
                String::new(),
            );
            let size = format!("about {size} MB");
            let size = row(RoomItem::Progress, self.both("Size", "大小"), size);
            return [fetch]
                .into_iter()
                .chain(actions)
                .chain([missing, size])
                .collect();
        }
        let come = match lack.progress.all {
            0 => "looking for them".into(),
            _ => size_text(&lack.progress),
        };
        let left = lack.progress.seconds_left();
        let left = left.map_or_else(|| "not known yet".into(), time_text);
        let left = row(RoomItem::TimeLeft, self.both("Time left", "剩餘時間"), left);
        let come = row(RoomItem::Progress, progress, come);
        actions.chain([missing, come, left]).collect()
    }

    /// Brings the lobby of the room and the notice above the battle up to date.
    fn show(&self, app: &mut Lf2App) {
        let notice = self.match_notice();
        let ways = std::array::from_fn(|seat| self.direct.way_in_match(seat as u64));
        let view = self.view(&app.router.net_lobby.room);
        if app.room_notice != notice {
            app.room_notice = notice;
            app.request_redraw();
        }
        if app.room_ways != ways {
            app.room_ways = ways;
            app.request_redraw();
        }
        if let Some(view) = view.filter(|view| *view != app.router.net_lobby.room) {
            app.router.net_lobby.room = view;
            if app.router.scene == SceneId::NetLobby {
                app.request_redraw();
            }
        }
    }
}

impl Drop for RoomClient {
    fn drop(&mut self) {
        self.direct.leave();
        // The window was closed, for example. The others need not wait 45 seconds for this seat.
        if self.room.is_some() && self.leave_until.is_none() {
            self.send(json!({"type": "leave"}));
            if let Some(line) = self.line.as_mut().filter(|_| self.open) {
                line.finish();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::net::Ipv4Addr;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use lf2_app::NetLobbyState;
    use lf2_core::constants::Edition;
    use lf2_data::guest_path;
    use lf2_golden::assets::synthetic_vfs;
    use lf2_render::RenderCommand;
    use lf2_testkit::wait::poll_until;

    use super::*;

    /// Both ends of a line that only delivers what a test puts on it.
    #[derive(Default)]
    struct Wire {
        down: VecDeque<LinkEvent>,
        up: Vec<Value>,
        /// How often the client has dialled.
        calls: u32,
    }

    struct WireEnd(Rc<RefCell<Wire>>);

    impl RoomLine for WireEnd {
        fn poll(&mut self) -> Option<LinkEvent> {
            self.0.borrow_mut().down.pop_front()
        }

        fn send(&mut self, message: &Value) {
            self.0.borrow_mut().up.push(message.clone());
        }
    }

    /// A computer with a client that asked for a seat, and the relay's end of its line.
    struct Seated {
        app: Lf2App,
        client: RoomClient,
        wire: Rc<RefCell<Wire>>,
    }

    const CODE: &str = "123456";
    const DAVIS: i64 = 11;

    fn vanilla(id: u32) -> ObjectKey {
        let edition = Edition::Vanilla;
        ObjectKey { edition, id }
    }

    fn app(edition: Edition) -> Lf2App {
        app_with_guests(edition, "")
    }

    /// Everybody of the small edition is there once more for each of the guests.
    fn app_with_guests(edition: Edition, guests: &str) -> Lf2App {
        let mut app = Lf2App::new(edition, false);
        app.vfs = synthetic_vfs();
        bring(&mut app, guests);
        app.set_gpu_drawing(true);
        app.router.change_scene(SceneId::NetLobby, None);
        app.router.net_lobby.state = NetLobbyState::RoomConnecting;
        app
    }

    fn bring(app: &mut Lf2App, guests: &str) {
        for guest in guests.split(',').filter_map(Edition::from_key) {
            for (path, bytes) in synthetic_vfs().iter() {
                app.vfs.write_file(&guest_path(guest, path), bytes);
            }
        }
        app.set_guests(guests);
        assert!(app.load_edition_internal(app.edition(), false) > 0);
    }

    impl Seated {
        fn asking(code: &str) -> Self {
            Self::asking_with(code, "")
        }

        fn asking_with(code: &str, guests: &str) -> Self {
            Self::asking_for(Edition::Vanilla, code, guests)
        }

        fn asking_for(edition: Edition, code: &str, guests: &str) -> Self {
            let app = app_with_guests(edition, guests);
            let wire = Rc::new(RefCell::new(Wire::default()));
            let theirs = Rc::clone(&wire);
            let connect: Connect = Box::new(move |address| {
                assert_eq!(address, "relay.test");
                theirs.borrow_mut().calls += 1;
                Box::new(WireEnd(Rc::clone(&theirs)))
            });
            let client = RoomClient::enter_through(&app, "relay.test", code, "Tester", connect);
            let mut seated = Self {
                app,
                client: client.unwrap(),
                wire,
            };
            seated.event(LinkEvent::Open);
            seated
        }

        /// In room [`CODE`] as the second player, behind a host on the web page.
        fn joined() -> Self {
            let mut seated = Self::asking(CODE);
            seated.relay(json!({"type": "found", "edition": "vanilla", "code": CODE}));
            seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE}));
            seated.relay(room("lobby", DAVIS, false));
            seated.sent();
            seated
        }

        /// The player agrees to be called without the relay, which is at this computer.
        fn reachable(mut self) -> Self {
            let direct = self.client.direct_mut();
            direct.is_on = true;
            direct.set_relay(Some(Ipv4Addr::LOCALHOST.into()), None);
            self
        }

        fn event(&mut self, event: LinkEvent) {
            self.wire.borrow_mut().down.push_back(event);
            self.pass(0.0);
        }

        fn relay(&mut self, message: Value) {
            self.event(LinkEvent::Message(message));
        }

        /// Lets time pass for the client and the game.
        fn pass(&mut self, ms: f64) -> bool {
            let alive = self.client.tick(&mut self.app, ms);
            self.app.tick_with_dt_ms(ms);
            self.client.exchange(&mut self.app);
            alive
        }

        /// The line breaks and is made again. Returns how the client asks for its seat.
        fn lose_line(&mut self) -> Value {
            self.event(LinkEvent::Closed);
            self.call_again()
        }

        fn call_again(&mut self) -> Value {
            self.pass(RETRY_AFTER_MS);
            assert_eq!(self.sent(), [] as [Value; 0], "nobody is there to hear it");
            self.event(LinkEvent::Open);
            self.sent().remove(0)
        }

        /// The relay gives the seat back while the match is in `phase`.
        fn take_seat_again(&mut self, phase: &str, slot: usize) {
            self.relay(json!({"type": "seat", "ticket": "second", "code": CODE, "rev": 5}));
            self.relay(rollback_room(phase, slot));
            if phase == "playing" {
                self.relay(game("go", json!({"frame": 0})));
            }
        }

        /// What the client told the relay since the last call, other than datagrams.
        fn told(&mut self) -> Vec<Value> {
            let mut told = self.sent();
            told.retain(|message| message["type"] != "dgram");
            told
        }

        /// Plays on until the match is at `frame`. One frame of time may bring none of the match, as
        /// the engine corrects its speed.
        fn play_to(&mut self, frame: u64) {
            for _ in 0..2 * frame {
                if self.app.world.tick_count < frame {
                    self.pass(33.0);
                }
            }
            assert_eq!(self.app.world.tick_count, frame);
        }

        /// What the client sent since the last call, without the pings.
        fn sent(&mut self) -> Vec<Value> {
            let sent = std::mem::take(&mut self.wire.borrow_mut().up);
            sent.into_iter().filter(|m| m["type"] != "ping").collect()
        }

        fn view(&self) -> &RoomView {
            &self.app.router.net_lobby.room
        }

        fn mine(&self) -> &RoomSeat {
            let mine = self.view().seats.iter().find(|seat| seat.is_mine);
            mine.expect("a seat of our own")
        }

        fn row(&self, item: RoomItem) -> &RoomRow {
            let row = self.view().rows.iter().find(|row| row.item == item);
            row.unwrap_or_else(|| panic!("there is no line for {item:?}"))
        }

        /// Sets a match up and answers the client's check with the start.
        fn start_match(&mut self, frame: u32, epoch: i64) -> Value {
            self.relay(room("sync", DAVIS, true));
            let slots = [7 | 1 << 16, DAVIS as u32 | 2 << 16];
            self.relay(json!({
                "type": "prepare", "game": "match", "epoch": epoch, "seed": 77, "frame": frame,
                "config": rules(), "slots": slots, "slot": 1,
            }));
            let mut sent = Vec::new();
            for _ in 0..2000 {
                sent.extend(self.sent());
                if sent.iter().any(|m| m["type"] == "check") {
                    break;
                }
                self.pass(5.0);
            }
            sent.pop().expect("a check before the match goes on")
        }
    }

    /// What the player may do something with.
    fn open_items(view: &RoomView) -> Vec<RoomItem> {
        let open = view.rows.iter().filter(|row| !row.locked);
        open.map(|row| row.item).collect()
    }

    fn rules() -> Value {
        json!({"mode": 0, "map": 2, "difficulty": 1, "delay": 3, "bots": []})
    }

    /// The room as the relay tells it to the second seat. The name of the host is not ASCII.
    fn room(phase: &str, fighter: i64, ready: bool) -> Value {
        json!({
            "type": "room", "code": CODE, "edition": "vanilla", "config": rules(), "phase": phase, "slot": 1,
            "players": [
                {"name": "\u{623f}\u{4e3b}", "team": 1, "fighter": 7, "ready": true, "connected": true},
                {"name": "Tester", "team": 2, "fighter": fighter, "ready": ready, "connected": true},
            ],
        })
    }

    fn game(kind: &str, fields: Value) -> Value {
        let mut message = json!({"type": kind, "game": "match", "epoch": 1});
        for (key, value) in fields.as_object().unwrap() {
            message[key] = value.clone();
        }
        message
    }

    #[test]
    fn a_seat_is_asked_for_with_the_build_that_the_engine_gives() {
        let mut seated = Seated::asking(CODE);
        let lookup = json!({"v": 1, "type": "lookup", "code": CODE});
        assert_eq!(seated.sent(), [lookup], "first the edition of the room");
        seated.relay(json!({"type": "found", "edition": "vanilla", "code": CODE}));
        let build = seated.app.online_build();
        assert_eq!(build.len(), 64);
        let join = json!({
            "v": 1, "type": "join", "code": CODE, "edition": "vanilla", "build": build,
            "name": "Tester", "fighter": 1, "rb": lf2_app::ROLLBACK_RULES, "hold": 1, "files": 1,
        });
        assert_eq!(seated.sent(), [join]);
        assert_eq!(
            seated.app.router.net_lobby.state,
            NetLobbyState::RoomConnecting
        );

        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE}));
        seated.relay(room("lobby", 1, false));
        assert_eq!(seated.app.router.net_lobby.state, NetLobbyState::Room);
        assert_eq!(seated.client.code(), Some(CODE));
        let view = seated.view();
        assert_eq!(
            (view.title.as_str(), view.detail.as_str()),
            ("ROOM 123456", "vanilla")
        );
        let host = RoomSeat {
            name: "??".into(),
            fighter: 7,
            fighter_name: "Firen".into(),
            team: 1,
            team_name: "Red team".into(),
            state: RoomSeatState::Ready,
            round_trip_ms: None,
            way: None,
            is_host: true,
            is_mine: false,
        };
        let mine = RoomSeat {
            name: "Tester".into(),
            fighter: 1,
            fighter_name: seated.client.catalog.fighter_name(vanilla(1)),
            team: 2,
            team_name: "Blue team".into(),
            state: RoomSeatState::NotReady,
            round_trip_ms: None,
            way: None,
            is_host: false,
            is_mine: true,
        };
        assert_eq!(view.seats, [host, mine]);
        let guest = [
            RoomItem::Fighter,
            RoomItem::Team,
            RoomItem::Ready,
            RoomItem::Leave,
        ];
        assert_eq!(open_items(view), guest, "the rules are the host's");
        assert_eq!(seated.row(RoomItem::Mode).value, "Versus");
        assert_eq!(seated.row(RoomItem::Delay).value, "3 frames");
        assert!(view.rows.iter().all(|row| row.item != RoomItem::Start));

        // A new room instead: the rules of the web page, and the first fighter.
        let mut host = Seated::asking("");
        let create = &host.sent()[0];
        assert_eq!(create["type"], "create");
        let mut config = rules();
        config["hp"] = 500.into();
        config["auto"] = true.into();
        config["rollback"] = true.into();
        assert_eq!(create["config"], config);
        assert_eq!(create["rb"], lf2_app::ROLLBACK_RULES);
        assert_eq!(
            (&create["build"], &create["fighter"]),
            (&json!(build), &json!(1))
        );
    }

    #[test]
    fn the_others_only_hear_how_to_call_this_computer_if_the_player_agrees() {
        let mut seated = Seated::joined();
        assert_eq!(seated.lose_line().get("rtc"), None);
        seated.client.direct_mut().is_on = true;
        let resume = seated.lose_line();
        assert_eq!(
            (&resume["type"], &resume["rtc"]),
            (&json!("resume"), &json!(RTC))
        );
    }

    #[test]
    fn changes_stay_on_the_screen_until_the_relay_has_answered_them() {
        let mut seated = Seated::joined();
        let fighter = |seated: &Seated| seated.row(RoomItem::Fighter).value.clone();
        assert_eq!(fighter(&seated), "Davis");
        seated
            .client
            .command(&mut seated.app, RoomItem::Fighter, -1);
        seated.client.command(&mut seated.app, RoomItem::Team, 1);
        let select =
            |fighter: i64, team: i64| json!({"type": "select", "fighter": fighter, "team": team});
        assert_eq!(seated.sent(), [select(10, 2), select(10, 3)]);

        // The answer to the first change says nothing of the second one yet.
        let mut answer = room("lobby", 10, false);
        seated.relay(answer.clone());
        seated.relay(json!({"type": "pong", "time": 0}));
        seated.relay(json!({"type": "pong", "time": 0}));
        assert_eq!(fighter(&seated), "Woody");
        assert_eq!(seated.row(RoomItem::Team).value, "Green team");
        let mine = seated.mine();
        assert_eq!((mine.fighter, mine.team), (10, 3), "the picture follows");
        assert_eq!(mine.fighter_name, "Woody");
        seated
            .client
            .command(&mut seated.app, RoomItem::Fighter, -1);
        assert_eq!(seated.sent(), [select(9, 3)], "the team is not lost");

        // The relay turns the last change down: its word counts once it has answered.
        answer["players"][1]["team"] = 3.into();
        seated.relay(answer);
        seated.relay(json!({"type": "pong", "time": 0}));
        seated.relay(json!({"type": "error", "error": "选角或队伍无效"}));
        seated.relay(json!({"type": "pong", "time": 0}));
        assert_eq!(fighter(&seated), "Woody");
        assert_eq!(
            seated.view().notice,
            "The service refused the fighter or the team."
        );
        assert!(seated.view().notice_is_error);

        // Only the host may change the rules, and nobody anything during a match.
        seated.client.command(&mut seated.app, RoomItem::Mode, 1);
        seated.client.command(&mut seated.app, RoomItem::Start, 1);
        seated.client.command(&mut seated.app, RoomItem::Ready, 1);
        assert_eq!(seated.sent(), [json!({"type": "ready", "ready": true})]);
        seated.relay(room("playing", 10, true));
        seated.client.command(&mut seated.app, RoomItem::Fighter, 1);
        assert_eq!(seated.sent(), [] as [Value; 0]);
    }

    #[test]
    fn the_host_changes_the_rules_as_a_whole() {
        let mut seated = Seated::asking("");
        let mut state = room("lobby", 7, false);
        state["slot"] = 0.into();
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE}));
        seated.relay(state);
        seated.sent();
        fn change(seated: &mut Seated, item: RoomItem, step: i32) -> (Option<Value>, String) {
            seated.client.command(&mut seated.app, item, step);
            seated.pass(0.0);
            let config = seated.sent().pop().map(|sent| sent["config"].clone());
            (config, seated.row(item).value.clone())
        }
        // The relay of these tests is older than the choice of the health and names none. This
        // client names the original's, which is what the relay meant. Nor does it find a delay.
        let with = |key: &str, value: Value| {
            let mut config = rules();
            config["hp"] = 500.into();
            config["auto"] = false.into();
            config[key] = value;
            Some(config)
        };
        assert_eq!(
            change(&mut seated, RoomItem::Delay, 1),
            (with("delay", 4.into()), "4 frames".into())
        );
        assert_eq!(
            change(&mut seated, RoomItem::Delay, -9).1,
            "1 frames",
            "not below one"
        );
        assert_eq!(change(&mut seated, RoomItem::Delay, -1).0, None);
        assert_eq!(change(&mut seated, RoomItem::Difficulty, 1).1, "Difficult");
        assert_eq!(change(&mut seated, RoomItem::Difficulty, 1).1, "Crazy");
        assert_eq!(change(&mut seated, RoomItem::Difficulty, 1).1, "Easy");
        assert_eq!(change(&mut seated, RoomItem::Map, 1).0.unwrap()["map"], 3);

        // The health that the fighters start with, around the four choices.
        assert_eq!(seated.row(RoomItem::Hp).value, "500");
        for (step, health) in [
            (1, 1000),
            (1, 2000),
            (1, 5000),
            (1, 500),
            (-1, 5000),
            (-1, 2000),
        ] {
            let (config, shown) = change(&mut seated, RoomItem::Hp, step);
            assert_eq!(config.unwrap()["hp"], health);
            assert_eq!(shown, health.to_string());
        }

        // Computers are on the other side in a versus match, and on ours in a stage.
        let bots = change(&mut seated, RoomItem::Computers, 1).0.unwrap()["bots"].clone();
        assert_eq!(bots, json!([{"fighter": 1, "team": 2}]));
        for _ in 0..7 {
            change(&mut seated, RoomItem::Computers, 1);
        }
        assert_eq!(
            change(&mut seated, RoomItem::Computers, 1),
            (None, "6".into()),
            "eight seats in all"
        );
        let (config, mode) = change(&mut seated, RoomItem::Mode, 1);
        assert_eq!(
            (config.unwrap()["map"].clone(), mode.as_str()),
            (json!(0), "Stage")
        );
        assert_eq!(seated.row(RoomItem::Map).label, "Stage");
        assert_eq!(seated.row(RoomItem::Map).value, "Stage 1-1");
        // A stage does not look at the health, so there is nothing to choose.
        let room = &seated.app.router.net_lobby.room;
        assert!(room.rows.iter().all(|row| row.item != RoomItem::Hp));
        assert!(
            seated.row(RoomItem::Team).locked,
            "everybody is on one side"
        );
        assert_eq!(change(&mut seated, RoomItem::Mode, 1).0.unwrap()["map"], 50);
        assert_eq!(
            change(&mut seated, RoomItem::Map, 1),
            (None, "Endless waves".into())
        );
        seated.client.command(&mut seated.app, RoomItem::Start, 1);
        assert_eq!(seated.sent(), [json!({"type": "start"})]);
    }

    #[test]
    fn the_seats_show_everybody_and_the_computers() {
        let mut seated = Seated::joined();
        let mut state = room("lobby", DAVIS, true);
        state["config"]["bots"] = json!([{"fighter": 8, "team": 4}, {"fighter": 1, "team": 2}]);
        state["players"][0]["connected"] = false.into();
        seated.relay(state.clone());
        let shown = |seated: &Seated| {
            let seats = seated.view().seats.iter();
            seats
                .map(|seat| (seat.name.clone(), seat.fighter, seat.team, seat.state))
                .collect::<Vec<_>>()
        };
        let computer = |fighter, team| {
            let state = RoomSeatState::Computer;
            ("Computer".to_string(), fighter, team, state)
        };
        let versus = [
            ("??".to_string(), 7, 1, RoomSeatState::Offline),
            ("Tester".to_string(), 11, 2, RoomSeatState::Ready),
            computer(8, 4),
            computer(1, 2),
        ];
        assert_eq!(shown(&seated), versus);

        // On a stage nobody has a team of their own, whatever they chose before.
        state["config"]["mode"] = 1.into();
        state["config"]["map"] = 0.into();
        seated.relay(state.clone());
        assert!(shown(&seated).iter().all(|seat| seat.2 == 0));
        assert_eq!(seated.mine().team_name, "Same team");

        // The way out is all that is left while a match is set up, and everything else comes back.
        assert_eq!(
            open_items(seated.view()),
            [RoomItem::Fighter, RoomItem::Ready, RoomItem::Leave]
        );
        state["phase"] = "sync".into();
        seated.relay(state.clone());
        assert_eq!(open_items(seated.view()), [RoomItem::Leave]);

        // Whoever moves up to the first seat gets to change the rules.
        state["phase"] = "lobby".into();
        state["config"]["mode"] = 0.into();
        state["slot"] = 0.into();
        state["players"].as_array_mut().unwrap().remove(0);
        seated.relay(state);
        assert!(seated.mine().is_host);
        let host = [
            RoomItem::Fighter,
            RoomItem::Team,
            RoomItem::Ready,
            RoomItem::Start,
            RoomItem::Leave,
            RoomItem::Computers,
            RoomItem::Mode,
            RoomItem::Map,
            RoomItem::Delay,
            RoomItem::Difficulty,
            RoomItem::Hp,
        ];
        assert_eq!(open_items(seated.view()), host);
    }

    /// Everything that can be chosen, with the real pictures and names of all editions and of guests.
    #[test]
    #[ignore = "needs dist/"]
    fn every_fighter_and_place_of_the_editions_fits_on_the_screen_of_a_room() {
        use lf2_core::GUEST_ID_SPAN;
        use lf2_testkit::dist::DistDir;
        let dist = DistDir::locate();
        let alone = Edition::ALL.map(|edition| (edition, None));
        let together = [
            (Edition::Kate3, Some(Edition::Ntsd)),
            (Edition::Ntsd, Some(Edition::Kate3)),
        ];
        for (edition, guest) in alone.into_iter().chain(together) {
            let mut app = Lf2App::new(edition, false);
            app.vfs = dist.load_vfs(edition, &["bmp", "dat", "txt"]);
            if let Some(guest) = guest {
                dist.load_guest_into(guest, &["bmp", "dat", "txt"], &mut app.vfs);
                app.set_guests(guest.as_str());
            }
            assert!(app.load_edition_internal(edition, false) > 0);
            let catalog = Catalog::read(&app).unwrap();
            let is_guest = |choice: &&Choice| choice.id >= GUEST_ID_SPAN;
            let guests = catalog.fighters.iter().filter(is_guest).count();
            assert_eq!(
                guests > 9,
                guest.is_some(),
                "{guests} guests of {edition:?}"
            );
            for Choice { id, name, .. } in &catalog.fighters {
                let entry = app.roster().iter().find(|entry| entry.id == *id);
                let face = &entry.expect("a fighter of the roster").head_f;
                assert!(app.vfs.exists(face), "{edition:?} {name}: {face}");
                assert!(name.len() <= 12, "{edition:?}: {name} hits the arrows");
            }
            for mode in 0..3 {
                for place in catalog.places(mode) {
                    // "Stage: < Endless waves >" in 296 pixels, 8 of them for a character.
                    let name = catalog.place_name(mode, place);
                    assert!(name.len() <= 24, "{edition:?}: {name}");
                }
            }
        }
    }

    #[test]
    fn a_match_runs_on_the_frames_of_the_relay_and_is_compared_with_the_others() {
        let mut seated = Seated::joined();
        let check = seated.start_match(0, 1);
        assert!(seated.app.online.active);
        assert_eq!(seated.app.online.local, 1);
        assert_ne!(seated.app.router.scene, SceneId::NetLobby);
        let hash = seated.app.online_hash();
        assert_eq!(check, game("check", json!({"frame": 0, "hash": hash})));
        assert_eq!(
            seated.app.room_notice.as_ref().unwrap().0,
            "Waiting for the other players..."
        );

        // The buttons are sent three frames ahead, as the rules of the room say.
        seated.relay(room("playing", DAVIS, true));
        seated.relay(game("go", json!({"frame": 0})));
        assert_eq!(seated.app.room_notice, None);
        let input = |frame: u32, keys: u32| game("input", json!({"frame": frame, "keys": keys}));
        assert_eq!(seated.sent(), [input(1, 0), input(2, 0), input(3, 0)]);

        // The second seat plays with the keys of the first player on this computer.
        let right = seated.app.router.control_cfg.players[0].keys[4] as u8;
        seated.app.send_vk_down(right);
        let x = |seated: &Seated| seated.app.world.pool.slots[1].x;
        let before = x(&seated);
        for frame in 1..=60 {
            seated.relay(game("frame", json!({"frame": frame, "keys": [0, 0x10]})));
            let mut sent = seated.sent();
            assert_eq!(sent.pop().unwrap(), input(frame + 3, 0x10), "frame {frame}");
            if frame == 60 {
                let hash = seated.app.online_hash();
                assert_eq!(sent, [game("check", json!({"frame": 60, "hash": hash}))]);
            } else {
                assert_eq!(sent, [] as [Value; 0]);
            }
        }
        assert_eq!(seated.app.online.frame, 60);
        assert!(
            x(&seated) > before,
            "the fighter of the second seat walked to the right"
        );

        // Messages of another match or of an earlier run of this one do not count.
        seated.relay(
            json!({"type": "frame", "game": "other", "epoch": 1, "frame": 61, "keys": [0, 0]}),
        );
        seated.relay(
            json!({"type": "frame", "game": "match", "epoch": 0, "frame": 61, "keys": [0, 0]}),
        );
        assert_eq!(seated.app.online.frame, 60);

        // The match pauses for a player who is gone.
        let mut waiting = room("waiting", DAVIS, true);
        waiting["players"][0]["connected"] = false.into();
        seated.relay(waiting);
        let notice = seated.app.room_notice.clone().unwrap().0;
        assert_eq!(
            notice,
            "A player lost the connection. Waiting up to 45 s..."
        );

        seated.relay(json!({"type": "ended", "reason": "对局结束", "result": 2}));
        seated.relay(room("lobby", DAVIS, false));
        assert!(!seated.app.online.active);
        assert_eq!(seated.app.router.scene, SceneId::NetLobby);
        assert_eq!(seated.app.router.net_lobby.state, NetLobbyState::Room);
        assert_eq!(seated.view().notice, "Blue team wins.");
        let over = seated.client.last_match().unwrap();
        assert_eq!((over.frame, over.result), (60, Some(2)));
        assert_eq!(over.hash, hash_of_last_check(&seated));
    }

    fn hash_of_last_check(seated: &Seated) -> u32 {
        seated.client.last_hash
    }

    #[test]
    fn the_fighters_start_with_the_health_that_the_room_names() {
        let health = |seated: &Seated| {
            let world = &seated.app.world;
            let fighters = world.starters().map(|slot| &world.pool.slots[slot]);
            fighters
                .map(|f| (f.hp, f.dark_hp, f.max_hp))
                .collect::<Vec<_>>()
        };
        let prepare = |game: &str, config: Value| {
            let slots = [7 | 1 << 16, DAVIS as u32 | 2 << 16];
            json!({
                "type": "prepare", "game": game, "epoch": 1, "seed": 77, "frame": 0,
                "config": config, "slots": slots, "slot": 1,
            })
        };
        let mut seated = Seated::joined();
        seated.relay(room("sync", DAVIS, true));
        let mut config = rules();
        config["hp"] = 2000.into();
        seated.relay(prepare("first", config.clone()));
        assert!(seated.app.online.active);
        assert_eq!(health(&seated), [(2000, 2000, 2000); 2]);

        // A relay older than the choice names none, which is the original's 500.
        seated.relay(prepare("second", rules()));
        assert_eq!(health(&seated), [(500, 500, 500); 2]);

        // What this build does not know cannot be played, and the lobby says so.
        config["hp"] = 700.into();
        seated.relay(prepare("third", config));
        let lobby = &seated.app.router.net_lobby;
        let said = [&lobby.status_msg, &lobby.room.notice];
        assert!(
            said.iter().any(|text| text.contains("that much health")),
            "{said:?}"
        );
    }

    /// A seat of a relay that says this of itself.
    fn joined_with(rev: u64) -> Seated {
        let mut seated = Seated::joined();
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE, "rev": rev}));
        seated
    }

    /// A seat of a relay that takes the comparison of a state later, so that frames can wait.
    fn joined_paced() -> Seated {
        joined_with(2)
    }

    #[test]
    fn a_match_is_played_evenly_and_the_buttons_do_not_wait_for_it() {
        let mut seated = joined_paced();
        seated.start_match(0, 1);
        seated.relay(room("playing", DAVIS, true));
        seated.relay(game("go", json!({"frame": 0})));
        assert_eq!(seated.sent().len(), 3);
        let frame = |frame: u32| game("frame", json!({"frame": frame, "keys": [0, 0x10]}));
        let kinds = |sent: &[Value]| -> Vec<(String, u64)> {
            let kind = |m: &Value| {
                (
                    m["type"].as_str().unwrap().into(),
                    m["frame"].as_u64().unwrap(),
                )
            };
            sent.iter().map(kind).collect()
        };
        let mut next = 0;
        while next < 57 {
            next += 1;
            seated.relay(frame(next));
            assert_eq!(seated.app.online.frame, next, "even frames do not wait");
            seated.pass(33.0);
        }
        seated.sent();

        // Four at once: one is played, and the last one waits for two frames. All are answered.
        for next in 58..=61 {
            let message = LinkEvent::Message(frame(next));
            seated.wire.borrow_mut().down.push_back(message);
        }
        seated.pass(0.0);
        assert_eq!(seated.app.online.frame, 59);
        let answers = [61, 62, 63, 64].map(|frame| ("input".to_string(), frame));
        assert_eq!(kinds(&seated.sent()), answers);
        seated.pass(32.0);
        assert_eq!(seated.app.online.frame, 59);
        // The state is compared right after the frame that it belongs to.
        seated.pass(1.0);
        let hash = seated.app.online_hash();
        let check = game("check", json!({"frame": 60, "hash": hash}));
        assert_eq!(seated.sent(), [check]);

        // Before a break is made up for, what was waiting is played.
        assert_eq!(seated.app.online.frame, 60);
        seated.relay(json!({
            "type": "prepare", "game": "match", "epoch": 2, "seed": 77, "frame": 61,
            "config": rules(), "slots": [7 | 1 << 16, DAVIS as u32 | 2 << 16], "slot": 1,
        }));
        assert_eq!(seated.app.online.frame, 61);
        seated.pass(5.0);
        let mut check = game(
            "check",
            json!({"frame": 61, "hash": seated.app.online_hash()}),
        );
        check["epoch"] = 2.into();
        assert_eq!(seated.sent(), [check]);
    }

    #[test]
    fn frames_do_not_wait_for_an_older_relay_or_without_a_player() {
        for unattended in [false, true] {
            let mut seated = if unattended {
                joined_paced()
            } else {
                Seated::joined()
            };
            seated.start_match(0, 1);
            seated.client.set_unattended(unattended);
            seated.relay(game("go", json!({"frame": 0})));
            for frame in 1..=10 {
                seated.relay(game("frame", json!({"frame": frame, "keys": [0, 0]})));
                assert_eq!(seated.app.online.frame, frame);
            }
        }
    }

    #[test]
    fn nothing_is_sent_or_played_after_the_result() {
        let mut seated = joined_paced();
        seated.start_match(0, 1);
        seated.relay(game("go", json!({"frame": 0})));
        seated.app.world.pool.slots[0].hp = 0;
        let mut sent = Vec::new();
        let mut frame = 0;
        while seated.app.online.result == 0 {
            assert!(frame < 2000, "the match does not end");
            // Always two on the way, like behind a line that was slow once.
            frame += 1;
            seated.relay(game("frame", json!({"frame": frame, "keys": [0, 0]})));
            if frame > 2 {
                seated.pass(33.0);
            }
            sent.extend(seated.sent());
        }
        let last = seated.app.online.frame;
        let hash = seated.app.online_hash();
        let finish = json!({"frame": last, "hash": hash, "result": 2});
        assert_eq!(sent.pop(), Some(game("finish", finish)));
        for later in frame + 1..frame + 4 {
            seated.relay(game("frame", json!({"frame": later, "keys": [0, 0]})));
            seated.pass(33.0);
        }
        assert_eq!(seated.sent(), [] as [Value; 0]);
        assert_eq!(seated.app.online.frame, last);
    }

    #[test]
    fn a_line_that_breaks_around_the_last_frame_does_not_cost_the_result() {
        // `epoch` counts how often the match was put together.
        let of = |epoch: i64, kind: &str, fields: Value| {
            let mut message = game(kind, fields);
            message["epoch"] = epoch.into();
            message
        };
        let begin = || {
            let mut seated = joined_paced();
            seated.start_match(0, 1);
            seated.relay(game("go", json!({"frame": 0})));
            // The first player is beaten, and nobody answers the score board.
            seated.app.world.pool.slots[0].hp = 0;
            seated
        };
        let mut first = begin();
        let mut frame = 0;
        while first.app.online.result == 0 {
            assert!(frame < 2000, "the match does not end");
            frame += 1;
            first.relay(game("frame", json!({"frame": frame, "keys": [0, 0]})));
            first.pass(33.0);
        }
        let last = first.app.online.frame;
        let hash = first.app.online_hash();
        let result = json!({"frame": last, "hash": hash, "result": 2});
        assert_eq!(first.sent().pop(), Some(game("finish", result.clone())));

        // The relay had been a few frames ahead when the line of the other one broke. Everybody is
        // where the relay is, as far as there is anything to play. This can happen again.
        let ahead = last + 5;
        for epoch in 2..4 {
            let check = first.start_match(ahead, epoch);
            let expected = json!({"frame": ahead, "hash": hash});
            assert_eq!(check, of(epoch, "check", expected));
            assert_eq!(first.app.online.frame, last, "it is not played again");
            first.relay(of(epoch, "go", json!({"frame": ahead})));
            assert_eq!(first.sent(), [of(epoch, "finish", result.clone())]);
        }

        // Another computer has to catch up, and finds the result in the record.
        let mut second = begin();
        for frame in 1..=10 {
            second.relay(game("frame", json!({"frame": frame, "keys": [0, 0]})));
            second.pass(33.0);
        }
        second.sent();
        let ahead = 10 + (last - 10).next_multiple_of(3) + 3;
        second.relay(room("sync", DAVIS, true));
        second.relay(json!({
            "type": "prepare", "game": "match", "epoch": 2, "seed": 77, "frame": ahead,
            "config": rules(), "slots": [7 | 1 << 16, DAVIS as u32 | 2 << 16], "slot": 1,
        }));
        second.pass(REPLAY_AFTER_MS);
        assert_eq!(second.sent(), [of(2, "replay", json!({"from": 11}))]);
        // Three frames without a button are 16 letters.
        let data = "A".repeat((ahead - 10) as usize / 3 * 16);
        second.relay(of(2, "history", json!({"from": 11, "data": data})));
        second.pass(5.0);
        let check = json!({"frame": ahead, "hash": hash});
        assert_eq!(second.sent(), [of(2, "check", check)]);
        assert!(!second.app.online.catching_up);
        let notice = second.app.room_notice.clone().unwrap().0;
        assert_eq!(notice, "Waiting for the other players...");
        second.relay(of(2, "go", json!({"frame": ahead})));
        assert_eq!(second.sent(), [of(2, "finish", result)]);

        // The next match is a new one, also for a player who has not heard how the last one ended.
        second.relay(json!({"type": "ended", "reason": "对局结束", "result": 2}));
        for mut seated in [first, second] {
            let check = seated.start_match(0, 4);
            assert_eq!(check["frame"], 0);
            seated.relay(of(4, "go", json!({"frame": 0})));
            let kinds: Vec<_> = seated.sent().iter().map(|m| m["type"].clone()).collect();
            assert_eq!(kinds, ["input", "input", "input"]);
            seated.relay(of(4, "frame", json!({"frame": 1, "keys": [0, 0]})));
            assert_eq!(seated.app.online.frame, 1);
        }
    }

    #[test]
    fn the_players_tell_each_other_how_good_their_lines_are() {
        let mut seated = joined_paced();
        let pings = |seated: &mut Seated| {
            let sent = std::mem::take(&mut seated.wire.borrow_mut().up);
            let pings = sent.into_iter().filter(|m| m["type"] == "ping");
            pings.collect::<Vec<_>>()
        };
        let trip = |seated: &Seated, seat: usize| seated.view().seats[seat].round_trip_ms;
        pings(&mut seated);
        seated.pass(PING_EVERY_MS);
        assert_eq!(pings(&mut seated), [json!({"type": "ping", "time": 500})]);
        assert_eq!(seated.view().detail, "vanilla");
        seated.pass(35.0);
        seated.relay(json!({"type": "pong", "time": 500, "rtts": [120, null]}));
        assert_eq!(seated.view().detail, "vanilla  35 ms");
        assert_eq!((trip(&seated, 0), trip(&seated, 1)), (Some(120), None));

        // Of 40 round trips, 38 take no longer than what is reported. Older ones do not count.
        for i in 0..60 {
            seated.pass(PING_EVERY_MS);
            let ping = pings(&mut seated).pop().unwrap();
            let late = if i % 40 >= 37 { 200 + i } else { 40 };
            let time = ping["time"].as_u64().unwrap();
            let time = json!({"type": "pong", "time": time, "rtts": [15000, 7]});
            seated.pass(f64::from(late));
            seated.relay(time);
        }
        assert_eq!(seated.view().detail, "vanilla  40-237 ms");
        assert_eq!((trip(&seated, 0), trip(&seated, 1)), (Some(9999), Some(7)));
        seated.pass(PING_EVERY_MS);
        assert_eq!(pings(&mut seated).pop().unwrap()["rtt"], 237);

        // What was measured before there is a seat says nothing about the line.
        seated.relay(json!({"type": "seat", "ticket": "second", "code": CODE, "rev": 2}));
        assert_eq!(seated.view().detail, "vanilla");
    }

    #[test]
    fn the_relay_can_find_the_input_delay_if_it_knows_how() {
        let host = |rev: u64, config: Value| {
            let mut seated = Seated::joined();
            seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE, "rev": rev}));
            let mut room = room("lobby", DAVIS, false);
            room["slot"] = 0.into();
            room["config"] = config;
            seated.relay(room);
            seated.sent();
            seated
        };
        let step = |seated: &mut Seated, item: RoomItem, step: i32| {
            seated.client.command(&mut seated.app, item, step);
            seated.pass(0.0);
            let config = seated.sent().pop().map(|m| m["config"].clone());
            let value = seated.row(RoomItem::Delay).value.clone();
            let config = config.map(|config| (config["auto"].clone(), config["delay"].clone()));
            (config, value)
        };
        let sent = |auto: bool, delay: i64| Some((json!(auto), json!(delay)));

        let mut config = rules();
        config["auto"] = true.into();
        config["delay"] = 4.into();
        let mut seated = host(2, config);
        assert_eq!(seated.row(RoomItem::Delay).value, "Auto (4 frames)");
        // Another rule leaves it as it is.
        let kept = (sent(true, 4), "Auto (4 frames)".to_string());
        assert_eq!(step(&mut seated, RoomItem::Difficulty, 1), kept);
        let one = (sent(false, 1), "1 frames".to_string());
        assert_eq!(step(&mut seated, RoomItem::Delay, 1), one);
        let two = (sent(false, 2), "2 frames".to_string());
        assert_eq!(step(&mut seated, RoomItem::Delay, 1), two);
        assert_eq!(step(&mut seated, RoomItem::Delay, -1), one);
        let auto = (sent(true, 1), "Auto (1 frames)".to_string());
        assert_eq!(step(&mut seated, RoomItem::Delay, -1), auto);
        assert_eq!(step(&mut seated, RoomItem::Delay, -1), (None, auto.1));

        // An older relay would drop it. There the numbers are all there is.
        let mut seated = host(1, rules());
        assert_eq!(step(&mut seated, RoomItem::Delay, -2), one);
        assert_eq!(step(&mut seated, RoomItem::Delay, -1), (None, one.1));
    }

    #[test]
    fn an_unattended_client_leaves_the_score_board_of_a_versus_match() {
        let mut seated = Seated::joined();
        seated.start_match(0, 1);
        seated.sent();
        let keys = |seated: &mut Seated, frame: u32| {
            seated.client.input(&mut seated.app, frame);
            seated.sent().pop().unwrap()["keys"].as_i64().unwrap()
        };
        seated.client.set_unattended(true);
        assert_eq!(keys(&mut seated, 1), 0, "the fight is still on");
        seated.app.world.round_counter = 144;
        assert_eq!(keys(&mut seated, 2), 0x08);
        // Somebody who watches chooses for themselves.
        seated.client.set_unattended(false);
        assert_eq!(keys(&mut seated, 3), 0);
    }

    #[test]
    fn a_lost_connection_is_made_again_and_the_missed_frames_are_replayed() {
        let mut seated = Seated::joined();
        seated.start_match(0, 1);
        seated.relay(room("playing", DAVIS, true));
        seated.relay(game("go", json!({"frame": 0})));
        for frame in 1..=5 {
            seated.relay(game("frame", json!({"frame": frame, "keys": [0x20, 0]})));
        }
        seated.sent();

        seated.event(LinkEvent::Closed);
        assert!(seated.app.online.active, "the match waits");
        let notice = seated.app.room_notice.clone().unwrap().0;
        assert_eq!(notice, "Connection lost. Trying again for 45 s...");
        assert!(seated.pass(RETRY_AFTER_MS - 1.0));
        assert_eq!(seated.wire.borrow().calls, 1);
        seated.pass(1.0);
        assert_eq!(seated.wire.borrow().calls, 2);
        seated.event(LinkEvent::Open);
        let resume = &seated.sent()[0];
        assert_eq!(
            (&resume["type"], &resume["ticket"]),
            (&json!("resume"), &json!("first"))
        );
        assert_eq!(resume["build"], seated.app.online_build());
        assert_eq!(resume.get("game"), None, "the relay has the record");

        // The others went on to frame 8 meanwhile. The relay hands the inputs out in parts.
        seated.relay(json!({"type": "seat", "ticket": "second", "code": CODE}));
        seated.relay(room("sync", DAVIS, true));
        let slots = [7 | 1 << 16, DAVIS as u32 | 2 << 16];
        seated.relay(json!({
            "type": "prepare", "game": "match", "epoch": 2, "seed": 77, "frame": 8,
            "config": rules(), "slots": slots, "slot": 1,
        }));
        assert_eq!(seated.app.online.frame, 5, "the same match goes on");
        assert!(seated.app.online.catching_up);
        let notice = seated.app.room_notice.clone().unwrap().0;
        assert_eq!(notice, "Catching up: frame 5 of 8");
        let second = |kind: &str, fields: Value| {
            let mut message = game(kind, fields);
            message["epoch"] = 2.into();
            message
        };
        seated.pass(REPLAY_AFTER_MS);
        assert_eq!(seated.sent(), [second("replay", json!({"from": 6}))]);
        // Frames 6 and 7: "IAAAACAAAAA=" are the bytes 0x20 0 0 0, twice.
        seated.relay(second(
            "history",
            json!({"from": 6, "data": "IAAAACAAAAA="}),
        ));
        seated.pass(REPLAY_AFTER_MS);
        assert_eq!(seated.sent(), [second("replay", json!({"from": 8}))]);
        seated.relay(second("history", json!({"from": 8, "data": "IAAAAA=="})));
        let hash = seated.app.online_hash();
        let check = second("check", json!({"frame": 8, "hash": hash}));
        assert_eq!(seated.sent(), [check]);
        assert!(!seated.app.online.catching_up);

        // A record that does not follow the last frame ends the match for everybody.
        seated.relay(second("history", json!({"from": 8, "data": "IAAAAA=="})));
        assert_eq!(seated.sent(), [second("abort", json!({}))]);

        // Without any word from the relay, the line counts as lost as well.
        seated.pass(SILENCE_MS + PING_EVERY_MS);
        assert_eq!(seated.wire.borrow().calls, 2);
        seated.pass(PING_EVERY_MS);
        seated.pass(RETRY_AFTER_MS);
        assert_eq!(seated.wire.borrow().calls, 3);
        // Nobody answers until the relay has given the seat away.
        for _ in 0..40 {
            seated.event(LinkEvent::Closed);
            seated.pass(RETRY_AFTER_MS);
        }
        let end = RoomEnd::Failed("The connection was lost for too long.".into());
        assert_eq!(seated.client.end(), Some(&end));
        assert!(!seated.app.online.active);
        assert_eq!(seated.app.router.scene, SceneId::NetLobby);
    }

    #[test]
    fn escape_leaves_a_match_only_when_it_is_pressed_twice() {
        let mut seated = Seated::joined();
        seated.client.escape(&mut seated.app);
        assert_eq!(
            seated.sent(),
            [] as [Value; 0],
            "the lobby has a line for leaving"
        );
        seated.start_match(0, 1);
        seated.relay(room("playing", DAVIS, true));
        seated.relay(game("go", json!({"frame": 0})));
        seated.sent();

        seated.client.escape(&mut seated.app);
        seated.pass(0.0);
        let notice = seated.app.room_notice.clone().unwrap().0;
        assert!(notice.starts_with("Press Esc again to leave the room."));
        seated.pass(ESCAPE_TWICE_MS + 1.0);
        assert_eq!(seated.app.room_notice, None);
        seated.client.escape(&mut seated.app);
        assert_eq!(
            seated.sent(),
            [] as [Value; 0],
            "too late for the second one"
        );
        seated.client.escape(&mut seated.app);
        assert_eq!(seated.sent(), [json!({"type": "leave"})]);

        seated.relay(json!({"type": "left"}));
        assert_eq!(seated.client.end(), Some(&RoomEnd::Left));
        assert!(!seated.app.online.active);

        // If the relay does not confirm, the seat is given up all the same.
        let mut seated = Seated::joined();
        seated.client.command(&mut seated.app, RoomItem::Leave, 1);
        assert!(seated.pass(LEAVE_WITHIN_MS - 1.0));
        assert!(!seated.pass(1.0));
        assert_eq!(seated.client.end(), Some(&RoomEnd::Left));
    }

    #[test]
    fn there_is_no_seat_for_an_unknown_edition_another_build_or_without_a_relay() {
        let failed = |seated: &Seated| match seated.client.end() {
            Some(RoomEnd::Failed(text)) => text.clone(),
            other => panic!("{other:?}"),
        };
        let mut seated = Seated::asking(CODE);
        seated.relay(json!({"type": "found", "edition": "ver9", "code": CODE}));
        assert_eq!(
            failed(&seated),
            "This version does not know the room's edition."
        );
        assert_eq!(seated.sent().len(), 1, "no seat was asked for");

        let mut seated = Seated::asking(CODE);
        seated.relay(json!({"type": "found", "edition": "vanilla", "code": CODE}));
        seated.relay(json!({"type": "error", "error": "游戏版本、引擎或玩法资源不一致"}));
        assert_eq!(
            failed(&seated),
            "Other edition, program version or game data."
        );

        let mut seated = Seated::asking(CODE);
        seated.relay(json!({"type": "error", "error": "找不到这个房间"}));
        assert_eq!(failed(&seated), "There is no room with this number.");

        let mut seated = Seated::asking(CODE);
        seated.event(LinkEvent::Closed);
        assert_eq!(failed(&seated), "No room service answers at relay.test.");
    }

    /// A room of `ver3` and `guests`, whose files somebody in it has.
    fn found_elsewhere(seated: &Seated, guests: &[&str], share: &[&str]) -> Value {
        let build = blank_build(&seated.app, Edition::Kate3);
        let build = format!("{}12345678{}", &build[..12], &build[20..]);
        json!({
            "type": "found", "edition": "ver3", "code": CODE, "guests": guests, "build": build,
            "share": share,
        })
    }

    fn sets(names: &[&str]) -> Vec<ShareSet> {
        names.iter().map(|name| name.parse().unwrap()).collect()
    }

    #[test]
    fn there_is_no_seat_where_the_files_cannot_come_from() {
        let refused = |found: &dyn Fn(&Seated) -> Value, fetching, lacking: &[&str]| {
            let mut seated = Seated::asking(CODE);
            seated.client.set_fetching(fetching);
            let found = found(&seated);
            seated.relay(found);
            let wanted = seated.client.wanted_setup().unwrap();
            assert_eq!(wanted.edition, Edition::Kate3);
            seated.sent();
            seated.client.lack(&mut seated.app, sets(lacking));
            assert_eq!(seated.sent(), [] as [Value; 0]);
            match seated.client.end() {
                Some(RoomEnd::Failed(text)) if text.len() <= 50 => text.clone(),
                other => panic!("{other:?}"),
            }
        };
        let theirs = |seated: &Seated| found_elsewhere(seated, &["ntsd"], &["ver3", "guest:ntsd"]);
        let none = "No files of ver3 here, for this room.";
        assert_eq!(refused(&theirs, Fetching::Never, &["ver3"]), none);
        let old = |_: &Seated| json!({"type": "found", "edition": "ver3", "code": CODE});
        assert_eq!(refused(&old, Fetching::Ask, &["ver3"]), none);
        let less = |seated: &Seated| found_elsewhere(seated, &["ntsd"], &["guest:ver3", "ver1"]);
        let text = "Nobody in the room has the files of ver3.";
        assert_eq!(refused(&less, Fetching::Ask, &["ver3"]), text);
        let text = "Nobody in the room has the files of ntsd.";
        assert_eq!(refused(&less, Fetching::Always, &["guest:ntsd"]), text);
        let newer = |seated: &Seated| {
            let mut found = theirs(seated);
            let build = found["build"].as_str().unwrap();
            found["build"] = format!("{}ff{}", &build[..10], &build[12..]).into();
            found
        };
        let text = "This room runs another version of the game.";
        assert_eq!(refused(&newer, Fetching::Ask, &["ver3"]), text);
        // The edition is the player's own, but it is not the same.
        let text = "Your game data are not those of this room.";
        assert_eq!(refused(&theirs, Fetching::Ask, &[]), text);
    }

    #[test]
    fn a_player_without_the_files_takes_a_seat_and_is_asked() {
        let mut seated = Seated::asking(CODE);
        // Whoever has the whole edition has what its fighters need elsewhere.
        let found = found_elsewhere(&seated, &["ntsd"], &["ver3", "ntsd"]);
        let build = found["build"].as_str().unwrap().to_owned();
        seated.relay(found);
        seated.sent();
        seated
            .client
            .lack(&mut seated.app, sets(&["ver3", "guest:ntsd"]));
        let join = seated.sent().remove(0);
        assert_eq!(
            (&join["type"], &join["edition"]),
            (&json!("join"), &json!("ver3"))
        );
        assert_eq!((&join["files"], &join["fighter"]), (&json!(1), &json!(1)));
        let told = join["build"].as_str().unwrap();
        assert_eq!((told.len(), &told[..12]), (64, &build[..12]));
        assert!(told[12..].bytes().all(|digit| digit == b'0'));

        let seat = json!({"type": "seat", "ticket": "t", "code": CODE, "rev": 6, "pass": "p"});
        seated.relay(seat.clone());
        let mut state = room("lobby", 1, false);
        state["edition"] = "ver3".into();
        state["guests"] = json!(["ntsd"]);
        state["players"][0]["id"] = 7.into();
        state["players"][1]["id"] = 8.into();
        state["players"][1]["stale"] = true.into();
        seated.relay(state.clone());
        assert_eq!(seated.app.router.net_lobby.state, NetLobbyState::Room);
        assert_eq!(seated.client.pass(), Some("p"));
        assert_eq!(seated.client.order().0, [], "nobody said yes");
        let lines = |seated: &Seated| {
            let rows = seated.view().rows.iter();
            let rows = rows.map(|row| format!("{}|{}", row.label, row.value));
            rows.collect::<Vec<_>>()
        };
        let missing = "Missing (缺少)|ver3, ntsd fighters";
        let asked = [
            "Get files (取得檔案)|",
            "Leave the room|",
            missing,
            "Size (大小)|about 48 MB",
        ];
        assert_eq!(lines(&seated), asked);
        assert_eq!(
            open_items(seated.view()),
            [RoomItem::Fetch, RoomItem::Leave]
        );
        assert_eq!(seated.view().detail.split("  ").next(), Some("ver3 + ntsd"));
        assert_eq!(seated.view().seats[1].state, RoomSeatState::Fetching);
        assert_eq!(seated.view().notice, "You need these files to play here.");
        assert_eq!(seated.view().progress, None);

        // The rules are not for somebody who does not know them.
        seated.client.command(&mut seated.app, RoomItem::Ready, 1);
        assert_eq!(seated.sent(), [] as [Value; 0]);
        seated.client.command(&mut seated.app, RoomItem::Fetch, 1);
        seated.pass(0.0);
        assert_eq!(
            seated.client.order(),
            (sets(&["ver3", "guest:ntsd"]), vec![8])
        );
        let progress = |have, all, speed| Progress {
            have,
            all,
            speed,
            ..Progress::default()
        };
        let leave = "Leave the room|";
        for (progress, come, left, part) in [
            (
                progress(0, 0, None),
                "looking for them",
                "not known yet",
                None,
            ),
            (
                progress(0, 10_000_000, None),
                "0.0 of 10.0 MB",
                "not known yet",
                Some(0),
            ),
            (
                progress(4_000_000, 10_000_000, Some(1e5)),
                "4.0 of 10.0 MB",
                "about 60 s",
                Some(400),
            ),
            (
                progress(1_000_000, 10_000_000, Some(5e4)),
                "1.0 of 10.0 MB",
                "about 3 min",
                Some(100),
            ),
        ] {
            seated.client.show_progress(progress, None);
            seated.pass(0.0);
            let come = format!("Progress (進度)|{come}");
            let left = format!("Time left (剩餘時間)|{left}");
            assert_eq!(lines(&seated), [leave, missing, &come, &left]);
            assert_eq!(seated.view().progress, part);
            assert_eq!(seated.view().notice, "Getting the files...");
        }

        // It did not work out, and the player may try again.
        let reason = "Nobody can give them.";
        seated.client.files_do_not_come(reason.into());
        seated.pass(0.0);
        assert_eq!(seated.client.order().0, []);
        assert_eq!(lines(&seated), asked);
        assert!(seated.view().notice_is_error);
        assert_eq!(seated.view().notice, reason);
        seated.client.command(&mut seated.app, RoomItem::Fetch, 1);

        // A broken line does not stop it. There is a seat again at once.
        let resume = seated.lose_line();
        assert_eq!(
            (&resume["type"], &resume["build"]),
            (&json!("resume"), &join["build"])
        );
        seated.relay(seat);
        seated.relay(state.clone());
        assert_eq!(seated.client.order().0.len(), 2);

        // Then the game data are here, and they are those of the room.
        seated.client.data_are_here();
        assert_eq!(
            seated.client.wanted_setup().unwrap().guests,
            [Edition::Ntsd]
        );
        seated.app = app_with_guests(Edition::Kate3, "ntsd");
        assert!(!seated.client.has_data_of(&seated.app));
        seated.client.setup_is_loaded(&mut seated.app);
        let loaded = json!({"type": "build", "build": seated.app.online_build()});
        assert!(seated.sent().contains(&loaded));
        state["players"][1].as_object_mut().unwrap().remove("stale");
        seated.relay(state.clone());
        assert!(open_items(seated.view()).contains(&RoomItem::Ready));

        // The rest comes while the player chooses a fighter. It is the same order as before.
        assert_eq!(seated.client.order().0, sets(&["ver3", "guest:ntsd"]));
        let fighter = state["players"][1]["fighter"].as_u64().unwrap() as u32;
        let next = seated.client.next_match().unwrap();
        assert!(next.objects.contains(&fighter), "{next:?}");
        assert_eq!((next.arena, next.stage), (Some(2), None));
        let all = progress(12_340_000, 47_000_000, Some(2e5));
        seated.client.show_progress(all.clone(), None);
        seated.pass(0.0);
        let text = "More files: 12.3 of 47.0 MB, about 3 min";
        assert_eq!(seated.view().notice, text);
        assert_eq!(seated.row(RoomItem::Ready).value, "No");
        let trouble = Progress {
            trouble: "Nobody in the room can give ver3.".into(),
            ..all
        };
        seated.client.show_progress(trouble.clone(), None);
        seated.pass(0.0);
        assert_eq!(seated.view().notice, trouble.trouble);
        seated.client.files_are_here();
        seated.pass(0.0);
        assert_eq!(seated.client.order().0, []);
        assert!(seated.view().notice.starts_with("Everybody has to"));
    }

    /// Somebody whose pictures are still coming, in a room in which everybody can play already.
    fn while_files_come() -> (Seated, Value, Progress) {
        let mut seated = Seated::joined();
        seated.client.coming = Some(Coming {
            sets: sets(&["ver3"]),
            progress: Progress::default(),
            next: None,
        });
        let part = Progress {
            have: 45,
            all: 100,
            speed: Some(5.0),
            ..Progress::default()
        };
        (seated, room("lobby", DAVIS, false), part)
    }

    #[test]
    fn nobody_is_ready_before_the_files_of_the_next_match_are_here() {
        let ready = |ready: bool| json!({"type": "ready", "ready": ready});
        let (mut seated, mut state, part) = while_files_come();
        let all = Progress::default();
        let choose = |seated: &mut Seated, item| {
            seated.client.command(&mut seated.app, item, 1);
            seated.pass(0.0);
        };
        seated.client.show_progress(all.clone(), Some(part.clone()));
        seated.pass(0.0);
        assert_eq!(seated.row(RoomItem::Ready).value, "No (45%)");
        let text = "Files for this match: 45%, about 11 s";
        assert_eq!(seated.view().notice, text);
        choose(&mut seated, RoomItem::Ready);
        assert_eq!(seated.row(RoomItem::Ready).value, "Soon (45%)");
        choose(&mut seated, RoomItem::Ready);
        assert_eq!(seated.row(RoomItem::Ready).value, "No (45%)");
        choose(&mut seated, RoomItem::Ready);
        assert_eq!(seated.sent(), [] as [Value; 0], "the others need not know");
        seated.client.show_progress(all.clone(), None);
        assert_eq!(seated.sent(), [ready(true)]);
        seated.client.show_progress(all.clone(), None);
        assert_eq!(seated.sent(), [] as [Value; 0], "once is enough");
        state["players"][1]["ready"] = true.into();
        seated.relay(state.clone());
        assert_eq!(seated.row(RoomItem::Ready).value, "Yes");

        // Player 1 takes a fighter whose files are missing.
        state["players"][0]["fighter"] = 7.into();
        seated.relay(state.clone());
        let next = seated.client.next_match().unwrap();
        assert!(next.objects.contains(&7));
        seated.client.show_progress(all.clone(), Some(part.clone()));
        seated.client.show_progress(all.clone(), Some(part.clone()));
        assert_eq!(seated.sent(), [ready(false)]);
        state["players"][1]["ready"] = false.into();
        seated.relay(state.clone());
        assert_eq!(seated.row(RoomItem::Ready).value, "Soon (45%)");
        seated.client.files_are_here();
        assert_eq!(seated.sent(), [ready(true)]);

        // Other rules are another match, which the player has not agreed to.
        let (mut seated, mut state, part) = while_files_come();
        seated.client.show_progress(all.clone(), Some(part));
        choose(&mut seated, RoomItem::Ready);
        state["config"]["map"] = 3.into();
        seated.relay(state);
        assert_eq!(seated.row(RoomItem::Ready).value, "No (45%)");
        seated.client.files_are_here();
        assert_eq!(seated.sent(), [] as [Value; 0]);
    }

    #[test]
    fn nothing_changes_during_a_match_that_began_without_some_files() {
        let (mut seated, _, part) = while_files_come();
        seated.start_match(0, 1);
        seated.relay(room("playing", DAVIS, true));
        seated.sent();
        seated.client.show_progress(Progress::default(), Some(part));
        seated.client.files_are_here();
        assert_eq!(seated.sent(), [] as [Value; 0]);
    }

    #[test]
    fn an_unattended_client_waits_for_the_files_of_the_match() {
        let (mut seated, state, part) = while_files_come();
        seated.client.set_unattended(true);
        seated.client.show_progress(Progress::default(), Some(part));
        seated.relay(state);
        assert_eq!(seated.sent(), [] as [Value; 0]);
        seated.client.show_progress(Progress::default(), None);
        assert_eq!(seated.sent(), [json!({"type": "ready", "ready": true})]);
    }

    #[test]
    fn files_need_a_relay_that_passes_them_on() {
        let mut seated = Seated::asking(CODE);
        seated.relay(found_elsewhere(&seated, &[], &["ver3"]));
        seated.client.lack(&mut seated.app, sets(&["ver3"]));
        seated.relay(json!({"type": "seat", "ticket": "t", "code": CODE, "rev": 6}));
        let text = "This room service does not pass files on.".to_owned();
        assert_eq!(seated.client.end(), Some(&RoomEnd::Failed(text)));
    }

    #[test]
    fn the_guests_of_a_room_can_change_under_a_player() {
        let mut seated = Seated::asking(CODE);
        let build = seated.app.online_build();
        let found = json!({"type": "found", "edition": "vanilla", "code": CODE, "build": build});
        seated.relay(found);
        let seat = json!({"type": "seat", "ticket": "t", "code": CODE, "rev": 6, "pass": "p"});
        seated.relay(seat);
        let mut state = room("lobby", DAVIS, false);
        seated.relay(state.clone());
        seated.client.lend(&sets(&["vanilla"]));
        seated.client.lend(&sets(&["vanilla"]));
        let share = json!({"type": "share", "share": ["vanilla"]});
        let sent = seated.sent();
        assert_eq!(sent.iter().filter(|sent| **sent == share).count(), 1);

        // The host brings in a guest.
        let mut mine = app_with_guests(Edition::Vanilla, "ntsd");
        let build = mine.online_build();
        state["guests"] = json!(["ntsd"]);
        state["build"] = build.as_str().into();
        state["players"][1]["stale"] = true.into();
        seated.relay(state.clone());
        let wanted = seated.client.wanted_setup().unwrap().clone();
        assert_eq!(
            (wanted.edition, wanted.guests),
            (Edition::Vanilla, vec![Edition::Ntsd])
        );
        assert!(!seated.client.has_data_of(&seated.app));
        std::mem::swap(&mut seated.app, &mut mine);
        assert!(seated.client.has_data_of(&seated.app));
        seated.client.setup_is_loaded(&mut seated.app);
        // The fighter is one of this edition, and stays.
        let loaded = json!({"type": "build", "build": build});
        assert_eq!(seated.sent(), [loaded]);
        seated.pass(0.0);
        assert_eq!(seated.view().notice, "Loaded for this room: ntsd.");
        // The relay sent this before it knew.
        seated.relay(state.clone());
        assert!(seated.client.wanted_setup().is_none());

        // Then the host comes back with other files of that guest. They have to come from the room.
        state["build"] = format!("{}00000000{}", &build[..12], &build[20..]).into();
        seated.relay(state.clone());
        assert!(seated.client.wanted_setup().is_some());
        assert!(!seated.client.has_data_of(&seated.app));
        seated.client.lack(&mut seated.app, sets(&["guest:ntsd"]));
        seated.pass(0.0);
        assert_eq!(
            open_items(seated.view()),
            [RoomItem::Fetch, RoomItem::Leave]
        );
        seated.relay(state);
        assert!(seated.client.wanted_setup().is_none(), "it is on its way");
        seated.client.command(&mut seated.app, RoomItem::Fetch, 1);
        seated.client.data_are_here();
        assert!(
            !seated.client.has_data_of(&seated.app),
            "but it did not help"
        );
        // Once is enough.
        assert!(seated.client.wanted_setup().is_some());
        seated.client.lack(&mut seated.app, sets(&["guest:ntsd"]));
        let text = "Your game data are not those of this room.".to_owned();
        assert_eq!(seated.client.end(), Some(&RoomEnd::Failed(text)));
        assert_eq!(seated.sent().last(), Some(&json!({"type": "leave"})));
    }

    /// The host of a room of `ver3`, with somebody who lends `share`, and what the relay says of it.
    fn hosting(guests: &str, share: &[&str]) -> (Seated, Value) {
        let mut seated = Seated::asking_for(Edition::Kate3, "", guests);
        let mut state = room("lobby", DAVIS, false);
        state["edition"] = "ver3".into();
        state["build"] = seated.app.online_build().into();
        state["slot"] = 0.into();
        if !guests.is_empty() {
            state["guests"] = guests.split(',').collect();
        }
        state["players"][0]["id"] = 1.into();
        state["players"][1]["id"] = 2.into();
        state["players"][1]["share"] = json!(share);
        let seat = json!({"type": "seat", "ticket": "t", "code": CODE, "rev": 6, "pass": "p"});
        seated.relay(seat);
        seated.relay(state.clone());
        seated.sent();
        (seated, state)
    }

    fn guests_of(seated: &Seated) -> (&str, bool) {
        let row = seated.row(RoomItem::Guests);
        assert_eq!(row.label, "Guests (客方)");
        (&row.value, !row.locked)
    }

    /// The relay answers everything that it was told.
    fn answer_all(seated: &mut Seated) {
        while seated.client.pongs < seated.client.pings {
            seated.relay(json!({"type": "pong", "time": 0}));
        }
    }

    #[test]
    fn the_host_changes_the_guests_of_the_room() {
        let (mut seated, mut state) = hosting("", &[]);
        assert_eq!(guests_of(&seated), ("none (無)", true));
        seated.client.command(&mut seated.app, RoomItem::Guests, 1);
        let wanted = seated.client.wanted_setup().unwrap();
        assert_eq!(wanted.edition, Edition::Kate3);
        assert_eq!(wanted.guests, [Edition::Ntsd]);
        assert_eq!(
            seated.sent(),
            [] as [Value; 0],
            "they have to be here first"
        );
        let old = std::mem::replace(&mut seated.app, app_with_guests(Edition::Kate3, "ntsd"));
        assert!(seated.client.has_data_of(&seated.app));
        seated.client.setup_is_loaded(&mut seated.app);
        let build = seated.app.online_build();
        assert_eq!(
            seated.sent(),
            [json!({
                "type": "guests", "guests": ["ntsd"], "build": build, "config": seated.client
                    .room.as_ref().unwrap().rules.write(Edition::Kate3),
                "fighter": seated.client.catalog.fighters[0].key.id,
            })]
        );
        // The relay sent this before it heard of them.
        seated.relay(state.clone());
        assert!(seated.client.wanted_setup().is_none());
        let before = state.clone();
        state["guests"] = json!(["ntsd"]);
        state["build"] = build.into();
        state["players"][1]["stale"] = true.into();
        seated.relay(state);
        answer_all(&mut seated);
        assert!(seated.client.wanted_setup().is_none());
        assert_eq!(guests_of(&seated), ("ntsd", true));
        assert_eq!(seated.view().notice, "Loaded for this room: ntsd.");

        // The next one is nobody again. This time the relay says no, and everything stays.
        seated.client.command(&mut seated.app, RoomItem::Guests, 1);
        assert_eq!(seated.client.wanted_setup().unwrap().guests, []);
        let new = std::mem::replace(&mut seated.app, old);
        seated.client.setup_is_loaded(&mut seated.app);
        assert_eq!(seated.sent()[0]["guests"], json!([]));
        seated.relay(json!({"type": "error", "error": "房间规则无效"}));
        assert!(seated.client.wanted_setup().is_none(), "not sure yet");
        answer_all(&mut seated);
        assert_eq!(
            seated.client.wanted_setup().unwrap().guests,
            [Edition::Ntsd]
        );
        seated.app = new;
        seated.client.setup_is_loaded(&mut seated.app);
        assert_eq!(seated.sent()[0]["type"], "build");
        seated.pass(0.0);
        assert!(seated.view().notice_is_error);

        // The others only see them. So does a host where they cannot be changed.
        let (mut seated, _) = hosting("", &[]);
        let mut state = before;
        state["slot"] = 1.into();
        seated.relay(state.clone());
        assert_eq!(guests_of(&seated), ("none (無)", false));
        state["slot"] = 0.into();
        state["players"][1].as_object_mut().unwrap().remove("id");
        seated.relay(state);
        seated.client.command(&mut seated.app, RoomItem::Guests, 1);
        seated.pass(0.0);
        assert!(seated.client.wanted_setup().is_none());
        let text = "The game of player 2 is too old for that.";
        assert_eq!(seated.view().notice, text);
        seated.client.pass = None;
        seated.pass(0.0);
        assert!(!guests_of(&seated).1);

        // Those from the command line can come back, and there is no room for all their names.
        let (seated, _) = hosting("vanilla,ver1", &[]);
        assert_eq!(guests_of(&seated), ("2", true));
        let choices = seated.client.guest_choices();
        let brought = vec![Edition::Vanilla, Edition::Kate1];
        assert_eq!(choices, [vec![], vec![Edition::Ntsd], brought]);
    }

    #[test]
    fn the_host_can_get_guests_from_the_others_or_do_without() {
        let (mut seated, mut state) = hosting("", &[]);
        let invite = |seated: &mut Seated| {
            seated.client.command(&mut seated.app, RoomItem::Guests, 1);
            seated.client.lack(&mut seated.app, sets(&["guest:ntsd"]));
            seated.pass(0.0);
        };
        let stays = |seated: &mut Seated| {
            // What is loaded fits the room, so there is nothing to tell.
            let wanted = seated.client.wanted_setup().unwrap();
            assert_eq!(wanted.guests, []);
            seated.client.setup_is_loaded(&mut seated.app);
            seated.pass(0.0);
            assert!(seated.client.wanted_setup().is_none() && seated.client.end().is_none());
            assert_eq!(seated.sent(), [] as [Value; 0]);
            assert!(open_items(seated.view()).contains(&RoomItem::Start));
        };
        invite(&mut seated);
        stays(&mut seated);
        assert!(seated.view().notice_is_error);
        let text = "Nobody in the room has the files of ntsd.";
        assert_eq!(seated.view().notice, text);

        state["players"][1]["share"] = json!(["ntsd"]);
        seated.relay(state.clone());
        invite(&mut seated);
        let asked = [RoomItem::Fetch, RoomItem::Cancel, RoomItem::Leave];
        assert_eq!(open_items(seated.view()), asked);
        let text = "You need these files to bring them along.";
        assert_eq!(seated.view().notice, text);
        seated.client.command(&mut seated.app, RoomItem::Cancel, 1);
        stays(&mut seated);
        assert_eq!(guests_of(&seated), ("none (無)", true));

        // The room goes on as it is until they are here.
        invite(&mut seated);
        seated.client.command(&mut seated.app, RoomItem::Fetch, 1);
        seated.relay(state);
        assert_eq!(seated.client.order(), (sets(&["guest:ntsd"]), vec![]));
        assert_eq!(
            open_items(seated.view()),
            [RoomItem::Cancel, RoomItem::Leave]
        );
        seated.client.data_are_here();
        assert_eq!(
            seated.client.wanted_setup().unwrap().guests,
            [Edition::Ntsd]
        );
        let old = std::mem::replace(&mut seated.app, app_with_guests(Edition::Kate3, "ntsd"));
        seated.client.setup_is_loaded(&mut seated.app);
        assert_eq!(seated.sent()[0]["guests"], json!(["ntsd"]));
        assert_eq!(seated.client.order().0, sets(&["guest:ntsd"]));

        // Nobody waits for the rest of them if they have to go before it is here.
        answer_all(&mut seated);
        seated.client.command(&mut seated.app, RoomItem::Guests, 1);
        seated.app = old;
        seated.client.setup_is_loaded(&mut seated.app);
        assert_eq!(seated.client.order().0, []);
    }

    #[test]
    fn the_others_see_who_has_to_get_files() {
        let mut seated = Seated::joined();
        seated.client.set_unattended(true);
        let mut state = room("lobby", DAVIS, false);
        state["players"][0]["stale"] = true.into();
        seated.relay(state.clone());
        assert_eq!(seated.view().seats[0].state, RoomSeatState::Fetching);
        assert_eq!(seated.view().notice, "Player 1 has to get files first.");
        assert_eq!(seated.sent(), [json!({"type": "ready", "ready": true})]);
        seated.relay(json!({"type": "give", "id": "abc"}));
        assert_eq!(seated.client.take_gives(), ["abc"]);
        assert_eq!(seated.client.take_gives(), [] as [&str; 0]);
    }

    #[test]
    fn an_unattended_client_gets_ready_and_starts_as_the_host_once() {
        let mut seated = Seated::asking("");
        seated.client.set_unattended(true);
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE}));
        let mut state = room("lobby", 7, false);
        state["slot"] = 0.into();
        state["players"][0]["ready"] = false.into();
        seated.sent();
        seated.relay(state.clone());
        assert_eq!(seated.sent(), [json!({"type": "ready", "ready": true})]);
        state["players"][0]["ready"] = true.into();
        seated.relay(state.clone());
        assert_eq!(
            seated.sent(),
            [] as [Value; 0],
            "the other player is not ready"
        );
        state["players"][1]["ready"] = true.into();
        seated.relay(state.clone());
        assert_eq!(seated.sent(), [json!({"type": "start"})]);

        // After the match, the player at the keys decides.
        seated.relay(json!({"type": "ended", "reason": "对局结束", "result": 1}));
        state["players"][0]["ready"] = false.into();
        seated.relay(state);
        assert_eq!(seated.sent(), [] as [Value; 0]);
    }

    #[test]
    fn the_fighter_and_the_team_of_the_command_line_are_taken_before_getting_ready() {
        let mut seated = Seated::asking(CODE);
        seated.client.set_unattended(true);
        seated.client.set_choice(Some(vanilla(8)), Some(4));
        seated.relay(json!({"type": "found", "edition": "vanilla", "code": CODE}));
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE}));
        seated.sent();
        seated.relay(room("lobby", 1, false));
        let select = json!({"type": "select", "fighter": 8, "team": 4});
        let ready = json!({"type": "ready", "ready": true});
        assert_eq!(seated.sent(), [select, ready.clone()]);
        assert_eq!(seated.row(RoomItem::Fighter).value, "Freeze");
        // Once: what the player chooses later is not undone.
        seated.relay(room("lobby", 2, false));
        assert_eq!(seated.sent(), [ready]);

        // A fighter that this edition does not have would stop the match for everybody.
        let mut seated = Seated::asking(CODE);
        seated.client.set_choice(Some(vanilla(999)), None);
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE}));
        seated.sent();
        seated.relay(room("lobby", 1, false));
        assert_eq!(seated.sent(), [] as [Value; 0]);
    }

    #[test]
    fn every_word_of_the_relay_has_a_text_that_the_lobby_can_show() {
        // All the texts of `relay/rooms.mjs`.
        let errors = [
            "无效消息",
            "联机协议不匹配，请更新游戏",
            "房间已过期，或当前游戏版本不一致",
            "找不到这个房间",
            "请检查昵称、角色和版本",
            "房间规则无效",
            "房间已满，请稍后重试",
            "游戏版本、引擎或玩法资源不一致",
            "房间正在对局中",
            "房间没有空位",
            "选角或队伍无效",
            "请检查地图和电脑席位",
            "至少需要两名玩家，且所有人都要准备",
            "对战至少需要两支队伍",
            "当前操作不可用",
            "有人的游戏版本较旧，不能在准备区更换客方",
            "玩家已离开，重新准备后可开局",
            "对局结束",
            "本局已取消，回到准备区",
            "等待玩家超时，请重新准备",
            "达到本局时长上限",
            "第 120 帧状态不一致，本局已停止",
        ];
        let unknown = relay_text("新的说法");
        let mut texts: Vec<_> = errors.map(relay_text).to_vec();
        assert!(texts.iter().all(|text| *text != unknown), "{texts:?}");
        assert_eq!(
            texts[errors.len() - 1],
            "Out of sync at frame 120. The match was stopped."
        );
        texts.push(unknown);
        assert!(
            texts.iter().all(|text| text.is_ascii() && text.len() <= 50),
            "{texts:?}"
        );
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), errors.len() + 1);
    }

    #[test]
    fn inputs_of_a_match_are_read_from_base64() {
        assert_eq!(
            decode_base64("IAAAACAAAAA=").unwrap(),
            [0x20, 0, 0, 0, 0x20, 0, 0, 0]
        );
        assert_eq!(decode_base64("+/8=").unwrap(), [0xFB, 0xFF]);
        assert_eq!(decode_base64("-_8").unwrap(), [0xFB, 0xFF]);
        assert_eq!(decode_base64("").unwrap(), [] as [u8; 0]);
        assert_eq!(decode_base64("a b"), None);
    }

    /// A room in which everybody can do rollback, as seat `slot` hears of it.
    fn rollback_room(phase: &str, slot: usize) -> Value {
        let mut state = room(phase, DAVIS, phase != "lobby");
        state["slot"] = slot.into();
        state["config"]["rollback"] = true.into();
        for player in state["players"].as_array_mut().unwrap() {
            player["rb"] = lf2_app::ROLLBACK_RULES.into();
        }
        state
    }

    /// The same with players who can be called without the relay.
    fn direct_room(phase: &str, slot: usize) -> Value {
        let mut state = rollback_room(phase, slot);
        for player in state["players"].as_array_mut().unwrap() {
            player["rtc"] = RTC.into();
        }
        state
    }

    /// What the relay tells a room in a phase, as a seat hears of it.
    type RoomState = fn(&str, usize) -> Value;

    /// Two computers in a room with rollback, and what the relay does for them.
    struct Pair([Seated; 2], RoomState);

    impl Pair {
        /// Both have checked in for a match, and the relay has not let it begin yet.
        fn synced() -> Self {
            let slots = [7 | 1 << 16, DAVIS as u32 | 2 << 16];
            Self::synced_in(rollback_room, [0, 1].map(|_| joined_with(3)), &slots)
        }

        fn synced_in(room: RoomState, mut computers: [Seated; 2], slots: &[u32]) -> Self {
            for (slot, seated) in computers.iter_mut().enumerate() {
                let state = room("sync", slot);
                let mut prepare = json!({
                    "type": "prepare", "game": "match", "epoch": 1, "seed": 77, "frame": 0,
                    "config": state["config"], "slots": slots, "slot": slot,
                    "rollback": lf2_app::ROLLBACK_RULES,
                });
                if let Some(guests) = state.get("guests") {
                    prepare["guests"] = guests.clone();
                }
                seated.relay(state);
                seated.relay(prepare);
            }
            let mut pair = Self(computers, room);
            let mut told = [Vec::new(), Vec::new()];
            for _ in 0..2000 {
                if told.iter().all(|told| !told.is_empty()) {
                    break;
                }
                for (told, more) in told.iter_mut().zip(pair.pass(5.0)) {
                    told.extend(more);
                }
            }
            let [host, guest] = told.map(|mut told| {
                assert!(told.len() <= 1, "{told:?}");
                told.pop().expect("a check before the match begins")
            });
            assert_eq!(host, guest, "both have the same match");
            assert_eq!(
                (&host["type"], &host["frame"]),
                (&json!("check"), &json!(0))
            );
            assert_ne!(host["hash"], 0);
            pair
        }

        fn go(&mut self) {
            for (slot, seated) in self.0.iter_mut().enumerate() {
                seated.relay(self.1("playing", slot));
                seated.relay(game("go", json!({"frame": 0})));
                assert_eq!(seated.app.room_notice, None);
            }
        }

        /// Gives both of them a frame of time, see [`Self::pass`].
        fn frame(&mut self) -> [Vec<Value>; 2] {
            self.pass(33.0)
        }

        /// Lets time pass for both of them and passes on what they have for each other. Returns what
        /// else they told the relay.
        fn pass(&mut self, ms: f64) -> [Vec<Value>; 2] {
            let mut told = [Vec::new(), Vec::new()];
            for (slot, told) in told.iter_mut().enumerate() {
                self.0[slot].pass(ms);
                for message in self.0[slot].sent() {
                    match message["type"].as_str() {
                        Some("dgram") => self.0[1 - slot].relay(relayed(&message, slot)),
                        Some("signal") => {
                            assert_eq!(message["to"], 1 - slot, "nobody else is there");
                            let fields = json!({"from": slot, "data": message["data"]});
                            self.0[1 - slot].relay(game("signal", fields));
                        }
                        _ => told.push(message),
                    }
                }
            }
            told
        }

        /// The same for two who do not mind to be called without the relay. They have got through to
        /// each other.
        fn synced_directly() -> Self {
            let slots = [7 | 1 << 16, DAVIS as u32 | 2 << 16];
            let computers = [0, 1].map(|_| joined_with(5).reachable());
            let mut pair = Self::synced_in(direct_room, computers, &slots);
            pair.get_through();
            pair
        }

        fn get_through(&mut self) {
            poll_until("a direct way", || {
                assert_eq!(self.pass(0.0).concat(), [] as [Value; 0]);
                let mut seats = self.0.iter().enumerate();
                let is_open = |(slot, seated): (usize, &Seated)| {
                    seated.client.direct().is_open_in_match(1 - slot as u64)
                };
                seats.all(is_open).then_some(())
            });
        }

        /// What both of them know for certain of the match, which has to be the same.
        fn compare(&mut self, frame: u64) {
            let [first, second] = self.0.each_mut().map(|seated| {
                let session = &mut seated.app.rollback.as_mut().unwrap().session;
                assert!(session.confirmed_tick() as u64 > frame);
                let certain = std::iter::from_fn(|| session.spectator.pop_ready(frame as _));
                certain.map(|tick| tick.state_hash32).collect::<Vec<_>>()
            });
            assert!(first.len() as u64 > frame - frame / 10);
            assert_eq!(first, second);
        }

        /// Plays on until both have told the relay the result. The host is unattended and leaves the
        /// score board.
        fn finish(&mut self) -> [Value; 2] {
            self.0[0].client.set_unattended(true);
            let mut told = [Vec::new(), Vec::new()];
            let mut frames = 0;
            while told.iter().any(Vec::is_empty) {
                frames += 1;
                assert!(frames < 2000, "the match does not end");
                for (told, more) in told.iter_mut().zip(self.frame()) {
                    told.extend(more);
                }
            }
            told.map(|told| {
                assert_eq!(told.len(), 1, "{told:?}");
                told[0].clone()
            })
        }

        /// The seat `slot` is knocked out in the match of both, who are at the same frame. Whoever
        /// has to go back to that frame would undo it, so nobody may press anything in the next one.
        fn beat(&mut self, slot: usize) {
            for seated in &mut self.0 {
                let rollback = seated.app.rollback.as_mut().unwrap();
                rollback.session.sim.world.pool.slots[slot].hp = 0;
            }
        }
    }

    /// The datagrams that seat `from` sent, as the only other player gets them.
    fn relayed(message: &Value, from: usize) -> Value {
        let out = message["out"].as_array().unwrap().iter();
        let data: Vec<_> = out
            .map(|item| {
                assert_eq!(item[0], 1 - from, "nobody else is there");
                item[1].clone()
            })
            .collect();
        game("dgram", json!({"from": from, "data": data}))
    }

    #[test]
    fn a_match_with_rollback_is_played_until_the_relay_ends_it() {
        let mut pair = Pair::synced();
        for seated in &pair.0 {
            assert!(seated.app.rollback.is_some() && !seated.app.online.active);
            assert_ne!(seated.app.router.scene, SceneId::NetLobby);
            let notice = seated.app.room_notice.as_ref().unwrap();
            assert_eq!(notice.0, "Waiting for the other players...");
        }
        pair.0[0].pass(500.0);
        assert_eq!(pair.0[0].app.world.tick_count, 0, "nobody starts early");
        pair.0[0].sent();
        // The first player is beaten, which decides the match once the score board is up.
        pair.beat(0);
        pair.go();
        for _ in 0..3 {
            pair.frame();
        }

        // The keys of the first player on this computer move the fighter of its seat, on both.
        let right = pair.0[1].app.router.control_cfg.players[0].keys[4] as u8;
        let x = |pair: &Pair| pair.0.each_ref().map(|s| s.app.world.pool.slots[1].x);
        let before = x(&pair);
        pair.0[1].app.send_vk_down(right);
        for _ in 0..40 {
            assert_eq!(pair.frame().concat(), [] as [Value; 0], "only datagrams");
        }
        pair.0[1].app.send_vk_up(right);
        let after = x(&pair);
        assert!(
            after[0] > before[0] && after[1] > before[1],
            "{before:?} {after:?}"
        );
        assert!(pair.0[0].app.world.tick_count >= 38);

        // Both find the same result.
        let [host, guest] = pair.finish();
        // The others may still miss something, so the datagrams go on. The result is told once.
        for seated in &mut pair.0 {
            for _ in 0..5 {
                seated.pass(33.0);
            }
            let sent = seated.sent();
            assert!(sent.len() >= 4, "{sent:?}");
            assert!(sent.iter().all(|message| message["type"] == "dgram"));
        }
        assert_eq!(host, guest);
        let finish = &host;
        assert_eq!(
            (&finish["type"], &finish["result"]),
            (&json!("finish"), &json!(2))
        );
        assert!(finish["frame"].as_u64().unwrap() > 100);

        for (slot, seated) in pair.0.iter_mut().enumerate() {
            seated.relay(json!({"type": "ended", "reason": "对局结束", "result": 2}));
            seated.relay(rollback_room("lobby", slot));
            assert!(seated.app.rollback.is_none());
            assert_eq!(seated.app.router.scene, SceneId::NetLobby);
            assert_eq!(seated.app.router.net_lobby.state, NetLobbyState::Room);
            assert_eq!(seated.view().notice, "Blue team wins.");
            assert!(!seated.view().notice_is_error);
            let over = seated.client.last_match().unwrap();
            assert_eq!(json!(over.frame), finish["frame"]);
            assert_eq!(json!(over.hash), finish["hash"]);
            assert_eq!(over.result, Some(2));
            // What is still on the way does no harm.
            seated.relay(game("dgram", json!({"from": 1 - slot, "data": ["AAAA"]})));
            seated.pass(33.0);
            seated.sent();
        }
    }

    /// How many datagrams a computer got and sent, straight and by way of the relay.
    fn counts(seated: &Seated) -> [[u64; 2]; 2] {
        let ways = seated.client.direct().ways().unwrap();
        let seats = ways["seats"].as_array().unwrap();
        assert_eq!((&ways["for"], seats.len()), (&json!("match"), 1));
        ["direct", "relay"].map(|way| [0, 2].map(|what| seats[0][way][what].as_u64().unwrap()))
    }

    #[test]
    fn every_datagram_is_sent_on_every_way() {
        for slot in 0..2 {
            let mut pair = Pair::synced_directly();
            pair.go();
            for _ in 0..20 {
                assert_eq!(pair.frame().concat(), [] as [Value; 0]);
            }
            // The last ones may still be waiting for the thread of the lines. The other one has
            // not hung up, so all of them can go out.
            let seated = &mut pair.0[slot];
            seated.client.direct_mut().finish();
            let ways = seated.client.direct().ways().unwrap();
            let sent =
                ["direct", "relay"].map(|way| &ways["seats"][0][way].as_array().unwrap()[2..]);
            assert!(sent[0][0].as_u64() >= Some(20), "{sent:?}");
            assert_eq!(sent[0], sent[1], "as many, and as many bytes");
        }
    }

    #[test]
    fn datagrams_take_every_way_and_one_is_enough() {
        let mut pair = Pair::synced_directly();
        pair.go();
        let confirmed = |pair: &Pair| {
            let sessions = pair
                .0
                .iter()
                .map(|s| &s.app.rollback.as_ref().unwrap().session);
            sessions
                .map(|session| session.confirmed_tick())
                .min()
                .unwrap() as u64
        };
        for _ in 0..20 {
            assert_eq!(pair.frame().concat(), [] as [Value; 0]);
        }
        assert!(confirmed(&pair) > 15, "the relay is enough");
        for seated in &pair.0 {
            let [_, relay] = counts(seated);
            assert!(relay[0] >= 19, "{relay:?}");
        }

        // Nobody hears of the relay any more, and nobody has to wait.
        let by_relay = pair.0.each_ref().map(|seated| counts(seated)[1]);
        for seated in &mut pair.0 {
            seated.event(LinkEvent::Closed);
        }
        poll_until("the match to go on", || {
            // The thread of the lines has no other clock than the real one. Whoever is ahead of it
            // must not have less time than that, or the room is given up before anything arrives.
            let ticks = pair.0.iter().map(|seated| seated.app.world.tick_count);
            let is_ahead = ticks.max().unwrap() > confirmed(&pair) + 2;
            let told = pair.pass(if is_ahead { 1.0 } else { 33.0 });
            assert_eq!(told.concat(), [] as [Value; 0]);
            std::thread::sleep(Duration::from_millis(1));
            (confirmed(&pair) > 80).then_some(())
        });
        assert_eq!(pair.0.each_ref().map(|seated| counts(seated)[1]), by_relay);
        pair.compare(80);
        for (slot, seated) in pair.0.iter().enumerate() {
            assert_eq!(seated.app.room_ways, other_way(slot, SeatWay::Direct));
        }

        // Nothing in the log tells where somebody is.
        let ways = pair.0[1].client.direct().ways().unwrap();
        let seat = ways["seats"][0].as_object().unwrap();
        assert_eq!(seat["seat"], 0);
        assert!(seat["open"][0].is_u64());
        let keys: Vec<_> = seat.keys().map(String::as_str).collect();
        assert_eq!(keys, ["direct", "open", "relay", "seat", "trip", "via"]);

        for (slot, seated) in pair.0.iter_mut().enumerate() {
            seated.call_again();
            seated.relay(json!({"type": "seat", "ticket": "second", "code": CODE, "rev": 5}));
            seated.relay(direct_room("playing", slot));
            seated.relay(game("go", json!({"frame": 0})));
            assert_eq!(seated.told(), [] as [Value; 0], "the way is still there");
            seated.relay(json!({"type": "ended", "reason": "本局已取消，回到准备区"}));
            assert!(seated.client.direct().ways().is_none());
            seated.pass(0.0);
            assert_eq!(seated.app.room_ways, [None; 8]);
        }
    }

    #[test]
    fn somebody_who_is_back_is_called_at_once() {
        let mut pair = Pair::synced_directly();
        pair.go();
        let old = counts(&pair.0[0])[0][0];
        // The game of the guest was started again, or something else has cut them off.
        pair.0[1].client.direct_mut().end();
        poll_until("the end of the way", || {
            assert_eq!(
                pair.0[0].client.direct().ways().unwrap()["seats"][0]["open"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            let is_open = pair.0[0].client.direct().is_open_in_match(1);
            (!is_open).then_some(())
        });
        let mut away = direct_room("playing", 0);
        away["players"][1]["connected"] = false.into();
        let host = &mut pair.0[0];
        host.relay(away);
        host.sent();
        let since = Instant::now();
        host.relay(direct_room("playing", 0));
        let call = poll_until("a call", || {
            host.pass(0.0);
            host.told().pop()
        });
        assert!(
            since.elapsed() < Duration::from_secs(3),
            "not only when it is due"
        );
        assert_eq!((&call["type"], &call["to"]), (&json!("signal"), &json!(1)));
        assert_eq!(
            (&call["game"], &call["epoch"]),
            (&json!("match"), &json!(1))
        );
        assert_eq!(counts(host)[0][0], old);
    }

    #[test]
    fn nobody_is_called_who_cannot_be_reached() {
        let slots = [7 | 1 << 16, DAVIS as u32 | 2 << 16];
        for (is_on, room) in [
            (false, direct_room as RoomState),
            (true, rollback_room),
            (true, |phase, slot| without_rtc(phase, slot, 0)),
            (true, |phase, slot| without_rtc(phase, slot, 1)),
        ] {
            let computers = [0, 1].map(|_| {
                let mut seated = joined_with(5).reachable();
                seated.client.direct_mut().is_on = is_on;
                seated
            });
            let mut pair = Pair::synced_in(room, computers, &slots);
            pair.go();
            for _ in 0..10 {
                pair.frame();
            }
            for seated in &pair.0 {
                let ways = seated.client.direct().ways().unwrap();
                assert_eq!(ways["seats"][0]["open"], json!([]));
                let [direct, relay] = counts(seated);
                assert_eq!(direct, [0, 0]);
                assert!(relay[0] >= 9 && relay[1] >= 9, "{relay:?}");
            }
            for (slot, seated) in pair.0.iter().enumerate() {
                assert_eq!(seated.app.room_ways, other_way(slot, SeatWay::Relay));
            }
        }
    }

    /// What the panels say to the player in `slot` about the only other one.
    fn other_way(slot: usize, way: SeatWay) -> [Option<SeatWay>; 8] {
        std::array::from_fn(|seat| (seat == 1 - slot).then_some(way))
    }

    fn without_rtc(phase: &str, slot: usize, seat: usize) -> Value {
        let mut state = direct_room(phase, slot);
        let player = state["players"][seat].as_object_mut().unwrap();
        player.remove("rtc");
        state
    }

    #[test]
    fn datagrams_that_come_before_the_start_are_not_lost() {
        let mut pair = Pair::synced();
        let [host, guest] = &mut pair.0;
        host.relay(game("go", json!({"frame": 0})));
        host.play_to(3);
        let early = host.sent();
        assert_eq!(early.len(), 3);
        for message in &early[..2] {
            guest.relay(relayed(message, 0));
        }
        // Those of another match are not for this one, nor is what is no datagram at all.
        let third = relayed(&early[2], 0);
        let mut other = third.clone();
        other["epoch"] = 7.into();
        guest.relay(other);
        guest.relay(game("dgram", json!({"from": 0, "data": ["%", "AAAA", 5]})));
        guest.relay(game("dgram", json!({"from": 300})));
        guest.relay(game("go", json!({"frame": 0})));
        guest.pass(33.0);
        let confirmed = |s: &Seated| s.app.rollback.as_ref().unwrap().session.confirmed_tick();
        assert_eq!(confirmed(guest), 1, "the input of the host was here first");
        assert_eq!(guest.sent().len(), 1);
        guest.play_to(4);
        assert_eq!(confirmed(guest), 2, "the third was for another match");
        guest.relay(third);
        guest.pass(33.0);
        guest.pass(33.0);
        assert_eq!(confirmed(guest), 3);
    }

    #[test]
    fn the_relay_alone_says_whether_a_match_uses_rollback() {
        // The rules ask for it, but somebody in the room cannot do it.
        let mut seated = joined_with(3);
        seated.relay(rollback_room("lobby", 1));
        let check = seated.start_match(0, 1);
        assert!(seated.app.online.active && seated.app.rollback.is_none());
        assert_eq!(check["hash"], seated.app.online_hash());
        seated.relay(game("go", json!({"frame": 0})));
        let kinds: Vec<_> = seated.sent().iter().map(|m| m["type"].clone()).collect();
        assert_eq!(kinds, ["input", "input", "input"]);
        seated.relay(game("dgram", json!({"from": 0, "data": ["AAAA"]})));
        seated.relay(game("frame", json!({"frame": 1, "keys": [0, 0]})));
        assert_eq!(seated.app.online.frame, 1);

        // The next one does, and the one after that does not again.
        let mut prepare = json!({
            "type": "prepare", "game": "second", "epoch": 1, "seed": 5, "frame": 0,
            "config": rules(), "slots": [7 | 1 << 16, DAVIS as u32 | 2 << 16], "slot": 1,
            "rollback": lf2_app::ROLLBACK_RULES,
        });
        seated.relay(prepare.clone());
        assert!(!seated.app.online.active && seated.app.rollback.is_some());
        prepare["game"] = "third".into();
        prepare.as_object_mut().unwrap().remove("rollback");
        seated.relay(prepare.clone());
        assert!(seated.app.online.active && seated.app.rollback.is_none());

        // Rules of rollback that this build does not have.
        prepare["game"] = "fourth".into();
        prepare["rollback"] = 200.into();
        seated.sent();
        seated.relay(prepare);
        assert!(seated.app.rollback.is_none());
        assert_eq!(seated.sent().pop().unwrap()["type"], "abort");
        assert_eq!(
            seated.view().notice,
            "This game cannot play with Rollback now."
        );
    }

    #[test]
    fn players_who_no_longer_see_the_same_match_say_so_once() {
        let mut pair = Pair::synced();
        pair.go();
        for _ in 0..5 {
            pair.frame();
        }
        let rollback = pair.0[1].app.rollback.as_mut().unwrap();
        rollback.session.sim.world.pool.slots[0].hp -= 1;
        let mut told = Vec::new();
        for _ in 0..200 {
            told.extend(pair.frame().concat());
        }
        assert!(!told.is_empty(), "nobody noticed");
        for message in &told {
            assert_eq!(message["type"], "desync");
            assert!(
                (1..60).contains(&message["frame"].as_u64().unwrap()),
                "{message}"
            );
        }
        assert!(told.len() <= 2, "each of them once");
        for seated in &mut pair.0 {
            seated.relay(json!({"type": "ended", "reason": "第 9 帧状态不一致，本局已停止"}));
            assert!(seated.app.rollback.is_none());
            let view = seated.view();
            assert_eq!(
                view.notice,
                "Out of sync at frame 9. The match was stopped."
            );
            assert!(view.notice_is_error);
            assert_eq!(seated.client.last_match().unwrap().result, None);
        }
    }

    #[test]
    fn a_match_with_rollback_goes_on_once_the_line_is_back() {
        let mut pair = Pair::synced();
        // The first player is beaten, which decides the match once somebody leaves the score board.
        pair.beat(0);
        pair.go();
        for _ in 0..10 {
            pair.frame();
        }
        let notice = |seated: &Seated| seated.app.room_notice.clone().unwrap().0;
        let ticks = |pair: &Pair| pair.0.each_ref().map(|s| s.app.world.tick_count);
        let held = |seated: &Seated| seated.app.rollback.as_ref().unwrap().held;
        let right = pair.0[0].app.router.control_cfg.players[0].keys[4] as u8;
        pair.0[0].app.send_vk_down(right);
        let before = ticks(&pair);

        let [away, there] = &mut pair.0;
        away.event(LinkEvent::Closed);
        assert_eq!(notice(away), "Connection lost. Trying again for 45 s...");
        let mut state = rollback_room("playing", 1);
        state["players"][0]["connected"] = false.into();
        there.relay(state);
        let lost = "Player 1 lost the connection. Waiting up to 45 s...";
        assert_eq!(notice(there), lost);
        // Both run ahead as far as they can, and wait there for three seconds.
        for _ in 0..90 {
            there.pass(33.0);
            away.pass(33.0);
        }
        let waiting = ticks(&pair);
        for (before, waiting) in before.iter().zip(waiting) {
            assert!((before + 5..=before + 9).contains(&waiting), "{waiting}");
        }

        let [away, there] = &mut pair.0;
        assert_eq!(away.told(), [] as [Value; 0]);
        away.event(LinkEvent::Open);
        let resume = &away.sent()[0];
        assert_eq!(
            [&resume["type"], &resume["ticket"], &resume["game"]],
            ["resume", "first", "match"]
        );
        assert_eq!((&resume["hold"], &resume["rb"]), (&json!(1), &json!(1)));
        assert_eq!(notice(away), "Connection lost. Trying again for 43 s...");
        away.take_seat_again("playing", 0);
        there.sent();
        there.relay(rollback_room("playing", 1));
        assert_eq!(ticks(&pair), waiting, "nobody starts anew");
        for seated in &mut pair.0 {
            assert_eq!(seated.app.room_notice, None);
            assert_eq!(seated.told(), [] as [Value; 0]);
        }
        assert_eq!(held(&pair.0[0]), 0x10, "the key was not let go of");
        for _ in 0..20 {
            pair.frame();
        }
        assert!(ticks(&pair).iter().all(|&tick| tick >= waiting[0] + 15));
        pair.0[0].app.send_vk_up(right);

        let [first, second] = pair.finish();
        assert_eq!(first["type"], "finish");
        assert_eq!(first, second, "both have played the same match");
    }

    #[test]
    fn what_the_relay_was_told_last_is_told_again_after_a_line_broke() {
        // The relay may not have heard that this computer is ready.
        let mut pair = Pair::synced();
        let away = &mut pair.0[0];
        let hash = away.app.rollback_start_hash();
        let check = game("check", json!({"frame": 0, "hash": hash}));
        for _ in 0..2 {
            assert_eq!(away.lose_line()["game"], "match");
            away.take_seat_again("sync", 0);
            assert_eq!(away.told(), std::slice::from_ref(&check));
        }
        pair.beat(0);
        pair.go();
        let away = &mut pair.0[0];
        away.lose_line();
        away.take_seat_again("playing", 0);
        assert_eq!(away.told(), [] as [Value; 0], "that is over");

        // The second player knows the result, which the first one gets to know without a line.
        pair.0[0].client.set_unattended(true);
        let mut told = pair.frame();
        while told[1].is_empty() {
            told = pair.frame();
        }
        let [away, there] = &mut pair.0;
        assert_eq!(told[0], [] as [Value; 0]);
        away.event(LinkEvent::Closed);
        assert!(!away.client.over);
        away.pass(33.0);
        assert!(away.client.over);
        away.call_again();
        for _ in 0..2 {
            away.take_seat_again("playing", 0);
            assert_eq!(away.told(), told[1], "once, and whenever it is needed");
            away.lose_line();
        }
        // The other one had told it before its line broke, and still has inputs for the others.
        there.lose_line();
        there.take_seat_again("playing", 1);
        assert_eq!(there.told(), told[1]);
        there.pass(33.0);
        assert_eq!(there.sent().pop().unwrap()["type"], "dgram");

        // Somebody who sees another match says so again.
        let mut pair = Pair::synced();
        pair.go();
        for _ in 0..5 {
            pair.frame();
        }
        let rollback = pair.0[1].app.rollback.as_mut().unwrap();
        rollback.session.sim.world.pool.slots[0].hp -= 1;
        let (slot, desync) = (0..200)
            .find_map(|_| {
                let told = pair.frame();
                let slot = told.iter().position(|told| !told.is_empty())?;
                Some((slot, told[slot][0].clone()))
            })
            .expect("nobody noticed");
        assert_eq!(desync["type"], "desync");
        let away = &mut pair.0[slot];
        away.lose_line();
        away.take_seat_again("playing", slot);
        assert_eq!(away.told(), [desync]);

        // So does somebody who cannot play the match at all.
        let mut seated = joined_with(5);
        seated.relay(rollback_room("sync", 1));
        seated.relay(json!({
            "type": "prepare", "game": "match", "epoch": 1, "seed": 5, "frame": 0,
            "config": rules(), "slots": [7 | 1 << 16, DAVIS as u32 | 2 << 16], "slot": 1,
            "rollback": 200,
        }));
        let abort = [game("abort", json!({}))];
        assert_eq!(seated.told(), abort);
        seated.lose_line();
        seated.take_seat_again("sync", 1);
        assert_eq!(seated.told(), abort);
    }

    #[test]
    fn a_match_that_ended_without_this_player_is_shown_with_its_result() {
        let mut pair = Pair::synced();
        pair.beat(0);
        pair.go();
        let [_, finish] = pair.finish();
        for (slot, seated) in pair.0.iter_mut().enumerate() {
            // The relay had heard the result from everybody, and nobody got its answer.
            seated.client.set_unattended(true);
            assert_eq!(seated.lose_line()["game"], "match");
            seated.relay(json!({"type": "seat", "ticket": "second", "code": CODE, "rev": 5}));
            seated.relay(json!({"type": "ended", "reason": "对局结束", "result": 2}));
            seated.relay(rollback_room("lobby", slot));
            assert_eq!(seated.sent(), [] as [Value; 0], "it does not get ready");
            assert!(seated.app.rollback.is_none());
            assert_eq!(seated.app.router.scene, SceneId::NetLobby);
            assert_eq!(seated.view().notice, "Blue team wins.");
            assert!(!seated.view().notice_is_error);
            let over = seated.client.last_match().unwrap();
            assert_eq!(json!(over.frame), finish["frame"]);
            assert_eq!(json!(over.hash), finish["hash"]);
            assert_eq!(over.result, Some(2));
            // There is no match to come back to any more.
            assert_eq!(seated.lose_line().get("game"), None);
        }
    }

    #[test]
    fn datagrams_do_not_pile_up_on_a_line_that_has_gone_quiet() {
        let mut pair = Pair::synced();
        pair.go();
        let seated = &mut pair.0[0];
        let datagrams = |seated: &mut Seated| {
            seated.sent();
            (0..10).for_each(|_| assert!(seated.pass(33.0)));
            seated.sent().len()
        };
        // They go on while the engine waits for the other player, and stop when the relay is gone.
        // Now and then the engine leaves a frame out to correct its speed.
        for _ in 0..5 {
            assert!(datagrams(seated) >= 9);
        }
        seated.pass(QUIET_MS - 1650.0);
        assert_eq!(datagrams(seated), 0);
        assert!(seated.client.open, "it may still come back");
        seated.relay(json!({"type": "pong", "time": 0}));
        assert!(datagrams(seated) >= 9);
    }

    #[test]
    fn everybody_who_lost_the_connection_is_named() {
        let mut pair = Pair::synced();
        let four = |phase: &str, away: &[usize]| {
            let mut state = rollback_room(phase, 0);
            let players = state["players"].as_array_mut().unwrap();
            players.extend_from_within(..);
            for &seat in away {
                players[seat]["connected"] = false.into();
            }
            state
        };
        let seated = &mut pair.0[0];
        let notice = |seated: &Seated| seated.app.room_notice.clone().map(|notice| notice.0);
        for (away, who) in [
            (&[2][..], "Player 3"),
            (&[1, 3], "Players 2 and 4"),
            (&[1, 2, 3], "Players 2, 3 and 4"),
        ] {
            let text = format!("{who} lost the connection. Waiting up to 45 s...");
            for phase in ["sync", "playing"] {
                seated.relay(four(phase, away));
                assert_eq!(notice(seated).as_ref(), Some(&text));
            }
        }
        seated.relay(four("playing", &[]));
        assert_eq!(notice(seated), None);
    }

    #[test]
    fn an_older_relay_ends_a_match_with_rollback_when_a_line_breaks() {
        let mut pair = Pair::synced();
        pair.go();
        for _ in 0..10 {
            pair.frame();
        }
        let [away, there] = &mut pair.0;
        away.event(LinkEvent::Closed);
        let notice = |seated: &Seated| seated.app.room_notice.clone().unwrap().0;
        assert_eq!(notice(away), "Connection lost. Trying again for 45 s...");
        // The other one is told at once, and waits for nobody.
        there.relay(json!({"type": "ended", "reason": "有玩家断线，本局已结束"}));
        assert!(there.app.rollback.is_none());
        assert_eq!(
            there.view().notice,
            "A player lost the connection. The match is over."
        );

        // A page that is closed says so, and the relay tells at which seat it was.
        for (from, notice) in [
            (json!(1), "Player 2 left the match. The match is over."),
            (json!(0), "Player 1 left the match. The match is over."),
            (json!(2), "The match was called off."),
            (json!(-1), "The match was called off."),
            (json!("1"), "The match was called off."),
            (Value::Null, "The match was called off."),
        ] {
            let mut pair = Pair::synced();
            pair.go();
            let [_, there] = &mut pair.0;
            there.relay(json!({"type": "ended", "reason": "本局已取消，回到准备区", "from": from}));
            assert!(there.app.rollback.is_none());
            assert_eq!(there.view().notice, notice, "{from}");
        }

        // The engine waits for the other player as well, but it is the line that matters.
        for _ in 0..40 {
            away.pass(33.0);
        }
        let shown = |seated: &Seated, wanted: &str| {
            let commands = seated.app.renderer.commands().iter();
            let mut texts = commands.filter_map(|command| match command {
                RenderCommand::DrawText { text, .. } => Some(text.as_str()),
                _ => None,
            });
            texts.any(|text| text.starts_with(wanted))
        };
        assert!(away.app.rollback.as_ref().unwrap().notice().is_some());
        assert!(shown(away, "Connection lost."));
        assert!(!shown(away, "Waiting for player"));
        assert_eq!(away.wire.borrow().calls, 2);
        away.event(LinkEvent::Open);
        let resume = away.sent().remove(0);
        assert_eq!(
            (&resume["type"], &resume["rb"]),
            (&json!("resume"), &json!(1))
        );
        away.relay(json!({"type": "seat", "ticket": "second", "code": CODE, "rev": 3}));
        away.relay(rollback_room("lobby", 0));
        assert!(away.app.rollback.is_none());
        assert_eq!(away.app.router.scene, SceneId::NetLobby);
        assert_eq!(
            away.view().notice,
            "The connection was lost. The match is over."
        );
        assert!(away.view().notice_is_error);
    }

    #[test]
    fn nothing_is_pressed_while_nobody_is_at_the_keys() {
        let mut pair = Pair::synced();
        pair.go();
        let seated = &mut pair.0[0];
        let keys = &seated.app.router.control_cfg.players[0].keys;
        let (right, attack) = (keys[4] as u8, keys[5] as u8);
        let pressed = |seated: &Seated| {
            let rollback = seated.app.rollback.as_ref().unwrap();
            rollback.held | rollback.pressed
        };
        seated.app.send_vk_down(right);
        seated.app.send_vk_down(attack);
        assert_eq!(pressed(seated), 0x18);
        seated.client.clear_input(&mut seated.app);
        assert_eq!(pressed(seated), 0);

        // An unattended player does not press anything either, until there is a score board.
        seated.client.set_unattended(true);
        seated.client.tick(&mut seated.app, 1.0);
        assert_eq!(pressed(seated), 0);
        seated.app.world.round_counter = 144;
        seated.client.tick(&mut seated.app, 1.0);
        assert_eq!(pressed(seated), ATTACK_KEY);
    }

    #[test]
    fn datagrams_go_out_in_messages_that_fit_into_a_packet() {
        let data: Vec<u8> = (0..lf2_net::DATAGRAM_BYTES)
            .map(|i| (i * 37 + 200) as u8)
            .collect();
        for len in 0..=data.len() {
            let text = encode_base64(&data[..len]);
            assert_eq!(text.len(), len.div_ceil(3) * 4);
            assert_eq!(decode_base64(&text).unwrap(), data[..len]);
        }
        assert_eq!(
            encode_base64(b"any carnal pleas"),
            "YW55IGNhcm5hbCBwbGVhcw=="
        );

        let out = |count: usize| vec![(3, data.clone()); count];
        assert_eq!(dgram_messages(out(0)).count(), 0);
        let messages: Vec<_> = dgram_messages(out(30)).collect();
        let sizes = messages.iter().map(|m| m["out"].as_array().unwrap().len());
        assert_eq!(sizes.collect::<Vec<_>>(), [12, 12, 6]);
        assert_eq!(messages[2]["out"][5], json!([3, encode_base64(&data)]));
        // The relay sends what it gets on in packets of 1232 bytes, of which its frame of a
        // message takes some. The names of matches have 12 letters.
        let mut whole = messages[0].clone();
        whole["type"] = "dgram".into();
        whole["game"] = "ABCDEFGHIJKL".into();
        whole["epoch"] = 999.into();
        assert!(
            whole.to_string().len() < 1232 - 100,
            "{}",
            whole.to_string().len()
        );
    }

    #[test]
    fn the_room_says_how_the_next_match_stays_in_step() {
        let mut seated = joined_with(3);
        type Expected<'a> = (&'a str, &'a str, &'a str);
        let mut shows = |rev: u64, change: &dyn Fn(&mut Value), expected: Expected| {
            seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE, "rev": rev}));
            let mut state = rollback_room("lobby", 0);
            let two = state["players"][1].clone();
            state["players"].as_array_mut().unwrap().push(two);
            change(&mut state);
            seated.relay(state);
            let (sync, delay) = (seated.row(RoomItem::Sync), seated.row(RoomItem::Delay));
            let note = seated.view().sync_note.as_str();
            assert_eq!((sync.value.as_str(), delay.value.as_str(), note), expected);
            assert!(note.len() <= 27, "{note} runs over the edge");
            assert_eq!(sync.label, "Sync (同步方式)");
            // The delay is grey and out of reach where it does nothing.
            assert_eq!(delay.locked, delay.value == "not used");
            sync.locked
        };
        let (rollback, lockstep) = ("Rollback (回滾)", "Lockstep (鎖步)");
        let without = |seats: &'static [usize]| {
            move |state: &mut Value| {
                for &seat in seats {
                    state["players"][seat].as_object_mut().unwrap().remove("rb");
                }
            }
        };
        assert!(!shows(3, &|_| (), (rollback, "not used", "")));
        assert!(!shows(9, &|_| (), (rollback, "not used", "")));
        let one = "Lockstep: P2 lacks Rollback";
        assert!(!shows(3, &without(&[1]), (rollback, "3 frames", one)));
        let two = "Lockstep: P1 P3 lack it";
        assert!(!shows(3, &without(&[0, 2]), (rollback, "3 frames", two)));
        let other = |state: &mut Value| state["players"][2]["rb"] = 2.into();
        let differ = "Lockstep: versions differ";
        assert!(!shows(3, &other, (rollback, "3 frames", differ)));
        let chosen = |state: &mut Value| state["config"]["rollback"] = Value::Null;
        assert!(!shows(3, &chosen, (lockstep, "3 frames", "")));
        // There is nothing to choose with an old relay, and in the modes against the computer.
        let old = "Lockstep: old room service";
        assert!(shows(2, &chosen, (lockstep, "3 frames", old)));
        for mode in [1, 2] {
            let alone = |state: &mut Value| state["config"]["mode"] = mode.into();
            assert!(shows(
                3,
                &alone,
                (lockstep, "3 frames", "Rollback: Versus only")
            ));
        }
    }

    #[test]
    fn the_host_chooses_between_rollback_and_lockstep() {
        let mut seated = joined_with(3);
        seated.relay(rollback_room("lobby", 0));
        let step = |seated: &mut Seated, item: RoomItem| {
            seated.client.command(&mut seated.app, item, 1);
            seated.pass(0.0);
            seated
                .sent()
                .pop()
                .map(|sent| sent["config"]["rollback"].clone())
        };
        assert!(open_items(seated.view()).contains(&RoomItem::Sync));
        assert_eq!(
            step(&mut seated, RoomItem::Difficulty),
            Some(json!(true)),
            "kept"
        );
        assert_eq!(step(&mut seated, RoomItem::Sync), Some(Value::Null));
        assert!(!seated.row(RoomItem::Delay).locked);
        assert_eq!(step(&mut seated, RoomItem::Sync), Some(json!(true)));
        // Another mode has no choice, but what was chosen is still there afterwards.
        assert_eq!(step(&mut seated, RoomItem::Mode), Some(json!(true)));
        assert!(!open_items(seated.view()).contains(&RoomItem::Sync));
        assert_eq!(step(&mut seated, RoomItem::Sync), None);

        // A guest sees it. An older relay would not know what is meant.
        seated.relay(json!({"type": "pong", "time": 0}));
        let mut guest = joined_with(3);
        guest.relay(rollback_room("lobby", 1));
        assert!(guest.row(RoomItem::Sync).locked);
        assert_eq!(step(&mut guest, RoomItem::Sync), None);
        let mut old = joined_with(2);
        old.relay(rollback_room("lobby", 0));
        assert_eq!(step(&mut old, RoomItem::Sync), None);
    }

    /// A room with a guest: the host plays Firen of NTSD, and a computer Freeze of NTSD.
    fn mixed_room(phase: &str, slot: usize) -> Value {
        let mut state = rollback_room(phase, slot);
        state["guests"] = json!(["ntsd"]);
        state["players"][0]["home"] = "ntsd".into();
        state["config"]["bots"] = json!([{"fighter": 8, "team": 2, "home": "ntsd"}]);
        state
    }

    fn in_mixed_room(slot: usize) -> Seated {
        let mut seated = Seated::asking_with(CODE, "ntsd");
        let found = json!({
            "type": "found", "edition": "vanilla", "code": CODE, "guests": ["ntsd"],
        });
        seated.relay(found);
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE, "rev": 4}));
        seated.relay(mixed_room("lobby", slot));
        assert_eq!(seated.client.end(), None);
        seated.sent();
        seated
    }

    fn failure(seated: &Seated) -> &str {
        match seated.client.end() {
            Some(RoomEnd::Failed(text)) => {
                assert!(text.is_ascii() && text.len() <= 50, "{text}");
                text
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_room_calls_the_fighters_of_a_guest_by_their_home() {
        // Only a room with guests says so. The others are what they were for older services.
        assert!(Seated::asking("").sent()[0].get("guests").is_none());
        let mut host = Seated::asking_with("", "ntsd,ver3");
        let create = &host.sent()[0];
        assert_eq!(create["guests"], json!(["ntsd", "ver3"]));
        assert_eq!(create["rb"], lf2_app::ROLLBACK_RULES);

        let mut seated = in_mixed_room(0);
        let view = seated.view();
        assert_eq!(view.detail, "vanilla + ntsd");
        assert_eq!(view.sync_note, "", "the next match uses rollback");
        let shown = view
            .seats
            .iter()
            .map(|seat| (seat.fighter, seat.fighter_name.as_str()));
        let expected = [(100_007, "Firen"), (11, "Davis"), (100_008, "Freeze")];
        assert_eq!(shown.collect::<Vec<_>>(), expected);

        // The guests come after the last fighter of the edition itself.
        let keys = seated.client.catalog.fighters.iter();
        let keys: Vec<ObjectKey> = keys.map(|choice| choice.key).collect();
        let own = app(Edition::Vanilla).roster().len() - 1;
        let (hosts, guests) = keys.split_at(own);
        assert!(hosts.iter().all(|key| key.edition == Edition::Vanilla));
        assert!(!guests.is_empty() && guests.iter().all(|key| key.edition == Edition::Ntsd));
        let at = |key: ObjectKey| keys.iter().position(|&other| other == key).unwrap() as i32;
        let naruto = ObjectKey {
            edition: Edition::Ntsd,
            id: 7,
        };
        let across = at(naruto) - at(vanilla(7));
        for (step, home) in [(-across, None), (across, Some("ntsd"))] {
            seated
                .client
                .command(&mut seated.app, RoomItem::Fighter, step);
            let mut select = json!({"type": "select", "fighter": 7, "team": 1});
            if let Some(home) = home {
                select["home"] = home.into();
            }
            assert_eq!(seated.sent(), [select]);
        }

        // The rules go to the relay as a whole, with the homes of the computers.
        seated
            .client
            .command(&mut seated.app, RoomItem::Computers, 1);
        let bots = json!([
            {"fighter": 8, "team": 2, "home": "ntsd"}, {"fighter": keys[0].id, "team": 2},
        ]);
        assert_eq!(seated.sent().pop().unwrap()["config"]["bots"], bots);
    }

    #[test]
    fn the_guests_of_a_room_are_loaded_before_a_seat_is_taken() {
        let found = |guests: Value| {
            let mut found = json!({"type": "found", "edition": "vanilla", "code": CODE});
            found["guests"] = guests;
            found
        };
        let mut seated = Seated::asking(CODE);
        let naruto = ObjectKey {
            edition: Edition::Ntsd,
            id: 8,
        };
        seated.client.set_choice(Some(naruto), None);
        seated.sent();
        seated.relay(found(json!(["ntsd"])));
        let setup = |edition, guests: &[Edition]| Setup {
            edition,
            guests: guests.to_vec(),
        };
        let wanted = setup(Edition::Vanilla, &[Edition::Ntsd]);
        assert_eq!(seated.client.wanted_setup(), Some(&wanted));
        assert_eq!(seated.sent(), [] as [Value; 0], "not with other data");
        let alone = seated.app.online_build();
        bring(&mut seated.app, "ntsd");
        seated.app.router.change_scene(SceneId::NetLobby, None);
        seated.client.setup_is_loaded(&mut seated.app);
        assert_eq!(seated.client.wanted_setup(), None);
        let join = seated.sent().pop().unwrap();
        assert_eq!(
            (&join["type"], &join["code"]),
            (&json!("join"), &json!(CODE))
        );
        assert_eq!(join["build"], seated.app.online_build());
        assert_ne!(join["build"], alone);
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE, "rev": 4}));
        seated.relay(mixed_room("lobby", 1));
        assert_eq!(seated.view().notice, "Loaded for this room: ntsd.");
        assert!(!seated.view().notice_is_error);
        // The fighter of the command line can be one who came with the room.
        let select = json!({"type": "select", "fighter": 8, "team": 2, "home": "ntsd"});
        assert_eq!(seated.sent(), [select]);

        // The other way around, this game brings guests that the room does not have.
        let mut seated = Seated::asking_with(CODE, "ntsd");
        seated.relay(json!({"type": "found", "edition": "vanilla", "code": CODE}));
        let wanted = setup(Edition::Vanilla, &[]);
        assert_eq!(seated.client.wanted_setup(), Some(&wanted));
        bring(&mut seated.app, "");
        seated.app.router.change_scene(SceneId::NetLobby, None);
        seated.client.setup_is_loaded(&mut seated.app);
        assert_eq!(seated.sent().pop().unwrap()["build"], alone);
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE, "rev": 4}));
        seated.relay(room("lobby", DAVIS, false));
        let notice = &seated.view().notice;
        assert_eq!(notice, "This room plays without guest fighters.");
        assert!(notice.len() <= 50);

        // The room can also play another edition altogether. The fighters are others then.
        let mut seated = Seated::asking(CODE);
        seated.relay(json!({"type": "found", "edition": "ver3", "code": CODE, "guests": ["ntsd"]}));
        let wanted = setup(Edition::Kate3, &[Edition::Ntsd]);
        assert_eq!(seated.client.wanted_setup(), Some(&wanted));
        seated.app = app_with_guests(Edition::Kate3, "ntsd");
        seated.app.router.change_scene(SceneId::NetLobby, None);
        seated.client.setup_is_loaded(&mut seated.app);
        let join = seated.sent().pop().unwrap();
        assert_eq!(join["edition"], "ver3");
        assert_eq!(join["build"], seated.app.online_build());
        seated.relay(json!({"type": "seat", "ticket": "first", "code": CODE, "rev": 4}));
        let mut state = mixed_room("lobby", 1);
        state["edition"] = "ver3".into();
        seated.relay(state);
        let view = seated.view();
        assert_eq!(view.notice, "Loaded for this room: ver3, ntsd.");
        assert!(view.detail.starts_with("ver3 + ntsd"), "{}", view.detail);

        // Nobody can bring an edition that this program has never heard of.
        for guests in [json!(["ver9"]), json!([1])] {
            let mut seated = Seated::asking(CODE);
            seated.relay(found(guests));
            let text = "This version does not know the room's edition.";
            assert_eq!(failure(&seated), text);
        }
    }

    #[test]
    fn a_room_that_does_not_have_the_guests_of_this_game_is_left() {
        for (rev, text) in [
            (3, "This room service cannot mix editions."),
            (4, "The room has other guests than this game."),
        ] {
            let mut seated = Seated::asking_with("", "ntsd");
            seated.relay(json!({"type": "seat", "ticket": "t", "code": CODE, "rev": rev}));
            seated.sent();
            seated.relay(room("lobby", DAVIS, false));
            assert_eq!(failure(&seated), text);
            assert_eq!(seated.sent(), [json!({"type": "leave"})]);
        }
    }

    #[test]
    fn a_match_of_a_room_with_guests_runs_in_lockstep_if_the_relay_says_so() {
        let mut computers = [0, 1].map(in_mixed_room);
        let home = 1 << 25;
        let slots = [
            7 | 1 << 16 | home,
            DAVIS as u32 | 1 << 16,
            8 | 1 << 16 | 1 << 24 | home,
        ];
        // Versus with two teams, and a stage together.
        for (epoch, mode, map) in [(1, 0, 2), (2, 1, 0)] {
            let mut slots = slots;
            if mode == 0 {
                slots[1] = DAVIS as u32 | 2 << 16;
            }
            for (slot, seated) in computers.iter_mut().enumerate() {
                let mut state = mixed_room("sync", slot);
                (state["config"]["mode"], state["config"]["map"]) = (mode.into(), map.into());
                seated.relay(state.clone());
                seated.sent();
                seated.relay(json!({
                    "type": "prepare", "game": "match", "epoch": epoch, "seed": 77, "frame": 0,
                    "config": state["config"], "guests": ["ntsd"], "slots": slots, "slot": slot,
                }));
                let check = seated.sent().pop().unwrap();
                assert_eq!(check["type"], "check", "{check}");
                assert!(seated.app.online.active && seated.app.rollback.is_none());
                seated.relay(json!({"type": "go", "game": "match", "epoch": epoch, "frame": 0}));
            }
            for frame in 1..=120 {
                let keys = [frame % 7 * 8, frame % 5 * 16];
                for seated in &mut computers {
                    seated.relay(json!({
                        "type": "frame", "game": "match", "epoch": epoch, "frame": frame, "keys": keys,
                    }));
                }
            }
            for seated in &mut computers {
                seated.play_to(120);
            }
            let [first, second] = &computers;
            assert_eq!(first.app.online_hash(), second.app.online_hash());
            for seated in &mut computers {
                seated.relay(json!({"type": "ended", "reason": "对局结束", "result": 1}));
                seated.relay(mixed_room("lobby", 0));
                seated.sent();
            }
        }
    }

    #[test]
    fn a_match_of_a_room_with_guests_runs_with_rollback() {
        let home = 1 << 25;
        let slots = [
            7 | 1 << 16 | home,
            DAVIS as u32 | 2 << 16,
            8 | 2 << 16 | 1 << 24 | home,
        ];
        let mut pair = Pair::synced_in(mixed_room, [0, 1].map(in_mixed_room), &slots);
        for seated in &pair.0 {
            assert!(seated.app.rollback.is_some() && !seated.app.online.active);
            let (db, pool) = (seated.app.db.as_ref().unwrap(), &seated.app.world.pool);
            // Those at the keys come first, and the computers have places of their own.
            let there = (0..pool.exists.len()).filter(|&slot| pool.exists[slot]);
            let ids = there.map(|slot| db.file(pool.slots[slot].file_idx).unwrap().id);
            assert_eq!(ids.collect::<Vec<_>>(), [100_007, 11, 100_008]);
        }
        pair.go();
        for frame in 0..120 {
            // Each of them walks at times of their own, so both have to guess wrong now and then.
            for (slot, seated) in pair.0.iter_mut().enumerate() {
                let key = seated.app.router.control_cfg.players[0].keys[3 + slot] as u8;
                match (frame + 5 * slot) % 20 {
                    0 => seated.app.send_vk_down(key),
                    10 => seated.app.send_vk_up(key),
                    _ => {}
                }
            }
            assert_eq!(pair.frame().concat(), [] as [Value; 0], "only datagrams");
        }
        pair.compare(100);
    }

    /// The relay does not know the fighters, so it starts matches that nobody can play.
    #[test]
    fn a_match_that_cannot_be_set_up_says_why_and_leaves_the_room_open() {
        let mut seated = in_mixed_room(1);
        let mut state = mixed_room("sync", 1);
        state["players"][0]["fighter"] = 999.into();
        seated.relay(state.clone());
        let unknown = &seated.view().seats[0];
        assert_eq!(
            (unknown.fighter, unknown.fighter_name.as_str()),
            (u32::MAX, "ntsd:999")
        );
        let prepare = |slot: u32, guests: Value| {
            json!({
                "type": "prepare", "game": "match", "epoch": 1, "seed": 77, "frame": 0,
                "config": state["config"], "guests": guests, "slot": 1,
                "slots": [slot, DAVIS as u32 | 2 << 16, 8 | 2 << 16 | 1 << 24 | 1 << 25],
            })
        };
        let ntsd = 1 << 25;
        for (message, text) in [
            (
                prepare(999 | 1 << 16 | ntsd, json!(["ntsd"])),
                "P1 has a fighter unknown here: ntsd:999.",
            ),
            (
                prepare(7 | 1 << 16 | ntsd, json!(["ver3"])),
                "The match has other guests than this game.",
            ),
            (
                prepare(7 | 1 << 16 | ntsd, Value::Null),
                "The match has other guests than this game.",
            ),
        ] {
            assert!(text.len() <= 50);
            seated.sent();
            seated.relay(message);
            let abort = json!({"type": "abort", "game": "match", "epoch": 1});
            assert_eq!(seated.sent(), [abort]);
            assert!(!seated.app.online.active && !seated.app.in_battle());
            // The answer of the relay does not take the reason away.
            seated.relay(json!({"type": "ended", "reason": "本局已取消，回到准备区"}));
            seated.relay(mixed_room("lobby", 1));
            assert_eq!(seated.view().notice, text);
            assert!(seated.view().notice_is_error);
            assert_eq!(seated.client.end(), None);
        }
        // It only counts for the match it was about.
        seated.relay(prepare(7 | 1 << 16 | ntsd, json!(["ntsd"])));
        assert_eq!(seated.sent().pop().unwrap()["type"], "check");
        seated.relay(json!({"type": "ended", "reason": "本局已取消，回到准备区"}));
        seated.relay(mixed_room("lobby", 1));
        assert_eq!(seated.view().notice, "The match was called off.");
    }

    #[test]
    fn a_mod_that_rollback_cannot_take_back_is_told_to_the_room() {
        let mut seated = Seated::asking(CODE);
        let item = r#"lf2.register_item({ id = 100, name = "Blade", type = 1,
            hooks = { on_tick = function(ctx, self) self.vars.age = 1 end } })"#;
        seated.app.eval_lua_mod("blade.lua", item).unwrap();
        assert_eq!(seated.app.rollback_rules(), 0);
        seated.sent();
        seated.relay(json!({"type": "found", "edition": "vanilla", "code": CODE}));
        let join = seated.sent().remove(0);
        assert_eq!(join["type"], "join");
        assert!(join.get("rb").is_none());
    }

    #[test]
    fn ntsd_has_no_chinese_words_in_a_room() {
        let mut seated = joined_with(3);
        seated.client.catalog.edition = Edition::Ntsd;
        seated.relay(rollback_room("lobby", 0));
        let sync = seated.row(RoomItem::Sync);
        assert_eq!(
            (sync.label.as_str(), sync.value.as_str()),
            ("Sync", "Rollback")
        );
    }
}
