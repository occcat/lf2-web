//! When a computer player backs off from its target, see `ai_control_object`.

use lf2_core::{Edition, GameMode, MemoryVfs, HUNTER_DAT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{starting_slot, FrameInput, WorldState};

const PLAYER: usize = 0;
/// Where a stage puts its first fighter. Those who are badly hurt only back off from here on.
const COMPUTER: usize = 20;
/// Neither an archer nor anybody else with rules of their own.
const NOBODY: u32 = 1;

fn synthetic_db(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    let frame = "<frame> 0 stand pic: 0 state: 0 wait: 3 next: 0 centerx: 40 centery: 79 \
                 bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end: <frame_end>\n";
    let mut list = String::from("<object>\n");
    for id in [NOBODY, HUNTER_DAT] {
        list += &format!("id: {id} type: 0 file: data\\{id}.dat\n");
        let text = format!("<bmp_begin>\nname: {id}\n<bmp_end>\n{frame}");
        vfs.write_file(&format!("data/{id}.dat"), encrypt_dat(text.as_bytes()));
    }
    list += "<object_end>\n<background>\nid: 0 file: bg\\arena.dat\n<background_end>\n";
    vfs.write_file("data/data.txt", list.into_bytes());
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// In how many of 300 ticks a computer player that stands at `x` walks away from somebody at 1200.
///
/// `foe` is its fighter, team and health in stage mode. Only team 5 are the stage's own enemies, so
/// whoever they fight is on that team when they are not.
fn backs_off(edition: Edition, foe: (u32, u32, i32), x: i32) -> usize {
    let db = synthetic_db(edition);
    let mut world = WorldState::new(edition);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    let (id, team, hp) = foe;
    assert!(world.spawn_fighter(&db, PLAYER, NOBODY, 6 - team, 1200, 420, true));
    assert!(world.spawn_fighter(&db, 1, id, team, x, 420, false));
    let seat = starting_slot(1, false);
    world.pool.slots.swap(seat, COMPUTER);
    world.pool.exists.swap(seat, COMPUTER);
    world.pool.slots[COMPUTER].owner = COMPUTER as i32;
    (0..300)
        .filter(|_| {
            for (slot, x, hp) in [(PLAYER, 1200, 500), (COMPUTER, x, hp)] {
                let fighter = &mut world.pool.slots[slot];
                (fighter.x, fighter.x_position) = (x, f64::from(x));
                (fighter.hp, fighter.frame_id1) = (hp, 0);
            }
            world.step_frame(&db, &FrameInput::default());
            let foe = &world.pool.slots[COMPUTER];
            if x < 1200 {
                foe.click_left
            } else {
                foe.click_right
            }
        })
        .count()
}

/// `0x004094B0` compares the plain difference in x with 100, without its absolute value.
#[test]
fn to_the_right_of_the_target_no_distance_is_enough() {
    let archer = (HUNTER_DAT, 5, 500);
    // Everybody else does so when badly hurt, unless the stage sent them.
    let hurt = (NOBODY, 1, 100);
    for (edition, foe) in [
        (Edition::Vanilla, archer),
        (Edition::Kate3, archer),
        (Edition::Vanilla, hurt),
        (Edition::Ntsd, hurt),
    ] {
        for distance in [90, 150, 600] {
            let times = backs_off(edition, foe, 1200 + distance);
            assert!(
                times > 30,
                "{edition:?} {foe:?} {distance} to the right: {times}"
            );
        }
        assert!(backs_off(edition, foe, 1200 - 90) > 30);
        assert_eq!(backs_off(edition, foe, 1200 - 150), 0);
    }
}

#[test]
fn nobody_else_backs_off() {
    // In NTSD number 31 is no archer.
    for (edition, foe) in [
        (Edition::Vanilla, (NOBODY, 1, 500)),
        (Edition::Vanilla, (NOBODY, 5, 100)),
        (Edition::Ntsd, (HUNTER_DAT, 5, 500)),
    ] {
        for distance in [-90, 90, 600] {
            assert_eq!(backs_off(edition, foe, 1200 + distance), 0, "{foe:?}");
        }
    }
}
