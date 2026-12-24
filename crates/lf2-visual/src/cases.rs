//! Writes pictures of battles down for `tools/original_parity/draw.cjs`, which has the original
//! code draw the same objects.
//!
//! One line each, fields separated by tabs. `F`: an object file with its sheets. `f`: a frame of
//! the file above. `C`: a battle, with what the original reads of each object, followed by what
//! this engine recorded for them.

use crate::expect::{recorded, Common, Expected};
use lf2_core::{to_lower_posix_path, MAX_FRAMES};
use lf2_data::AssetDb;
use lf2_gameplay::{Object, WorldState};
use lf2_render::{Lf2Renderer, RenderCommand, TextureId};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Result, Write as _};
use std::path::Path;
use std::sync::Mutex;

/// What makes the original take another path or read other values.
type Key = (u32, u32, u8, i32, i32, bool, i32);

pub struct Cases {
    known: Mutex<HashSet<Key>>,
    out: Mutex<BufWriter<File>>,
}

fn definitions(db: &AssetDb) -> String {
    let mut text = String::new();
    for (index, file) in db.files.iter().enumerate() {
        let _ = write!(text, "F\t{index}\t{}\t{}", file.id, file.obj_type);
        for sheet in &file.sheets {
            let path = to_lower_posix_path(&sheet.path);
            let (row, col, w, h) = (sheet.row, sheet.col, sheet.w, sheet.h);
            let _ = write!(text, "\t{row},{col},{w},{h},{path}");
        }
        text.push('\n');
        for id in 0..MAX_FRAMES {
            let Some(frame) = file.frames.get(id) else {
                continue;
            };
            let _ = writeln!(
                text,
                "f\t{id}\t{}\t{}\t{}\t{}\t{}\t{}",
                frame.pic as i32,
                frame.state,
                frame.centerx,
                frame.centery,
                frame.bpoint.x,
                frame.bpoint.y
            );
        }
    }
    text
}

fn object(slot: usize, object: &Object) -> String {
    let mut text = [
        slot as i32,
        i32::from(object.file_idx.0),
        object.x,
        object.y,
        object.z,
        object.blink_time,
        object.weapon_type,
        object.frame_id1 as i32,
        i32::from(object.facing),
        object.shaking,
        object.pic_no_gain,
        object.hp,
        object.max_hp,
        object.spark_count as i32,
    ]
    .map(|number| number.to_string())
    .join(",");
    for spark in object.sparks.iter().take(object.spark_count) {
        let _ = write!(text, ",{},{},{}", spark.kind, spark.x, spark.y);
    }
    text
}

impl Cases {
    pub fn create(path: &Path, db: &AssetDb) -> Result<Self> {
        let mut out = BufWriter::new(File::create(path)?);
        out.write_all(definitions(db).as_bytes())?;
        Ok(Self {
            known: Mutex::default(),
            out: Mutex::new(out),
        })
    }

    pub fn finish(self) -> Result<usize> {
        self.out.into_inner().unwrap().flush()?;
        Ok(self.known.into_inner().unwrap().len())
    }

    /// Adds the picture if it shows an object in a way that no earlier one did.
    pub fn add(
        &self,
        world: &WorldState,
        db: &AssetDb,
        renderer: &Lf2Renderer,
        common: &Common,
        expected: &Expected,
        is_sheet: impl Fn(TextureId) -> bool,
    ) -> Result<()> {
        let slots = || expected.bodies.iter().map(|(slot, _)| *slot);
        let keys = slots().map(|slot| {
            let object = &world.pool.slots[slot];
            let shake = if object.shaking < 0 { world.shake } else { -1 };
            (
                db.file(object.file_idx).map_or(0, |file| file.id),
                object.frame_id1,
                object.facing,
                object.pic_no_gain,
                shake,
                object.hp < object.max_hp / 3,
                object.blink_time.clamp(-70, 4),
            )
        });
        let fresh = {
            let mut known = self.known.lock().unwrap();
            keys.filter(|key| known.insert(*key)).count() > 0
        };
        if !fresh {
            return Ok(());
        }
        let mut objects: Vec<usize> = slots().collect();
        objects.sort_unstable();
        let objects: Vec<_> = objects
            .into_iter()
            .map(|slot| object(slot, &world.pool.slots[slot]))
            .collect();
        let departures: Vec<_> = expected
            .departures
            .iter()
            .map(|(slot, departure)| format!("{slot}:{departure:?}"))
            .collect();
        let mut draws = Vec::new();
        let commands: Vec<_> = recorded(renderer.commands(), common, is_sheet).collect();
        // Which object a command belongs to is only known where the two lists agree.
        let agree = commands.len() == expected.draws.len();
        for (i, command) in commands.into_iter().enumerate() {
            let slot = if agree {
                expected.draws[i].slot as i32
            } else {
                -1
            };
            let RenderCommand::BlitSprite {
                texture,
                src,
                dst_x,
                dst_y,
                flip_x,
                ..
            } = command
            else {
                continue;
            };
            let path = renderer
                .cache
                .get(*texture)
                .map_or("?", |entry| &entry.path);
            let part = match Some(*texture) {
                id if id == common.shadow => "shadow",
                id if id == common.spark => "spark",
                id if id == common.bars => "blood",
                _ => path,
            };
            let cell = src.map_or(String::new(), |r| {
                format!("{},{},{},{}", r.x, r.y, r.w, r.h)
            });
            draws.push(format!(
                "{slot},{part},{dst_x},{dst_y},{},{cell}",
                u8::from(*flip_x)
            ));
        }
        let (w, h) = common.shadow_size;
        let line = format!(
            "C\t{}\t{}\t{w}\t{h}\t{}\t{}\t{}\n",
            world.shake,
            expected.view_x,
            objects.join(";"),
            departures.join(";"),
            draws.join(";")
        );
        self.out.lock().unwrap().write_all(line.as_bytes())
    }
}
