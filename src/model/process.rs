//! One observed process, and the detail popup's metadata.
//!
//! RSS comes from sysinfo and counts resident pages, including pages shared
//! with other processes. `deep` is the platform probe's value for this
//! process measured alone.

use super::memory::ProcessDeep;
use crate::platform::termination::ProcessIdentity;

#[derive(Debug, Clone)]
pub struct ProcessMemory {
    pub pid: i32,
    pub name: String,
    /// Executable path when known. Linux app identity also matches its
    /// basename (`firefox-bin` → Firefox).
    pub exe: String,
    pub termination_identity: Option<ProcessIdentity>, // recorded for TUI termination
    pub cmdline: String,
    pub cwd: String,       // used for project grouping
    pub rss: u64,          // resident memory from sysinfo
    pub deep: ProcessDeep, // deep value of this PID alone
}

impl ProcessMemory {
    pub fn total(&self) -> Option<u64> {
        self.deep.memory().map(|m| m.total)
    }

    pub fn swapped(&self) -> Option<u64> {
        self.deep.memory().map(|m| m.swapped)
    }

    pub fn new(pid: i32, name: String, rss: u64) -> Self {
        Self {
            pid,
            name,
            exe: String::new(),
            termination_identity: None,
            cmdline: String::new(),
            cwd: String::new(),
            rss,
            deep: ProcessDeep::Pending,
        }
    }
}

/// Metadata for the detail popup. Memory values come from the scan, not a
/// new read; `deep` follows later scan results.
pub struct ProcessDetail {
    pub pid: i32,
    pub name: String,
    pub cmd: Vec<String>,
    pub exe: String,
    pub cwd: String,
    pub status: String,
    pub start_time: u64,
    pub cpu_usage: f32,
    pub rss: u64,
    pub deep: ProcessDeep,
    pub parent_pid: Option<i32>,
    pub parent_cmd: Option<String>,
}
