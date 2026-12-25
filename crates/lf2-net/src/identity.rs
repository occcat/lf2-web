//! What two computers must have in common to play the same match.

use crate::session::DesyncCause;

/// The rules and the data a player's program plays by. If they are not the same everywhere, the
/// same inputs lead to different matches.
///
/// This crate only compares the numbers. How they are worked out is up to the program, as long as
/// it is the same on every system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameIdentity {
    pub edition: u8,
    /// Stands for the source code of the simulation.
    pub engine: u32,
    /// Stands for the gameplay data of this edition.
    pub data: u32,
}

const fn fold16(value: u32) -> u32 {
    (value ^ (value >> 16)) & 0xFFFF
}

impl GameIdentity {
    /// What an input datagram has room for: 16 bits for the engine, then 16 for the data. One
    /// mismatch in 65,536 goes unnoticed here and ends with different state hashes instead.
    pub(crate) const fn short(self) -> u32 {
        (fold16(self.engine) << 16) | fold16(self.data)
    }

    /// Why nobody whose [`Self::short`] is `remote` can take part in our match, if so.
    pub(crate) const fn conflict_with(self, remote: u32) -> Option<DesyncCause> {
        let differing = self.short() ^ remote;
        if differing >> 16 != 0 {
            Some(DesyncCause::OtherEngine)
        } else if differing != 0 {
            Some(DesyncCause::OtherData)
        } else {
            None
        }
    }
}
