#![forbid(unsafe_code)]

//! Binary entrypoint for the 64-bit native LF2 desktop client.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use lf2_desktop::cli::CliConfig;
    use lf2_desktop::host::DemoHost;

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

    let host = DemoHost::new(cfg.edition);
    if let Err(err) = lf2_desktop::run_with_host(cfg, host) {
        eprintln!("[lf2-desktop] fatal: {err}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(target_arch = "wasm32")]
fn main() {}
