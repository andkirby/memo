//! Linux process identity: PID plus start time. Stub until pidfd support.

use crate::platform::termination::{Identities, ProcessIdentity, unsupported};
use std::io;

/// Start time in clock ticks since boot (`/proc/<pid>/stat` field 22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token(u64);

impl Token {
    #[cfg(test)]
    pub fn fixture(_pid: i32, generation: u32) -> Self {
        Self(u64::from(generation))
    }
}

pub fn capture_identities() -> Identities {
    Identities::new()
}

pub fn process_identity(_pid: i32) -> Option<ProcessIdentity> {
    None
}

pub fn send_sigkill(_identity: ProcessIdentity) -> io::Result<()> {
    Err(unsupported())
}
