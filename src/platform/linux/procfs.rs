//! Linux process list hooks for the shared sysinfo collection.

use std::os::unix::ffi::OsStrExt;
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
    let exe = p.exe().map(|e| e.as_os_str().as_bytes());
    let argv0 = p.cmd().first().map(|a| a.as_bytes());
    expand_name(p.name().as_bytes(), exe, argv0)
}

/// Basename of a path, without the ` (deleted)` mark of a replaced binary.
pub fn basename(path: &[u8]) -> &[u8] {
    let path = path.strip_suffix(b" (deleted)").unwrap_or(path);
    path.rsplit(|&b| b == b'/').next().unwrap_or(path)
}

/// `comm` is cut to 15 bytes (`gnome-system-mo`), possibly inside a UTF-8
/// character. When it is, and the exe or argv[0] basename starts with those
/// bytes, show that longer name. Bytes are compared before any lossy
/// conversion, so a cut character still matches.
pub fn expand_name(comm: &[u8], exe: Option<&[u8]>, argv0: Option<&[u8]>) -> String {
    if comm.len() >= COMM_MAX {
        for candidate in [exe, argv0].into_iter().flatten().map(basename) {
            if candidate.len() > comm.len() && candidate.starts_with(comm) {
                return String::from_utf8_lossy(candidate).into_owned();
            }
        }
    }
    String::from_utf8_lossy(comm).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(comm: &str, exe: Option<&str>, argv0: Option<&str>) -> String {
        expand_name(
            comm.as_bytes(),
            exe.map(str::as_bytes),
            argv0.map(str::as_bytes),
        )
    }

    #[test]
    fn truncated_comm_expands_from_exe_or_argv0() {
        assert_eq!(
            expand(
                "gnome-system-mo",
                Some("/usr/bin/gnome-system-monitor"),
                None
            ),
            "gnome-system-monitor"
        );
        assert_eq!(
            expand(
                "xdg-desktop-por",
                None,
                Some("/usr/libexec/xdg-desktop-portal-gtk")
            ),
            "xdg-desktop-portal-gtk"
        );
        assert_eq!(
            expand(
                "Isolated Web Co",
                Some("/usr/lib/firefox/firefox-bin"),
                Some("/usr/lib/firefox/firefox")
            ),
            "Isolated Web Co",
            "unrelated exe keeps comm"
        );
        assert_eq!(
            expand("bash", Some("/usr/bin/bash5"), None),
            "bash",
            "short comm is not truncated"
        );
        assert_eq!(
            expand(
                "pipewire-pulse1",
                Some("/usr/bin/pipewire-pulse12 (deleted)"),
                None
            ),
            "pipewire-pulse12"
        );
    }

    #[test]
    fn comm_cut_inside_a_utf8_character_still_expands() {
        // "abcdefghijklmnü-demo": the kernel keeps 15 bytes, the first half of ü.
        let full = "abcdefghijklmnü-demo".as_bytes();
        let comm = &full[..15];
        assert_eq!(comm.last(), Some(&0xc3));
        let exe = [b"/tmp/x/".as_slice(), full].concat();
        assert_eq!(expand_name(comm, Some(&exe), None), "abcdefghijklmnü-demo");
        assert_eq!(
            expand_name(comm, None, None),
            "abcdefghijklmn\u{fffd}",
            "no candidate: lossy comm"
        );
    }
}
