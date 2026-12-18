//! Linux adapters: PSS from smaps_rollup, /proc/meminfo, procfs process
//! hooks over sysinfo, and pidfd-based termination.

pub mod identity;
pub mod meminfo;
pub mod procfs;
pub mod smaps;

use super::sysinfo_collect::{self, Hooks};
use super::{MemoryProbe, MetricLabels, Platform, ProcessSource, SetSemantics};
use crate::grouping::apps::{AppMatcher, AppRule, Cond};
use crate::model::{ProcessDetail, ProcessMemory, SetMeasurement};

pub static PLATFORM: Platform = Platform {
    memory: &Smaps,
    processes: &Processes,
    system: &meminfo::MemInfo,
    apps: AppMatcher::new(LINUX_APPS, true),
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
        // AppImage mounts; Electron apps inside carry a package.json.
        "/tmp/.mount_*",
    ],
};

/// Linux executable names of apps the common rules know by macOS names.
/// Firefox content processes (`Isolated Web Co`) match through their exe,
/// `firefox-bin`, and the common Firefox rule.
const LINUX_APPS: &[AppRule] = &[
    AppRule {
        label: "Google Chrome",
        any: &[
            Cond::Exact("chrome"),
            Cond::Exact("google-chrome"),
            Cond::Prefix("chrome_crashpad"),
        ],
    },
    AppRule {
        label: "Chromium",
        any: &[Cond::Exact("chromium"), Cond::Exact("chromium-browser")],
    },
    AppRule {
        label: "Microsoft Edge",
        any: &[Cond::Prefix("msedge")],
    },
    AppRule {
        label: "VS Code",
        any: &[Cond::Exact("code"), Cond::Exact("code-insiders")],
    },
    AppRule {
        label: "Cursor",
        any: &[Cond::Exact("cursor")],
    },
    AppRule {
        label: "Windsurf",
        any: &[Cond::Exact("windsurf")],
    },
];

/// `Pss + SwapPss` per process; groups add their members.
pub struct Smaps;

impl MemoryProbe for Smaps {
    fn measure_set(&self, pids: &[i32]) -> anyhow::Result<SetMeasurement> {
        smaps::measure_set(pids)
    }

    fn semantics(&self) -> SetSemantics {
        SetSemantics::Additive
    }

    fn labels(&self) -> &'static MetricLabels {
        &super::labels::PSS
    }
}

pub struct Processes;

const HOOKS: Hooks = Hooks {
    keep: procfs::is_process,
    name: procfs::display_name,
    // sysinfo reads /proc/<pid>/cwd; without permission there is no cwd to
    // backfill from elsewhere.
    cwd_backfill: Default::default,
};

impl ProcessSource for Processes {
    fn collect(&self, record_identities: bool) -> Vec<ProcessMemory> {
        sysinfo_collect::collect(&HOOKS, record_identities)
    }

    /// Process metadata from sysinfo alone; the parent comes from sysinfo too.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_apps_match_names_and_exe_basenames() {
        let app = |name: &str, exe: &str| PLATFORM.apps.canonical(name, exe, "");
        assert_eq!(
            app("Isolated Web Co", "/usr/lib/firefox/firefox-bin"),
            "Firefox"
        );
        assert_eq!(
            app("forkserver", "/snap/firefox/1/usr/lib/firefox/firefox"),
            "Firefox"
        );
        assert_eq!(app("chrome", "/opt/google/chrome/chrome"), "Google Chrome");
        assert_eq!(app("code", "/usr/share/code/code"), "VS Code");
        assert_eq!(app("slack", "/usr/lib/slack/slack"), "Slack");
        assert_eq!(
            app("telegram-deskto", "/usr/bin/telegram-desktop"),
            "Telegram"
        );
        assert_eq!(app("uvicorn", "/usr/bin/python3.12"), "uvicorn");
        assert_eq!(app("cinnamon", "/usr/bin/cinnamon"), "cinnamon");
    }

    /// An owned child whose 15-byte comm ends inside a UTF-8 character
    /// still gets its full name and a termination identity.
    #[test]
    fn split_utf8_comm_keeps_name_and_identity() {
        let dir = std::env::temp_dir().join(format!("memo-utf8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("abcdefghijklmnü-demo");
        // A renamed shell blocked on a builtin `read`. Coreutils `sleep` will
        // not do: multi-call builds (uutils on Ubuntu 26.04) dispatch on
        // argv[0] and exit at once under another name, leaving a zombie.
        std::fs::copy("/bin/sh", &exe).unwrap();
        let mut child = std::process::Command::new(&exe)
            .args(["-c", "read line"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawn renamed shell");
        let pid = child.id() as i32;
        // Wait until the exec is visible: comm is the new name's first 15 bytes.
        let comm = format!("/proc/{pid}/comm");
        for _ in 0..200 {
            if std::fs::read(&comm).is_ok_and(|c| c.starts_with(b"abcdefghijklmn")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let processes = Processes.collect(true);
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);

        let row = processes.iter().find(|p| p.pid == pid).expect("child row");
        assert_eq!(row.name, "abcdefghijklmnü-demo");
        assert_eq!(
            row.termination_identity.map(|i| i.pid()),
            Some(pid),
            "identity despite a non-UTF-8 stat line"
        );
    }
}
