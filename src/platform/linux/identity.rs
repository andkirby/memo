//! Linux process identity: the PID plus its start time in clock ticks since
//! boot (`/proc/<pid>/stat` field 22). A reused PID has a later start time.
//!
//! SIGKILL goes through a pidfd: open it, check that the PID still has the
//! recorded start time, then signal the pidfd. A pidfd names one process, so
//! if the check passes after opening, the pidfd refers to the recorded
//! process and a later PID reuse cannot redirect the signal.

use crate::platform::termination::{Identities, ProcessIdentity, unsupported};
use std::{fs, io};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token(u64);

impl Token {
    #[cfg(test)]
    pub fn fixture(_pid: i32, generation: u32) -> Self {
        Self(u64::from(generation))
    }
}

/// Start time (field 22) from a `/proc/<pid>/stat` line. `comm` (field 2)
/// may contain spaces, parentheses and bytes that are not UTF-8, so fields
/// are counted after the last `)`: field 3 is the first one there. Only that
/// numeric suffix is decoded.
pub fn parse_start_time(stat: &[u8]) -> Option<u64> {
    let close = stat.iter().rposition(|&b| b == b')')?;
    let rest = std::str::from_utf8(&stat[close + 1..]).ok()?;
    rest.split_whitespace().nth(22 - 3)?.parse().ok()
}

fn start_time(pid: i32) -> Option<u64> {
    parse_start_time(&fs::read(format!("/proc/{pid}/stat")).ok()?)
}

pub fn capture_identities() -> Identities {
    let Ok(dir) = fs::read_dir("/proc") else {
        return Identities::new();
    };
    dir.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter_map(|pid| process_identity(pid).map(|identity| (pid, identity)))
        .collect()
}

pub fn process_identity(pid: i32) -> Option<ProcessIdentity> {
    if pid <= 0 {
        return None;
    }
    start_time(pid).map(|ticks| ProcessIdentity::new(pid, Token(ticks)))
}

pub fn send_sigkill(identity: ProcessIdentity) -> io::Result<()> {
    send_signal(identity, libc::SIGKILL)
}

fn send_signal(identity: ProcessIdentity, signal: libc::c_int) -> io::Result<()> {
    let pid = identity.pid();
    if pid <= 0 {
        return Err(io::Error::from_raw_os_error(libc::ESRCH));
    }
    // SAFETY: pidfd_open takes a PID and flags and returns a new fd or -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        let error = io::Error::last_os_error();
        return Err(match error.raw_os_error() {
            Some(libc::ENOSYS) => unsupported(),
            _ => error,
        });
    }
    let fd = fd as libc::c_int;
    let result = if start_time(pid) != Some(identity.token().0) {
        Err(io::Error::from_raw_os_error(libc::ESRCH))
    } else {
        // SAFETY: fd is the pidfd opened above; a null siginfo sends a
        // plain signal as kill(2) would.
        let sent = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                fd,
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if sent == 0 {
            Ok(())
        } else {
            let error = io::Error::last_os_error();
            Err(match error.raw_os_error() {
                Some(libc::ENOSYS) => unsupported(),
                _ => error,
            })
        }
    };
    // SAFETY: fd is owned here and closed once.
    unsafe { libc::close(fd) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn stat_fields_survive_hostile_comm() {
        let stat = b"4242 (a) b (c)) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 \
                    987654 1000 200";
        assert_eq!(parse_start_time(stat), Some(987_654));
        assert_eq!(parse_start_time(b"garbage"), None);
        // A comm cut inside a UTF-8 character ends in a lone lead byte.
        let split = [
            b"77 (abcdefghijklmn\xc3) S 1 77 77 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 ".as_slice(),
            b"4242 1000 200",
        ]
        .concat();
        assert_eq!(parse_start_time(&split), Some(4242));
    }

    #[test]
    fn own_identity_is_stable() {
        let me = std::process::id() as i32;
        let a = process_identity(me).expect("own stat");
        assert_eq!(process_identity(me), Some(a));
        assert!(capture_identities().get(&me) == Some(&a));
        assert_eq!(process_identity(0), None);
    }

    /// A child we started: a stale start time is refused and the child keeps
    /// running; the recorded identity kills it.
    #[test]
    fn pidfd_kill_requires_the_recorded_start_time() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id() as i32;
        let live = process_identity(pid).expect("child identity");
        let stale = ProcessIdentity::new(pid, Token(live.token().0.wrapping_sub(1)));

        let refused = send_sigkill(stale).expect_err("stale identity");
        if refused.kind() == io::ErrorKind::Unsupported {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!("pidfd unsupported on this kernel; skipping");
            return;
        }
        assert_eq!(refused.raw_os_error(), Some(libc::ESRCH));
        assert!(
            child.try_wait().unwrap().is_none(),
            "stale send must not kill"
        );

        send_sigkill(live).expect("recorded identity");
        let status = child.wait().unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert_eq!(
            send_sigkill(live).unwrap_err().raw_os_error(),
            Some(libc::ESRCH),
            "a reaped process is gone"
        );
    }
}
