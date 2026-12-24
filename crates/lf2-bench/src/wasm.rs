//! Exports for `wasm.cjs`, which feeds in the game files and owns the clock.
//!
//! Strings and files travel through one shared buffer: the runner asks for its address, fills it
//! and passes lengths. Nothing here dereferences a pointer.

use lf2_bench::{edition_cases, load_app, synthetic_cases, trace::trace_edition, Case};
use lf2_core::{Edition, MemoryVfs};
use std::cell::RefCell;

#[derive(Default)]
struct Host {
    shared: Vec<u8>,
    vfs: MemoryVfs,
    cases: Vec<Case>,
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::default();
}

fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> R {
    HOST.with_borrow_mut(f)
}

/// Resizes the shared buffer and returns its address.
#[no_mangle]
extern "C" fn bench_buffer(len: usize) -> *mut u8 {
    with_host(|host| {
        host.shared.clear();
        host.shared.resize(len, 0);
        host.shared.as_mut_ptr()
    })
}

#[no_mangle]
extern "C" fn bench_buffer_len() -> usize {
    with_host(|host| host.shared.len())
}

/// Stores a game file. The buffer holds its path followed by its contents.
#[no_mangle]
extern "C" fn bench_add_file(path_len: usize) {
    with_host(|host| {
        let (path, data) = host.shared.split_at(path_len);
        let path = std::str::from_utf8(path).expect("UTF-8 path");
        host.vfs.write_file(path, data.to_vec());
    });
}

/// Builds the synthetic cases (`edition < 0`) or those of an edition, and returns their number.
#[no_mangle]
extern "C" fn bench_load_cases(edition: i32) -> usize {
    with_host(|host| {
        host.cases = if edition < 0 {
            synthetic_cases()
        } else {
            edition_cases(Edition::from_index(edition), std::mem::take(&mut host.vfs))
        };
        host.cases.len()
    })
}

/// Puts the name of a case into the shared buffer and returns its address.
#[no_mangle]
extern "C" fn bench_case_name(index: usize) -> *const u8 {
    with_host(|host| {
        host.shared = host.cases[index].name.clone().into_bytes();
        host.shared.as_ptr()
    })
}

#[no_mangle]
extern "C" fn bench_run(index: usize, runs: u32) {
    with_host(|host| {
        for _ in 0..runs {
            host.cases[index].run();
        }
    });
}

/// Traces an edition into the shared buffer and returns its address.
#[no_mangle]
extern "C" fn bench_trace(edition: i32, versus_backgrounds: usize) -> *const u8 {
    with_host(|host| {
        let vfs = std::mem::take(&mut host.vfs);
        let mut app = load_app(Edition::from_index(edition), vfs);
        host.shared = trace_edition(&mut app, versus_backgrounds).into_bytes();
        host.shared.as_ptr()
    })
}
