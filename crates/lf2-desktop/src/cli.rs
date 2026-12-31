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
    /// The editions whose fighters play along with those of [`Self::edition`].
    pub guests: Vec<Edition>,
    /// Initial window scale multiplier (`1` = `794x550`, `2` = `1588x1100`), lowered if the window
    /// would not fit on the screen.
    pub scale: u32,
    /// Let the CPU draw the picture even if the graphics card could.
    pub cpu_drawing: bool,
    /// Blur the enlarged picture like a plain linear filter instead of keeping pixels crisp.
    pub linear_filter: bool,
    /// Keep the original 16-bit ground fill colour instead of matching it to the ground tiles.
    pub no_ground_blend: bool,
    /// Interpolate movement between logic ticks at the display's refresh rate.
    pub interpolate: bool,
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
            guests: Vec::new(),
            scale: 1,
            cpu_drawing: false,
            linear_filter: false,
            no_ground_blend: false,
            interpolate: false,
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
                    cfg.guests = guests.collect::<Result<_, _>>()?;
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
                "--interpolate" => cfg.interpolate = true,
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

    fn check_guests(&self) -> Result<(), String> {
        for (n, guest) in self.guests.iter().enumerate() {
            let name = guest.as_str();
            if *guest == self.edition {
                return Err(format!("--guests {name}: that is the edition itself"));
            }
            if self.guests[..n].contains(guest) {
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
        if self.room_create && home != edition && !self.guests.contains(&home) {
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
           --guests <ED,...>      Editions whose fighters play along, also in a new online room\n\
           --scale <1..4>         Initial window scale (default: 1), lower if the screen is too small\n\
           --render <auto|cpu>    What draws the picture: the GPU if it can (default), or the CPU\n\
           --linear               Soften the enlarged picture instead of keeping pixels crisp\n\
           --no-ground-blend      Paint ground fills like the original (differs on custom maps only)\n\
           --interpolate          Smoother motion on high-refresh displays (uses more CPU)\n\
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
        assert_eq!(parse("--headless"), Ok(Vec::new()));
        assert_eq!(
            parse("--guests ntsd,vanilla --edition ver3"),
            Ok(vec![Edition::Ntsd, Edition::Vanilla])
        );
        for (args, reason) in [
            ("--guests", "missing value"),
            ("--guests naruto", "unknown edition 'naruto'"),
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
            assert_eq!(guests, Ok(vec![Edition::Ntsd]), "{online}");
        }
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
    fn interpolation_is_off_unless_requested() {
        let parse = |args: &[&str]| CliConfig::parse_args(args.iter().copied()).expect("valid cli");
        assert!(!parse(&[]).interpolate);
        assert!(parse(&["--interpolate"]).interpolate);
        assert!(CliConfig::usage().contains("--interpolate"));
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
        assert_eq!(cfg.room_name.as_deref(), Some("\u{73a9}\u{5bb6}"));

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
