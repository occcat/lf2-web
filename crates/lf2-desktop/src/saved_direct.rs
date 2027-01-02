//! Keeps between two runs whether the player wants direct ways to the others in a room: one word in
//! a text file for all editions, next to the control settings.

use std::io;
use std::path::{Path, PathBuf};

use crate::saved_controls::{read_text, write_text};

pub fn file(dir: &Path) -> PathBuf {
    dir.join("direct.txt")
}

/// Nobody has said no if nothing was saved yet. A file with anything else in it than the word for
/// yes may have been meant to.
pub fn read(dir: &Path) -> io::Result<bool> {
    let text = read_text(&file(dir))?;
    Ok(text.is_none_or(|text| text.trim() == "on"))
}

pub fn write(dir: &Path, direct: bool) -> io::Result<()> {
    write_text(&file(dir), if direct { "on\n" } else { "off\n" })
}
