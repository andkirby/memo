//! macOS adapters: Apple `footprint`, vm_stat/sysctl, `lsof`/`ps` fallbacks,
//! and Mach audit-token identities.

pub mod cwd;
pub mod footprint;
pub mod identity;
pub mod system;

use super::sysinfo_collect::{self, Hooks};
use super::{MemoryProbe, MetricLabels, Platform, ProcessSource, SetSemantics};
use crate::grouping::apps::AppMatcher;
use crate::model::{ProcessDetail, ProcessMemory, SetMeasurement};
use std::process::Command;

pub static PLATFORM: Platform = Platform {
    memory: &Footprint,
    processes: &Processes,
    system: &system::VmStat,
    apps: AppMatcher::new(&[], false),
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
        "/System",
        "/Library",
        "/Applications",
        "/private",
    ],
};

/// Apple's `footprint`: one call per PID set, shared memory counted once.
pub struct Footprint;

impl MemoryProbe for Footprint {
    fn measure_set(&self, pids: &[i32]) -> anyhow::Result<SetMeasurement> {
        footprint::measure_set(pids)
    }

    fn semantics(&self) -> SetSemantics {
        SetSemantics::Measured
    }

    fn labels(&self) -> &'static MetricLabels {
        &super::labels::FOOTPRINT
    }
}

pub struct Processes;

const HOOKS: Hooks = Hooks {
    keep: |_| true,
    name: |p| sysinfo_collect::lossy(p.name()),
    cwd_backfill: cwd::bulk_cwd_map,
};

impl ProcessSource for Processes {
    fn collect(&self, record_identities: bool) -> Vec<ProcessMemory> {
        sysinfo_collect::collect(&HOOKS, record_identities)
    }

    /// Process metadata via sysinfo, with `ps` and `lsof` fallbacks.
    fn detail(&self, proc: &ProcessMemory) -> ProcessDetail {
        let pid = proc.pid;
        let base = sysinfo_collect::detail(pid);
        let mut cmd = base.cmd;
        let mut cwd = base.cwd;

        // ps fallback for cmdline
        if cmd.is_empty() || cmd.iter().all(|s| s.is_empty()) {
            cmd = Command::new("ps")
                .args(["-p", &pid.to_string(), "-o", "args="])
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.split_whitespace().map(|w| w.to_string()).collect())
                .unwrap_or_default();
        }

        // lsof fallback for cwd
        if cwd.is_empty() {
            cwd = Command::new("lsof")
                .args(["-p", &pid.to_string(), "-Fn"])
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .and_then(|out| {
                    out.lines()
                        .find(|l| l.starts_with("n/") && !l.contains("(deleted)"))
                        .map(|l| l[1..].to_string())
                })
                .unwrap_or_default();
        }

        // Parent
        let (parent_pid, parent_cmd) = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "ppid="])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<i32>().ok())
            .map(|ppid| {
                let pcmd = Command::new("ps")
                    .args(["-p", &ppid.to_string(), "-o", "args="])
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8(o.stdout).ok())
                    .map(|s| s.trim().to_string());
                (Some(ppid), pcmd)
            })
            .unwrap_or((None, None));

        ProcessDetail {
            pid,
            name: proc.name.clone(),
            cmd,
            exe: base.exe,
            cwd,
            status: base.status,
            start_time: base.start_time,
            cpu_usage: base.cpu_usage,
            rss: proc.rss,
            deep: proc.deep,
            parent_pid,
            parent_cmd,
        }
    }
}
