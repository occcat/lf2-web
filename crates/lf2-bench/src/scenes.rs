//! Deterministic matches and menus shared by the raster cases and the frame trace.

use lf2_app::{CharSlotUi, Lf2App, SceneId};
use lf2_core::GameMode;

/// Characters picked for the eight seats, spread over the edition's roster.
fn roster_picks(app: &Lf2App) -> [usize; 8] {
    let playable = app.roster().len() - 1;
    std::array::from_fn(|seat| 1 + seat * playable / 8)
}

/// Seats eight fighters in two teams. Seat 0 is human (and idle), the others are AI.
fn seat_fighters(app: &mut Lf2App) {
    let picks = roster_picks(app);
    let slots = &mut app.router.char_select.slots;
    for (seat, slot) in slots.iter_mut().enumerate() {
        *slot = CharSlotUi {
            joined: true,
            is_ready: true,
            is_human: seat == 0,
            roster_idx: picks[seat],
            team: 1 + seat as i32 % 2,
            ..CharSlotUi::default()
        };
    }
}

/// Starts an eight-fighter VS match on background `bg_id`.
pub fn start_versus(app: &mut Lf2App, bg_id: i32) {
    seat_fighters(app);
    app.router.char_select.selected_mode = GameMode::Vs;
    app.router.char_select.selected_bg_id = bg_id;
    app.enter_battle_from_loading(false);
    assert!(app.in_battle());
}

/// Starts stage mode at stage choice `stage` with eight allied fighters.
pub fn start_stage(app: &mut Lf2App, stage: i32) {
    seat_fighters(app);
    for slot in &mut app.router.char_select.slots {
        slot.team = 1;
    }
    app.router.char_select.selected_mode = GameMode::Stage;
    app.router.char_select.selected_stage_choice = stage;
    app.enter_battle_from_loading(false);
    assert!(app.in_battle());
}

/// Shows one of the menus, with all eight seats filled in.
pub fn open_menu(app: &mut Lf2App, scene: SceneId) {
    if app.in_battle() {
        app.return_to_menu();
    }
    let vfs = std::mem::take(&mut app.vfs);
    app.router.change_scene(scene, Some(&vfs));
    app.vfs = vfs;
    seat_fighters(app);
}
