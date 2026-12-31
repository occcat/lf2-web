//! Names an object across editions: `ntsd:38` is the object that NTSD's `data.txt` calls 38.

use crate::Edition;
use std::fmt;
use std::str::FromStr;

/// The edition an object comes from and the id it has there.
///
/// This is what to show, save and send. The ids and [`crate::FileIdx`] inside the engine depend on
/// which editions are loaded together.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ObjectKey {
    pub edition: Edition,
    pub id: u32,
}

impl fmt::Display for ObjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.edition.as_str(), self.id)
    }
}

/// The text is not `<edition>:<id>` the way [`ObjectKey`] writes it.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ObjectKeyError;

impl fmt::Display for ObjectKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not an object key like ntsd:38")
    }
}

impl std::error::Error for ObjectKeyError {}

impl FromStr for ObjectKey {
    type Err = ObjectKeyError;

    fn from_str(text: &str) -> Result<Self, ObjectKeyError> {
        let (edition, id) = text.split_once(':').ok_or(ObjectKeyError)?;
        let key = Self {
            edition: Edition::from_key(edition).ok_or(ObjectKeyError)?,
            id: id.parse().map_err(|_| ObjectKeyError)?,
        };
        // One object has one key: no `ntsd:+38` and no `ntsd:038`.
        if key.to_string() == text {
            Ok(key)
        } else {
            Err(ObjectKeyError)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_reads_back_as_written() {
        for edition in Edition::ALL {
            for id in [0, 38, 999, u32::MAX] {
                let key = ObjectKey { edition, id };
                assert_eq!(key.to_string().parse(), Ok(key));
            }
        }
        let naruto = ObjectKey {
            edition: Edition::Ntsd,
            id: 38,
        };
        assert_eq!(naruto.to_string(), "ntsd:38");
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "38",
            "ntsd",
            "ntsd:",
            ":38",
            "NTSD:38",
            "naruto:38",
            "ntsd:-1",
            "ntsd:+38",
            "ntsd:038",
            "ntsd: 38",
            "ntsd:38 ",
            "ntsd:38:1",
            "ntsd:4294967296",
        ] {
            assert_eq!(text.parse::<ObjectKey>(), Err(ObjectKeyError), "{text:?}");
        }
    }
}
