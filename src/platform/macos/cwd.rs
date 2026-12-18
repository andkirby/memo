//! Bulk cwd (one lsof call). sysinfo usually gives cwd via proc_pidinfo;
//! where it doesn't (some system procs, or depending on refresh flags), a
//! single `lsof -d cwd` call fills the gaps for the whole process list at
//! once (~0.14s on a ~350-proc machine).

use std::collections::HashMap;
use std::process::Command;

pub fn bulk_cwd_map() -> HashMap<i32, String> {
    let mut map = HashMap::new();
    let Ok(o) = Command::new("lsof")
        .arg("-d")
        .arg("cwd")
        .arg("-Fn")
        .output()
    else {
        return map;
    };
    if !o.status.success() {
        return map;
    }

    let text = String::from_utf8_lossy(&o.stdout);
    let mut cur_pid: Option<i32> = None;
    for line in text.lines() {
        match line.chars().next() {
            Some('p') => cur_pid = line[1..].trim().parse::<i32>().ok(),
            Some('n') => {
                if let Some(pid) = cur_pid {
                    let path = &line[1..];
                    if path.starts_with('/') && !path.contains("(deleted)") {
                        map.insert(pid, path.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    map
}
