//! Where the program keeps files of its own on this computer. Those of the game are somewhere else,
//! see [`crate::library`].

use std::ffi::OsString;
use std::path::PathBuf;

const DIR_NAME: &str = "lf2-desktop";

/// A place that the system does not name for this user is missing. Nothing is kept there then.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Places {
    /// What the player chose: the controls, the addresses, what is turned on.
    pub settings: Option<PathBuf>,
    /// The files that other players gave.
    pub borrowed: Option<PathBuf>,
    /// What can be fetched again. The system may clean up here.
    pub cache: PathBuf,
}

impl Places {
    /// Those of this user on a computer that many programs share.
    pub fn of_system() -> Self {
        let os = std::env::consts::OS;
        let cache = std::env::temp_dir();
        Self::of(os, |name| std::env::var_os(name), cache)
    }

    fn of(os: &str, var: impl Fn(&str) -> Option<OsString>, cache: PathBuf) -> Self {
        // A relative path would depend on where the game was started.
        let dir = |name| var(name).map(PathBuf::from).filter(|dir| dir.is_absolute());
        let in_home = |below| dir("HOME").map(|home| home.join(below));
        let (settings, borrowed) = match os {
            // What others gave is not for the folder that follows the user to other computers: it can
            // be 100 MB.
            "windows" => (dir("APPDATA"), dir("LOCALAPPDATA")),
            "macos" => {
                let both = in_home("Library/Application Support");
                (both.clone(), both)
            }
            _ => (
                dir("XDG_CONFIG_HOME").or_else(|| in_home(".config")),
                dir("XDG_DATA_HOME").or_else(|| in_home(".local/share")),
            ),
        };
        Self {
            settings: settings.map(|base| base.join(DIR_NAME)),
            borrowed: borrowed.map(|base| base.join(DIR_NAME).join("borrowed")),
            cache,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_system_has_its_own_places() {
        let root = std::env::temp_dir();
        let support = "HOME/Library/Application Support";
        let all = &[
            "HOME",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
        ][..];
        for (os, names, settings, borrowed) in [
            ("windows", all, Some("APPDATA"), Some("LOCALAPPDATA")),
            ("windows", &["APPDATA"], Some("APPDATA"), None),
            ("windows", &["HOME"], None, None),
            ("macos", all, Some(support), Some(support)),
            ("linux", all, Some("XDG_CONFIG_HOME"), Some("XDG_DATA_HOME")),
            (
                "linux",
                &["HOME"],
                Some("HOME/.config"),
                Some("HOME/.local/share"),
            ),
            ("linux", &[], None, None),
        ] {
            let var = |name: &str| names.contains(&name).then(|| root.join(name).into());
            let expected = Places {
                settings: settings.map(|dir| root.join(dir).join("lf2-desktop")),
                borrowed: borrowed.map(|dir| root.join(dir).join("lf2-desktop").join("borrowed")),
                cache: root.clone(),
            };
            let found = Places::of(os, var, root.clone());
            assert_eq!(found, expected, "{os} {names:?}");
        }
        let nowhere = Places::of("macos", |_| Some("relative".into()), root);
        assert_eq!((nowhere.settings, nowhere.borrowed), (None, None));
    }
}
