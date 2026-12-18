//! Per-process PSS from `/proc/<pid>/smaps_rollup`.
//!
//! PSS charges each resident page in equal parts to the processes that map
//! it; `SwapPss` does the same for swapped pages. A process's deep total is
//! `Pss + SwapPss`, its swapped part `SwapPss`. Because the shares add up, a
//! group is the sum of its members (`SetSemantics::Additive`). A group still
//! carries its share of pages it shares with processes outside the group.

use crate::model::{Memory, SetMeasurement};
use anyhow::{Context, Result, bail};
use std::fs;

/// Parse a smaps_rollup body. `None` when `Pss` or `SwapPss` is missing
/// (kernel threads and zombies have an empty rollup).
pub fn parse_rollup(text: &str) -> Option<Memory> {
    let (mut pss, mut swap_pss) = (None, None);
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "Pss" => &mut pss,
            "SwapPss" => &mut swap_pss,
            _ => continue,
        };
        *slot = parse_kib(rest);
    }
    let (pss, swapped) = (pss?, swap_pss?);
    Some(Memory {
        total: pss.saturating_add(swapped),
        swapped,
    })
}

/// `"   1234 kB"` → bytes.
pub fn parse_kib(value: &str) -> Option<u64> {
    let mut parts = value.split_whitespace();
    let n: u64 = parts.next()?.parse().ok()?;
    match parts.next() {
        Some("kB") | None => Some(n.saturating_mul(1024)),
        Some(_) => None,
    }
}

/// One process: its rollup, or an error when it cannot be read (EACCES for
/// other users' processes, ENOENT after exit) or has no PSS.
pub fn read_process(pid: i32) -> Result<Memory> {
    let path = format!("/proc/{pid}/smaps_rollup");
    let text = fs::read_to_string(&path).with_context(|| format!("read {path}"))?;
    parse_rollup(&text).with_context(|| format!("no Pss/SwapPss in {path}"))
}

/// Read every PID and add the readable ones. Unreadable PIDs are left out of
/// `pids`; reading none is an error.
pub fn measure_set(pids: &[i32]) -> Result<SetMeasurement> {
    let mut read = Vec::new();
    let mut memory = Memory {
        total: 0,
        swapped: 0,
    };
    for &pid in pids {
        if let Ok(m) = read_process(pid) {
            read.push(pid);
            memory.total = memory.total.saturating_add(m.total);
            memory.swapped = memory.swapped.saturating_add(m.swapped);
        }
    }
    if read.is_empty() {
        bail!("no readable smaps_rollup among {} PIDs", pids.len());
    }
    read.sort_unstable();
    read.dedup();
    Ok(SetMeasurement { pids: read, memory })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLLUP: &str = "\
5e98f5dfe000-7ffd965d5000 ---p 00000000 00:00 0                          [rollup]
Rss:                2088 kB
Pss:                 272 kB
Pss_Dirty:           116 kB
Pss_Anon:            116 kB
Swap:                 64 kB
SwapPss:              32 kB
Locked:                0 kB
";

    #[test]
    fn rollup_total_is_pss_plus_swap_pss() {
        assert_eq!(
            parse_rollup(ROLLUP),
            Some(Memory {
                total: (272 + 32) * 1024,
                swapped: 32 * 1024
            })
        );
    }

    #[test]
    fn missing_fields_are_not_zero() {
        assert_eq!(parse_rollup(""), None, "kernel threads have no rollup");
        assert_eq!(parse_rollup("Rss: 4 kB\nPss: 4 kB\n"), None, "no SwapPss");
        assert_eq!(parse_rollup("Pss: x kB\nSwapPss: 0 kB\n"), None);
        assert_eq!(parse_kib("  12 kB"), Some(12 * 1024));
        assert_eq!(parse_kib("12 MB"), None);
    }

    #[test]
    fn own_process_is_readable_and_others_are_left_out() {
        let me = std::process::id() as i32;
        let m = read_process(me).expect("own smaps_rollup");
        assert!(m.total > 0 && m.total >= m.swapped);
        // PID 0 never exists in /proc.
        let set = measure_set(&[me, 0]).unwrap();
        assert_eq!(set.pids, vec![me]);
        assert!(measure_set(&[0]).is_err());
    }

    /// Children forked by a test, held until it ends.
    struct Children {
        pids: Vec<libc::pid_t>,
        /// Write end of the pipe the children wait on.
        release: libc::c_int,
    }

    impl Drop for Children {
        fn drop(&mut self) {
            unsafe {
                libc::close(self.release);
                for pid in &self.pids {
                    if std::thread::panicking() {
                        libc::kill(*pid, libc::SIGKILL);
                    }
                    libc::waitpid(*pid, std::ptr::null_mut(), 0);
                }
            }
        }
    }

    /// Real kernel: two child processes share one 64 MiB shared mapping.
    /// PSS charges each child half of it, so the sum carries it once. The
    /// parent unmaps it, so only the children hold it.
    #[test]
    fn real_pss_splits_a_shared_mapping_between_its_mappers() {
        const SHARED: usize = 64 * 1024 * 1024;
        const MIB: u64 = 1024 * 1024;
        unsafe {
            let region = libc::mmap(
                std::ptr::null_mut(),
                SHARED,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            assert_ne!(region, libc::MAP_FAILED);
            let mut release = [0; 2];
            assert_eq!(libc::pipe(release.as_mut_ptr()), 0);
            // Closes the release pipe and reaps the children however the
            // test ends; on a failed assertion it kills them first.
            let mut children = Children {
                pids: Vec::new(),
                release: release[1],
            };
            let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
            for writer in [true, false] {
                // One ready pipe per child: once the parent closes its write
                // end, a child that dies early gives EOF instead of a hang.
                let mut ready = [0; 2];
                assert_eq!(libc::pipe(ready.as_mut_ptr()), 0);
                let pid = libc::fork();
                assert!(pid >= 0);
                if pid == 0 {
                    // Child: async-signal-safe calls only. The alarm bounds a
                    // stuck run. Once the parent closes the release write
                    // end, the read below returns and the child exits.
                    libc::alarm(60);
                    libc::close(release[1]);
                    libc::close(ready[0]);
                    let bytes = region as *mut u8;
                    let mut sum = 0u8;
                    for offset in (0..SHARED).step_by(page) {
                        if writer {
                            *bytes.add(offset) = (offset / page) as u8 | 1;
                        } else {
                            sum = sum.wrapping_add(std::ptr::read_volatile(bytes.add(offset)));
                        }
                    }
                    let token = [sum];
                    libc::write(ready[1], token.as_ptr().cast(), 1);
                    libc::close(ready[1]);
                    libc::read(release[0], [0u8].as_mut_ptr().cast(), 1);
                    libc::_exit(0);
                }
                children.pids.push(pid);
                libc::close(ready[1]);
                // The reader starts after the writer has dirtied every page.
                let got = libc::read(ready[0], [0u8].as_mut_ptr().cast(), 1);
                libc::close(ready[0]);
                assert_eq!(got, 1, "child {pid} exited before it was ready");
            }
            libc::close(release[0]);
            libc::munmap(region, SHARED);

            let alone: Vec<Memory> = children
                .pids
                .iter()
                .map(|pid| read_process(*pid).expect("own child is readable"))
                .collect();
            let both = measure_set(&children.pids).expect("both children");
            let pids = children.pids.clone();
            drop(children); // release and reap before asserting

            assert_eq!(both.pids, crate::model::group_key(pids.iter().copied()));
            let half = SHARED as u64 / 2;
            for m in &alone {
                // Each child also holds a share of pages it inherited from
                // this test process; allow for that, not for the whole region.
                assert!(
                    m.total >= half - 2 * MIB && m.total < half + 16 * MIB,
                    "each child carries half the region: {alone:?}"
                );
            }
            assert!(
                both.memory.total >= SHARED as u64 - 4 * MIB
                    && both.memory.total < SHARED as u64 + 32 * MIB,
                "the pair carries the region once: {:?}",
                both.memory
            );
        }
    }
}
