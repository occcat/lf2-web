//! Made-up editions with one thing wrong each, and the state of the real ones.

use super::*;
use finding::{Cause, Severity};
use lf2_data::{decode_dat_blob, FileDef};
use lf2_render::bmp::encode_bmp_24bpp_dims;
use serde_json::json;

/// Colours with enough distance to each other, by number.
fn colour(n: u32) -> [u8; 4] {
    let part = |shift: u32| (60 + 60 * (n >> shift & 3)) as u8;
    [part(0), part(2), part(4), 0xFF]
}

fn picture(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
    let bytes: Vec<u8> = pixels.flat_map(|(x, y)| pixel(x, y)).collect();
    encode_bmp_24bpp_dims(w, h, &bytes).unwrap()
}

/// `cols` by `rows` cells of 20 by 20 pixels, each with a square in its own colour in the middle.
/// Cells in `blank` hold nothing.
fn sheet(cols: u32, rows: u32, first: u32, blank: &[u32]) -> Vec<u8> {
    picture(cols * 21 - 1, rows * 21 - 1, |x, y| {
        let cell = y / 21 * cols + x / 21;
        let inside = |at: u32| (4..16).contains(&(at % 21));
        if inside(x) && inside(y) && !blank.contains(&cell) {
            colour(first + cell)
        } else {
            [0, 0, 0, 0xFF]
        }
    })
}

struct Files {
    vfs: MemoryVfs,
    objects: String,
    backgrounds: String,
}

const FIGHTER: &str = "name: Someone\nhead: face.bmp\nsmall: small.bmp\n\
    file(0-3): a.bmp w: 20 h: 20 row: 2 col: 2\n";

impl Files {
    /// Pictures and one background without a flaw, and nobody to fight.
    fn new() -> Self {
        let mut vfs = MemoryVfs::new();
        for (name, (w, h)) in ui::wanted() {
            let plain = picture(w as u32, h as u32, |_, _| colour(1));
            vfs.write_file(&format!("data/ui/{name}"), plain);
        }
        vfs.write_file("face.bmp", picture(120, 120, |_, _| colour(2)));
        vfs.write_file("small.bmp", picture(40, 45, |_, _| colour(2)));
        vfs.write_file("a.bmp", sheet(2, 2, 1, &[]));
        vfs.write_file("shadow.bmp", picture(37, 9, |_, _| colour(3)));
        vfs.write_file("wall.bmp", picture(1000, 422, |x, _| colour(x / 50)));
        vfs.write_file("data/stage.dat", Vec::new());
        let mut files = Self {
            vfs,
            objects: String::new(),
            backgrounds: String::new(),
        };
        files.background(0, "layer: wall.bmp width: 1000 x: 0 y: 128 layer_end");
        files
    }

    fn object(&mut self, id: u32, kind: u32, head: &str, frames: &str) -> &mut Self {
        let path = format!("data/{id}.dat");
        self.objects += &format!("id: {id} type: {kind} file: {path}\n");
        let text = format!("<bmp_begin>\n{head}\n<bmp_end>\n{frames}\n");
        self.vfs.write_file(&path, text.into_bytes());
        self
    }

    fn background(&mut self, id: u32, layers: &str) -> &mut Self {
        self.background_of(id, 1000, "shadow.bmp shadowsize: 37 9", layers)
    }

    fn background_of(&mut self, id: u32, width: u32, shadow: &str, layers: &str) -> &mut Self {
        let path = format!("bg/{id}/bg.dat");
        self.backgrounds += &format!("id: {id} file: {path}\n");
        let head = format!("width: {width} zboundary: 350 500\nshadow: {shadow}");
        let text = format!("name: Place{id}\n{head}\n{layers}\n");
        self.vfs.write_file(&path, text.into_bytes());
        self
    }

    fn audit(&mut self) -> Vec<Finding> {
        self.audit_with(|_| {})
    }

    /// `misread` makes the mistakes of a loader.
    fn audit_with(&mut self, misread: impl Fn(&mut AssetDb)) -> Vec<Finding> {
        let list = format!(
            "<object>\n{}<object_end>\n<background>\n{}<background_end>\n",
            self.objects, self.backgrounds
        );
        self.vfs.write_file("data/data.txt", list.into_bytes());
        let mut db = edition_db_from_vfs(Edition::Vanilla, &self.vfs);
        misread(&mut db);
        let shipped = Shipped {
            files: BTreeSet::new(),
            music: Some(["bgm/known.wma".to_string()].into()),
        };
        audit(&db, &self.vfs, &shipped).1
    }
}

/// One line of a frame table. The centre is the middle of a cell's lower edge.
fn frame(id: u32, pic: u32, next: i32, more: &str) -> String {
    let centre = "centerx: 10 centery: 16";
    format!(
        "<frame> {id} x\n pic: {pic} state: 3 wait: 1 next: {next} {centre} {more}\n<frame_end>\n"
    )
}

fn of<'a>(findings: &'a [Finding], issue: &str) -> Vec<&'a Finding> {
    findings.iter().filter(|f| f.issue == issue).collect()
}

fn issues(findings: &[Finding]) -> Vec<&str> {
    let mut names: Vec<&str> = findings.iter().map(|f| f.issue).collect();
    names.dedup();
    names
}

#[test]
fn files_without_a_flaw_have_no_findings() {
    let frames = frame(0, 0, 1, "") + &frame(1, 1, 2, "") + &frame(2, 2, 999, "");
    let findings = Files::new().object(1, 0, FIGHTER, &frames).audit();
    assert_eq!(issues(&findings), Vec::<&str>::new(), "{findings:?}");
}

#[test]
fn pictures_are_numbered_by_the_cells_before_them() {
    // Four cells come first, so the second sheet starts at 4 whatever the file says.
    let head = format!("{FIGHTER}file(5-8): b.bmp w: 20 h: 20 row: 2 col: 2");
    let mut files = Files::new();
    files.vfs.write_file("b.bmp", sheet(2, 2, 10, &[]));
    let frames = frame(0, 0, 0, "") + &frame(1, 4, 0, "") + &frame(2, 5, 0, "");
    files.object(1, 0, &head, &frames);
    let findings = files.audit_with(|db| db.files[0].sheets[1].start_idx = 5);
    let wrong = of(&findings, "wrong-cell");
    let wrong: Vec<_> = wrong.iter().map(|f| f.number("frame")).collect();
    assert_eq!(wrong, [Some(1), Some(2)]);
    let numbering = of(&findings, "sheet-numbering");
    assert_eq!(numbering[0].number("port"), Some(5));
    assert_eq!(numbering[0].number("original"), Some(4));

    let findings = files.audit_with(|db| db.files[0].sheets[1].start_idx = 4);
    assert_eq!(issues(&findings), Vec::<&str>::new(), "{findings:?}");
}

#[test]
fn recoloured_sheets_are_looked_up_like_in_the_original() {
    // Object 39 is recoloured by 140 pictures in battle mode.
    let sheets = |second| {
        format!(
            "head: face.bmp small: small.bmp\n\
             file(0-139): a.bmp w: 20 h: 20 row: 14 col: 10\n\
             file(140-279): {second} w: 20 h: 20 row: 14 col: 10"
        )
    };
    let mut files = Files::new();
    files.vfs.write_file("a.bmp", sheet(14, 10, 0, &[]));
    files.vfs.write_file("b.bmp", sheet(14, 10, 1, &[]));
    files.object(39, 0, &sheets("b.bmp"), &frame(0, 3, 0, ""));
    let findings = files.audit_with(|db| db.files[0].sheets[1].start_idx = 0);
    let same = of(&findings, "shifted-not-recoloured");
    assert_eq!(same.len(), 1, "{findings:?}");
    let findings = files.audit_with(|db| db.files[0].sheets[1].start_idx = 139);
    let wrong = of(&findings, "shifted-wrong-cell");
    assert_eq!(wrong.len(), 1, "{findings:?}");

    // The second set has something else in this place.
    files.vfs.write_file("b.bmp", sheet(14, 10, 1, &[3]));
    let findings = files.audit_with(|db| db.files[0].sheets[1].start_idx = 0);
    let odd = of(&findings, "shifted-wrong-in-original");
    assert_eq!(odd.len(), 1, "{findings:?}");

    // There is no second set.
    files.objects.clear();
    let head = sheets("b.bmp");
    let (first, _) = head.split_once("file(140").unwrap();
    files.object(39, 0, first, &frame(0, 3, 0, ""));
    let findings = files.audit();
    let only = of(&findings, "shifted-only-in-port");
    assert_eq!(only.len(), 1, "{findings:?}");
    assert_eq!(only[0].known, Some("docs/original-parity.md"));

    // The usual picture is not in the bitmap either.
    files.vfs.write_file("a.bmp", sheet(2, 1, 0, &[]));
    let findings = files.audit();
    assert_eq!(of(&findings, "shifted-only-in-port").len(), 0);
}

#[test]
fn cells_that_show_nothing_are_found() {
    let head = "head: face.bmp small: small.bmp\nfile(0-7): a.bmp w: 20 h: 20 row: 2 col: 4";
    let mut files = Files::new();
    // Two rows are missing, one of them not completely.
    let short = picture(41, 50, |x, y| {
        let cell = y / 21 * 2 + x / 21;
        let gap = x % 21 == 20 || y % 21 == 20;
        if gap || cell == 1 {
            [0, 0, 0, 0xFF]
        } else {
            colour(cell + 1)
        }
    });
    files.vfs.write_file("a.bmp", short);
    let frames = [
        frame(0, 0, 1, ""),
        frame(1, 1, 2, ""),
        frame(2, 2, 3, ""),
        frame(3, 4, 5, ""),
        frame(5, 6, 6, ""),
        frame(6, 99, 0, ""),
        // Nothing leads here.
        frame(150, 1, 0, ""),
    ];
    let findings = files.object(1, 0, head, &frames.concat()).audit();
    let empty = of(&findings, "empty-cell");
    let empty: Vec<_> = empty
        .iter()
        .map(|f| (f.number("frame"), f.severity))
        .collect();
    assert_eq!(
        empty,
        [(Some(1), Severity::High), (Some(150), Severity::Low)]
    );
    assert_eq!(
        of(&findings, "cell-partly-outside")[0].number("frame"),
        Some(3)
    );
    assert_eq!(
        of(&findings, "cell-outside-bitmap")[0].number("frame"),
        Some(5)
    );
    assert_eq!(of(&findings, "sheet-too-small").len(), 1);
    let unmapped = of(&findings, "pic-unmapped");
    assert_eq!(unmapped[0].number("frame"), Some(6));
    assert!(unmapped[0].known.is_some());
}

#[test]
fn numbers_the_original_reads_differently_are_found() {
    let nameless =
        "<frame> 1\n pic: 2 state: 3 wait: 1 next: 0 centerx: 10 centery: 16\n<frame_end>\n";
    let frames = frame(0, 0, 1, "") + nameless + &frame(2, 1, 0, "dvx:3 hit_a: x");
    let findings = Files::new().object(1, 0, FIGHTER, &frames).audit();
    let read = of(&findings, "read-differently");
    assert_eq!(read[0].detail["why"], "no name");
    let pic = json!({"field": "pic", "port": 2, "original": 0});
    assert_eq!(read[0].detail["values"], json!([pic]));
    assert_eq!(of(&findings, "unknown-word")[0].detail["word"], "dvx:3");
    assert_eq!(
        of(&findings, "word-without-number")[0].detail["word"],
        "hit_a:"
    );
}

#[test]
fn weapon_strengths_that_get_lost_are_found() {
    let list = |entries: &str| {
        format!("<weapon_strength_list>\n{entries}\n<weapon_strength_list_end>\n")
            + &frame(0, 0, 0, "")
    };
    let hits = list("entry: 1 normal\n dvx: 2 fall: 40 injury: 40\nentry: 4 dash\n injury: 50");
    let mut files = Files::new();
    let files = files.object(120, 1, FIGHTER, &hits);
    assert_eq!(issues(&files.audit()), Vec::<&str>::new());

    // Taken for a part of the picture section, the list is never found.
    let findings = files.audit_with(|db| db.files[0].attacking_itrs = Default::default());
    let lost = of(&findings, "strength-read-differently");
    let entries: Vec<_> = lost.iter().map(|f| f.number("entry")).collect();
    assert_eq!(entries, [Some(1), Some(4)]);
    let injury = json!({"field": "injury", "port": 0, "original": 50});
    assert_eq!(lost[1].detail["values"], json!([injury]));

    let empty = list("entry: 1 normal\n injury: 0");
    let findings = Files::new().object(120, 1, FIGHTER, &empty).audit();
    assert_eq!(of(&findings, "strength-empty").len(), 1, "{findings:?}");
}

#[test]
fn differences_kept_on_purpose_are_told_apart() {
    let nameless =
        "<frame> 332\n pic: 2 state: 3 wait: 1 next: 0 centerx: 10 centery: 16\n<frame_end>\n";
    let frames = frame(0, 0, 332, "") + nameless;
    let mut findings = Files::new().object(4, 0, FIGHTER, &frames).audit();
    // The original edition has no such exception.
    assert_eq!(of(&findings, "read-differently")[0].known, None);
    kept::mark(Edition::Kate1, &mut findings);
    let read = of(&findings, "read-differently");
    assert_eq!(read[0].known, Some("docs/original-parity.md"));
}

#[test]
fn frames_the_two_do_not_share_are_found() {
    let numberless =
        "<frame> x\n pic: 0 state: 3 wait: 1 next: 0 centerx: 10 centery: 16\n<frame_end>\n";
    // The end of frame 1 is broken, so that the original reads on to the end of frame 2.
    let broken = frame(1, 0, 0, "").replace("<frame_end>", "<frame_end");
    let frames = numberless.to_string()
        + &broken
        + &frame(2, 1, 0, "")
        + &frame(3, 1, 0, "")
        + &frame(3, 1, 0, "")
        + &frame(400, 1, 0, "");
    let findings = Files::new().object(1, 0, FIGHTER, &frames).audit();
    for (issue, frame) in [
        ("frame-not-read", 0),
        ("frame-only-in-port", 2),
        ("frame-defined-twice", 3),
        ("frame-out-of-range", 400),
    ] {
        let found: Vec<_> = of(&findings, issue)
            .iter()
            .map(|f| f.number("frame"))
            .collect();
        assert_eq!(found, [Some(frame)], "{issue}: {findings:?}");
    }
}

#[test]
fn lists_that_are_wrong_or_too_long_are_found() {
    let mut files = Files::new();
    let sheet = "file(0-3): a.bmp w: 20 h: 20 row: 2 col: 2\n";
    let voices = |object: u32| -> String {
        let voice = |id: u32| frame(id, 0, 0, &format!("sound: data\\{object}_{id}.wav"));
        (0..300).map(voice).collect()
    };
    files.object(1, 0, &sheet.repeat(11), &voices(1));
    files.object(2, 3, sheet, &voices(2));
    files.object(3, 3, sheet, &frame(0, 0, 0, ""));
    files.objects += "id: 2 type: 3 file: data/3.dat\nid: 4 type: 3 file: data/gone.dat\n";
    files.background(0, "layer: wall.bmp width: 1000 x: 0 y: 128 layer_end");
    files.backgrounds += "id: 5 file: bg/gone/bg.dat\n";
    let stage = "<stage> id: 30\n<phase> bound: 900\n id: 2 hp: 50\n<phase_end>\n<stage_end>\n";
    files
        .vfs
        .write_file("data/stage.dat", stage.as_bytes().to_vec());
    let findings = files.audit();
    for (issue, count) in [
        ("too-many-sheets", 1),
        ("no-portrait", 2),
        ("duplicate-id", 1),
        ("missing-dat", 1),
        ("duplicate-bg-id", 1),
        ("missing-bg-dat", 1),
        ("stage-without-background", 1),
        // The original has room for 512.
        ("sound-over-limit", 88),
    ] {
        assert_eq!(of(&findings, issue).len(), count, "{issue}");
    }
}

#[test]
fn references_that_lead_nowhere_are_found() {
    let spawn = |oid: u32, action: u32| {
        format!("opoint: kind: 1 x: 1 y: 1 action: {action} oid: {oid} opoint_end:")
    };
    let catch = "itr: kind: 1 x: 1 y: 1 w: 9 h: 9 catchingact: 0 0 caughtact: 130 130 itr_end:";
    let holds = "wpoint: kind: 1 x: 10 y: 10 weaponact: 21 wpoint_end:";
    let frames = [
        frame(0, 0, 77, &spawn(9, 0)),
        frame(1, 0, 0, &spawn(100, 60)),
        frame(2, 0, 0, catch),
        frame(3, 0, 0, holds),
    ];
    let weapon = "<frame> 0 x\n pic: 0 state: 1004 wait: 1 next: 0 centerx: 10 centery: 16\n\
        bdy: kind: 0 x: 1 y: 1 w: 9 h: 9 bdy_end:\n<frame_end>\n";
    let sheet = "file(0-3): a.bmp w: 20 h: 20 row: 2 col: 2";
    let mut files = Files::new();
    files.object(1, 0, FIGHTER, &frames.concat());
    let findings = files.object(100, 1, sheet, weapon).audit();
    assert_eq!(
        of(&findings, "undefined-frame")[0].number("target"),
        Some(77)
    );
    assert_eq!(of(&findings, "unknown-object")[0].number("oid"), Some(9));
    assert_eq!(
        of(&findings, "undefined-spawn-frame")[0].number("action"),
        Some(60)
    );
    assert_eq!(
        of(&findings, "undefined-victim-frame")[0].number("target"),
        Some(130)
    );
    let weapon = of(&findings, "undefined-weapon-frame");
    assert_eq!(weapon[0].number("target"), Some(21));
    assert_eq!(weapon[0].detail["missing_in"], json!([100]));
}

#[test]
fn findings_say_how_to_get_there() {
    let shot = "opoint: kind: 1 x: 1 y: 1 action: 70 oid: 200 opoint_end:";
    let fighter = [
        frame(0, 0, 0, "hit_Fa: 240"),
        frame(240, 0, 241, ""),
        frame(241, 0, 242, ""),
        frame(242, 0, 999, shot),
    ];
    let shots = frame(70, 0, 71, "") + &frame(71, 0, 77, "") + &frame(150, 0, 77, "");
    let sheet = "file(0-3): a.bmp w: 20 h: 20 row: 2 col: 2";
    let mut files = Files::new();
    files.object(1, 0, FIGHTER, &fighter.concat());
    let findings = files.object(200, 3, sheet, &shots).audit();
    let nowhere = of(&findings, "undefined-frame");
    let found: Vec<_> = nowhere
        .iter()
        .map(|f| (f.number("frame"), f.severity, &f.detail["route"]))
        .collect();
    let route = json!(["1:0 hit_Fa", "1:242 opoint"]);
    assert_eq!(
        found,
        [
            (Some(71), Severity::Medium, &route),
            (Some(150), Severity::Low, &json!([])),
        ]
    );
}

#[test]
fn a_transformation_goes_on_with_the_same_frame() {
    let turn = |id| frame(id, 0, 0, "state: 4002");
    let fighter = frame(0, 0, 0, "hit_Fa: 240 hit_Ua: 250") + &turn(240) + &turn(250);
    // Nothing else leads to 240, and 250 is missing.
    let other = frame(0, 0, 0, "") + &frame(240, 0, 241, "") + &frame(241, 99, 999, "");
    let mut files = Files::new();
    files.object(1, 0, FIGHTER, &fighter);
    let findings = files.object(2, 0, FIGHTER, &other).audit();
    let unmapped = of(&findings, "pic-unmapped");
    assert_eq!(unmapped.len(), 1, "{findings:?}");
    assert_ne!(unmapped[0].severity, Severity::Low);
    let route = json!(["1:0 hit_Fa", "1:240 state"]);
    assert_eq!(unmapped[0].detail["route"], route);
    assert!(of(&findings, "undefined-frame").is_empty(), "{findings:?}");
}

#[test]
fn pictures_in_the_wrong_place_are_found() {
    let at = |id: u32, pic: u32, next: i32, x: i32, y: i32, more: &str| {
        let head = format!("<frame> {id} x\n pic: {pic} state: 3 wait: 1 next: {next}");
        format!("{head} centerx: {x} centery: {y} {more}\n<frame_end>\n")
    };
    let frames = [
        at(0, 0, 1, 10, 16, ""),
        at(1, 0, 2, 10, 16, ""),
        // One frame far to the side, and above the ground.
        at(2, 0, 3, 60, 56, ""),
        at(3, 0, 5, 10, 16, ""),
        at(5, 1, 0, 10, 16, "wpoint: kind: 1 x: 80 y: 10 wpoint_end:"),
        at(
            6,
            1,
            0,
            10,
            16,
            "wpoint: kind: 1 x: 80 y: 10 dvx: 9 wpoint_end:",
        ),
        at(7, 1, 0, 10, 16, "bpoint: x: 80 y: 10 bpoint_end:"),
    ];
    let findings = Files::new().object(1, 0, FIGHTER, &frames.concat()).audit();
    for issue in [
        "centre-outside-cell",
        "centre-unlike-others",
        "leap-for-one-frame",
        "feet-off-the-ground",
    ] {
        let found: Vec<_> = of(&findings, issue)
            .iter()
            .map(|f| f.number("frame"))
            .collect();
        assert_eq!(found, [Some(2)], "{issue}");
    }
    let loose = of(&findings, "held-weapon-loose");
    assert_eq!(loose.len(), 1, "a weapon that is being thrown is fine");
    assert_eq!(loose[0].number("frame"), Some(5));
    assert_eq!(of(&findings, "blood-loose")[0].number("frame"), Some(7));
}

#[test]
fn missing_files_are_found() {
    let head = "head: nobody.bmp small: face.bmp\nfile(0-3): gone.bmp w: 20 h: 20 row: 2 col: 2";
    let mut files = Files::new();
    files.background(1, "layer: gone.bmp width: 1000 x: 0 y: 128 layer_end");
    files
        .vfs
        .write_file("data/ui/bars.bmp", picture(20, 20, |_, _| colour(1)));
    files
        .vfs
        .write_file("data/ui/frame.bmp", b"not a picture".to_vec());
    let findings = files
        .object(1, 0, head, &frame(0, 0, 0, "sound: data\\gone.wav"))
        .audit();
    for issue in [
        "missing-portrait",
        "portrait-size",
        "missing-sheet",
        "missing-layer",
        "missing-sound",
        "missing-ui",
        "ui-too-small",
    ] {
        assert_eq!(of(&findings, issue).len(), 1, "{issue}: {findings:?}");
    }
}

#[test]
fn backgrounds_are_compared_with_how_the_original_paints_them() {
    let mut files = Files::new();
    // Three copies in the original, as many as fit on the screen in the port.
    files
        .vfs
        .write_file("tile.bmp", picture(50, 40, |_, _| colour(9)));
    let wall = "layer: wall.bmp width: 1000 x: 0 y: 128 layer_end\n";
    let tiles = "layer: tile.bmp width: 300 x: 0 y: 200 loop: 100 layer_end";
    files.background(1, &format!("{wall}{tiles}"));
    // Lets one see through on the right, and leaves the lowest rows out.
    files
        .vfs
        .write_file("part.bmp", picture(1000, 400, |x, _| colour(x / 50)));
    files
        .vfs
        .write_file("left.bmp", picture(700, 422, |x, _| colour(x / 50)));
    files.background(2, "layer: part.bmp width: 1000 x: 0 y: 128 layer_end");
    files.background(3, "layer: left.bmp width: 700 x: 0 y: 128 layer_end");
    let findings = files.audit();
    let place = |issue: &str| -> Vec<_> {
        of(&findings, issue)
            .iter()
            .map(|f| f.number("background"))
            .collect()
    };
    assert_eq!(place("painted-differently"), [Some(1)], "{findings:?}");
    assert_eq!(place("background-bar"), [Some(2)]);
    assert_eq!(place("background-hole"), [Some(3)]);
}

#[test]
fn layers_that_make_no_sense_are_found() {
    let mut files = Files::new();
    let wall = "layer: wall.bmp width: 1000 x: 0 y: 128 layer_end\n";
    let long = "bg/a_place_with_a_long_name/wall.bmp";
    files
        .vfs
        .write_file(long, picture(1000, 422, |x, _| colour(x / 50)));
    // Half of it is black.
    files.vfs.write_file("half.bmp", sheet(20, 5, 0, &[]));
    let at = |path: &str, more: &str| format!("layer: {path} width: 1000 {more} layer_end\n");
    let odd = [
        at(long, "x: 0 y: 128"),
        at("wall.bmp", "x: 0 y: 128 cc: 10 c1: 5 c2: 3"),
        at("wall.bmp", "x: 2000 y: 128"),
        at("rect: 100", "height: 0 x: 0 y: 200"),
        at("half.bmp", "x: 0 y: 200 transparency: 0"),
        at("half.bmp", "x: 0 y: 200 transparency: 1"),
    ];
    files.background(1, &(wall.to_string() + &odd.concat()));
    files.background(2, &wall.repeat(31));
    files.background_of(3, 1000, "gone.bmp shadowsize: 37 9", wall);
    files.background_of(4, 1000, "shadow.bmp shadowsize: 60 9", wall);
    let loops = at("wall.bmp", "x: 0 y: 128 loop: 1000");
    files.background_of(5, 794, "shadow.bmp shadowsize: 37 9", &loops);
    let findings = files.audit();
    for (issue, place) in [
        ("layer-path-too-long", json!([1, 1])),
        ("layer-never-shown", json!([1, 2])),
        ("layer-off-screen", json!([1, 3])),
        ("empty-fill", json!([1, 4])),
        ("too-many-layers", json!([2, null])),
        ("missing-shadow", json!([3, null])),
        ("shadow-size", json!([4, null])),
        ("loop-divides-by-zero", json!([5, 0])),
    ] {
        let found: Vec<_> = of(&findings, issue)
            .iter()
            .map(|f| json!([f.number("background"), f.number("layer")]))
            .collect();
        assert_eq!(found, [place], "{issue}: {findings:?}");
    }
    let conflict = of(&findings, "colour-key-conflict");
    assert_eq!(conflict[0].detail["path"], "half.bmp");
}

/// A kind of finding nobody has seen is one that may never be reported at all.
#[test]
fn every_issue_has_a_test() {
    let tests = include_str!("tests.rs");
    let untested: Vec<_> = report::ISSUES
        .iter()
        .map(|(issue, _)| *issue)
        .filter(|issue| !tests.contains(&format!("\"{issue}\"")))
        .collect();
    assert!(untested.is_empty(), "{untested:?}");
}

#[test]
fn stages_with_strangers_and_silence_are_found() {
    let mut files = Files::new();
    let stage = "<stage> id: 0\n<phase> bound: 1200 music: bgm\\unknown.wma\n\
        id: 77 hp: 50\n id: 1 hp: 50 act: 30\n id: 3000 hp: 50\n<phase_end>\n\
        <phase> bound: 900 music: bgm\\known.wma\n id: 1 hp: 50 act: 0\n<phase_end>\n<stage_end>\n";
    files
        .vfs
        .write_file("data/stage.dat", stage.as_bytes().to_vec());
    files.background(1, "layer: wall.bmp width: 1000 x: 0 y: 128 layer_end");
    let findings = files.object(1, 0, FIGHTER, &frame(0, 0, 0, "")).audit();
    for issue in [
        "missing-music",
        "unknown-stage-object",
        "undefined-stage-frame",
        "bound-past-background",
    ] {
        let phases: Vec<_> = of(&findings, issue)
            .iter()
            .map(|f| f.number("phase"))
            .collect();
        assert_eq!(phases, [Some(0)], "{issue}: {findings:?}");
    }
}

/// How many differences from the original nobody has settled yet, next to those in [`kept`]. The
/// missing sheets are left out by the packing script.
const KNOWN: [(Edition, &[(&str, usize)]); 5] = [
    (Edition::Vanilla, &[]),
    (Edition::Kate1, &[]),
    (Edition::Kate2, &[]),
    (Edition::Kate3, &[]),
    (Edition::Ntsd, &[("missing-sheet", 2)]),
];

/// Every blow of every weapon hurts. Nothing here asks the reader of the audit, so that the two
/// cannot be wrong together.
#[test]
#[ignore = "requires dist/"]
fn the_real_weapons_hurt_in_the_hand() {
    let dist = DistDir::locate();
    for (edition, weapons) in [
        (Edition::Vanilla, 9),
        (Edition::Kate1, 12),
        (Edition::Kate2, 12),
        (Edition::Kate3, 12),
        (Edition::Ntsd, 15),
    ] {
        let db = dist.load_edition_db(edition);
        let vfs = dist.load_vfs(edition, &["dat"]);
        let has_list = |file: &&FileDef| {
            let raw = vfs.read_file(&file.source_path).expect("loaded before");
            let text = decode_dat_blob(raw, true).expect("decoded before");
            let text = String::from_utf8_lossy(&text);
            text.split_whitespace()
                .any(|w| w == "<weapon_strength_list>")
        };
        let listed: Vec<_> = db.files.iter().filter(has_list).collect();
        assert_eq!(listed.len(), weapons, "{}", edition.as_str());
        for file in listed {
            let hurts = file.attacking_itrs[1..]
                .iter()
                .all(|i| i.injury > 0 && i.fall != 0);
            assert!(
                hurts,
                "{} {}: {:?}",
                edition.as_str(),
                file.id,
                file.attacking_itrs
            );
        }
    }
}

#[test]
#[ignore = "requires dist/"]
fn the_real_files_have_no_new_flaws() {
    let results = audit_editions(
        &DistDir::locate(),
        KNOWN.iter().map(|(edition, _)| *edition),
    );
    let mut wrong = Vec::new();
    for (edition, known) in KNOWN {
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        let ours = |f: &&Finding| {
            let settled = f.known.is_some() || f.severity == Severity::Low;
            f.cause == Cause::Port && !settled || f.issue.starts_with("missing-")
        };
        for finding in results[&edition].1.iter().filter(ours) {
            *counts.entry(finding.issue).or_default() += 1;
        }
        for (issue, count) in counts {
            let limit = known
                .iter()
                .find(|(name, _)| *name == issue)
                .map_or(0, |(_, n)| *n);
            if count > limit {
                wrong.push(format!(
                    "{}: {count} {issue}, not {limit}",
                    edition.as_str()
                ));
            }
        }
    }
    // Whatever is written down as kept has to be there still.
    for (editions, object, frames) in kept::FRAMES {
        for (edition, frame) in editions
            .iter()
            .flat_map(|e| frames.iter().map(move |f| (e, *f)))
        {
            let place = (Some(i64::from(object)), Some(i64::from(frame)));
            let found = results[edition].1.iter().any(|f| {
                ["read-differently", "frame-only-in-port"].contains(&f.issue)
                    && (f.number("object"), f.number("frame")) == place
            });
            if !found {
                let edition = edition.as_str();
                wrong.push(format!("{edition}: {object}:{frame} is no exception"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
