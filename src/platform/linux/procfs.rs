//! Linux process list hooks for the shared sysinfo collection.

use sysinfo::Process;

/// The kernel truncates `comm` to 15 bytes (TASK_COMM_LEN − 1).
const COMM_MAX: usize = 15;

/// sysinfo lists every thread as a process on Linux, and kernel threads have
/// no executable and are children of kthreadd (PID 2).
pub fn is_process(p: &Process) -> bool {
    if p.thread_kind().is_some() {
        return false;
    }
    let pid = p.pid().as_u32();
    let kthread = p.exe().is_none() && (pid == 2 || p.parent().is_some_and(|pp| pp.as_u32() == 2));
    !kthread
}

pub fn display_name(p: &Process) -> String {
    let comm = p.name().to_string_lossy();
    let exe = p.exe().map(|e| e.to_string_lossy().into_owned());
    let argv0 = p.cmd().first().map(|a| a.to_string_lossy().into_owned());
    expand_name(&comm, exe.as_deref(), argv0.as_deref())
}

/// Basename of a path, without the ` (deleted)` mark of a replaced binary.
pub fn basename(path: &str) -> &str {
    let path = path.strip_suffix(" (deleted)").unwrap_or(path);
    path.rsplit('/').next().unwrap_or(path)
}

/// `comm` is cut to 15 bytes (`gnome-system-mo`). When it is, and the exe or
/// argv[0] basename starts with it, show that longer name.
pub fn expand_name(comm: &str, exe: Option<&str>, argv0: Option<&str>) -> String {
    if comm.len() >= COMM_MAX {
        for candidate in [exe, argv0].into_iter().flatten().map(basename) {
            if candidate.len() > comm.len() && candidate.starts_with(comm) {
                return candidate.to_string();
            }
        }
    }
    comm.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_comm_expands_from_exe_or_argv0() {
        assert_eq!(
            expand_name(
                "gnome-system-mo",
                Some("/usr/bin/gnome-system-monitor"),
                None
            ),
            "gnome-system-monitor"
        );
        assert_eq!(
            expand_name(
                "xdg-desktop-por",
                None,
                Some("/usr/libexec/xdg-desktop-portal-gtk")
            ),
            "xdg-desktop-portal-gtk"
        );
        assert_eq!(
            expand_name(
                "Isolated Web Co",
                Some("/usr/lib/firefox/firefox-bin"),
                Some("/usr/lib/firefox/firefox")
            ),
            "Isolated Web Co",
            "unrelated exe keeps comm"
        );
        assert_eq!(
            expand_name("bash", Some("/usr/bin/bash5"), None),
            "bash",
            "short comm is not truncated"
        );
        assert_eq!(
            expand_name(
                "pipewire-pulse1",
                Some("/usr/bin/pipewire-pulse12 (deleted)"),
                None
            ),
            "pipewire-pulse12"
        );
    }
}
