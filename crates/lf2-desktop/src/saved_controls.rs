//! Keeps the control settings of the player between two runs: one text file for each edition, in the
//! same format as the game's `data/control.txt`, in the user's own configuration directory.

use std::path::{Path, PathBuf};
use std::{fs, io};

use lf2_core::Edition;

pub fn file(dir: &Path, edition: Edition) -> PathBuf {
    dir.join(format!("controls-{}.txt", edition.as_str()))
}

/// `None` if nothing was saved yet. Damaged text is for the engine to recognize.
pub fn read(dir: &Path, edition: Edition) -> io::Result<Option<String>> {
    read_text(&file(dir, edition))
}

/// The new file takes the place of the old one when it is complete.
pub fn write(dir: &Path, edition: Edition, text: &str) -> io::Result<()> {
    write_text(&file(dir, edition), text)
}

/// The text of `file`, or `None` if there is no such file.
pub(crate) fn read_text(file: &Path) -> io::Result<Option<String>> {
    match fs::read(file) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Makes the directory of `file` if needed. The new file takes the place of the old one when it
/// is complete.
pub(crate) fn write_text(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let new = file.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(&new, file)
}
