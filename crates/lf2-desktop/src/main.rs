#![forbid(unsafe_code)]

//! Binary entrypoint for the 64-bit native LF2 desktop client.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use lf2_desktop::app_host::AppDesktopHost;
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

    match AppDesktopHost::load(cfg.assets_dir.clone(), cfg.edition) {
        Ok(host) if host.manifest_loaded() || !cfg.mount_packs.is_empty() => {
            for pack_src in &cfg.mount_packs {
                host.mount_pack_async(pack_src);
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
