//! Process collection through sysinfo, shared by the OS adapters. Each
//! adapter supplies hooks for what differs: which entries are processes,
//! the display name, and a cwd backfill.

use super::termination::{self, Identities};
use crate::model::ProcessMemory;
use std::collections::HashMap;
use sysinfo::{Process, System};

pub struct Hooks {
    /// False for entries that are not processes (Linux threads).
    pub keep: fn(&Process) -> bool,
    /// Display name for a process.
    pub name: fn(&Process) -> String,
    /// PID → cwd for processes sysinfo gives no cwd for.
    pub cwd_backfill: fn() -> HashMap<i32, String>,
}

pub fn lossy(s: &std::ffi::OsStr) -> String {
    s.to_string_lossy().to_string()
}

pub fn cmdline(p: &Process) -> String {
    p.cmd()
        .iter()
        .map(|s| lossy(s))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Collect all processes via sysinfo — fast, gives RSS, cmdline and cwd.
pub fn collect(hooks: &Hooks, record_identities: bool) -> Vec<ProcessMemory> {
    // Bracket the sysinfo and cwd reads with identities. PID reuse during
    // collection must leave the row without a termination identity.
    let identities = if record_identities {
        termination::capture_identities()
    } else {
        Identities::new()
    };
    let mut sys = System::new_all();
    sys.refresh_all();
    let cwd_map = (hooks.cwd_backfill)();

    sys.processes()
        .iter()
        .filter(|(_, proc)| (hooks.keep)(proc))
        .map(|(pid, proc)| {
            let pid_i = pid.as_u32() as i32;
            let mut p = ProcessMemory::new(pid_i, (hooks.name)(proc), proc.memory());
            p.exe = proc.exe().map(|e| lossy(e.as_os_str())).unwrap_or_default();
            p.cmdline = cmdline(proc);
            p.cwd = proc
                .cwd()
                .map(|c| lossy(c.as_os_str()))
                .unwrap_or_else(|| cwd_map.get(&pid_i).cloned().unwrap_or_default());
            p.termination_identity = identities
                .get(&pid_i)
                .copied()
                .filter(|identity| termination::process_identity(pid_i) == Some(*identity));
            p
        })
        .collect()
}

/// Detail metadata from one fresh sysinfo read:
/// (cmd, exe, cwd, status, start_time, cpu_usage, parent pid).
pub struct SysinfoDetail {
    pub cmd: Vec<String>,
    pub exe: String,
    pub cwd: String,
    pub status: String,
    pub start_time: u64,
    pub cpu_usage: f32,
    // macOS takes the parent from `ps` instead.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub parent: Option<i32>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub parent_cmd: Option<String>,
}

pub fn detail(pid: i32) -> SysinfoDetail {
    let mut sys = System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let Some(p) = sys.process(sysinfo::Pid::from(pid as usize)) else {
        return SysinfoDetail {
            cmd: vec![],
            exe: String::new(),
            cwd: String::new(),
            status: "Unknown".into(),
            start_time: 0,
            cpu_usage: 0.0,
            parent: None,
            parent_cmd: None,
        };
    };
    let parent = p.parent();
    SysinfoDetail {
        cmd: p.cmd().iter().map(|s| lossy(s)).collect(),
        exe: p.exe().map(|e| lossy(e.as_os_str())).unwrap_or_default(),
        cwd: p.cwd().map(|c| lossy(c.as_os_str())).unwrap_or_default(),
        status: p.status().to_string(),
        start_time: p.start_time(),
        cpu_usage: p.cpu_usage(),
        parent: parent.map(|pid| pid.as_u32() as i32),
        parent_cmd: parent
            .and_then(|pid| sys.process(pid))
            .map(cmdline)
            .filter(|cmd| !cmd.is_empty()),
    }
}
