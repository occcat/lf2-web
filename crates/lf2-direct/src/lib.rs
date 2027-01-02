#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

//! Ways straight from this program to the other players of an online room, past the relay.
//!
//! They are WebRTC data channels, because a browser has nothing else, and they behave like those of
//! `web/direct.js`. So it does not matter which of the two is at the other end. `docs/online.md`
//! says how the players find each other and what goes over the channels.
//!
//! The relay carries everything as well. So nothing depends on this: whatever goes wrong in here,
//! only the shorter way is missing. Whoever is at the other end may send anything.

use std::net::IpAddr;

mod addresses;
mod crypto;
mod lines;
mod link;
mod names;
mod near;
mod stun;
mod words;

pub use lines::{Line, Lines, News, Tally, Way, FRESH};
pub use near::{Answer, Given, Giver, Near, Taker};

/// What the names of all threads in here begin with. They survive a mistake in what they do, if the
/// program lets them: `panic = "unwind"`, and no hook that ends it.
pub const THREAD: &str = "lf2-direct";

/// Where the other players are talked to otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relay {
    pub ip: IpAddr,
    /// The port at which it tells a computer how that is seen from outside, by STUN.
    pub stun: Option<u16>,
}

/// What a line is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The datagrams of a match, each for itself. They may get lost.
    Datagrams,
    /// Requests and answers. Everything arrives, in order.
    Files,
}

/// Which kind of address of the other side it was that worked, by the names of WebRTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// One of its own.
    Host,
    /// The one under which the relay sees it.
    Srflx,
    /// Another one, from which it called.
    Prflx,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Srflx => "srflx",
            Self::Prflx => "prflx",
        }
    }
}
