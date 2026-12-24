//! On-disk format shared by the native runner and `tools/stress_wasm.cjs`.
//!
//! A run directory holds one `run.json`, and for every worker a `<worker>.f32` file of
//! little-endian `f32` rows plus a `<worker>.jsonl` file with one line per case pointing at its
//! rows. All durations are microseconds. `NaN` marks a column the runner could not measure.

use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::Path;

/// Column names in row order. `tools/stress_wasm.cjs` writes the same order.
pub const COLUMNS: [&str; 14] = [
    "step",
    "render_first",
    "render_again",
    "mix",
    "json",
    "copy",
    "raster_background",
    "raster_sprites",
    "raster_overlay",
    "sound_decode",
    "new_textures",
    "new_sounds",
    "objects",
    "stuck_objects",
];

/// The Wasm build does not say when it decodes a texture. Two renders of the same tick have to
/// differ by more than timer and scheduler noise before the difference counts as one.
const UNCOUNTED_DECODE_US: f32 = 300.0;

const ROW_BYTES: usize = COLUMNS.len() * 4;

/// Measurements of one simulation tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Simulation tick, including the decoding of sounds that play for the first time.
    pub step: f32,
    /// First render after the tick, including the decoding of textures seen for the first time.
    pub render_first: f32,
    /// Second render of the same tick with every texture cached.
    pub render_again: f32,
    /// One tick's worth of audio (1,470 stereo frames).
    pub mix: f32,
    pub json: f32,
    /// Copying the finished framebuffer out of the engine.
    pub copy: f32,
    pub raster_background: f32,
    pub raster_sprites: f32,
    pub raster_overlay: f32,
    /// Part of `step` spent decoding new sounds, measured by decoding them again.
    pub sound_decode: f32,
    pub new_textures: f32,
    pub new_sounds: f32,
    pub objects: f32,
    /// Objects standing in a frame their data file does not define.
    pub stuck_objects: f32,
}

impl Frame {
    pub fn to_row(self) -> [f32; COLUMNS.len()] {
        [
            self.step,
            self.render_first,
            self.render_again,
            self.mix,
            self.json,
            self.copy,
            self.raster_background,
            self.raster_sprites,
            self.raster_overlay,
            self.sound_decode,
            self.new_textures,
            self.new_sounds,
            self.objects,
            self.stuck_objects,
        ]
    }

    pub fn from_row(row: [f32; COLUMNS.len()]) -> Self {
        let [step, render_first, render_again, mix, json, copy, raster_background, raster_sprites, raster_overlay, sound_decode, new_textures, new_sounds, objects, stuck_objects] =
            row;
        Self {
            step,
            render_first,
            render_again,
            mix,
            json,
            copy,
            raster_background,
            raster_sprites,
            raster_overlay,
            sound_decode,
            new_textures,
            new_sounds,
            objects,
            stuck_objects,
        }
    }

    /// Time spent decoding textures. The second render shows what the first would have cost
    /// without them.
    pub fn texture_decode(&self) -> f32 {
        let extra = self.render_first - self.render_again;
        let loaded = if self.new_textures.is_nan() {
            extra > UNCOUNTED_DECODE_US
        } else {
            self.new_textures > 0.0
        };
        if loaded && extra > 0.0 {
            extra
        } else {
            0.0
        }
    }

    /// The most expensive display frame of this tick: the one that also advances the simulation.
    /// Half the audio is charged to it because a tick spans at least two frames at 60 Hz.
    pub fn heaviest_display_frame(&self) -> f32 {
        self.step + self.render_first + self.mix / 2.0 + self.copy
    }

    /// CPU time per tick when the display refreshes `hz` times a second.
    pub fn cpu_per_tick(&self, hz: f32) -> f32 {
        let redraws = (hz / 30.0).max(1.0);
        self.step + self.mix + self.render_again * redraws + self.copy * redraws
    }
}

/// What happened in one case, next to its rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaseLog {
    pub case: usize,
    pub status: String,
    /// Setting the match up, before its first tick.
    pub enter_us: f64,
    pub rows: usize,
    /// Textures and sounds decoded after the first frame, as `(tick, path)`.
    pub decoded: Vec<(usize, String)>,
}

impl CaseLog {
    fn to_json(&self) -> Value {
        json!({
            "case": self.case,
            "status": self.status,
            "enter_us": self.enter_us,
            "rows": self.rows,
            "decoded": self.decoded.iter().map(|(tick, path)| json!([tick, path])).collect::<Vec<_>>(),
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        let decoded = value["decoded"].as_array().map_or(&[][..], Vec::as_slice);
        Some(Self {
            case: value["case"].as_u64()? as usize,
            status: value["status"].as_str()?.to_string(),
            enter_us: value["enter_us"].as_f64()?,
            rows: value["rows"].as_u64()? as usize,
            decoded: decoded
                .iter()
                .filter_map(|d| Some((d[0].as_u64()? as usize, d[1].as_str()?.to_string())))
                .collect(),
        })
    }
}

/// Appends the cases one worker ran.
pub struct RunWriter {
    rows: BufWriter<fs::File>,
    logs: BufWriter<fs::File>,
}

impl RunWriter {
    pub fn create(dir: &Path, worker: usize) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let create = |ext: &str| fs::File::create_new(dir.join(format!("{worker}.{ext}")));
        Ok(Self {
            rows: BufWriter::new(create("f32")?),
            logs: BufWriter::new(create("jsonl")?),
        })
    }

    pub fn write(&mut self, log: &CaseLog, frames: &[Frame]) -> io::Result<()> {
        debug_assert_eq!(log.rows, frames.len());
        for frame in frames {
            for value in frame.to_row() {
                self.rows.write_all(&value.to_le_bytes())?;
            }
        }
        writeln!(self.logs, "{}", log.to_json())
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.rows.flush()?;
        self.logs.flush()
    }
}

/// A finished run loaded back into memory.
pub struct Run {
    pub meta: Value,
    pub cases: Vec<(CaseLog, Vec<Frame>)>,
}

impl Run {
    pub fn load(dir: &Path) -> io::Result<Self> {
        let invalid = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
        let meta: Value = serde_json::from_str(&fs::read_to_string(dir.join("run.json"))?)?;
        if meta["columns"] != json!(COLUMNS) {
            return Err(invalid(format!("{}: columns do not match", dir.display())));
        }
        let mut cases = Vec::new();
        for worker in 0.. {
            let log_path = dir.join(format!("{worker}.jsonl"));
            if !log_path.is_file() {
                break;
            }
            let bytes = fs::read(dir.join(format!("{worker}.f32")))?;
            let mut rows = bytes.chunks_exact(ROW_BYTES).map(decode_row);
            for line in fs::read_to_string(&log_path)?.lines() {
                let log = CaseLog::from_json(&serde_json::from_str(line)?)
                    .ok_or_else(|| invalid(format!("{}: malformed line", log_path.display())))?;
                let frames: Vec<Frame> = rows.by_ref().take(log.rows).collect();
                if frames.len() != log.rows {
                    return Err(invalid(format!("{}: missing rows", log_path.display())));
                }
                cases.push((log, frames));
            }
        }
        cases.sort_by_key(|(log, _)| log.case);
        Ok(Self { meta, cases })
    }

    pub fn label(&self) -> &str {
        self.meta["label"].as_str().unwrap_or("unnamed")
    }
}

fn decode_row(bytes: &[u8]) -> Frame {
    let mut row = [0.0; COLUMNS.len()];
    for (value, raw) in row.iter_mut().zip(bytes.chunks_exact(4)) {
        *value = f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    }
    Frame::from_row(row)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A plain tick: 100 µs simulation, 1 ms render, nothing decoded.
    pub(crate) fn plain_frame() -> Frame {
        Frame {
            step: 100.0,
            render_first: 1000.0,
            render_again: 1000.0,
            mix: 20.0,
            json: 5.0,
            copy: 50.0,
            raster_background: 600.0,
            raster_sprites: 200.0,
            raster_overlay: 100.0,
            sound_decode: 0.0,
            new_textures: 0.0,
            new_sounds: 0.0,
            objects: 2.0,
            stuck_objects: 0.0,
        }
    }

    #[test]
    fn rows_keep_the_column_order() {
        let row: [f32; COLUMNS.len()] = std::array::from_fn(|i| i as f32);
        assert_eq!(Frame::from_row(row).to_row(), row);
        assert_eq!(Frame::from_row(row).step, 0.0);
        assert_eq!(Frame::from_row(row).stuck_objects, 13.0);
    }

    #[test]
    fn texture_decode_needs_a_loaded_texture() {
        let mut frame = plain_frame();
        frame.render_first = 5000.0;
        assert_eq!(frame.texture_decode(), 0.0);
        frame.new_textures = 1.0;
        assert_eq!(frame.texture_decode(), 4000.0);
        frame.new_textures = f32::NAN;
        assert_eq!(frame.texture_decode(), 4000.0);
        frame.render_first = frame.render_again + UNCOUNTED_DECODE_US;
        assert_eq!(frame.texture_decode(), 0.0, "noise is not a decode");
        frame.new_textures = 1.0;
        frame.render_first = 900.0;
        assert_eq!(frame.texture_decode(), 0.0);
    }

    #[test]
    fn display_rate_only_multiplies_presentation_cost() {
        let frame = plain_frame();
        assert_eq!(frame.heaviest_display_frame(), 100.0 + 1000.0 + 10.0 + 50.0);
        assert_eq!(frame.cpu_per_tick(30.0), 120.0 + 1050.0);
        assert_eq!(frame.cpu_per_tick(60.0), 120.0 + 2.0 * 1050.0);
    }

    #[test]
    fn a_run_survives_a_round_trip() {
        let dir = std::env::temp_dir().join(format!("lf2_stress_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (worker, case) in [(0, 7), (1, 3)] {
            let mut writer = RunWriter::create(&dir, worker).unwrap();
            let log = CaseLog {
                case,
                status: "done".into(),
                enter_us: 12.5,
                rows: 2,
                decoded: vec![(1, "sprite/a.bmp".into())],
            };
            writer.write(&log, &[plain_frame(); 2]).unwrap();
            writer.finish().unwrap();
        }
        let meta = json!({"label": "test", "columns": COLUMNS});
        fs::write(dir.join("run.json"), meta.to_string()).unwrap();

        let run = Run::load(&dir).unwrap();
        assert_eq!(run.label(), "test");
        assert_eq!(run.cases.len(), 2);
        assert_eq!(run.cases[0].0.case, 3);
        assert_eq!(run.cases[1].0.decoded, [(1, "sprite/a.bmp".to_string())]);
        assert_eq!(run.cases[1].1, [plain_frame(); 2]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
