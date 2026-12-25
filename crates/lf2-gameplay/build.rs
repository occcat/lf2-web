//! Works out `ENGINE_FINGERPRINT`, see there for what it is good for.

use std::path::Path;
use std::{env, fs, io};

#[allow(dead_code)]
#[path = "../lf2-core/src/hash.rs"]
mod hash;

/// The crates that decide how a match goes. They lie next to each other.
///
/// `lf2-app` sets a match up, but does not run it: players whose matches begin differently find out
/// with the first tick. `lf2-net` has a version of its own, `InputDatagram::MAGIC_VER`.
const CRATES: [&str; 4] = ["lf2-core", "lf2-data", "lf2-gameplay", "lf2-lua"];

fn main() -> io::Result<()> {
    for name in CRATES {
        println!("cargo:rerun-if-changed=../{name}/src");
    }
    println!("cargo:rerun-if-changed=build.rs");
    let own = env::var_os("CARGO_MANIFEST_DIR").ok_or(io::ErrorKind::NotFound)?;
    let sources = sources(&Path::new(&own).join(".."))?;
    let fingerprint = fingerprint(sources);
    println!("cargo:rustc-env=LF2_ENGINE_FINGERPRINT={fingerprint}");
    Ok(())
}

/// Path below `crates` and content of every source file.
pub fn sources(crates: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut found = Vec::new();
    let mut dirs = CRATES.map(|name| format!("{name}/src")).to_vec();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(crates.join(&dir))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{dir}/{name}");
            if entry.file_type()?.is_dir() {
                dirs.push(path);
            } else if name.ends_with(".rs") && !name.starts_with('.') {
                found.push((path, fs::read(entry.path())?));
            }
        }
    }
    Ok(found)
}

/// The same for the same sources, whichever system they are on: neither the order in which it lists
/// the files nor its line endings count.
pub fn fingerprint(mut sources: Vec<(String, Vec<u8>)>) -> u32 {
    sources.sort();
    let mut hash = hash::Fnv1a64::new();
    for (path, mut text) in sources {
        text.retain(|&byte| byte != b'\r');
        for part in [path.as_bytes(), &text] {
            hash.write_u32(part.len() as u32);
            hash.write(part);
        }
    }
    hash.finish32()
}
