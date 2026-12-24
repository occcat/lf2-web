//! Pictures the engine asks for by name: menus, bars, sparks, score board.

use crate::bitmap::Bitmaps;
use crate::finding::{Cause, Finding, Severity};
use lf2_render::scene::get_spark_subrect;
use serde_json::json;

/// Name and the part that is drawn from it. Pictures drawn as a whole only have to exist, and
/// their size is what the layout of the screen around them expects.
const PICTURES: [(&str, (i32, i32)); 34] = [
    ("MENU_CLIP.bmp", (495, 121)),
    ("MENU_CLIP3.bmp", (775, 545)),
    ("MENU_CLIP5.bmp", (254, 161)),
    ("MENU_WAIT.bmp", (794, 550)),
    ("SLOGAN.bmp", (597, 1)),
    ("CHARMENU.bmp", (705, 487)),
    ("CMA.bmp", (120, 66)),
    ("CMA2.bmp", (120, 66)),
    ("CMC.bmp", (365, 100)),
    ("RFACE.bmp", (120, 120)),
    ("CM1.bmp", (51, 58)),
    ("CM2.bmp", (51, 58)),
    ("CM3.bmp", (51, 58)),
    ("CM4.bmp", (51, 58)),
    ("CM5.bmp", (51, 58)),
    ("BATTLEMODE.bmp", (705, 487)),
    ("BATTLETROOPS.bmp", (251, 412)),
    ("LF2_CURSOR.bmp", (1, 1)),
    ("LF2_CURSOR2.bmp", (1, 1)),
    ("FRAME.bmp", (198, 54)),
    ("BARS.bmp", (124, 50)),
    ("SHADOW1.bmp", (37, 9)),
    ("PAUSE.bmp", (1, 1)),
    ("DEMO.bmp", (1, 1)),
    ("SCORE_BOARD1.bmp", (490, 61)),
    ("SCORE_BOARD2.bmp", (490, 45)),
    ("SCORE_BOARD3.bmp", (490, 32)),
    ("SCORE_BOARD4.bmp", (490, 45)),
    ("WIN_ALIVE.bmp", (1, 1)),
    ("WIN_DEAD.bmp", (1, 1)),
    ("LOSE_DEAD.bmp", (1, 1)),
    ("ENDING.bmp", (1, 1)),
    ("BACK99_1.bmp", (1, 1)),
    ("BACK99_2.bmp", (1, 1)),
];
/// Title screens, `MENU_BACK1.bmp` and so on.
const TITLES: std::ops::RangeInclusive<u32> = 1..=13;

/// Every picture with the size it needs. The sparks tell theirs themselves.
pub fn wanted() -> impl Iterator<Item = (String, (i32, i32))> {
    let titles = TITLES.map(|n| (format!("MENU_BACK{n}.bmp"), (1, 1)));
    let sparks = (0..40).filter_map(get_spark_subrect);
    let sparks = sparks.fold((0, 0), |(w, h), (r, _, _)| {
        (w.max(r.x + r.w), h.max(r.y + r.h))
    });
    let pictures = PICTURES
        .iter()
        .map(|&(name, size)| (name.to_string(), size));
    pictures
        .chain([
            ("BACK99_3.bmp".to_string(), (1, 1)),
            ("SPARK.bmp".to_string(), sparks),
        ])
        .chain(titles)
}

/// How many pictures [`check`] looks at.
pub fn count() -> usize {
    wanted().count()
}

pub fn check(bitmaps: &Bitmaps, out: &mut Vec<Finding>) {
    for (name, (w, h)) in wanted() {
        let place = json!({"path": name});
        match bitmaps.get(&format!("data/ui/{name}")) {
            None => {
                let finding = Finding::new("missing-ui", Cause::Data, Severity::High, json!({}));
                out.push(finding.at(&place));
            }
            Some(image) if (image.width as i32) < w || (image.height as i32) < h => {
                let detail = json!({"size": [image.width, image.height], "needed": [w, h]});
                let finding = Finding::new("ui-too-small", Cause::Unsure, Severity::Medium, detail);
                out.push(finding.at(&place));
            }
            Some(_) => {}
        }
    }
}
