//! Linux adapters. Temporary stub: processes come from sysinfo without
//! threads; deep values and system memory are not read yet.

pub mod identity;

use super::sysinfo_collect::{self, Hooks};
use super::{MemoryProbe, MetricLabels, Platform, ProcessSource, SetSemantics, SystemMemorySource};
use crate::grouping::apps::AppMatcher;
use crate::model::{ProcessDetail, ProcessMemory, SetMeasurement, SystemMemory};

pub static PLATFORM: Platform = Platform {
    memory: &Smaps,
    processes: &Processes,
    system: &MemInfo,
    apps: AppMatcher::common(),
    project_exclusions: &[
        "/proc",
        "/sys",
        "/dev",
        "/run",
        "/usr",
        "/etc",
        "/boot",
        "/var",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/snap",
        "/opt",
        "/nix/store",
    ],
};

pub struct Smaps;

impl MemoryProbe for Smaps {
    fn measure_set(&self, _pids: &[i32]) -> anyhow::Result<SetMeasurement> {
        anyhow::bail!("smaps probe not implemented")
    }

    fn semantics(&self) -> SetSemantics {
        SetSemantics::Additive
    }

    fn labels(&self) -> &'static MetricLabels {
        &super::labels::PSS
    }
}

pub struct MemInfo;

impl SystemMemorySource for MemInfo {
    fn read(&self) -> SystemMemory {
        SystemMemory {
            total: 0,
            used: 0,
            swap_label: "Swap",
            swap_total: 0,
            swap_used: 0,
            segments: Vec::new(),
        }
    }
}

pub struct Processes;

const HOOKS: Hooks = Hooks {
    // sysinfo lists threads (and kernel threads) as processes on Linux.
    keep: |p| p.thread_kind().is_none(),
    name: |p| sysinfo_collect::lossy(p.name()),
    cwd_backfill: Default::default,
};

impl ProcessSource for Processes {
    fn collect(&self, record_identities: bool) -> Vec<ProcessMemory> {
        sysinfo_collect::collect(&HOOKS, record_identities)
    }

    fn detail(&self, proc: &ProcessMemory) -> ProcessDetail {
        let base = sysinfo_collect::detail(proc.pid);
        ProcessDetail {
            pid: proc.pid,
            name: proc.name.clone(),
            cmd: base.cmd,
            exe: base.exe,
            cwd: base.cwd,
            status: base.status,
            start_time: base.start_time,
            cpu_usage: base.cpu_usage,
            rss: proc.rss,
            deep: proc.deep,
            parent_pid: base.parent,
            parent_cmd: base.parent_cmd,
        }
    }
}
