#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! Binary entrypoint for the 64-bit native LF2 desktop client.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::net::SocketAddr;
    use std::time::Duration;

    use lf2_desktop::app_host::AppDesktopHost;
    use lf2_desktop::cli::CliConfig;
    use lf2_desktop::host::DemoHost;
    use lf2_net::{encode_relay_control, PeerId, UdpRoomRelay, UdpTransport, RELAY_CMD_JOIN};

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

    match AppDesktopHost::load(cfg.assets_dir.clone(), cfg.edition) {
        Ok(mut host) if host.manifest_loaded() || !cfg.mount_packs.is_empty() => {
            host.app_mut().set_ground_blend(!cfg.no_ground_blend);
            host.app_mut().set_subtick_interpolation(cfg.interpolate);
            for pack_src in &cfg.mount_packs {
                host.mount_pack_async(pack_src);
            }

            // Optional native GGPO UDP rollback netplay (`--net-host` / `--net-connect` / `--net-relay`)
            if cfg.net_host.is_some() || cfg.net_connect.is_some() {
                let is_host = cfg.net_host.is_some();
                let bind_addr = cfg.net_host.as_deref().unwrap_or("0.0.0.0:0");
                let local_slot = if is_host { 0 } else { 1 };
                let remote_slot = if is_host { 1 } else { 0 };
                match UdpTransport::bind(bind_addr) {
                    Ok(mut transport) => {
                        if let Some(peer_str) = cfg.net_connect.as_deref() {
                            match peer_str.parse::<SocketAddr>() {
                                Ok(addr) => transport.register_peer(PeerId(remote_slot), addr),
                                Err(e) => {
                                    eprintln!(
                                        "[lf2-desktop] invalid --net-connect '{peer_str}': {e}"
                                    );
                                    return std::process::ExitCode::FAILURE;
                                }
                            }
                        }
                        if let Some(relay_str) = cfg.net_relay.as_deref() {
                            match relay_str.parse::<SocketAddr>() {
                                Ok(raddr) => {
                                    transport.set_relay(raddr);
                                    let join = encode_relay_control(
                                        RELAY_CMD_JOIN,
                                        cfg.net_room,
                                        PeerId(local_slot),
                                    );
                                    let _ = transport.send_raw_to(raddr, &join);
                                }
                                Err(e) => {
                                    eprintln!(
                                        "[lf2-desktop] invalid --net-relay '{relay_str}': {e}"
                                    );
                                    return std::process::ExitCode::FAILURE;
                                }
                            }
                        }
                        let local_bound = transport
                            .local_addr()
                            .map(|a| a.to_string())
                            .unwrap_or_else(|_| bind_addr.to_string());
                        let started = host.app_mut().rollback_begin_udp(
                            0,
                            99,
                            1,
                            cfg.net_seed,
                            i32::from(local_slot),
                            0b11,
                            transport,
                        );
                        eprintln!(
                            "[lf2-desktop] GGPO rollback UDP {} on {} (slot {}, started={})",
                            if is_host { "host" } else { "peer" },
                            local_bound,
                            local_slot,
                            started
                        );
                    }
                    Err(err) => {
                        eprintln!("[lf2-desktop] UDP rollback transport bind failed: {err}");
                        return std::process::ExitCode::FAILURE;
                    }
                }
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
            eprintln!(
                "[lf2-desktop] no LF2 data/manifest found under '{}'; starting fallback demo host",
                cfg.assets_dir.display()
            );
            let host = DemoHost::new(cfg.edition);
            if let Err(err) = lf2_desktop::run_with_host(cfg, host) {
                eprintln!("[lf2-desktop] fatal: {err}");
                return std::process::ExitCode::FAILURE;
            }
            std::process::ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("[lf2-desktop] asset load error: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
