//! Waiting for work done by other threads or by the operating system.

use std::thread;
use std::time::{Duration, Instant};

/// Upper bound before a wait counts as a failure. It only has to be long enough for a heavily
/// loaded machine: a successful wait returns as soon as its condition holds.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Calls `poll` until it returns a value, panicking if that takes unreasonably long.
///
/// Use this instead of a fixed `sleep` followed by an assertion. `what` completes the sentence
/// "timed out waiting for ...".
pub fn poll_until<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(value) = poll() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_micros(100));
    }
}
