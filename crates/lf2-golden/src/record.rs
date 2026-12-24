//! The text format of the golden files, and the comparison against them.

use std::collections::BTreeMap;
use std::fmt;

/// One line of a golden file: `vanilla/duel 60 trace=0123456789abcdef ...`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub scene: String,
    pub frame: u32,
    pub values: Vec<(&'static str, u64)>,
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.scene, self.frame)?;
        for (name, value) in &self.values {
            write!(f, " {name}={value:016x}")?;
        }
        Ok(())
    }
}

/// Renders records as the body of a golden file.
pub fn to_text(records: &[Record]) -> String {
    records.iter().map(|record| format!("{record}\n")).collect()
}

type Checkpoints<'a> = Vec<(&'a str, &'a str)>;

/// Groups the lines by scene, as `(frame, values)` in file order. Skips `#` comments.
fn parse(text: &str) -> BTreeMap<&str, Checkpoints<'_>> {
    let mut scenes: BTreeMap<&str, Checkpoints<'_>> = BTreeMap::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let mut parts = line.splitn(3, ' ');
        if let (Some(scene), Some(frame), Some(values)) = (parts.next(), parts.next(), parts.next())
        {
            scenes.entry(scene).or_default().push((frame, values));
        }
    }
    scenes
}

/// Compares two golden texts and describes the first mismatch of every scene that has one.
pub fn compare(expected: &str, actual: &str) -> Result<(), String> {
    let (expected, actual) = (parse(expected), parse(actual));
    let mut problems = Vec::new();
    for (scene, want) in &expected {
        let Some(got) = actual.get(scene) else {
            problems.push(format!("{scene}: recorded, but no longer produced"));
            continue;
        };
        let differs = want.iter().zip(got).position(|(want, got)| want != got);
        if let Some(at) = differs {
            problems.push(describe(scene, want, got, at));
        } else if want.len() != got.len() {
            problems.push(format!(
                "{scene}: {} checkpoints recorded, {} produced",
                want.len(),
                got.len()
            ));
        }
    }
    for scene in actual.keys().filter(|scene| !expected.contains_key(*scene)) {
        problems.push(format!("{scene}: produced, but not recorded yet"));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

fn describe(scene: &str, want: &Checkpoints<'_>, got: &Checkpoints<'_>, at: usize) -> String {
    let ((want_frame, want_values), (got_frame, got_values)) = (want[at], got[at]);
    if want_frame != got_frame {
        return format!("{scene}: expected a checkpoint at frame {want_frame}, got {got_frame}");
    }
    let changed: Vec<&str> = want_values
        .split(' ')
        .zip(got_values.split(' '))
        .filter(|(want, got)| want != got)
        .map(|(want, _)| want.split('=').next().unwrap_or(want))
        .collect();
    let since = match at.checked_sub(1) {
        Some(previous) => format!("frame {} still matched", want[previous].0),
        None => "no earlier checkpoint".to_string(),
    };
    format!(
        "{scene}: first mismatch at frame {want_frame} ({since}) in {}\n  expected {want_values}\n  actual   {got_values}",
        changed.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = "# comment\na/one 10 x=1 y=2\na/one 20 x=3 y=4\nb/two 5 x=5\n";

    #[test]
    fn text_round_trips_through_the_comparison() {
        let record = Record {
            scene: "a/one".into(),
            frame: 10,
            values: vec![("x", 0xAB), ("y", 1)],
        };
        let text = to_text(&[record]);
        assert_eq!(text, "a/one 10 x=00000000000000ab y=0000000000000001\n");
        assert_eq!(compare(&text, &text), Ok(()));
        assert_eq!(compare(GOLDEN, GOLDEN.split_once('\n').unwrap().1), Ok(()));
    }

    #[test]
    fn reports_the_first_mismatch_of_each_scene() {
        let report =
            compare(GOLDEN, "a/one 10 x=1 y=2\na/one 20 x=3 y=9\nb/two 5 x=6\n").unwrap_err();
        assert!(
            report.contains("a/one: first mismatch at frame 20 (frame 10 still matched) in y\n"),
            "{report}"
        );
        assert!(
            report.contains("b/two: first mismatch at frame 5 (no earlier checkpoint) in x\n"),
            "{report}"
        );
    }

    #[test]
    fn reports_scenes_and_checkpoints_that_come_and_go() {
        let report = compare(GOLDEN, "a/one 10 x=1 y=2\nc/new 1 x=1\n").unwrap_err();
        assert_eq!(
            report,
            "a/one: 2 checkpoints recorded, 1 produced\n\
             b/two: recorded, but no longer produced\n\
             c/new: produced, but not recorded yet"
        );
    }
}
