#![forbid(unsafe_code)]

//! Benchmarks for the engine hot paths.
//!
//! This crate is a skeleton. It uses its own timing harness instead of a third-party benchmark
//! framework, and it is the only place for wall-clock measurements: tests must not assert how
//! long something takes, because that depends on the machine they run on.
