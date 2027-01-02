//! Keeps between two runs what the player turned on or off in the menu: one word in a text file for
//! all editions, next to the control settings.

use std::io;
use std::path::{Path, PathBuf};

use crate::saved_controls::{read_text, write_text};

/// What there is to choose, by the file with the choice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    /// Direct ways to the others in a room.
    Direct,
    /// Movement between the ticks.
    Interpolation,
}

impl Choice {
    pub fn file(self, dir: &Path) -> PathBuf {
        dir.join(match self {
            Self::Direct => "direct.txt",
            Self::Interpolation => "interpolation.txt",
        })
    }

    /// Nobody has said no if nothing was saved yet. A file with anything else in it than the word
    /// for yes may have been meant to.
    pub fn read(self, dir: &Path) -> io::Result<bool> {
        let text = read_text(&self.file(dir))?;
        Ok(text.is_none_or(|text| text.trim() == "on"))
    }

    pub fn write(self, dir: &Path, on: bool) -> io::Result<()> {
        write_text(&self.file(dir), if on { "on\n" } else { "off\n" })
    }
}
