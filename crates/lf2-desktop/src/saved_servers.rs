//! Keeps the addresses that the player connected to between two runs: one text file for all
//! editions, next to the control settings. The engine reads and writes its lines.

use std::io;
use std::path::{Path, PathBuf};

use crate::saved_controls::{read_text, write_text};

pub fn file(dir: &Path) -> PathBuf {
    dir.join("servers.txt")
}

/// `None` if nothing was saved yet.
pub fn read(dir: &Path) -> io::Result<Option<String>> {
    read_text(&file(dir))
}

pub fn write(dir: &Path, text: &str) -> io::Result<()> {
    write_text(&file(dir), text)
}
