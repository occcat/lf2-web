//! What the original's object loader (`0x0040ef70`) makes of a `.dat`.
//!
//! It reads word by word like `fscanf` and forgives nothing: no comments, no repaired tags, and a
//! frame that is defined twice keeps whatever the second definition leaves out. `lf2_data` is more
//! lenient on purpose, so any value that comes out differently here deserves a look.

use lf2_data::{FileDef, FrameDef, CPOINT_THROWVX_SENTINEL};
use lf2_render::sprite::Rect;
use std::collections::{BTreeMap, BTreeSet};

const FRAME_KEYS: [&str; 20] = [
    "pic", "state", "wait", "next", "dvx", "dvy", "dvz", "centerx", "centery", "hit_a", "hit_d",
    "hit_j", "hit_Fa", "hit_Ua", "hit_Da", "hit_Fj", "hit_Uj", "hit_Dj", "hit_ja", "mp",
];
const OPOINT_KEYS: [&str; 8] = ["kind", "x", "y", "action", "dvx", "dvy", "oid", "facing"];
const BPOINT_KEYS: [&str; 2] = ["x", "y"];
const CPOINT_KEYS: [&str; 19] = [
    "kind",
    "x",
    "y",
    "injury",
    "cover",
    "vaction",
    "aaction",
    "jaction",
    "taction",
    "daction",
    "throwvx",
    "throwvy",
    "throwvz",
    "hurtable",
    "throwinjury",
    "fronthurtact",
    "backhurtact",
    "decrease",
    "dircontrol",
];
const WPOINT_KEYS: [&str; 9] = [
    "kind",
    "x",
    "y",
    "weaponact",
    "attacking",
    "cover",
    "dvx",
    "dvy",
    "dvz",
];
const BDY_KEYS: [&str; 5] = ["kind", "x", "y", "w", "h"];
const ITR_KEYS: [&str; 19] = [
    "kind",
    "x",
    "y",
    "w",
    "h",
    "dvx",
    "dvy",
    "fall",
    "arest",
    "vrest",
    "respond",
    "bdefend",
    "injury",
    "zwidth",
    "effect",
    "catchingact",
    "caughtact",
    "pickingact",
    "pickedact",
];

/// What the strength of a weapon is made of.
pub const STRENGTH_KEYS: [&str; 10] = [
    "dvx", "dvy", "fall", "arest", "vrest", "respond", "effect", "bdefend", "injury", "zwidth",
];

/// The points of a frame that hold numbers, with the words they understand.
const POINTS: [(&str, &[&str]); 4] = [
    ("opoint", &OPOINT_KEYS),
    ("bpoint", &BPOINT_KEYS),
    ("cpoint", &CPOINT_KEYS),
    ("wpoint", &WPOINT_KEYS),
];

/// A sheet as the original numbers it: the range written in `file(a-b)` is ignored, every sheet
/// starts where `row * col` of the ones before it ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sheet {
    pub start: i32,
    pub w: i32,
    pub h: i32,
    pub row: i32,
    pub col: i32,
    pub path: String,
}

impl Sheet {
    pub fn cells(&self) -> i32 {
        self.row.saturating_mul(self.col)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub name: String,
    /// Numbers by name, `opoint.oid` for those in a point. Those never mentioned are zero.
    pub values: BTreeMap<String, i32>,
    /// `kind x y w h`.
    pub bodies: Vec<[i32; 5]>,
    pub attacks: Vec<[i32; 5]>,
    /// How many times the file defines this frame.
    pub definitions: u32,
}

impl Frame {
    pub fn value(&self, name: &str) -> i32 {
        self.values.get(name).copied().unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    pub sheets: Vec<Sheet>,
    pub frames: BTreeMap<i32, Frame>,
    /// `<weapon_strength_list>` by entry, in the order of [`STRENGTH_KEYS`].
    pub strengths: BTreeMap<i32, [i32; 10]>,
    /// Words that look like a setting but mean nothing where they stand: frame, block and word.
    pub unknown: BTreeSet<(i32, String, String)>,
    /// Settings without a number: frame, block and word.
    pub without_number: BTreeSet<(i32, String, String)>,
}

impl File {
    /// Sheet and cell of a picture, as `0x0040be70` looks it up.
    pub fn sprite(&self, pic: i32) -> Option<(usize, Rect)> {
        let holds = |s: &Sheet| pic >= s.start && pic < s.start.saturating_add(s.cells());
        let index = self.sheets.iter().position(holds)?;
        let sheet = &self.sheets[index];
        let cell = pic - sheet.start;
        let (column, line) = (cell % sheet.row, cell / sheet.row);
        let (x, y) = (column * (sheet.w + 1), line * (sheet.h + 1));
        Some((index, Rect::new(x, y, sheet.w, sheet.h)))
    }
}

/// Words and numbers the way `fscanf` hands them out.
struct Scan<'a> {
    text: &'a [u8],
    pos: usize,
}

impl<'a> Scan<'a> {
    fn skip_blanks(&mut self) {
        let blank = |b: &u8| matches!(b, b' ' | b'\t'..=b'\r');
        self.pos += self.text[self.pos..]
            .iter()
            .take_while(|b| blank(b))
            .count();
    }

    /// `%s`
    fn word(&mut self) -> Option<&'a str> {
        self.skip_blanks();
        let rest = &self.text[self.pos..];
        let blank = |b: &u8| matches!(b, b' ' | b'\t'..=b'\r');
        let len = rest.iter().take_while(|b| !blank(b)).count();
        self.pos += len;
        // Names may hold any bytes. No word the loader knows does.
        let word = std::str::from_utf8(&rest[..len]).unwrap_or("\u{FFFD}");
        (len > 0).then_some(word)
    }

    /// `%d`, which leaves everything that is not a number in place.
    fn number(&mut self) -> Option<i32> {
        self.skip_blanks();
        let rest = &self.text[self.pos..];
        let sign = usize::from(matches!(rest.first(), Some(b'-' | b'+')));
        let digits = rest[sign..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        self.pos += sign + digits;
        if digits == 0 {
            return None;
        }
        let value = rest[sign..sign + digits].iter().fold(0i32, |value, digit| {
            value.wrapping_mul(10).wrapping_add(i32::from(digit - b'0'))
        });
        Some(if rest[0] == b'-' {
            value.wrapping_neg()
        } else {
            value
        })
    }
}

pub fn read(text: &[u8]) -> File {
    let mut scan = Scan { text, pos: 0 };
    let mut file = File::default();
    let mut frame_id = 0;
    while let Some(word) = scan.word() {
        match word {
            "<bmp_begin>" => read_sheets(&mut scan, &mut file.sheets),
            "<weapon_strength_list>" => read_strengths(&mut scan, &mut file.strengths),
            "<frame>" => {
                // Without a number the previous one stays.
                frame_id = scan.number().unwrap_or(frame_id);
                read_frame(&mut scan, &mut file, frame_id);
            }
            _ => {}
        }
    }
    let mut start = 0;
    for sheet in &mut file.sheets {
        sheet.start = start;
        start += sheet.cells();
    }
    file
}

fn read_sheets(scan: &mut Scan, sheets: &mut Vec<Sheet>) {
    while let Some(word) = scan.word() {
        if word == "<bmp_end>" {
            return;
        }
        if word.starts_with("file") {
            sheets.push(Sheet {
                path: scan.word().unwrap_or_default().to_string(),
                ..Sheet::default()
            });
            continue;
        }
        let Some(sheet) = sheets.last_mut() else {
            continue;
        };
        let target = match word {
            "w:" => &mut sheet.w,
            "h:" => &mut sheet.h,
            "row:" => &mut sheet.row,
            "col:" => &mut sheet.col,
            _ => continue,
        };
        *target = scan.number().unwrap_or(*target);
    }
}

fn read_strengths(scan: &mut Scan, strengths: &mut BTreeMap<i32, [i32; 10]>) {
    let mut entry = 0;
    while let Some(word) = scan.word() {
        if word == "<weapon_strength_list_end>" {
            return;
        }
        let key = word.strip_suffix(':').unwrap_or_default();
        if key == "entry" {
            entry = scan.number().unwrap_or(entry);
            strengths.entry(entry).or_default();
            scan.word();
        } else if let Some(at) = STRENGTH_KEYS.iter().position(|k| *k == key) {
            if let Some(value) = scan.number() {
                strengths.entry(entry).or_default()[at] = value;
            }
        }
    }
}

fn read_frame(scan: &mut Scan, file: &mut File, id: i32) {
    let name = scan.word().unwrap_or_default().to_string();
    let mut frame = file.frames.remove(&id).unwrap_or_default();
    frame.name = name;
    frame.definitions += 1;
    frame.bodies.clear();
    frame.attacks.clear();
    while let Some(word) = scan.word() {
        let key = word.strip_suffix(':').unwrap_or_default();
        if word == "<frame_end>" {
            break;
        } else if key == "sound" {
            scan.word();
        } else if FRAME_KEYS.contains(&key) {
            match scan.number() {
                Some(value) => {
                    frame.values.insert(key.to_string(), value);
                }
                None => {
                    file.without_number
                        .insert((id, String::new(), word.to_string()));
                }
            }
        } else if key == "itr" || key == "bdy" {
            let keys: &[&str] = if key == "itr" { &ITR_KEYS } else { &BDY_KEYS };
            let mut shape = [0; 5];
            read_block(scan, file, id, key, keys, |name, value| {
                if let Some(at) = BDY_KEYS.iter().position(|k| *k == name) {
                    shape[at] = value;
                }
            });
            let list = if key == "itr" {
                &mut frame.attacks
            } else {
                &mut frame.bodies
            };
            list.push(shape);
        } else if let Some((block, keys)) = POINTS.iter().find(|(block, _)| *block == key) {
            read_block(scan, file, id, block, keys, |name, value| {
                // The same four bytes under two names.
                let name = match name {
                    "fronthurtact" => "injury",
                    "backhurtact" => "cover",
                    name => name,
                };
                frame.values.insert(format!("{block}.{name}"), value);
            });
        } else if word.contains(':') || word.starts_with('<') {
            file.unknown.insert((id, String::new(), word.to_string()));
        }
    }
    file.frames.insert(id, frame);
}

fn read_block(
    scan: &mut Scan,
    file: &mut File,
    id: i32,
    block: &str,
    keys: &[&str],
    mut set: impl FnMut(&str, i32),
) {
    while let Some(word) = scan.word() {
        let key = word.strip_suffix(':').unwrap_or_default();
        if key.strip_suffix("_end") == Some(block) {
            return;
        }
        if !keys.contains(&key) {
            if word.contains(':') || word.starts_with('<') {
                file.unknown
                    .insert((id, block.to_string(), word.to_string()));
            }
            continue;
        }
        let Some(value) = scan.number() else {
            file.without_number
                .insert((id, block.to_string(), word.to_string()));
            continue;
        };
        set(key, value);
        if key == "catchingact" || key == "caughtact" {
            scan.number();
        }
    }
}

/// What the files hold where the authors' editor had nothing to save, a freed heap cell.
const NOT_SET: i32 = 0xCDCD_CDCDu32 as i32;

/// A value the port and the original disagree on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    pub field: String,
    pub port: i32,
    pub original: i32,
}

/// Compares a frame of the port, before any repairs, with what the original has.
pub fn compare(frame: &FrameDef, file: &FileDef, original: &Frame) -> Vec<Difference> {
    let mut differences = Vec::new();
    let mut check = |field: &str, port: i32, original: i32| {
        if port != original {
            let field = field.to_string();
            differences.push(Difference {
                field,
                port,
                original,
            });
        }
    };
    for (field, port) in port_values(frame) {
        let value = original.value(field);
        // The port has its own marker for these, or reads them as zero right away.
        let not_set = field == "cpoint.throwvx" && port == CPOINT_THROWVX_SENTINEL;
        if value != NOT_SET && !not_set {
            check(field, port, value);
        }
    }
    let bodies = frame.bdys(&file.frames);
    let bodies = bodies.iter().map(|b| [b.kind as i32, b.x, b.y, b.w, b.h]);
    let attacks = frame.itrs(&file.frames);
    let attacks = attacks.iter().map(|i| [i.kind as i32, i.x, i.y, i.w, i.h]);
    let (bodies, attacks): (Vec<_>, Vec<_>) = (bodies.collect(), attacks.collect());
    for (block, port, original) in [
        ("bdy", &bodies, &original.bodies),
        ("itr", &attacks, &original.attacks),
    ] {
        check(
            &format!("{block}.count"),
            port.len() as i32,
            original.len() as i32,
        );
        for (n, (port, original)) in port.iter().zip(original).enumerate() {
            for (key, (&port, &original)) in BDY_KEYS.iter().zip(port.iter().zip(original)) {
                check(&format!("{block}[{n}].{key}"), port, original);
            }
        }
    }
    differences
}

/// Compares what a weapon does in the hand, by entry. Those neither side knows are left out.
pub fn compare_strengths(file: &FileDef, original: &File) -> Vec<(i32, Vec<Difference>)> {
    let port = |entry: i32| {
        let strength = usize::try_from(entry)
            .ok()
            .and_then(|entry| file.attacking_itrs.get(entry));
        strength.map_or([0; 10], |i| {
            [
                i.dvx,
                i.dvy,
                i.fall,
                i.arest as i32,
                i.vrest as i32,
                i.respond as i32,
                i.effect as i32,
                i.bdefend as i32,
                i.injury,
                i.zwidth as i32,
            ]
        })
    };
    let entries: BTreeSet<i32> = original.strengths.keys().copied().chain(0..5).collect();
    let compared = entries.into_iter().map(|entry| {
        let original = original.strengths.get(&entry).copied().unwrap_or_default();
        let values = STRENGTH_KEYS
            .iter()
            .zip(port(entry).into_iter().zip(original));
        let differences = values.filter(|(_, (port, original))| port != original);
        let differences = differences.map(|(field, (port, original))| Difference {
            field: field.to_string(),
            port,
            original,
        });
        (entry, differences.collect::<Vec<_>>())
    });
    compared.filter(|(_, d)| !d.is_empty()).collect()
}

fn port_values(f: &FrameDef) -> [(&'static str, i32); 56] {
    let (o, b, c, w) = (&f.opoint, &f.bpoint, &f.cpoint, &f.wpoint);
    [
        ("pic", f.pic as i32),
        ("state", f.state as i32),
        ("wait", f.wait as i32),
        ("next", f.next),
        ("dvx", f.dvx),
        ("dvy", f.dvy),
        ("dvz", f.dvz),
        ("centerx", f.centerx),
        ("centery", f.centery),
        ("hit_a", f.hit_a as i32),
        ("hit_d", f.hit_d as i32),
        ("hit_j", f.hit_j as i32),
        ("hit_Fa", f.hit_fa as i32),
        ("hit_Ua", f.hit_ua as i32),
        ("hit_Da", f.hit_da as i32),
        ("hit_Fj", f.hit_fj as i32),
        ("hit_Uj", f.hit_uj as i32),
        ("hit_Dj", f.hit_dj as i32),
        ("hit_ja", f.hit_ja as i32),
        ("mp", f.mp),
        ("opoint.kind", o.kind as i32),
        ("opoint.x", o.x),
        ("opoint.y", o.y),
        ("opoint.action", o.action as i32),
        ("opoint.dvx", o.dvx),
        ("opoint.dvy", o.dvy),
        ("opoint.oid", o.oid as i32),
        ("opoint.facing", o.facing),
        ("bpoint.x", b.x),
        ("bpoint.y", b.y),
        ("cpoint.kind", c.kind),
        ("cpoint.x", c.x),
        ("cpoint.y", c.y),
        ("cpoint.injury", c.injury_or_front),
        ("cpoint.cover", c.cover_or_back),
        ("cpoint.vaction", c.vaction),
        ("cpoint.aaction", c.aaction),
        ("cpoint.jaction", c.jaction),
        ("cpoint.taction", c.taction),
        ("cpoint.daction", c.daction),
        ("cpoint.throwvx", c.throwvx),
        ("cpoint.throwvy", c.throwvy),
        ("cpoint.throwvz", c.throwvz),
        ("cpoint.hurtable", c.hurtable),
        ("cpoint.throwinjury", c.throwinjury),
        ("cpoint.decrease", c.decrease),
        ("cpoint.dircontrol", c.dircontrol),
        ("wpoint.kind", w.kind as i32),
        ("wpoint.x", w.x),
        ("wpoint.y", w.y),
        ("wpoint.weaponact", w.weaponact as i32),
        ("wpoint.attacking", w.attacking as i32),
        ("wpoint.cover", w.cover as i32),
        ("wpoint.dvx", w.dvx),
        ("wpoint.dvy", w.dvy),
        ("wpoint.dvz", w.dvz),
    ]
}
