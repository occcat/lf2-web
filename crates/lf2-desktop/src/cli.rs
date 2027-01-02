//! Command-line configuration for the 64-bit native LF2 desktop client.

use std::path::PathBuf;

use lf2_core::constants::Edition;
use lf2_core::ObjectKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliConfig {
    /// Run without creating an OS window (automated smoke tests & remote/service sessions).
    pub headless: bool,
    /// Legacy `--test` compatibility flag (enables finite-frame automated verification).
    pub test_mode: bool,
    /// Stop cleanly after `N` frames (defaults to `30` when `--test` is set without `--frames`).
    pub max_frames: Option<u64>,
    /// Root directory containing `dist/` assets, `bgm/`, or custom `.lua` scripts.
    pub assets_dir: PathBuf,
    /// Selected edition (`vanilla`, `ver1`, `ver2`, `ver3`, `ntsd`).
    pub edition: Edition,
    /// Where files from other players are (default: a folder of this user, except without a window).
    pub borrowed_dir: Option<PathBuf>,
    /// The editions whose fighters play along with those of [`Self::edition`], if the player named
    /// any or wants none. See [`Self::guests_to_load`].
    pub guests: Option<Vec<Edition>>,
    /// Initial window scale multiplier (`1` = `794x550`, `2` = `1588x1100`), lowered if the window
    /// would not fit on the screen.
    pub scale: u32,
    /// Let the CPU draw the picture even if the graphics card could.
    pub cpu_drawing: bool,
    /// Blur the enlarged picture like a plain linear filter instead of keeping pixels crisp.
    pub linear_filter: bool,
    /// Keep the original 16-bit ground fill colour instead of matching it to the ground tiles.
    pub no_ground_blend: bool,
    /// Whether movement between logic ticks is drawn in this run, as often as the display shows a
    /// picture, if the command line says so. See [`Self::interpolates`].
    pub interpolate: Option<bool>,
    /// Start in borderless fullscreen mode.
    pub fullscreen: bool,
    /// Disable OS audio stream initialization (force silent mixer).
    pub no_audio: bool,
    /// Repeats the random players and maps of a run (default: another seed each time, except
    /// without a window).
    pub seed: Option<u32>,
    /// Dynamic content-addressed character/mod packs (`http(s)://...` or local dir) to stream & mount.
    pub mount_packs: Vec<String>,
    /// Wait on this UDP address for a 2P GGPO rollback match (e.g. `0.0.0.0:19999`).
    pub net_host: Option<String>,
    /// Join the match hosted at this UDP address (e.g. `127.0.0.1:19999`).
    pub net_connect: Option<String>,
    /// Run a standalone `UdpRoomRelay` on this bind address, or route rollback UDP through it.
    pub net_relay: Option<String>,
    /// Room ID (`u32`) used when joining a `UdpRoomRelay` (default: `1`).
    pub net_room: u32,
    /// Deterministic PRNG seed used for GGPO rollback matches (default: `0x1F2026`). A guest that
    /// joins without a relay gets it from the host.
    pub net_seed: u32,
    /// Where the relay of the online rooms is: a host, with a port unless it is `18767`.
    pub room_relay: String,
    /// Take a seat in the room with this number, next to players of the web page.
    pub room_join: Option<String>,
    /// Open a new room at the relay.
    pub room_create: bool,
    /// What the others in the room call this player (default: `Player` and three digits).
    pub room_name: Option<String>,
    /// Get ready in the room right away and, as its host, start once everybody is ready.
    pub room_ready: bool,
    /// Get the files that a room needs from the others without asking.
    pub room_fetch: bool,
    /// Give files to the others in a room.
    pub room_share: bool,
    /// Reach the others in a room without the relay where possible. They get to know the address of
    /// this computer then.
    pub direct: bool,
    /// The fighter to take in the room (default: the first one of the edition).
    pub room_fighter: Option<ObjectKey>,
    /// The team to join in a versus match, `1` to `4` (default: one of your own).
    pub room_team: Option<u32>,
}

impl Default for CliConfig {
    fn default() -> Self {
        let default_assets = if PathBuf::from("dist").is_dir() {
            PathBuf::from("dist")
        } else {
            PathBuf::from(".")
        };
        Self {
            headless: false,
            test_mode: false,
            max_frames: None,
            assets_dir: default_assets,
            edition: Edition::Kate1,
            borrowed_dir: None,
            guests: None,
            scale: 1,
            cpu_drawing: false,
            linear_filter: false,
            no_ground_blend: false,
            interpolate: None,
            fullscreen: false,
            no_audio: false,
            seed: None,
            mount_packs: Vec::new(),
            net_host: None,
            net_connect: None,
            net_relay: None,
            net_room: 1,
            net_seed: 0x001F_2026,
            room_relay: "127.0.0.1".into(),
            room_join: None,
            room_create: false,
            room_name: None,
            room_ready: false,
            room_fetch: false,
            room_share: true,
            direct: true,
            room_fighter: None,
            room_team: None,
        }
    }
}

impl CliConfig {
    pub fn parse_env() -> Result<Self, String> {
        Self::parse_args(std::env::args().skip(1))
    }

    pub fn parse_args<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut cfg = Self::default();
        let mut room_fighter = None;
        let mut iter = args.into_iter().map(Into::into);
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--headless" => cfg.headless = true,
                "--test" => {
                    cfg.test_mode = true;
                    cfg.headless = true;
                }
                "--frames" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --frames".to_string())?;
                    let parsed: u64 = val
                        .parse()
                        .map_err(|_| format!("invalid --frames value: {val}"))?;
                    if parsed == 0 {
                        return Err("--frames must be >= 1".to_string());
                    }
                    cfg.max_frames = Some(parsed);
                }
                "--assets" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --assets".to_string())?;
                    cfg.assets_dir = PathBuf::from(val);
                }
                "--borrowed" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --borrowed".to_string())?;
                    cfg.borrowed_dir = Some(PathBuf::from(val));
                }
                "--edition" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --edition".to_string())?;
                    cfg.edition = parse_edition(&val)?;
                }
                "--guests" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --guests".to_string())?;
                    let guests = val.split(',').map(|guest| parse_edition(guest.trim()));
                    cfg.guests = Some(if val == "none" {
                        Vec::new()
                    } else {
                        guests.collect::<Result<_, _>>()?
                    });
                }
                "--scale" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --scale".to_string())?;
                    let parsed: u32 = val
                        .parse()
                        .map_err(|_| format!("invalid --scale value: {val}"))?;
                    cfg.scale = parsed.clamp(1, 4);
                }
                "--render" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --render".to_string())?;
                    cfg.cpu_drawing = match val.as_str() {
                        "auto" => false,
                        "cpu" => true,
                        _ => return Err(format!("invalid --render value: {val}")),
                    };
                }
                "--linear" => cfg.linear_filter = true,
                "--no-ground-blend" => cfg.no_ground_blend = true,
                "--interpolate" => cfg.interpolate = Some(true),
                "--no-interpolate" => cfg.interpolate = Some(false),
                "--fullscreen" => cfg.fullscreen = true,
                "--no-audio" => cfg.no_audio = true,
                "--mount-pack" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --mount-pack".to_string())?;
                    cfg.mount_packs.push(val);
                }
                "--net-host" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --net-host".to_string())?;
                    cfg.net_host = Some(val);
                }
                "--net-connect" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --net-connect".to_string())?;
                    cfg.net_connect = Some(val);
                }
                "--net-relay" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --net-relay".to_string())?;
                    cfg.net_relay = Some(val);
                }
                "--net-room" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --net-room".to_string())?;
                    cfg.net_room = val
                        .parse::<u32>()
                        .map_err(|_| format!("invalid --net-room value: {val}"))?;
                }
                "--seed" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --seed".to_string())?;
                    cfg.seed = Some(
                        val.parse::<u32>()
                            .map_err(|_| format!("invalid --seed value: {val}"))?,
                    );
                }
                "--net-seed" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --net-seed".to_string())?;
                    cfg.net_seed = val
                        .parse::<u32>()
                        .map_err(|_| format!("invalid --net-seed value: {val}"))?;
                }
                "--room-relay" => {
                    cfg.room_relay = iter
                        .next()
                        .filter(|val| !val.trim().is_empty())
                        .ok_or_else(|| "missing value after --room-relay".to_string())?;
                }
                "--room-join" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --room-join".to_string())?;
                    if val.len() != 6 || !val.bytes().all(|c| c.is_ascii_digit()) {
                        return Err(format!("--room-join takes the six digits of a room: {val}"));
                    }
                    cfg.room_join = Some(val);
                }
                "--room-create" => cfg.room_create = true,
                "--room-name" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --room-name".to_string())?;
                    let name = val.trim();
                    // What the relay accepts. It counts as the web page does, in UTF-16.
                    let fits = (1..=16).contains(&name.encode_utf16().count());
                    if !fits || name.chars().any(char::is_control) {
                        return Err(format!("--room-name takes 1 to 16 characters: {val}"));
                    }
                    cfg.room_name = Some(name.to_string());
                }
                "--room-ready" => cfg.room_ready = true,
                "--room-fetch" => cfg.room_fetch = true,
                "--room-no-share" => cfg.room_share = false,
                "--no-direct" => cfg.direct = false,
                "--room-fighter" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --room-fighter".to_string())?;
                    room_fighter = Some(val);
                }
                "--room-team" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --room-team".to_string())?;
                    let team = val.parse::<u32>().ok().filter(|n| (1..=4).contains(n));
                    let team = team.ok_or_else(|| format!("invalid --room-team value: {val}"))?;
                    cfg.room_team = Some(team);
                }
                "-h" | "--help" => return Err(Self::usage().to_string()),
                other => return Err(format!("unknown argument: {other}\n\n{}", Self::usage())),
            }
        }
        if cfg.room_join.is_some() && cfg.room_create {
            return Err("--room-join and --room-create exclude each other".to_string());
        }
        cfg.check_guests()?;
        // The edition may come after the fighter.
        let fighter = room_fighter.map(|val| cfg.read_fighter(&val));
        cfg.room_fighter = fighter.transpose()?;
        if cfg.test_mode && cfg.max_frames.is_none() {
            cfg.max_frames = Some(30);
        }
        Ok(cfg)
    }

    /// The guests to start with, or `None` for the usual ones, as far as their files are there. Runs
    /// without a window are tests and only get what they name. In a direct match both sides need the
    /// same guests, and a match of two different players can only count on having none.
    pub fn guests_to_load(&self) -> Option<Vec<Edition>> {
        let plain = self.headless || self.net_host.is_some() || self.net_connect.is_some();
        self.guests.clone().or_else(|| plain.then(Vec::new))
    }

    /// Windows show the movement between logic ticks unless the player does not want it, here or in
    /// the menu of an earlier run. Runs without one are tests, and their pictures are those of whole
    /// ticks.
    pub fn interpolates(&self) -> bool {
        self.interpolate.unwrap_or(!self.headless)
    }

    fn check_guests(&self) -> Result<(), String> {
        let guests = self.guests.as_deref().unwrap_or_default();
        for (n, guest) in guests.iter().enumerate() {
            let name = guest.as_str();
            if *guest == self.edition {
                return Err(format!("--guests {name}: that is the edition itself"));
            }
            if guests[..n].contains(guest) {
                return Err(format!("--guests names {name} twice"));
            }
        }
        Ok(())
    }

    /// `38` is a fighter of the edition itself, and `ntsd:38` one of a guest. A room that somebody
    /// else opened may bring guests that were not named here.
    fn read_fighter(&self, val: &str) -> Result<ObjectKey, String> {
        let edition = self.edition;
        let own = val.parse().map(|id| ObjectKey { edition, id }).ok();
        let fighter = own.or_else(|| val.parse().ok());
        let fighter = fighter.filter(|fighter| (1..=65535).contains(&fighter.id));
        let fighter = fighter.ok_or_else(|| {
            format!("invalid --room-fighter value: {val}, expected e.g. 38 or ntsd:38")
        })?;
        let home = fighter.edition;
        let guests = self.guests.as_deref().unwrap_or_default();
        if self.room_create && home != edition && !guests.contains(&home) {
            let home = home.as_str();
            return Err(format!("--room-fighter {val} needs --guests {home}"));
        }
        Ok(fighter)
    }

    pub const fn usage() -> &'static str {
        "Usage: lf2-desktop [OPTIONS]\n\
         \n\
         Options:\n\
           --headless             Run without opening an OS window\n\
           --test                 Automated headless smoke mode (defaults to 30 frames)\n\
           --frames <N>           Exit cleanly after running N frames\n\
           --assets <DIR>         Asset/script root directory (default: ./dist or .)\n\
           --edition <ED>         Edition: vanilla | ver1 | ver2 | ver3 | ntsd\n\
           --guests <ED,...>      Editions whose fighters play along, also in a new online room, or\n\
         \x20                         none (default: ntsd with ver1 to ver3, and ver3 with ntsd)\n\
           --borrowed <DIR>       Where files from other players are (default: a folder of yours)\n\
           --scale <1..4>         Initial window scale (default: 1), lower if the screen is too small\n\
           --render <auto|cpu>    What draws the picture: the GPU if it can (default), or the CPU\n\
           --linear               Soften the enlarged picture instead of keeping pixels crisp\n\
           --no-ground-blend      Paint ground fills like the original (differs on custom maps only)\n\
           --no-interpolate       Draw at most 30 pictures a second in this run instead of as many\n\
         \x20                         as the display shows, which is less smooth but uses less CPU\n\
           --interpolate          The opposite. Without either, a window does what Control Settings\n\
         \x20                         says (default: on), and --headless does not interpolate\n\
           --fullscreen           Start in borderless fullscreen (Alt+Enter switches)\n\
           --no-audio             Disable OS audio device output\n\
           --seed <SEED>          Get the same random players and maps in every run\n\
           --mount-pack <URL|DIR> Stream & hot-mount a content-addressed character/mod pack\n\
           --net-host <ADDR>      Wait for an opponent on UDP ADDR, e.g. 0.0.0.0:12345\n\
           --net-connect <ADDR>   Join the match hosted at UDP ADDR, e.g. 192.168.1.20:12345\n\
           --net-relay <ADDR>     Run standalone UDP room relay (or route peers via ADDR)\n\
           --net-room <ID>        Relay room ID (default: 1)\n\
           --net-seed <SEED>      Match seed. With a relay, both sides need the same\n\
           --room-join <CODE>     Join the online room with this number, as on the web page\n\
           --room-create          Open a new online room\n\
           --room-relay <HOST>    Where the relay of the rooms is (default: 127.0.0.1, port 18767)\n\
           --room-name <NAME>     Your name in the room (default: Player and three digits)\n\
           --room-ready           Get ready at once; as the host, start when everybody is ready\n\
           --room-fetch           Get files that the room needs from the others without asking\n\
           --room-no-share        Do not give files to the others in a room\n\
           --no-direct            Only reach the others in a room through the relay this time, which\n\
         \x20                         hides your address from them\n\
           --room-fighter <ID>    The fighter to take in the room, e.g. 38, or ntsd:38 for a guest\n\
           --room-team <1..4>     The team to join in a versus match (default: one of your own)"
    }
}

fn parse_edition(raw: &str) -> Result<Edition, String> {
    match raw.to_ascii_lowercase().as_str() {
        "vanilla" | "0" => Ok(Edition::Vanilla),
        "ver1" | "kate1" | "1" => Ok(Edition::Kate1),
        "ver2" | "kate2" | "2" => Ok(Edition::Kate2),
        "ver3" | "kate3" | "3" => Ok(Edition::Kate3),
        "ntsd" | "4" => Ok(Edition::Ntsd),
        _ => Err(format!(
            "unknown edition '{raw}'; expected vanilla|ver1|ver2|ver3|ntsd"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guests_are_other_editions_for_matches_on_this_computer() {
        let parse = |args: &str| CliConfig::parse_args(args.split(' ')).map(|cfg| cfg.guests);
        assert_eq!(parse("--edition ver3"), Ok(None));
        assert_eq!(
            parse("--guests ntsd,vanilla --edition ver3"),
            Ok(Some(vec![Edition::Ntsd, Edition::Vanilla]))
        );
        assert_eq!(parse("--guests none"), Ok(Some(Vec::new())));
        for (args, reason) in [
            ("--guests", "missing value"),
            ("--guests naruto", "unknown edition 'naruto'"),
            ("--guests ntsd,none", "unknown edition 'none'"),
            ("--guests ntsd --edition ntsd", "the edition itself"),
            ("--guests ntsd,vanilla,ntsd", "ntsd twice"),
        ] {
            let err = parse(args).unwrap_err();
            assert!(err.contains(reason), "{args}: {err}");
        }
        for online in [
            "--net-host 0.0.0.0:1",
            "--room-join 123456",
            "--room-create",
        ] {
            let guests = parse(&format!("{online} --guests ntsd"));
            assert_eq!(guests, Ok(Some(vec![Edition::Ntsd])), "{online}");
        }
    }

    #[test]
    fn the_usual_guests_only_come_to_players_who_did_not_choose() {
        let load = |args: &str| {
            let cfg = CliConfig::parse_args(args.split(' ')).expect("valid cli");
            cfg.guests_to_load()
        };
        for usual in ["--scale 1", "--room-create", "--room-join 123456"] {
            assert_eq!(load(usual), None, "{usual}");
        }
        for alone in [
            "--guests none",
            "--headless",
            "--net-host 0.0.0.0:1",
            "--net-connect 127.0.0.1:1",
        ] {
            assert_eq!(load(alone), Some(Vec::new()), "{alone}");
        }
        let named = load("--headless --guests ntsd");
        assert_eq!(named, Some(vec![Edition::Ntsd]));
    }

    #[test]
    fn the_fighter_for_a_room_can_come_from_another_edition() {
        let parse = |args: &str| CliConfig::parse_args(args.split(' ')).map(|cfg| cfg.room_fighter);
        let ntsd = ObjectKey {
            edition: Edition::Ntsd,
            id: 38,
        };
        // A number alone is somebody of the edition itself, wherever that stands.
        for args in [
            "--room-create --room-fighter 38 --edition ntsd",
            "--room-create --room-fighter ntsd:38 --guests ntsd",
            "--room-create --room-fighter ntsd:38 --edition ntsd",
            "--room-join 123456 --room-fighter ntsd:38",
        ] {
            assert_eq!(parse(args), Ok(Some(ntsd)), "{args}");
        }
        // Whoever joins a room gets its guests, but a new room only has those that are named.
        let err = parse("--room-create --room-fighter ntsd:38").unwrap_err();
        assert!(err.contains("needs --guests ntsd"), "{err}");
        for bad in [
            "0",
            "65536",
            "-1",
            "ntsd",
            "ntsd:",
            "ntsd:0",
            "ntsd:65536",
            "naruto:38",
        ] {
            assert!(parse(&format!("--room-fighter {bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_headless_and_legacy_test_flags() {
        let cfg = CliConfig::parse_args(["--headless", "--frames", "30", "--edition", "ntsd"])
            .expect("valid cli");
        assert!(cfg.headless);
        assert_eq!(cfg.max_frames, Some(30));
        assert_eq!(cfg.edition, Edition::Ntsd);

        let legacy = CliConfig::parse_args(["--test"]).expect("legacy --test");
        assert!(legacy.headless && legacy.test_mode);
        assert_eq!(legacy.max_frames, Some(30));
    }

    #[test]
    fn ground_blend_is_on_unless_disabled() {
        let parse = |args: &[&str]| CliConfig::parse_args(args.iter().copied()).expect("valid cli");
        assert!(!parse(&[]).no_ground_blend);
        assert!(parse(&["--no-ground-blend"]).no_ground_blend);
    }

    #[test]
    fn windows_interpolate_unless_told_otherwise() {
        let interpolates = |args: &str| {
            let args = args.split_whitespace();
            CliConfig::parse_args(args).map(|cfg| cfg.interpolates())
        };
        assert_eq!(interpolates(""), Ok(true));
        assert_eq!(interpolates("--interpolate"), Ok(true));
        assert_eq!(interpolates("--no-interpolate"), Ok(false));
        // The last one counts: an app passes its own options before those of the player.
        assert_eq!(interpolates("--interpolate --no-interpolate"), Ok(false));
        assert_eq!(interpolates("--no-interpolate --interpolate"), Ok(true));
        // The pictures of automated runs stay as they are, wherever the option is.
        assert_eq!(interpolates("--headless"), Ok(false));
        assert_eq!(interpolates("--test"), Ok(false));
        assert_eq!(interpolates("--interpolate --headless"), Ok(true));
        assert!(CliConfig::usage().contains("--no-interpolate"));
    }

    #[test]
    fn a_seed_is_only_set_on_request() {
        let seed = |args: &[&str]| CliConfig::parse_args(args.iter().copied()).map(|cfg| cfg.seed);
        assert_eq!(seed(&[]), Ok(None));
        assert_eq!(seed(&["--seed", "7"]), Ok(Some(7)));
        assert!(seed(&["--seed", "-1"]).is_err());
        assert!(seed(&["--seed"]).is_err());
    }

    #[test]
    fn a_room_is_named_by_six_digits_and_a_player_by_what_the_relay_accepts() {
        let parse = |args: &[&str]| CliConfig::parse_args(args.iter().copied());
        let cfg = parse(&[]).expect("valid cli");
        assert_eq!((cfg.room_join, cfg.room_create), (None, false));
        assert_eq!(cfg.room_relay, "127.0.0.1");

        let cfg = parse(&["--room-join", "012345", "--room-relay", "lf2.example:80"]);
        let cfg = cfg.expect("valid cli");
        assert_eq!(cfg.room_join.as_deref(), Some("012345"));
        assert_eq!(cfg.room_relay, "lf2.example:80");
        let cfg = parse(&[
            "--room-create",
            "--room-name",
            " \u{73a9}\u{5bb6} ",
            "--room-ready",
        ]);
        let cfg = cfg.expect("valid cli");
        assert!(cfg.room_create && cfg.room_ready);
        assert!(
            cfg.room_share && !cfg.room_fetch,
            "giving is on, and getting asks"
        );
        assert_eq!(cfg.room_name.as_deref(), Some("\u{73a9}\u{5bb6}"));
        let cfg = parse(&["--room-fetch", "--room-no-share"]).expect("valid cli");
        assert!(cfg.room_fetch && !cfg.room_share && cfg.direct);
        let cfg = parse(&["--headless", "--no-direct"]).expect("valid cli");
        assert!(!cfg.direct);

        for bad in [
            &["--room-join", "12345"][..],
            &["--room-join", "12345a"],
            &["--room-join", "123456", "--room-create"],
            &["--room-name", "seventeen letters"],
            &["--room-name", " "],
            &["--room-name", "a\tb"],
            &["--room-relay", ""],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        let cfg = parse(&["--room-fighter", "11", "--room-team", "4"]).expect("valid cli");
        let davis = "ver1:11".parse().ok();
        assert_eq!((cfg.room_fighter, cfg.room_team), (davis, Some(4)));
        for bad in [
            ["--room-team", "5"],
            ["--room-team", "0"],
            ["--room-fighter", "0"],
        ] {
            assert!(parse(&bad).is_err(), "{bad:?}");
        }
        for flag in [
            "--room-join",
            "--room-create",
            "--room-relay",
            "--room-name",
            "--room-ready",
            "--room-fighter",
            "--room-team",
        ] {
            assert!(CliConfig::usage().contains(flag), "{flag}");
        }
    }

    #[test]
    fn rejects_zero_frames_and_unknown_flags() {
        assert!(CliConfig::parse_args(["--frames", "0"]).is_err());
        assert!(CliConfig::parse_args(["--bogus"]).is_err());
    }
}
