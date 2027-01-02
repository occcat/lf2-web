#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! Binary entrypoint for the 64-bit native LF2 desktop client.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::time::Duration;

    use lf2_desktop::app_host::AppDesktopHost;
    use lf2_desktop::cli::CliConfig;
    use lf2_desktop::library::{default_borrowed_dir, Library};
    use lf2_desktop::netplay::clock_seed;
    use lf2_desktop::notice::NoticeHost;
    use lf2_desktop::saved_controls;
    use lf2_net::UdpRoomRelay;

    lf2_desktop::direct::outlive_mistakes();
    let cfg = match CliConfig::parse_env() {
        Ok(cfg) => cfg,
        Err(msg) => {
            if msg.starts_with("Usage:") {
                println!("{msg}");
                return std::process::ExitCode::SUCCESS;
            }
            eprintln!("{msg}");
            return std::process::ExitCode::FAILURE;
        }
    };

    // Standalone UDP room relay mode: `--net-relay <bind_addr>` without `--net-host` / `--net-connect`
    if let Some(relay_bind) = cfg.net_relay.as_deref() {
        if cfg.net_host.is_none() && cfg.net_connect.is_none() {
            match UdpRoomRelay::bind(relay_bind) {
                Ok(mut relay) => {
                    let bound = relay
                        .local_addr()
                        .map(|a| a.to_string())
                        .unwrap_or_else(|_| relay_bind.to_string());
                    eprintln!("[lf2-desktop] UDP room relay listening on {bound}");
                    let mut iters = 0u64;
                    loop {
                        if relay.poll_once() == 0 {
                            std::thread::sleep(Duration::from_micros(250));
                        }
                        iters += 1;
                        if let Some(limit) = cfg.max_frames {
                            if iters >= limit {
                                break;
                            }
                        }
                    }
                    return std::process::ExitCode::SUCCESS;
                }
                Err(err) => {
                    eprintln!("[lf2-desktop] UDP relay bind failed: {err}");
                    return std::process::ExitCode::FAILURE;
                }
            }
        }
    }

    // Automated runs do not depend on what the player got in a room some day.
    let borrowed = match &cfg.borrowed_dir {
        None if !cfg.headless || cfg.room_fetch => default_borrowed_dir(),
        named => named.clone(),
    };
    let library = Library::new(cfg.assets_dir.clone(), cfg.edition, borrowed);
    match AppDesktopHost::load_from(library.clone(), cfg.guests_to_load().as_deref()) {
        Ok(mut host) if host.manifest_loaded() || !cfg.mount_packs.is_empty() => {
            host.app_mut().set_ground_blend(!cfg.no_ground_blend);
            host.app_mut().set_subtick_interpolation(cfg.interpolates());
            // Automated runs do not depend on what the user changed.
            if !cfg.headless {
                if let Some(dir) = saved_controls::default_dir() {
                    host.keep_controls_in(dir.clone());
                    host.keep_lobby_in(dir.clone());
                    host.keep_interpolation_in(dir, cfg.interpolate);
                }
                host.app_mut().offer_subtick_interpolation();
            }
            for pack_src in &cfg.mount_packs {
                host.mount_pack_async(pack_src);
            }
            // A run without a window is a test and has to repeat.
            if let Some(seed) = cfg.seed.or_else(|| (!cfg.headless).then(clock_seed)) {
                host.app_mut().set_random_seed(seed);
            }

            if let Err(err) = host.start_netplay(&cfg) {
                eprintln!("[lf2-desktop] {err}");
                return std::process::ExitCode::FAILURE;
            }

            if let Err(err) = host.start_room(&cfg) {
                eprintln!("[lf2-desktop] {err}");
                return std::process::ExitCode::FAILURE;
            }

            eprintln!(
                "[lf2-desktop] loaded {} engine ({} mounted assets, {} .dat files, {} queued packs)",
                cfg.edition.as_str(),
                host.mounted_files(),
                host.app().db.as_ref().map(|d| d.files.len()).unwrap_or(0),
                cfg.mount_packs.len(),
            );
            if let Err(err) = lf2_desktop::run_with_host(cfg, host) {
                eprintln!("[lf2-desktop] fatal: {err}");
                return std::process::ExitCode::FAILURE;
            }
            std::process::ExitCode::SUCCESS
        }
        Ok(_) => {
            let host = NoticeHost::missing_assets(&library);
            if let Err(err) = lf2_desktop::run_with_host(cfg, host) {
                eprintln!("[lf2-desktop] fatal: {err}");
                return std::process::ExitCode::FAILURE;
            }
            std::process::ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("[lf2-desktop] asset load error: {err}");
            if !cfg.headless {
                let lines = ["GAME FILES CANNOT BE READ".into(), String::new(), err];
                let title = "LF2 · game files cannot be read".into();
                let _ = lf2_desktop::run_with_host(cfg, NoticeHost::new(title, &lines));
            }
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
