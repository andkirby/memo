//! Platform ports. Core code (model, grouping, scan, cli, tui) reaches the
//! OS only through `current()`: a memory probe, a process source, a system
//! memory source, and per-OS grouping data. Termination identity lives in
//! `termination` as free functions over a `Copy` identity type.

pub mod labels;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod sysinfo_collect;
pub mod termination;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("memo supports macOS and Linux only");

use crate::grouping::apps::AppMatcher;
use crate::model::{ProcessDetail, ProcessMemory, SetMeasurement, SystemMemory};

/// How a probe's per-set values relate to its per-process values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetSemantics {
    /// One measurement of the whole set counts shared memory once (Apple
    /// `footprint`). Groups need their own call.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Measured,
    /// Per-process values already split shared memory (Linux PSS). A group
    /// is the sum of its members.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Additive,
}

/// Every user-visible string that names the deep metric or its source.
#[derive(Debug)]
pub struct MetricLabels {
    /// Total column header, CLI and TUI: `FOOTPRINT` / `PSS+SWAP`.
    pub total_header: &'static str,
    /// Swapped column header in the CLI: `COMPRESSED OR SWAPPED` / `SWAPPED`.
    pub swapped_header: &'static str,
    /// Swapped column header in the TUI: `CMP/SWP` / `SWAP`.
    pub swapped_short: &'static str,
    /// Detail popup names: `Footprint`, `Compressed or swapped`.
    pub total_name: &'static str,
    pub swapped_name: &'static str,
    /// The tool or file the values come from: `footprint` / `smaps_rollup`.
    pub source: &'static str,
    /// Coverage counter: `footprint read` / `PSS read`.
    pub read: &'static str,
    /// CLI progress line; `{n}` is the process count.
    pub scan_intro: &'static str,
    /// CLI notes under `--ps` output.
    pub ps_notes: &'static [&'static str],
    /// CLI notes under grouped output, after the RSS SUM note.
    pub group_notes: &'static [&'static str],
    /// Detail popup note under the memory values.
    pub detail_note: &'static str,
    /// `--quick` and `--sort` help in `memo --help`.
    pub quick_help: &'static str,
    pub sort_help: &'static str,
}

pub trait MemoryProbe: Sync {
    /// Measure `pids` as one set. Unreadable PIDs are left out of the
    /// result; an error means nothing was read.
    fn measure_set(&self, pids: &[i32]) -> anyhow::Result<SetMeasurement>;
    fn semantics(&self) -> SetSemantics;
    fn labels(&self) -> &'static MetricLabels;
}

pub trait ProcessSource: Sync {
    /// Every process (not thread), with RSS, cmdline, cwd and exe. With
    /// `record_identities`, each row whose identity was stable across the
    /// read carries it for termination.
    fn collect(&self, record_identities: bool) -> Vec<ProcessMemory>;
    /// Metadata for the detail popup. Memory values come from `process`.
    fn detail(&self, process: &ProcessMemory) -> ProcessDetail;
}

pub trait SystemMemorySource: Sync {
    fn read(&self) -> SystemMemory;
}

pub struct Platform {
    pub memory: &'static dyn MemoryProbe,
    pub processes: &'static dyn ProcessSource,
    pub system: &'static dyn SystemMemorySource,
    /// Per-OS app identity rules.
    pub apps: AppMatcher,
    /// Absolute prefixes that are never projects outside `$HOME`.
    pub project_exclusions: &'static [&'static str],
}

/// The running OS's adapters.
pub fn current() -> &'static Platform {
    #[cfg(target_os = "macos")]
    {
        &macos::PLATFORM
    }
    #[cfg(target_os = "linux")]
    {
        &linux::PLATFORM
    }
}

/// The running OS's metric labels.
pub fn labels() -> &'static MetricLabels {
    current().memory.labels()
}
