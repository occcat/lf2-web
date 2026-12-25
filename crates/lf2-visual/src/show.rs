//! Plays a scene again and puts the ticks of interest next to each other.

use crate::check::{Checker, Site};
use crate::picture::{contact_sheet, Picture};
use crate::script::{Scene, Script};
use crate::session::Session;
use crate::{Args, Result, EXTENSIONS};
use lf2_core::{MAX_OBJECTS, WINDOW_HEIGHT, WINDOW_WIDTH};
use lf2_render::Software794x550Renderer;
use lf2_testkit::dist::DistDir;
use std::path::Path;

pub fn show(args: &Args) -> Result<()> {
    let scene = Scene::parse(args.text("scene")?).ok_or("cannot read --scene")?;
    let script = args.0.get("script").map_or("-", String::as_str);
    let script = Script::parse(script).ok_or("cannot read --script")?;
    let last = script.0.last().map_or(0, |event| event.tick);
    let from: u32 = args.number("from", 0)?;
    let to: u32 = args.number("to", last + 30)?;
    let every: u32 = args.number("every", 1)?;
    let slot: usize = args.number("slot", 0)?;
    // Zero shows the whole screen.
    let size: usize = args.number("size", 200)?;
    let follow = args.0.get("follow").is_some_and(|follow| follow == "yes");

    let vfs = DistDir::locate().load_vfs(scene.edition, EXTENSIONS);
    let mut session = Session::new(scene.edition, vfs);
    session.open(&scene)?;
    let mut checker = Checker::new(session.db.clone());
    let mut screen = Software794x550Renderer::new();
    let mut tiles = Vec::new();
    for tick in 0..=to {
        if tick > 0 {
            session.press(&script, tick - 1);
            session.step();
        }
        let site = |slot| Site {
            scene: String::new(),
            script: String::new(),
            tick,
            slot,
            command: String::new(),
        };
        // A stage may lead on to the next chapter.
        let bg = session.background().clone();
        // Objects outside the picture are only seen when the camera goes to them.
        let world = &mut session.app.world;
        let camera = world.camera_x;
        if follow {
            let x = world.pool.slots[slot.min(MAX_OBJECTS - 1)].x;
            let end = (world.bg_width - WINDOW_WIDTH).max(0);
            world.camera_x = (x - WINDOW_WIDTH / 2).clamp(0, end);
        }
        checker.look(&mut session.app, &bg, &site);
        let view = std::mem::replace(&mut session.app.world.camera_x, camera);
        if tick < from || !(tick - from).is_multiple_of(every.max(1)) {
            continue;
        }
        session.app.renderer.render_to_software(&mut screen);
        let world = &session.app.world;
        let object = &world.pool.slots[slot.min(MAX_OBJECTS - 1)];
        let middle = (object.x - view, object.z + object.y - 40);
        let picture = if size == 0 {
            Picture::screen(&screen)
        } else {
            Picture::crop(&screen, middle, (size, size), 1)
        };
        tiles.push((format!("{tick}: f{}", object.frame_id1), picture));
        for slot in (0..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]) {
            let object = &world.pool.slots[slot];
            let file = session.db.file(object.file_idx).map_or(0, |file| file.id);
            println!(
                "{tick} #{slot} {file}:{} at {},{},{} facing {} item {} blink {}",
                object.frame_id1,
                object.x,
                object.y,
                object.z,
                object.facing,
                object.weapon_type,
                object.blink_time
            );
        }
    }
    for (subject, finding) in &checker.findings {
        println!("{subject:?} {finding:?}");
    }
    let shape = if size == 0 {
        (WINDOW_WIDTH as usize, WINDOW_HEIGHT as usize)
    } else {
        (size, size)
    };
    let columns = args.number("columns", (1500 / shape.0).max(1))?;
    let tiles: Vec<_> = tiles
        .iter()
        .map(|(label, tile)| (label.as_str(), tile.clone()))
        .collect();
    let sheet = contact_sheet(&scene.to_string(), tiles.into_iter(), shape, columns.max(1));
    sheet.save(Path::new(args.text("out")?))?;
    Ok(())
}
