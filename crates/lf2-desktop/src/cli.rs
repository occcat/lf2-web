//! Command-line configuration for the 64-bit native LF2 desktop client.

use std::path::PathBuf;

use lf2_core::constants::Edition;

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
    /// Initial window scale multiplier (`1` = `794x550`, `2` = `1588x1100`).
    pub scale: u32,
    /// Use linear filtering instead of crisp pixel-art nearest sampling.
    pub linear_filter: bool,
    /// Start in borderless fullscreen mode.
    pub fullscreen: bool,
    /// Disable OS audio stream initialization (force silent mixer).
    pub no_audio: bool,
    /// Dynamic content-addressed character/mod packs (`http(s)://...` or local dir) to stream & mount.
    pub mount_packs: Vec<String>,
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
            scale: 1,
            linear_filter: false,
            fullscreen: false,
            no_audio: false,
            mount_packs: Vec::new(),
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
                "--scale" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --scale".to_string())?;
                    let parsed: u32 = val
                        .parse()
                        .map_err(|_| format!("invalid --scale value: {val}"))?;
                    cfg.scale = parsed.clamp(1, 4);
                }
                "--linear" => cfg.linear_filter = true,
                "--fullscreen" => cfg.fullscreen = true,
                "--no-audio" => cfg.no_audio = true,
                "--mount-pack" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value after --mount-pack".to_string())?;
                    cfg.mount_packs.push(val);
                }
                "-h" | "--help" => return Err(Self::usage().to_string()),
                other => return Err(format!("unknown argument: {other}\n\n{}", Self::usage())),
            }
        }
        if cfg.test_mode && cfg.max_frames.is_none() {
            cfg.max_frames = Some(30);
        }
        Ok(cfg)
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
           --scale <1..4>         Initial window integer scale (default: 1)\n\
           --linear               Enable linear filtering on framebuffer upscaling\n\
           --fullscreen           Start in borderless fullscreen\n\
           --no-audio             Disable OS audio device output\n\
           --mount-pack <URL|DIR> Stream & hot-mount a content-addressed character/mod pack"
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
    fn rejects_zero_frames_and_unknown_flags() {
        assert!(CliConfig::parse_args(["--frames", "0"]).is_err());
        assert!(CliConfig::parse_args(["--bogus"]).is_err());
    }
}
