//! What stage mode paints over the battle (`0x00437860`): the title, the arrow, the black bars
//! between two stages and the line with everybody's HP.

use lf2_core::{MemoryVfs, MAX_OBJECTS, TYPE_CHARACTER, WINDOW_WIDTH};
use lf2_data::AssetDb;
use lf2_gameplay::WorldState;
use lf2_render::{Lf2Renderer, Rect};

pub(crate) const LETTERS: &str = "data/ui/MENU_CLIP3.bmp";
pub(crate) const SURVIVAL_LETTERS: &str = "data/ui/MENU_CLIP2.bmp";

// The cells lie between the guide lines of the sheets, which are the same in all editions.
const STAGE: Rect = Rect::new(488, 400, 176, 41);
const ARROW: Rect = Rect::new(328, 401, 132, 41);
const STAGE_CLEAR: Rect = Rect::new(12, 552, 386, 40);
const SURVIVAL_STAGE: Rect = Rect::new(0, 403, 469, 41);

/// The cells for 1 to 9, then 0 and the hyphen.
const fn numeral(index: i32) -> Rect {
    let y = [9, 66, 124][index as usize / 4];
    Rect::new(662 + index % 4 * 30, y, 29, 40)
}
const HYPHEN: Rect = numeral(10);

/// Survival writes the number of a new wave in blinking letters for this many ticks.
const WAVE_FLASH_TICKS: u32 = 0x45;

const BLACK: u32 = 0;
// Colors are written as `0xBBGGRR`.
const GRAY: u32 = 0xc8_c8c8;
const BLUE: u32 = 0xc8_5a5a;
const ALLY_BLUE: u32 = 0xff_7878;
const ENEMY_PINK: u32 = 0xff_00ff;
/// Height of the line with everybody's HP, just below the panels of the fighters.
const STATUS_Y: i32 = 0x6e;

pub(crate) fn draw_stage_hud(
    renderer: &mut Lf2Renderer,
    vfs: &MemoryVfs,
    db: &AssetDb,
    world: &WorldState,
) {
    draw_titles(renderer, vfs, world);
    let overlay = world.stage_overlay;
    if overlay.shutter > 0 {
        for row in 0..10 {
            renderer.fill_color_rect(0, 0x87 + row * 0x2b, WINDOW_WIDTH, overlay.shutter, BLACK);
        }
    }
    if overlay.blackout {
        renderer.fill_color_rect(0, 0x6d, WINDOW_WIDTH, 0x1b8, BLACK);
    }
    // Between two chapters nothing else is drawn.
    if world.stage_fade == 0 {
        draw_status(renderer, db, world);
    }
}

fn draw_titles(renderer: &mut Lf2Renderer, vfs: &MemoryVfs, world: &WorldState) {
    let overlay = world.stage_overlay;
    let stage_id = world.stage_runtime.current_stage_id as i32;
    let mut cells: Vec<(Rect, i32, i32)> = Vec::new();
    if overlay.title {
        if world.is_survival_stage {
            draw_survival_title(renderer, vfs);
        } else {
            cells.extend([
                (STAGE, 265, 299),
                (HYPHEN, 490, 299),
                (numeral(stage_id / 10), 460, 299),
                (numeral(stage_id % 10), 520, 299),
            ]);
        }
    }
    if overlay.go {
        cells.push((ARROW, 660, 299));
    }
    if overlay.stage_clear {
        cells.push((STAGE_CLEAR, 215, 298));
    }
    if cells.is_empty() {
        return;
    }
    if let Some(letters) = renderer.load_texture(vfs, LETTERS, true) {
        for (cell, x, y) in cells {
            renderer.draw_sprite(letters, Some(cell), x, y, false, 255);
        }
    }
}

fn draw_survival_title(renderer: &mut Lf2Renderer, vfs: &MemoryVfs) {
    let letters = renderer.load_texture(vfs, SURVIVAL_LETTERS, true);
    let size = letters.and_then(|id| renderer.cache.texture_dims(id));
    match letters.filter(|_| size.is_some_and(|(_, height)| height >= 444)) {
        Some(letters) => renderer.draw_sprite(letters, Some(SURVIVAL_STAGE), 165, 299, false, 255),
        // Kate's editions have neither the letters nor a Survival of their own.
        None => renderer.draw_text("SURVIVAL STAGE", 229, 307, 255, 255, 255, 3, true),
    }
}

/// How many fighters are alive on one side, and their HP.
#[derive(Default)]
struct Side {
    men: i32,
    hp: i32,
}

fn draw_status(renderer: &mut Lf2Renderer, db: &AssetDb, world: &WorldState) {
    let (mut allies, mut enemies) = (Side::default(), Side::default());
    let mut reserve = 0;
    for slot in 0..MAX_OBJECTS {
        let object = &world.pool.slots[slot];
        let file = db.file(object.file_idx);
        if !world.pool.exists[slot] || file.is_none_or(|file| file.obj_type != TYPE_CHARACTER) {
            continue;
        }
        let enemy = object.team == 5;
        if !enemy {
            // Negative while they are on hold because no fighter is alive.
            reserve += (object.reserve - 1).max(0);
        }
        if object.hp > 0 {
            let side = if enemy { &mut enemies } else { &mut allies };
            side.men += 1;
            side.hp += object.hp;
        }
    }

    let stage_id = world.stage_runtime.current_stage_id;
    if world.is_survival_stage {
        let wave = world.survival_runtime.current_wave as i32 - 1;
        let age = world.stage_runtime.phase_ticks + 1;
        let blue = age <= WAVE_FLASH_TICKS && (age / 10).is_multiple_of(2);
        let color = if blue { BLUE } else { GRAY };
        let text = format!("Survival Stage: {wave}");
        renderer.draw_text_opaque(&text, 0x154, STATUS_Y, BLACK, color, 1);
    } else {
        let text = format!("STAGE {}-{}", stage_id / 10 + 1, stage_id % 10 + 1);
        renderer.draw_text_opaque(&text, 0x168, STATUS_Y, BLACK, GRAY, 1);
    }

    let mut text = format!("Man: {:3}      HP: {:4}", allies.men, allies.hp);
    if reserve > 0 {
        text += &format!("     Reserve: {reserve:3}");
    }
    renderer.draw_text_opaque(&text, 10, STATUS_Y, BLACK, ALLY_BLUE, 1);
    // The original starts at 645, with narrower letters.
    let text = format!("Man: {:3}      HP: {:4}", enemies.men, enemies.hp);
    let x = WINDOW_WIDTH - 10 - text.len() as i32 * 8;
    renderer.draw_text_opaque(&text, x, STATUS_Y, BLACK, ENEMY_PINK, 1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::{Edition, GameMode};
    use lf2_gameplay::StageOverlay;
    use lf2_render::{RenderCommand, RgbaImage};

    /// Position and width of a cell, and where it was drawn.
    type Placed = ((i32, i32, i32), (i32, i32));

    /// The cells drawn, and the texts.
    fn draw(sheet_height: u32, setup: impl FnOnce(&mut WorldState)) -> (Vec<Placed>, Vec<String>) {
        let mut renderer = Lf2Renderer::new();
        for path in [LETTERS, SURVIVAL_LETTERS] {
            let sheet = RgbaImage::new_filled(794, sheet_height, u32::MAX);
            renderer.cache.insert_image(path, sheet, true);
        }
        let mut world = WorldState::new(Edition::Vanilla);
        world.mode = GameMode::Stage;
        setup(&mut world);
        draw_stage_hud(
            &mut renderer,
            &MemoryVfs::default(),
            &AssetDb::empty(Edition::Vanilla),
            &world,
        );

        let (mut cells, mut texts) = (Vec::new(), Vec::new());
        for command in renderer.commands() {
            match command {
                RenderCommand::BlitSprite {
                    src: Some(src),
                    dst_x,
                    dst_y,
                    ..
                } => cells.push(((src.x, src.y, src.w), (*dst_x, *dst_y))),
                RenderCommand::DrawText { text, .. } => texts.push(text.clone()),
                RenderCommand::DrawTextOpaque { text, fg_bgr, .. } => {
                    texts.push(format!("{text} {fg_bgr:06x}"));
                }
                _ => {}
            }
        }
        (cells, texts)
    }

    fn title(world: &mut WorldState, stage_id: u32) {
        world.stage_runtime.current_stage_id = stage_id;
        world.stage_overlay.title = true;
    }

    #[test]
    fn a_stage_opens_with_its_number_in_big_letters() {
        let (cells, texts) = draw(600, |world| title(world, 14));
        let expected = [
            ((488, 400, 176), (265, 299)),
            ((722, 124, 29), (490, 299)),
            ((692, 9, 29), (460, 299)),
            ((662, 66, 29), (520, 299)),
        ];
        assert_eq!(cells, expected, "STAGE 2-5");
        assert_eq!(texts[0], "STAGE 2-5 c8c8c8");
    }

    #[test]
    fn survival_has_letters_of_its_own_where_the_sheet_has_them() {
        let survival = |world: &mut WorldState| {
            title(world, 50);
            world.is_survival_stage = true;
            world.stage_runtime.phase_ticks = 1;
        };
        let (cells, texts) = draw(444, survival);
        assert_eq!(cells, [((0, 403, 469), (165, 299))]);
        assert_eq!(texts[0], "Survival Stage: 0 c85a5a");

        let (cells, texts) = draw(353, survival);
        assert!(cells.is_empty());
        assert_eq!(texts[0], "SURVIVAL STAGE");
    }

    #[test]
    fn the_number_of_a_new_wave_blinks_seven_times_ten_ticks() {
        let color = |ticks| {
            let (_, texts) = draw(444, |world| {
                world.is_survival_stage = true;
                world.stage_runtime.phase_ticks = ticks;
            });
            texts[0].ends_with("c85a5a")
        };
        let blue: Vec<u32> = (1..200).filter(|&ticks| color(ticks)).collect();
        let expected: Vec<u32> = (1..9).chain(19..29).chain(39..49).chain(59..69).collect();
        assert_eq!(blue, expected);
    }

    #[test]
    fn nothing_but_black_is_drawn_between_two_chapters() {
        let (cells, texts) = draw(600, |world| {
            world.stage_fade = 5;
            world.stage_overlay = StageOverlay {
                shutter: 17,
                ..Default::default()
            };
        });
        assert_eq!((cells.len(), texts.len()), (0, 0));
    }

    #[test]
    fn arrow_and_end_of_a_chapter() {
        let (cells, _) = draw(600, |world| {
            (world.stage_overlay.go, world.stage_overlay.stage_clear) = (true, true);
        });
        let expected = [((328, 401, 132), (660, 299)), ((12, 552, 386), (215, 298))];
        assert_eq!(cells, expected);
    }
}
