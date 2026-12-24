#![forbid(unsafe_code)]

//! Benchmarks for the engine hot paths.
//!
//! The crate uses its own timing harness instead of a third-party benchmark framework, and it is
//! the only place for wall-clock measurements: tests must not assert how long something takes,
//! because that depends on the machine they run on.
//!
//! The library builds the cases and never looks at a clock, so the native binary and the Node
//! runner (`wasm.cjs`) time exactly the same work. See `README.md` for the commands.

pub mod assets;
pub mod raster;
pub mod runtime;
pub mod scenes;
pub mod trace;

use lf2_app::Lf2App;
use lf2_core::{Edition, MemoryVfs};

/// One benchmark. Every call of [`Case::run`] repeats a comparable amount of work.
pub struct Case {
    pub name: String,
    work: Box<dyn FnMut()>,
}

impl Case {
    pub fn new(name: impl Into<String>, work: impl FnMut() + 'static) -> Self {
        Self {
            name: name.into(),
            work: Box::new(work),
        }
    }

    #[inline]
    pub fn run(&mut self) {
        (self.work)();
    }
}

/// Cases that need no game files.
pub fn synthetic_cases() -> Vec<Case> {
    let mut cases = raster::synthetic_cases();
    cases.extend(assets::cases());
    cases.extend(runtime::cases());
    cases
}

/// Cases that replay real frames of `edition`, whose data and bitmaps are in `vfs`.
pub fn edition_cases(edition: Edition, vfs: MemoryVfs) -> Vec<Case> {
    let mut app = load_app(edition, vfs);
    let mut cases = raster::edition_cases(&mut app);
    cases.extend(runtime::edition_rollback_cases(&app));
    cases.push(runtime::edition_tick_case(app));
    cases
}

/// Boots the engine on `edition`, panicking when its files are incomplete.
pub fn load_app(edition: Edition, vfs: MemoryVfs) -> Lf2App {
    let mut app = Lf2App::new(edition, false);
    app.vfs = vfs;
    let loaded = app.load_edition_internal(edition, false);
    assert!(loaded > 0, "[{}] no game data in the VFS", edition.as_str());
    app
}
