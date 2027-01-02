//! Starts the game with everything that belongs to it, whatever the system is.

use crate::app_host::AppDesktopHost;
use crate::cli::CliConfig;
use crate::library::Library;
use crate::netplay::clock_seed;
use crate::notice::NoticeHost;
use crate::places::Places;
use crate::runner::run_with_host;
use crate::system::System;

/// Runs the game on `system` until the player leaves it.
///
/// Why it could not run is printed, and returned for those who show it in another way.
pub fn run_game(cfg: CliConfig, places: &Places, system: Box<dyn System>) -> Result<(), String> {
    // Automated runs do not depend on what the player got in a room some day.
    let borrowed = match &cfg.borrowed_dir {
        None if !cfg.headless || cfg.room_fetch => places.borrowed.clone(),
        named => named.clone(),
    };
    let library = Library::new(cfg.assets_dir.clone(), cfg.edition, borrowed);
    let fatal = |err| format!("fatal: {err}");
    match AppDesktopHost::load_from(library.clone(), cfg.guests_to_load().as_deref()) {
        Ok(mut host) if host.manifest_loaded() || !cfg.mount_packs.is_empty() => {
            prepare(&mut host, &cfg, places)
                .and_then(|()| run_with_host(cfg, host, system).map_err(fatal))
        }
        Ok(_) => {
            let host = NoticeHost::missing_assets(&library);
            run_with_host(cfg, host, system).map_err(fatal)
        }
        Err(err) => {
            // Now, and not when the player has closed the window.
            eprintln!("[lf2-desktop] asset load error: {err}");
            if !cfg.headless {
                let lines = [
                    "GAME FILES CANNOT BE READ".into(),
                    String::new(),
                    err.clone(),
                ];
                let title = "LF2 · game files cannot be read".into();
                let _ = run_with_host(cfg, NoticeHost::new(title, &lines), system);
            }
            return Err(err);
        }
    }
    .inspect_err(|err| eprintln!("[lf2-desktop] {err}"))
}

/// Does what the command line and the choices of earlier runs say.
fn prepare(host: &mut AppDesktopHost, cfg: &CliConfig, places: &Places) -> Result<(), String> {
    host.app_mut().set_ground_blend(!cfg.no_ground_blend);
    host.app_mut().set_subtick_interpolation(cfg.interpolates());
    // Automated runs do not depend on what the user changed.
    if !cfg.headless {
        if let Some(dir) = &places.settings {
            host.keep_controls_in(dir.clone());
            host.keep_lobby_in(dir.clone());
            host.keep_interpolation_in(dir.clone(), cfg.interpolate);
            host.keep_touch_in(dir.clone());
        }
        host.app_mut().offer_subtick_interpolation();
    }
    for pack_src in &cfg.mount_packs {
        host.mount_pack_async(pack_src, &places.cache);
    }
    // A run without a window is a test and has to repeat.
    if let Some(seed) = cfg.seed.or_else(|| (!cfg.headless).then(clock_seed)) {
        host.app_mut().set_random_seed(seed);
    }
    host.start_netplay(cfg)?;
    host.start_room(cfg)?;
    eprintln!(
        "[lf2-desktop] loaded {} engine ({} mounted assets, {} .dat files, {} queued packs)",
        cfg.edition.as_str(),
        host.mounted_files(),
        host.app().db.as_ref().map(|d| d.files.len()).unwrap_or(0),
        cfg.mount_packs.len(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use winit::event_loop::EventLoop;

    use super::*;
    use crate::gamepads::Gamepads;
    use crate::saved_choice::Choice;

    #[test]
    fn an_automated_run_does_not_depend_on_what_the_player_chose() {
        let root = std::env::temp_dir().join(format!("lf2_start_test_{}", std::process::id()));
        Choice::Interpolation.write(&root, false).unwrap();
        let places = Places {
            settings: Some(root.clone()),
            ..Places::default()
        };
        let is_smooth = |args: &str| {
            let cfg = CliConfig::parse_args(args.split_whitespace()).unwrap();
            let nowhere = PathBuf::from("/nonexistent-lf2-dir");
            let mut host = AppDesktopHost::load(nowhere, cfg.edition).unwrap();
            prepare(&mut host, &cfg, &places).unwrap();
            host.app_mut().subtick_interpolation()
        };
        assert!(!is_smooth(""));
        assert!(is_smooth("--interpolate"));
        assert!(is_smooth("--interpolate --headless"));
        Choice::Interpolation.write(&root, true).unwrap();
        assert!(is_smooth(""));
        assert!(!is_smooth("--headless"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_run_without_a_window_asks_for_no_event_loop() {
        struct NoScreen;
        impl System for NoScreen {
            fn event_loop(&mut self) -> Result<EventLoop<()>, String> {
                Err("no screen".into())
            }

            fn gamepads(&mut self) -> Gamepads {
                Gamepads::new(|| None)
            }
        }
        let run = |args: &[&str]| {
            let cfg = CliConfig::parse_args(args.iter().copied()).unwrap();
            run_game(cfg, &Places::default(), Box::new(NoScreen))
        };
        let nowhere = Path::new("/nonexistent-lf2-dir").to_string_lossy();
        let args = ["--no-audio", "--assets", &*nowhere, "--frames", "2"];
        assert_eq!(run(&[&args[..], &["--headless"]].concat()), Ok(()));
        let err = run(&args).unwrap_err();
        assert!(err.contains("no screen"), "{err}");
    }
}
