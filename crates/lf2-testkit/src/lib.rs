#![forbid(unsafe_code)]

//! Shared fixtures for the workspace's tests, golden scenarios and benchmarks.
//!
//! The crate depends on `lf2-core` and `lf2-data` only. It must never depend on `lf2-gameplay`:
//! that crate's unit tests use this one as a dev-dependency, and a cycle through it would compile
//! two incompatible copies of the gameplay types. It also has to build for
//! `wasm32-unknown-unknown`, so everything that touches the file system is native-only.
//!
//! Helpers panic with a descriptive message instead of returning errors, because a missing or
//! malformed fixture is always a test failure.

pub mod dist;
pub mod manifest;
pub mod oracle;
pub mod synthetic;
#[cfg(not(target_arch = "wasm32"))]
pub mod wait;

/// Reads a directory path from an environment variable, treating an empty value as unset.
#[cfg(not(target_arch = "wasm32"))]
fn env_dir(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(Into::into)
}
