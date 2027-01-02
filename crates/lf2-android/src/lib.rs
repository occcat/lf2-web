//! Starts the desktop client inside an Android activity. Everything that it prints goes to logcat
//! as `RustStdoutStderr`.
//!
//! This is the sample of milestone M4a: the game files have to be in `files/dist` of the app, and
//! `files/args.txt` can hold command line options of the desktop client, one per line. A line like
//! `env:NAME=VALUE` sets an environment variable, which switches parts of the sample.

#![cfg(target_os = "android")]

use std::path::Path;
use std::time::Instant;

use lf2_desktop::app_host::AppDesktopHost;
use lf2_desktop::cli::CliConfig;
use lf2_desktop::library::{default_borrowed_dir, Library};
use lf2_desktop::netplay::clock_seed;
use lf2_desktop::notice::NoticeHost;
use lf2_desktop::{run_in_window, saved_controls};
use winit::event_loop::EventLoop;
use winit::platform::android::activity::AndroidApp;
use winit::platform::android::EventLoopBuilderExtAndroid;

#[no_mangle]
fn android_main(app: AndroidApp) {
    let began = Instant::now();
    eprintln!("[lf2-android] android_main");
    if let Err(err) = run(app, began) {
        eprintln!("[lf2-android] fatal: {err}");
    }
    eprintln!("[lf2-android] android_main ends");
}

fn run(app: AndroidApp, began: Instant) -> Result<(), String> {
    lf2_desktop::direct::outlive_mistakes();
    let files = app
        .internal_data_path()
        .ok_or_else(|| "the app has no folder".to_string())?;
    // Stands in for folders that the caller names, see the list of milestone M4a.
    std::env::set_var("HOME", &files);
    std::env::set_var("TMPDIR", files.join("tmp"));

    let cfg = CliConfig::parse_args(arguments(&files))?;
    eprintln!("[lf2-android] files in {}", cfg.assets_dir.display());
    let event_loop = EventLoop::builder()
        .with_android_app(app)
        .build()
        .map_err(|err| format!("no event loop: {err}"))?;

    let borrowed = cfg.borrowed_dir.clone().or_else(default_borrowed_dir);
    let library = Library::new(cfg.assets_dir.clone(), cfg.edition, borrowed);
    match AppDesktopHost::load_from(library.clone(), cfg.guests_to_load().as_deref()) {
        Ok(mut host) if host.manifest_loaded() => {
            host.app_mut().set_ground_blend(!cfg.no_ground_blend);
            host.app_mut().set_subtick_interpolation(cfg.interpolates());
            if let Some(dir) = saved_controls::default_dir() {
                host.keep_controls_in(dir.clone());
                host.keep_lobby_in(dir.clone());
                host.keep_interpolation_in(dir, cfg.interpolate);
            }
            host.app_mut().offer_subtick_interpolation();
            host.app_mut()
                .set_random_seed(cfg.seed.unwrap_or_else(clock_seed));
            host.start_room(&cfg)?;
            eprintln!(
                "[lf2-android] {} files of {} mounted after {} ms",
                host.mounted_files(),
                cfg.edition.as_str(),
                began.elapsed().as_millis()
            );
            run_in_window(cfg, host, event_loop)
        }
        Ok(_) => run_in_window(cfg, NoticeHost::missing_assets(&library), event_loop),
        Err(err) => {
            eprintln!("[lf2-android] asset load error: {err}");
            let lines = ["GAME FILES CANNOT BE READ".into(), String::new(), err];
            let title = "LF2 · game files cannot be read".into();
            run_in_window(cfg, NoticeHost::new(title, &lines), event_loop)
        }
    }
}

fn arguments(files: &Path) -> Vec<String> {
    let more = std::fs::read_to_string(files.join("args.txt")).unwrap_or_default();
    let (env, more): (Vec<&str>, Vec<&str>) = more
        .lines()
        .map(str::trim)
        .filter(|arg| !arg.is_empty())
        .partition(|line| line.starts_with("env:"));
    for pair in env {
        if let Some((name, value)) = pair["env:".len()..].split_once('=') {
            std::env::set_var(name, value);
        }
    }
    let dist = files.join("dist").to_string_lossy().into_owned();
    let first = ["--assets".to_string(), dist];
    let more = more.into_iter().map(str::to_string);
    first.into_iter().chain(more).collect()
}
