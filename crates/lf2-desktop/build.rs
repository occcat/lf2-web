//! Puts the icons of the games into the program for Windows, if `tools/build_icons.py` has made them
//! on this computer. They are files of the games, so that it has to work without them too.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

/// The first one is what Windows shows for the file. Their numbers in the program count from 1, see
/// `src/icon.rs`.
const ICONS: [&str; 2] = ["lf2.ico", "ntsd.ico"];

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LF2_WINDOWS_ICONS");
    let is = |name: &str, value: &str| env::var(name).is_ok_and(|is| is == value);
    // Other linkers want another format.
    if !is("CARGO_CFG_TARGET_OS", "windows") || !is("CARGO_CFG_TARGET_ENV", "msvc") {
        return Ok(());
    }
    let dir = |name: &str| env::var_os(name).map(PathBuf::from);
    let (own, out) = (dir("CARGO_MANIFEST_DIR"), dir("OUT_DIR"));
    let (own, out) = own.zip(out).ok_or(io::ErrorKind::NotFound)?;
    let icons = dir("LF2_WINDOWS_ICONS").unwrap_or_else(|| own.join("../../target/icons/windows"));
    // Cargo builds again and again for something that is not there, and would not notice icons that
    // are made later.
    if fs::create_dir_all(&icons).is_ok() {
        println!("cargo:rerun-if-changed={}", icons.display());
    }

    let mut resources = Resources::new();
    for (number, name) in (1..).zip(ICONS) {
        match read(&icons.join(name)) {
            Ok(icon) => resources.add_icon(number, &icon),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => println!("cargo:warning={name} is left out: {err}"),
        }
    }
    if resources.icons > 0 {
        let file = out.join("icons.res");
        fs::write(&file, resources.file)?;
        println!("cargo:rustc-link-arg-bins={}", file.display());
    }
    Ok(())
}

/// The pictures of an icon: what its file says about each of them, without where it is, and the
/// picture itself.
fn read(path: &Path) -> io::Result<Vec<([u8; 12], Vec<u8>)>> {
    let file = fs::read(path)?;
    let damaged = || io::Error::new(io::ErrorKind::InvalidData, "the file is damaged");
    let [0, 0, 1, 0, count, 0] = *file.get(..6).ok_or_else(damaged)? else {
        return Err(damaged());
    };
    let pictures = (0..usize::from(count)).map(|at| {
        let entry = file.get(6 + 16 * at..)?.first_chunk::<16>()?;
        let (about, place) = entry.split_first_chunk::<12>()?;
        let number = |bytes: &[u8]| Some(u32::from_le_bytes(*bytes.first_chunk()?) as usize);
        let (length, start) = (number(&about[8..])?, number(place)?);
        let picture = file.get(start..start.checked_add(length)?)?;
        Some((*about, picture.to_vec()))
    });
    pictures.collect::<Option<_>>().ok_or_else(damaged)
}

/// A `.res` file, which is what the resource compiler of Windows makes.
struct Resources {
    file: Vec<u8>,
    icons: u16,
}

impl Resources {
    fn new() -> Self {
        let mut new = Self {
            file: Vec::new(),
            icons: 0,
        };
        // Every such file begins with an empty one.
        new.add(0, 0, &[]);
        new
    }

    fn add(&mut self, kind: u16, number: u16, data: &[u8]) {
        let file = &mut self.file;
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(32u32.to_le_bytes());
        for id in [kind, number] {
            file.extend([0xFF, 0xFF]);
            file.extend(id.to_le_bytes());
        }
        // The versions, flags that nothing has used for decades, and no language.
        file.extend([0; 16]);
        file.extend(data);
        file.resize(file.len().next_multiple_of(4), 0);
    }

    fn add_icon(&mut self, number: u16, pictures: &[([u8; 12], Vec<u8>)]) {
        let mut group = vec![0, 0, 1, 0];
        group.extend((pictures.len() as u16).to_le_bytes());
        for (about, picture) in pictures {
            self.icons += 1;
            self.add(RT_ICON, self.icons, picture);
            group.extend(about);
            group.extend(self.icons.to_le_bytes());
        }
        self.add(RT_GROUP_ICON, number, &group);
    }
}
