//! Per-frame hashes of fixed matches and menus.
//!
//! Two builds that print the same trace simulate and draw identically. Comparing traces is how an
//! optimisation or a change of compiler settings proves that it altered nothing but speed.

use crate::scenes;
use lf2_app::{Lf2App, SceneId};
use lf2_core::fnv1a64;
use std::fmt::Write;

const VERSUS_TICKS: usize = 600;
const STAGE_TICKS: usize = 600;
const MENU_TICKS: usize = 30;

/// Traces every background, stage 1 and the menus, one line per tick:
/// `<edition> <scene> <tick> <simulation hash> <framebuffer hash>`.
pub fn trace_edition(app: &mut Lf2App, versus_backgrounds: usize) -> String {
    let mut out = String::new();
    for scene in [SceneId::Title, SceneId::ModeSelect, SceneId::CharSelect] {
        scenes::open_menu(app, scene);
        trace_scene(app, &format!("{scene:?}"), MENU_TICKS, &mut out);
    }
    let backgrounds: Vec<i32> = app.backgrounds().iter().map(|bg| bg.id).collect();
    for id in backgrounds.into_iter().take(versus_backgrounds).chain([99]) {
        scenes::start_versus(app, id);
        trace_scene(app, &format!("versus-{id}"), VERSUS_TICKS, &mut out);
    }
    scenes::start_stage(app, 0);
    trace_scene(app, "stage-0", STAGE_TICKS, &mut out);
    out
}

fn trace_scene(app: &mut Lf2App, name: &str, ticks: usize, out: &mut String) {
    let edition = app.edition().as_str();
    for tick in 0..ticks {
        app.step_one_tick();
        app.render();
        let sim = app.world.state_hash64();
        let pixels = fnv1a64(app.sw.as_rgba_bytes());
        writeln!(out, "{edition} {name} {tick} {sim:016x} {pixels:016x}")
            .expect("writing to a String");
    }
}
