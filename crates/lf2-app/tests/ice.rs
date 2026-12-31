//! Fighters of NTSD in the ice of the other editions, with the real pictures.
//!
//! Needs `dist/`; run with `cargo test -p lf2-app --release -- --ignored`.

use lf2_app::Lf2App;
use lf2_core::{Edition, GUEST_ID_SPAN};
use lf2_render::RenderCommand;
use lf2_testkit::dist::DistDir;

const FREEZE: u32 = 8;
/// Marks a seat whose fighter is a guest.
const GUEST: u32 = 1 << 25;

const RIGHT: u32 = 0x10;
const ATTACK: u32 = 0x08;
const DEFEND: u32 = 0x02;

/// The pictures of somebody in ice that are on screen.
fn in_ice(app: &mut Lf2App) -> usize {
    app.request_redraw();
    app.render();
    let cache = &app.renderer.cache;
    let commands = app.renderer.commands().iter();
    let ice = commands.filter(|command| match command {
        RenderCommand::BlitSprite { texture, .. } => {
            let entry = cache.get(*texture);
            entry.is_some_and(|entry| entry.path.starts_with("ice/"))
        }
        _ => false,
    });
    ice.count()
}

/// Freeze throws his ball at somebody who only stands there. Returns for how many ticks they are
/// drawn in ice.
fn freeze(app: &mut Lf2App, by: u32, victim: u32) -> usize {
    let map = app.db.as_ref().unwrap().backgrounds[0].id;
    let seat = |id: u32, team: u32| match id.checked_sub(GUEST_ID_SPAN) {
        Some(id) => id | team << 16 | GUEST,
        None => id | team << 16,
    };
    let slots = [seat(by, 1), seat(victim, 2), 0, 0, 0, 0, 0, 0];
    assert!(app.online_begin(0, map, 1, 7, 0, slots));
    let z = app.world.pool.slots[0].z;
    let mut ticks = 0;
    for tick in 1..300 {
        if ticks == 0 {
            // Both stay where they are until then.
            for (slot, x) in [(0, 300), (1, 450)] {
                let fighter = &mut app.world.pool.slots[slot];
                (fighter.x, fighter.x_position) = (x, f64::from(x));
                (fighter.z, fighter.z_position) = (z, f64::from(z));
            }
        }
        // At first nobody can be hit.
        let keys = match tick {
            80..83 => DEFEND,
            83..86 => RIGHT,
            86..89 => ATTACK,
            _ => 0,
        };
        assert_eq!(app.online_step(tick, [keys, 0, 0, 0]), 1);
        match in_ice(app) {
            0 if ticks > 0 => break,
            seen => ticks += seen,
        }
    }
    app.online_end();
    ticks
}

#[test]
#[ignore = "requires dist/"]
fn everybody_from_ntsd_is_seen_in_the_ice() {
    let dist = DistDir::locate();
    std::thread::scope(|scope| {
        for (host, guest) in [
            (Edition::Kate3, Edition::Ntsd),
            (Edition::Ntsd, Edition::Kate3),
            (Edition::Ntsd, Edition::Vanilla),
        ] {
            let dist = &dist;
            scope.spawn(move || {
                let mut app = Lf2App::new(host, true);
                dist.load_into(host, &["bmp", "dat", "txt"], &mut app.vfs);
                dist.load_guest_into(guest, &["bmp", "dat", "txt"], &mut app.vfs);
                app.set_guests(guest.as_str());
                assert!(app.load_edition_internal(host, false) > 0);
                let span = |edition| if edition == host { 0 } else { GUEST_ID_SPAN };
                let ninjas = span(Edition::Ntsd);
                let roster = &app.db.as_ref().unwrap().roster;
                let ids = roster.iter().map(|entry| entry.id);
                let ids = ids.filter(|id| (ninjas..ninjas + 1000).contains(id));
                let ids: Vec<u32> = ids.collect();
                let others = if host == Edition::Ntsd { guest } else { host };
                let by = span(others) + FREEZE;
                let mut never = Vec::new();
                for &victim in &ids {
                    match freeze(&mut app, by, victim) {
                        // At first the blow itself holds them up a little longer.
                        96..=100 => {}
                        0 => never.push(victim),
                        ticks => panic!("{victim} in {host:?} for {ticks} ticks"),
                    }
                }
                assert!(ids.len() > 30, "{ids:?}");
                // The sand of Gaara stops the ball, and Deidara flies above it on his bird.
                assert_eq!(never, [16, 58].map(|id| ninjas + id), "in {host:?}");
                // Whoever has ice of their own does without.
                assert_eq!(freeze(&mut app, by, span(others) + 1), 0);
            });
        }
    });
}
