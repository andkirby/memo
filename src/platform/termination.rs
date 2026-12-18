//! Identity-bound SIGKILL. A `ProcessIdentity` names one process instance,
//! not a PID: macOS uses the Mach audit token, Linux the PID plus its start
//! time. The signal reaches the process only while that identity holds.

use std::{collections::HashMap, io};

#[cfg(target_os = "linux")]
pub use super::linux::identity::{capture_identities, process_identity, send_sigkill};
#[cfg(target_os = "macos")]
pub use super::macos::identity::{capture_identities, process_identity, send_sigkill};

#[cfg(target_os = "linux")]
pub(crate) type Token = super::linux::identity::Token;
#[cfg(target_os = "macos")]
pub(crate) type Token = super::macos::identity::Token;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessIdentity {
    pid: i32,
    token: Token,
}

#[cfg_attr(target_os = "linux", allow(dead_code))] // until pidfd termination
impl ProcessIdentity {
    pub(crate) fn new(pid: i32, token: Token) -> Self {
        Self { pid, token }
    }

    pub fn pid(self) -> i32 {
        self.pid
    }

    pub(crate) fn token(self) -> Token {
        self.token
    }

    /// A distinct identity per (pid, generation), for tests.
    #[cfg(test)]
    pub fn fixture(pid: i32, generation: u32) -> Self {
        Self::new(pid, Token::fixture(pid, generation))
    }
}

/// Identities of every PID, captured before a process scan.
pub type Identities = HashMap<i32, ProcessIdentity>;

pub(crate) fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "identity-bound SIGKILL is unavailable on this OS",
    )
}
