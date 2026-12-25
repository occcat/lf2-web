//! Battle mode from the setup page into the match: who comes in, where, and when it is over.

use lf2_app::scenes::battle_setup::ROW_FIGHT;
use lf2_app::{CharSelectPhase, CharSlotUi, Lf2App, MatchOption, SceneId, BATTLE_UNIT_IDS};
use lf2_core::{
    CtrlAction, Edition, GameMode, VirtualKey, FACING_RIGHT, MAX_OBJECTS, WINDOW_WIDTH,
};
use lf2_render::RenderCommand;
use lf2_testkit::synthetic::synthetic_vfs;
use std::collections::BTreeSet;

const ARENA_WIDTH: i32 = 2400;
const PUNCH: u32 = 60;
/// Computers do not walk away from here.
const DIZZY: u32 = 135;
/// Of the first army, before the leaders of the second one.
const LEADER: usize = 0;

/// The units of a Balanced (S) army that fight at the same time, in the order of the page.
const ON_FIELD: [usize; 11] = [2, 2, 1, 1, 1, 0, 0, 1, 0, 1, 1];

fn app() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    let units: String = BATTLE_UNIT_IDS
        .iter()
        .filter(|&&id| id != 122)
        .map(|&id| match id {
            123 => format!("id: {id} type: 6 file: data\\milk.dat\n"),
            _ => format!("id: {id} type: 0 file: data\\davis.dat\n"),
        })
        .collect();
    let list = String::from_utf8(app.vfs.read_file("data/data.txt").unwrap().to_vec()).unwrap();
    let list = list.replace("<object_end>", &(units + "<object_end>"));
    app.vfs.write_file("data/data.txt", list.into_bytes());
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    app
}

/// One leader against two, with the setup page as it is when it opens.
fn setup_page() -> Lf2App {
    let mut app = app();
    app.router.char_select.selected_mode = GameMode::Battle;
    for (seat, team) in [(0, 1), (1, 2), (4, 2)] {
        app.router.char_select.slots[seat] = CharSlotUi {
            joined: true,
            is_human: seat == 0,
            roster_idx: 1,
            team,
            ..CharSlotUi::default()
        };
    }
    app.router.change_scene(SceneId::BattleSetup, None);
    app
}

fn press(app: &mut Lf2App, vk: u8) {
    app.send_vk_down(vk);
    app.send_vk_up(vk);
    app.step_one_tick();
}

/// Presses "Fight!", the last row, which leads to the match options.
fn open_options(app: &mut Lf2App) {
    press(app, VirtualKey::Up.as_u8());
    press(app, attack_key(app));
    assert_eq!(phase(app), CharSelectPhase::MatchOptions);
}

fn choose(app: &mut Lf2App, option: MatchOption) {
    while app.router.char_select.option != option {
        press(app, VirtualKey::Down.as_u8());
    }
    press(app, attack_key(app));
}

fn phase(app: &Lf2App) -> CharSelectPhase {
    app.router.char_select.phase
}

fn fight(app: &mut Lf2App) {
    open_options(app);
    choose(app, MatchOption::Fight);
    assert_eq!(app.router.scene, SceneId::Battle);
}

fn ticks(app: &mut Lf2App, count: u32) {
    for _ in 0..count {
        app.step_one_tick();
    }
}

/// Slots with troops of an army, `1` or `2`.
fn troops(app: &Lf2App, army: i32) -> Vec<usize> {
    let pool = &app.world.pool;
    (20..MAX_OBJECTS)
        .filter(|&slot| pool.exists[slot] && pool.slots[slot].player_index == army)
        .collect()
}

fn units_on_field(app: &Lf2App, army: i32) -> [usize; 11] {
    let db = app.db.as_ref().unwrap();
    let troops = troops(app, army);
    BATTLE_UNIT_IDS.map(|id| {
        let file = db.file_idx_by_id(id as u32).unwrap();
        let of_kind = |&&slot: &&usize| app.world.pool.slots[slot].file_idx == file;
        troops.iter().filter(of_kind).count()
    })
}

fn reserve(app: &Lf2App) -> [i32; 2] {
    let hud = &app.world.last_battle_hud;
    [hud.team1_reserve_total, hud.team2_reserve_total]
}

/// Everybody the second army has on the field falls, without being hit.
fn second_army_falls(app: &mut Lf2App) {
    let pool = &mut app.world.pool;
    for (fighter, _) in pool.slots.iter_mut().zip(pool.exists).filter(|(_, e)| *e) {
        if fighter.team == 2 {
            fighter.hp = 0;
        }
    }
}

#[test]
fn the_armies_of_the_setup_page_come_in_behind_their_leaders() {
    let mut app = setup_page();
    app.router.battle_setup.teams[1].defense = 150;
    fight(&mut app);

    let leaders: Vec<_> = (app.world.pool.slots.iter().zip(app.world.pool.exists))
        .take(20)
        .filter_map(|(leader, exists)| exists.then_some(leader))
        .collect();
    assert_eq!(leaders.len(), 3);
    for (leader, team) in leaders.into_iter().zip([1, 2, 2]) {
        let (x, armor) = [(100, 100), (ARENA_WIDTH - 100, 150)][team as usize - 1];
        assert_eq!((leader.team, leader.player_index), (team, team as i32));
        assert_eq!((leader.x, leader.y, leader.facing), (x, 0, FACING_RIGHT));
        assert!((350..500).contains(&leader.z));
        assert_eq!((leader.hp, leader.mp), (500, 200));
        assert_eq!(leader.armor_multiplier, armor);
    }

    // One of each kind comes in per frame, from outside the arena.
    let mut seen = BTreeSet::new();
    for army in [1, 2] {
        assert_eq!(troops(&app, army).len(), 0);
    }
    for expected in [[8, 8], [10, 10], [10, 10]] {
        app.step_one_tick();
        for army in [1, 2] {
            let troops = troops(&app, army);
            assert_eq!(troops.len(), expected[army as usize - 1]);
            for slot in troops {
                if !seen.insert(slot) {
                    continue;
                }
                let new = &app.world.pool.slots[slot];
                let is_drink = new.team == 0;
                let expected = match (army, is_drink) {
                    (1, false) => -100,
                    (1, true) => 50,
                    (_, false) => ARENA_WIDTH + 100,
                    (_, true) => ARENA_WIDTH - 50,
                };
                assert_eq!((new.x, new.y), (expected, -300));
                assert_eq!(new.wait_counter, 1, "already part of this tick");
            }
        }
    }
    assert_eq!([1, 2].map(|army| units_on_field(&app, army)), [ON_FIELD; 2]);

    // Milk and beer are not men.
    let hud = &app.world.last_battle_hud;
    assert_eq!(
        hud.team1_line,
        "Man:   9     HP: 1350     Reserve:  11     Die:   0"
    );
    assert_eq!(
        hud.team2_line,
        "Man:  10     HP: 1850     Reserve:  11     Die:   0"
    );
    assert_eq!(hud.team1_formation_line, "Balanced(S)");
    assert_eq!(hud.team2_formation_line, "Balanced(S)    Defense: 1.5");

    // Both lines fit next to each other.
    app.render();
    let ends: Vec<_> = (app.renderer.commands().iter())
        .filter_map(|c| match c {
            RenderCommand::DrawTextOpaque { text, x, .. } if text.starts_with("Man: ") => {
                assert!(text.ends_with("Die:   0"));
                Some((*x, x + 8 * text.len() as i32))
            }
            _ => None,
        })
        .collect();
    assert_eq!(ends, [(10, 370), (424, WINDOW_WIDTH - 10)]);
}

#[test]
fn the_reserve_waits_until_a_corpse_is_gone() {
    let mut app = setup_page();
    fight(&mut app);
    ticks(&mut app, 5);
    let fallen = troops(&app, 2)[0];
    app.world.pool.slots[fallen].hp = 0;
    ticks(&mut app, 2);
    assert_eq!(reserve(&app), [11, 11]);
    app.world.pool.exists[fallen] = false;
    ticks(&mut app, 1);
    assert_eq!(reserve(&app), [11, 10]);
    assert_eq!(units_on_field(&app, 2), ON_FIELD);

    // The next match does not start with what is left of this one.
    app.enter_battle_from_loading(true);
    ticks(&mut app, 5);
    assert_eq!(reserve(&app), [11, 11]);
}

#[test]
fn a_battle_is_not_over_before_the_reserve_is_used_up() {
    let mut app = setup_page();
    fight(&mut app);
    ticks(&mut app, 5);
    for _ in 0..5 {
        second_army_falls(&mut app);
        app.step_one_tick();
    }
    assert_eq!((app.world.round_counter, app.world.winning_team), (0, -1));

    app.world.battle_hud_ctx.reserve_counts[11..].fill(0);
    for _ in 0..5 {
        second_army_falls(&mut app);
        app.step_one_tick();
    }
    assert_eq!((app.world.round_counter, app.world.winning_team), (4, 1));
}

/// Neither do both armies need one: with no troops, the leaders fight it out.
#[test]
fn a_battle_without_troops_lasts_as_long_as_the_leaders() {
    let mut app = setup_page();
    for team in 0..2 {
        (app.router.battle_setup).apply_preset(team, 0, 0, 100, Edition::Vanilla);
    }
    fight(&mut app);
    ticks(&mut app, 5);
    assert_eq!([1, 2].map(|army| troops(&app, army).len()), [0, 0]);
    assert_eq!(app.world.round_counter, 0);
    second_army_falls(&mut app);
    ticks(&mut app, 3);
    assert_eq!(app.world.winning_team, 1);
}

fn attack_key(app: &Lf2App) -> u8 {
    app.router.control_cfg.players[0].keys[CtrlAction::Attack as usize] as u8
}

/// "Fight!" on the page opens the options that the other modes have, too (`0x00438b40`).
#[test]
fn the_options_of_a_battle_lie_over_the_setup_page() {
    /// The height at which a text is drawn, if it is.
    fn height(app: &mut Lf2App, wanted: &str) -> Option<i32> {
        app.render();
        let mut commands = app.renderer.commands().iter();
        commands.find_map(|c| match c {
            RenderCommand::DrawText { text, y, .. } if text.starts_with(wanted) => Some(*y),
            _ => None,
        })
    }
    let mut app = setup_page();
    let attack = attack_key(&app);
    let music = |app: &Lf2App| app.audio.bgm.track_id();
    let at_first = music(&app);
    assert_eq!(phase(&app), CharSelectPhase::Armies);
    assert_eq!(height(&mut app, "Music: "), None);
    let defense = height(&mut app, "x 1.0").unwrap();

    open_options(&mut app);
    assert_eq!(app.router.scene, SceneId::BattleSetup);
    assert_eq!(app.router.char_select.option, MatchOption::ResetRandom);
    assert!(height(&mut app, "Music: ").is_some());
    // The page makes room for them.
    assert_eq!(height(&mut app, "x 1.0"), Some(defense + 47));

    // Left and right change nothing but the music.
    let armies = app.router.battle_setup.teams.clone();
    for option in [MatchOption::Arena, MatchOption::Difficulty] {
        choose(&mut app, option);
        let chosen = |app: &Lf2App| {
            let scene = &app.router.char_select;
            (scene.selected_bg_id, scene.difficulty)
        };
        let before = (chosen(&app), music(&app));
        press(&mut app, VirtualKey::Right.as_u8());
        assert_ne!(music(&app), before.1);
        press(&mut app, VirtualKey::Left.as_u8());
        assert_eq!((chosen(&app), music(&app)), before);
        press(&mut app, attack);
        assert_ne!(chosen(&app), before.0);
    }
    assert_eq!(music(&app), at_first);

    // CRAZY! is not among the choices, even when it is unlocked.
    app.router.input.cheat_lf2net = true;
    let mut seen = BTreeSet::new();
    for _ in 0..4 {
        choose(&mut app, MatchOption::Difficulty);
        seen.insert(app.router.char_select.difficulty);
    }
    assert_eq!(seen, BTreeSet::from([0, 1, 2]));

    // Jump leads back to the armies, and once more to the options.
    press(&mut app, VirtualKey::Escape.as_u8());
    assert_eq!(phase(&app), CharSelectPhase::Armies);
    assert_eq!(app.router.scene, SceneId::BattleSetup);
    assert_eq!(app.router.battle_setup.cursor, ROW_FIGHT);
    assert_eq!(app.router.battle_setup.teams, armies);
    press(&mut app, attack);
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);

    // Everybody chooses again, and later finds the armies as they were.
    choose(&mut app, MatchOption::Arena);
    choose(&mut app, MatchOption::ResetAll);
    assert_eq!(app.router.scene, SceneId::CharSelect);
    assert_eq!(phase(&app), CharSelectPhase::Players);
    let select = &app.router.char_select;
    assert!(select.slots.iter().all(|slot| !slot.joined));
    assert_eq!(select.slots.map(|slot| slot.team)[..2], [1, 2]);
    assert_eq!(select.selected_bg_id, -1);
    assert_eq!(app.router.battle_setup.teams, armies);

    let mut app = setup_page();
    open_options(&mut app);
    choose(&mut app, MatchOption::Exit);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
}

/// A match leads back to the page it was set up on (`0x0041bc90`).
#[test]
fn after_a_battle_the_setup_page_is_as_it_was_left() {
    let mut app = setup_page();
    let seats = app.router.char_select.slots;
    let setup = &mut app.router.battle_setup;
    setup.apply_preset(0, 3, 1, 100, Edition::Vanilla);
    setup.apply_preset(1, 5, 2, 250, Edition::Vanilla);
    setup.adjust_unit_count(1, 0, 3, Edition::Vanilla);
    let armies = setup.teams.clone();
    fight(&mut app);
    ticks(&mut app, 5);
    let music = app.audio.bgm.wma_path().to_owned();
    let at_start = (reserve(&app), [1, 2].map(|army| units_on_field(&app, army)));

    app.world.battle_hud_ctx.reserve_counts[11..].fill(0);
    app.world.battle_hud_ctx.team2_kills_or_deaths = 7;
    while app.world.round_counter < 144 {
        second_army_falls(&mut app);
        app.step_one_tick();
    }
    let attack = attack_key(&app);
    app.send_vk_down(attack);
    ticks(&mut app, 10);
    // Still held, the key does not start the next match, even when the keyboard repeats it.
    app.send_vk_down(attack);
    ticks(&mut app, 2);
    assert_eq!(app.router.scene, SceneId::BattleSetup);
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
    assert_eq!(app.router.char_select.option, MatchOption::Fight);
    assert_eq!(app.router.battle_setup.teams, armies);
    assert_eq!(app.router.char_select.slots, seats);
    assert_eq!(app.audio.bgm.wma_path(), music);

    app.send_vk_up(attack);
    app.step_one_tick();
    press(&mut app, attack);
    assert_eq!(app.router.scene, SceneId::Battle);
    ticks(&mut app, 5);
    let again = (reserve(&app), [1, 2].map(|army| units_on_field(&app, army)));
    assert_eq!(again, at_start);
    let hud = &app.world.battle_hud_ctx;
    assert_eq!((hud.team2_kills_or_deaths, hud.battle_over), (0, 0));

    // F4 gives up a match and leads to the same page. From there, it is two steps to the menu.
    press(&mut app, VirtualKey::F4.as_u8());
    ticks(&mut app, 2);
    assert_eq!(app.router.scene, SceneId::BattleSetup);
    press(&mut app, VirtualKey::Escape.as_u8());
    assert_eq!(phase(&app), CharSelectPhase::Armies);
    press(&mut app, VirtualKey::Escape.as_u8());
    assert_eq!(app.router.scene, SceneId::ModeSelect);
    assert_eq!(app.audio.bgm.wma_path(), "bgm/main.wma");
}

/// What pages and their tests read about both armies.
fn armies_json(app: &Lf2App) -> String {
    let state = app.build_state_json();
    let start = state.find("\"armies\":").unwrap();
    state[start..state.len() - 1].to_owned()
}

#[test]
fn the_page_can_read_both_armies() {
    let mut app = setup_page();
    app.router.battle_setup.teams[1].defense = 150;
    let planned = armies_json(&app);
    let units = |numbers: [[i32; 3]; 11]| {
        let units = (BATTLE_UNIT_IDS.iter().zip(numbers)).map(|(id, [alive, cap, reserve])| {
            format!(
                r#"{{"id":{id},"onField":{cap},"alive":{alive},"cap":{cap},"reserve":{reserve}}}"#
            )
        });
        units.collect::<Vec<_>>().join(",")
    };
    let balanced = [
        [2, 2, 4],
        [2, 2, 4],
        [1, 1, 1],
        [1, 1, 1],
        [1, 1, 1],
        [0, 0, 0],
        [0, 0, 0],
        [1, 1, 0],
        [0, 0, 0],
        [1, 1, 2],
        [1, 1, 2],
    ];
    assert_eq!(
        planned,
        format!(
            concat!(
                r#""armies":[{{"formation":1,"size":0,"defense":100,"label":"Balanced(S)","#,
                r#""men":9,"reserve":11,"dead":0,"units":[{units}]}},"#,
                r#"{{"formation":1,"size":0,"defense":150,"label":"Balanced(S)    Defense: 1.5","#,
                r#""men":10,"reserve":11,"dead":0,"units":[{units}]}}]"#
            ),
            units = units(balanced)
        )
    );

    // It comes true once everybody is there.
    fight(&mut app);
    assert_ne!(armies_json(&app), planned);
    ticks(&mut app, 5);
    assert_eq!(armies_json(&app), planned);

    // The fallen keep their places until they are gone.
    let bandit = troops(&app, 1)[0];
    app.world.pool.slots[bandit].hp = 0;
    app.world.battle_hud_ctx.team1_kills_or_deaths = 1;
    app.step_one_tick();
    let mut fallen = balanced;
    fallen[0][0] = 1;
    let state = armies_json(&app);
    assert!(state.contains(&format!(
        r#""men":8,"reserve":11,"dead":1,"units":[{}]"#,
        units(fallen)
    )));

    app.return_to_menu();
    assert_eq!(armies_json(&app), r#""armies":[]"#);
}

/// The leader of the first army hits `victim`, who has `hp` left. Returns the damage.
fn punch(app: &mut Lf2App, victim: usize, hp: i32) -> u32 {
    for (slot, x, hp, frame) in [(LEADER, 550, 500, PUNCH), (victim, 600, hp, DIZZY)] {
        let fighter = &mut app.world.pool.slots[slot];
        fighter.blink_time = 0;
        fighter.arest = 0;
        fighter.facing = 0;
        fighter.hp = hp;
        fighter.frame_id1 = frame;
        (fighter.x, fighter.y, fighter.z) = (x, 0, 400);
        fighter.x_position = f64::from(x);
        fighter.y_position = 0.0;
        fighter.z_position = 400.0;
        fighter.y_velocity = 0.0;
    }
    app.step_one_tick();
    // Before the victim hits back.
    let hp_lost = app.world.pool.slots[victim].hp_lost;
    app.world.pool.exists[victim] = false;
    hp_lost
}

/// The dead and the damage are counted for the army that suffers them (`0x0042e100`).
#[test]
fn the_score_board_shows_what_each_army_lost() {
    let mut app = setup_page();
    app.router.battle_setup.teams[1].defense = 200;
    fight(&mut app);
    ticks(&mut app, 5);

    let leader = (1..20).find(|&slot| app.world.pool.exists[slot]).unwrap();
    let [survivor, not_hit] = troops(&app, 2)[..2] else {
        panic!("the first two of the second army are Bandits");
    };
    // A punch costs 30 HP, half of that with this defense.
    assert_eq!(punch(&mut app, leader, 15), 15);
    app.world.pool.slots[survivor].armor_multiplier = 0;
    assert_eq!(punch(&mut app, survivor, 31), 30);
    // Only attacks count.
    app.world.pool.slots[not_hit].hp = 0;
    ticks(&mut app, 2);
    let armies = &app.world.battle_hud_ctx;
    assert_eq!(armies.damage_taken.0, [0, 45]);
    let dead = [armies.team1_kills_or_deaths, armies.team2_kills_or_deaths];
    assert_eq!(dead, [0, 1]);

    app.world.battle_hud_ctx.team1_kills_or_deaths = 7;
    app.world.battle_hud_ctx.damage_taken.0[0] = 890;
    app.world.round_counter = 150;
    app.render();
    let numbers: Vec<(i32, &str)> = (app.renderer.commands().iter())
        .filter_map(|c| match c {
            RenderCommand::DrawTextOpaque {
                text,
                x,
                fg_bgr: 0xff_afaf | 0xaf_afff,
                ..
            } => Some((*x, text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        numbers,
        [(0xf3, "7"), (0x143, "890"), (0x1e3, "1"), (0x233, "45")]
    );
}
