//! Keeps the control settings of the player between two runs: one text file for each edition, in the
//! same format as the game's `data/control.txt`, in the user's own configuration directory.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fs, io};

use lf2_core::Edition;

const DIR_NAME: &str = "lf2-desktop";

/// The directory for this user, unless the system does not name one.
pub fn default_dir() -> Option<PathBuf> {
    dir_for(std::env::consts::OS, |name| std::env::var_os(name))
}

fn dir_for(os: &str, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    // A relative path would depend on where the game was started.
    let dir = |name| var(name).map(PathBuf::from).filter(|dir| dir.is_absolute());
    let base = match os {
        "windows" => dir("APPDATA"),
        "macos" => dir("HOME").map(|home| home.join("Library/Application Support")),
        _ => dir("XDG_CONFIG_HOME").or_else(|| dir("HOME").map(|home| home.join(".config"))),
    };
    base.map(|base| base.join(DIR_NAME))
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_system_has_its_own_place() {
        let root = std::env::temp_dir();
        let set = |names: &'static [&'static str]| {
            let root = root.clone();
            move |name: &str| {
                let found = names.contains(&name);
                found.then(|| root.join(name).into_os_string())
            }
        };
        let home = root.join("HOME");
        for (os, names, expected) in [
            (
                "windows",
                &["APPDATA", "HOME"][..],
                Some(root.join("APPDATA")),
            ),
            ("windows", &["HOME"], None),
            (
                "macos",
                &["HOME"],
                Some(home.join("Library/Application Support")),
            ),
            (
                "linux",
                &["XDG_CONFIG_HOME", "HOME"],
                Some(root.join("XDG_CONFIG_HOME")),
            ),
            ("linux", &["HOME"], Some(home.join(".config"))),
            ("linux", &[], None),
        ] {
            let expected = expected.map(|base| base.join("lf2-desktop"));
            assert_eq!(dir_for(os, set(names)), expected, "{os} {names:?}");
        }
        assert_eq!(dir_for("macos", |_| Some("relative".into())), None);
    }
}
