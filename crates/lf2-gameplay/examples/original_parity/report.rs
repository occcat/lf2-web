//! Finds the first difference of each scene and sums up what it does to the fight.

use crate::{
    reach::Reach,
    scene::{Entry, Scene, Tick},
};
use lf2_core::Edition;
use lf2_data::AssetDb;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs::{self, File},
    io::{BufRead, BufReader},
    path::Path,
};

/// The object that draws broken weapons, ice splinters and smoke.
const DEBRIS: u16 = 999;

/// What a player would notice of a scene on one side.
#[derive(Default)]
struct Outcome {
    first_hit: usize,
    /// First tick after the start on which the attacker stands idle again.
    idle: usize,
    opponent_hp: i32,
    attacker_x: f64,
    /// Objects that appeared, without the splinters and smoke of [`DEBRIS`].
    births: usize,
    most_objects: usize,
    alive: BTreeSet<(u16, u16)>,
}

impl Outcome {
    fn see(&mut self, tick: usize, state: &Tick) {
        for object in &state.objects {
            match object.slot {
                0 => {
                    self.attacker_x = object.motion[0];
                    if self.idle == 0 && tick > 1 && (0..4).contains(&object.frame) {
                        self.idle = tick;
                    }
                }
                1 => {
                    if self.first_hit == 0 && object.hp() < 500 {
                        self.first_hit = tick;
                    }
                    self.opponent_hp = object.hp();
                }
                _ => {}
            }
        }
        let alive: BTreeSet<_> = state.objects.iter().map(|o| (o.slot, o.id)).collect();
        self.births += alive
            .difference(&self.alive)
            .filter(|(_, id)| *id != DEBRIS)
            .count();
        self.most_objects = self.most_objects.max(alive.len());
        self.alive = alive;
    }
}

/// The original computed on the x87 stack, so the last bits of a quotient may differ. Nothing in the
/// game is that fine: speeds have at most a few decimals and collisions use whole pixels.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(1.0)
}

/// The first difference within a tick, most telling kind first.
pub fn difference(original: &Tick, port: &Tick) -> Option<(&'static str, String)> {
    let mut found: Option<(usize, &'static str, String)> = None;
    let mut note = |rank: usize, kind: &'static str, detail: String| {
        if found.as_ref().is_none_or(|(best, ..)| rank < *best) {
            found = Some((rank, kind, detail));
        }
    };
    let slots: BTreeSet<u16> = original
        .objects
        .iter()
        .chain(&port.objects)
        .map(|o| o.slot)
        .collect();
    for slot in slots {
        let at = |side: &Tick| side.objects.iter().find(|o| o.slot == slot).copied();
        match (at(original), at(port)) {
            (Some(o), None) => note(0, "missing", format!("{}#{slot} f{}", o.id, o.frame)),
            (None, Some(p)) => note(1, "extra", format!("{}#{slot} f{}", p.id, p.frame)),
            (Some(o), Some(p)) if o.id != p.id => {
                note(2, "object", format!("#{slot} {} vs {}", o.id, p.id))
            }
            (Some(o), Some(p)) => {
                if o.frame != p.frame {
                    note(
                        3,
                        "frame",
                        format!("{}#{slot} {} vs {}", o.id, o.frame, p.frame),
                    );
                }
                for (k, name) in Entry::MOTION.iter().enumerate() {
                    if !same(o.motion[k], p.motion[k]) {
                        let kind = if k < 3 { "position" } else { "velocity" };
                        let values = format!(
                            "{}#{slot} f{} {name} {} vs {}",
                            o.id, o.frame, o.motion[k], p.motion[k]
                        );
                        note(4 + k, kind, values);
                    }
                }
                for (k, name) in Entry::NAMES.iter().enumerate() {
                    if o.numbers[k] != p.numbers[k] {
                        let values = format!(
                            "{}#{slot} f{} {} vs {}",
                            o.id, o.frame, o.numbers[k], p.numbers[k]
                        );
                        note(10 + k, name, values);
                    }
                }
            }
            (None, None) => unreachable!(),
        }
    }
    if original.draws != port.draws {
        note(
            30,
            "random",
            format!("{} vs {}", original.draws, port.draws),
        );
    }
    found.map(|(_, kind, detail)| (kind, detail))
}

/// Hundreds of megabytes, so it is read as the scenes are played.
fn open_trace(dir: &Path, name: &str) -> BufReader<File> {
    let path = dir.join(format!("{name}.trace"));
    let file = File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    BufReader::with_capacity(1 << 20, file)
}

/// Prints both sides of the named scenes tick by tick, `=` where they agree.
pub fn show(dir: &Path, name: &str, edition: Edition, db: &AssetDb, wanted: &[String]) {
    let scenes = Scene::parse_all(&fs::read_to_string(dir.join(format!("{name}.scenes"))).unwrap());
    let mut trace = open_trace(dir, name);
    let line = |o: &Entry| {
        let [x, y, z, vx, vy, vz] = o.motion;
        let numbers = Entry::NAMES
            .iter()
            .zip(&o.numbers)
            .map(|(n, v)| format!(" {n}{v}"))
            .collect::<String>();
        format!(
            "{}#{} f{} {x},{y},{z} v{vx},{vy},{vz}{numbers}",
            o.id, o.slot, o.frame
        )
    };
    for scene in &scenes {
        let reference: Vec<Tick> = (0..scene.ticks).map(|_| Tick::read(&mut trace)).collect();
        if !wanted.contains(&scene.name) {
            continue;
        }
        println!("{}", scene.name);
        let mut reference = reference.iter().enumerate();
        scene.play(db, edition, |port| {
            let (tick, original) = reference.next().unwrap();
            println!("t{} draws {} {}", tick + 1, original.draws, port.draws);
            let slots: BTreeSet<u16> = original
                .objects
                .iter()
                .chain(&port.objects)
                .map(|o| o.slot)
                .collect();
            for slot in slots {
                let at = |side: &Tick| side.objects.iter().find(|o| o.slot == slot).map(line);
                match (at(original), at(&port)) {
                    (Some(o), Some(p)) if o == p => println!("  = {o}"),
                    (o, p) => {
                        o.iter().for_each(|o| println!("  o {o}"));
                        p.iter().for_each(|p| println!("  p {p}"));
                    }
                }
            }
        });
    }
}

/// One scene: its first difference and what both sides made of it.
pub struct Row {
    scene: String,
    /// Tick, kind and values, or `None` when all ticks agree.
    pub first: Option<(usize, &'static str, String)>,
    inner: String,
    original: Outcome,
    port: Outcome,
    /// A character that starts on a frame it does not enter that way in play: which, and why.
    doubt: Option<(String, &'static str)>,
}

/// Plays every scene next to the original's recording.
///
/// `wait` and `random` alone do not end a scene's match: the first shows up as a frame one tick
/// later if it matters, the second as a different random result.
pub fn compare(dir: &Path, name: &str, edition: Edition, db: &AssetDb) -> Vec<Row> {
    let scenes = fs::read_to_string(dir.join(format!("{name}.scenes"))).unwrap();
    let mut trace = open_trace(dir, name);
    let mut reaches = BTreeMap::new();
    let rows = Scene::parse_all(&scenes).into_iter().map(|scene| {
        let (mut first, mut inner) = (None, String::new());
        let (mut original, mut port) = (Outcome::default(), Outcome::default());
        let doubt = scene.starts().find_map(|(id, frame)| {
            let file = db.file(db.file_idx_by_id(id).unwrap()).unwrap();
            let reach = reaches.entry(id).or_insert_with(|| Reach::of(db, file));
            let doubt = reach.doubt(frame).filter(|_| file.obj_type == 0)?;
            Some((format!("{id}:{frame}"), doubt))
        });
        let mut tick = 0;
        scene.play(db, edition, |state| {
            tick += 1;
            let reference = Tick::read(&mut trace);
            original.see(tick, &reference);
            port.see(tick, &state);
            if first.is_none() {
                match difference(&reference, &state) {
                    Some((kind @ ("wait" | "random"), _)) if inner.is_empty() => {
                        inner = format!("{kind}@{tick}");
                    }
                    Some(("wait" | "random", _)) | None => {}
                    Some((kind, detail)) => first = Some((tick, kind, detail)),
                }
            }
        });
        Row {
            scene: scene.name,
            first,
            inner,
            original,
            port,
            doubt,
        }
    });
    let rows = rows.collect();
    let rest = trace.fill_buf().unwrap();
    assert!(
        rest.is_empty(),
        "{name}.trace does not belong to {name}.scenes"
    );
    rows
}

/// Writes `<edition>.tsv`, a line per scene, and returns a one-line summary.
pub fn write(dir: &Path, name: &str, rows: &[Row]) -> String {
    let mut table = String::from(
        "scene\ttick\tkind\tdetail\tinner\thit_o\thit_p\thp_o\thp_p\tidle_o\tidle_p\tx_o\tx_p\tborn_o\tborn_p\tmost_o\tmost_p\tstart\n",
    );
    for Row {
        scene,
        first,
        inner,
        original: o,
        port: p,
        doubt,
    } in rows
    {
        let same = (0, "same", String::new());
        let (tick, kind, detail) = first.as_ref().unwrap_or(&same);
        write!(table, "{scene}\t{tick}\t{kind}\t{detail}\t{inner}").unwrap();
        write!(table, "\t{}\t{}", o.first_hit, p.first_hit).unwrap();
        write!(table, "\t{}\t{}", o.opponent_hp, p.opponent_hp).unwrap();
        write!(table, "\t{}\t{}", o.idle, p.idle).unwrap();
        write!(table, "\t{}\t{}", o.attacker_x, p.attacker_x).unwrap();
        write!(table, "\t{}\t{}", o.births, p.births).unwrap();
        write!(table, "\t{}\t{}", o.most_objects, p.most_objects).unwrap();
        writeln!(table, "\t{}", doubt.as_ref().map_or("", |d| d.1)).unwrap();
    }
    fs::write(dir.join(format!("{name}.tsv")), table).unwrap();
    let same = rows.iter().filter(|row| row.first.is_none()).count();
    let mut summary = format!("{same} of {} scenes identical", rows.len());
    for why in ["never reached", "only by next"] {
        let posed = rows.iter().filter_map(|r| r.doubt.as_ref());
        let posed: Vec<&str> = posed.filter(|d| d.1 == why).map(|d| d.0.as_str()).collect();
        if !posed.is_empty() {
            let frames: BTreeSet<&str> = posed.iter().copied().collect();
            let scenes = posed.len();
            write!(
                summary,
                "\n  {scenes} do not start as in play, {why}: {frames:?}"
            )
            .unwrap();
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(objects: &[(u16, i32, f64)]) -> Tick {
        let entry = |&(slot, frame, x): &(u16, i32, f64)| Entry {
            slot,
            id: 1,
            frame,
            motion: [x, 0.0, 0.0, 0.0, 0.0, 0.0],
            numbers: [500; 11],
        };
        Tick {
            draws: 0,
            objects: objects.iter().map(entry).collect(),
        }
    }

    #[test]
    fn the_most_telling_difference_is_reported() {
        let original = tick(&[(0, 5, 10.0), (1, 7, 20.0)]);
        let kind = |port: &Tick| difference(&original, port).map(|(kind, _)| kind);
        assert_eq!(kind(&original), None);
        assert_eq!(kind(&tick(&[(0, 5, 10.0 + 1e-12), (1, 7, 20.0)])), None);
        assert_eq!(kind(&tick(&[(0, 5, 10.5), (1, 7, 20.0)])), Some("position"));
        assert_eq!(kind(&tick(&[(0, 5, 10.5), (1, 8, 20.0)])), Some("frame"));
        assert_eq!(kind(&tick(&[(0, 5, 10.0)])), Some("missing"));
        let more = tick(&[(0, 6, 10.0), (1, 7, 20.0), (50, 0, 0.0)]);
        assert_eq!(kind(&more), Some("extra"));
        let mut hurt = original.clone();
        hurt.objects[1].numbers[0] = 460;
        assert_eq!(
            difference(&original, &hurt),
            Some(("hp", "1#1 f7 500 vs 460".to_owned()))
        );
    }
}
