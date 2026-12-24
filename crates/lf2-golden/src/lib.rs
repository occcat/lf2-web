#![forbid(unsafe_code)]

//! Golden state-hash scenarios for the deterministic gameplay kernel.
//!
//! This crate is a skeleton. Scenarios added here must run unchanged on native targets and on
//! `wasm32-unknown-unknown`, so that both can be compared against the same recorded hashes. Load
//! assets through `lf2-testkit` and keep file system access out of the scenarios themselves.
