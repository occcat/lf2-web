//! Keeps between two runs how the keys of the touch screen look: a text file for all editions, next
//! to the control settings, with a name and a value in each line.

use std::io;
use std::path::{Path, PathBuf};

use lf2_app::TouchSettings;

use crate::saved_controls::{read_text, write_text};

pub fn file(dir: &Path) -> PathBuf {
    dir.join("touch.txt")
}

/// The usual settings if nothing was saved yet, and for every line that makes no sense. Values that
/// nobody can play with are for the engine to correct.
pub fn read(dir: &Path) -> io::Result<TouchSettings> {
    Ok(parse(&read_text(&file(dir))?.unwrap_or_default()))
}

pub fn write(dir: &Path, settings: TouchSettings) -> io::Result<()> {
    write_text(&file(dir), &to_text(settings))
}

fn to_text(settings: TouchSettings) -> String {
    format!(
        "size {}\nopacity {}\nswapped {}\n",
        settings.size_percent,
        settings.opacity_percent,
        if settings.is_swapped { "on" } else { "off" }
    )
}

fn parse(text: &str) -> TouchSettings {
    let mut settings = TouchSettings::default();
    for line in text.lines() {
        let Some((name, value)) = line.trim().split_once(' ') else {
            continue;
        };
        let (value, number) = (value.trim(), value.trim().parse());
        match (name, number) {
            ("size", Ok(percent)) => settings.size_percent = percent,
            ("opacity", Ok(percent)) => settings.opacity_percent = percent,
            ("swapped", _) => settings.is_swapped = value == "on",
            _ => {}
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_as_they_were() {
        let settings = TouchSettings {
            size_percent: 125,
            opacity_percent: 40,
            is_swapped: true,
        };
        assert_eq!(parse(&to_text(settings)), settings);
        assert_eq!(parse(&to_text(Default::default())), Default::default());
    }

    #[test]
    fn what_makes_no_sense_is_left_out() {
        let usual = TouchSettings::default();
        assert_eq!(parse(""), usual);
        assert_eq!(
            parse("size big\n\u{0}\nopacity\nswapped maybe\nsize"),
            usual
        );
        let text = "  size 80 \nopacity 9999999999999\nshape round\n";
        let size_percent = 80;
        assert_eq!(
            parse(text),
            TouchSettings {
                size_percent,
                ..usual
            }
        );
    }
}
