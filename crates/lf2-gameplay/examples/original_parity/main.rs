//! Compares the port with the original battle loop, tick by tick. See `docs/original-parity.md`.
//!
//! ```text
//! cargo run --release -p lf2-gameplay --example original_parity -- export  <dir> <edition>...
//! cargo run --release -p lf2-gameplay --example original_parity -- compare <dir> <edition>...
//! cargo run --release -p lf2-gameplay --example original_parity -- show    <dir> <edition> <scene>...
//! ```

mod image;
mod report;
mod scene;

use lf2_core::Edition;
use lf2_testkit::dist::DistDir;
use std::{fs, path::Path};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, dir, editions @ ..] = args.as_slice() else {
        panic!("usage: original_parity export|compare <dir> <edition>...");
    };
    let (dir, dist) = (Path::new(dir), DistDir::locate());
    let find = |name: &String| {
        *Edition::ALL
            .iter()
            .find(|e| e.as_str() == name)
            .expect("unknown edition")
    };
    if command == "show" {
        let edition = find(&editions[0]);
        report::show(
            dir,
            &editions[0],
            edition,
            &dist.load_edition_db(edition),
            &editions[1..],
        );
        return;
    }
    std::thread::scope(|scope| {
        for name in editions {
            let edition = find(name);
            let dist = &dist;
            scope.spawn(move || {
                let db = dist.load_edition_db(edition);
                match command.as_str() {
                    "export" => fs::write(
                        dir.join(format!("{name}.image")),
                        image::write(&db, scene::ARENA),
                    )
                    .unwrap(),
                    "compare" => {
                        let rows = report::compare(dir, name, edition, &db);
                        println!("{name}: {}", report::write(dir, name, &rows));
                    }
                    _ => panic!("unknown command {command}"),
                }
            });
        }
    });
}
