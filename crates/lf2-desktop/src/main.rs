#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! Binary entrypoint for the 64-bit native LF2 desktop client.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::time::Duration;

    use lf2_desktop::cli::CliConfig;
    use lf2_desktop::places::Places;
    use lf2_net::UdpRoomRelay;
    use winit::event_loop::EventLoop;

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

    let make_event_loop =
        || EventLoop::new().map_err(|err| format!("winit EventLoop::new failed: {err}"));
    match lf2_desktop::run_game(cfg, &Places::of_system(), make_event_loop) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        // It is printed already.
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
