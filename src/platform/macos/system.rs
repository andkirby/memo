//! System memory from vm_stat + sysctl. See ARCHITECTURE.md, "macOS system
//! memory calculation".

use crate::model::{Segment, SegmentRole, SystemMemory};
use crate::platform::SystemMemorySource;
use std::process::Command;

pub struct VmStat;

impl SystemMemorySource for VmStat {
    fn read(&self) -> SystemMemory {
        get_system_memory()
    }
}

fn get_system_memory() -> SystemMemory {
    let total = get_total_ram();
    let vm_stats = get_vm_stats();
    let swap = get_swap_usage();

    let page_size = get_page_size();
    let free = vm_stats.free_count * page_size;
    let active = vm_stats.active_count * page_size;
    let speculative = vm_stats.speculative_count * page_size;
    let wired = vm_stats.wire_count * page_size;
    let compressed = vm_stats.compressor_page_count * page_size;
    let purgeable = vm_stats.purgeable_count * page_size;

    let app_memory = active.saturating_add(speculative).saturating_sub(purgeable);
    let cache = vm_stats.file_backed_count * page_size;
    let used = total
        .saturating_sub(free)
        .saturating_sub(cache)
        .saturating_sub(purgeable);

    SystemMemory {
        total,
        used,
        // The TUI percentage has always added all four segments.
        gauge: app_memory + wired + compressed + cache,
        swap_label: "Disk swap",
        swap_total: swap.total,
        swap_used: swap.used,
        segments: vec![
            Segment {
                label: "App",
                bytes: app_memory,
                role: SegmentRole::Apps,
            },
            Segment {
                label: "Wired",
                bytes: wired,
                role: SegmentRole::Kernel,
            },
            // Pages occupied by compressor × page_size (physical)
            Segment {
                label: "Compressed",
                bytes: compressed,
                role: SegmentRole::Compressed,
            },
            // File-backed pages (≈ Activity Monitor "Cached Files")
            Segment {
                label: "Cache",
                bytes: cache,
                role: SegmentRole::Cache,
            },
        ],
    }
}

fn get_page_size() -> u64 {
    Command::new("sysctl")
        .arg("-n")
        .arg("hw.pagesize")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(16384)
}

fn get_total_ram() -> u64 {
    Command::new("sysctl")
        .arg("-n")
        .arg("hw.memsize")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
}

#[derive(Default)]
struct VmStats {
    free_count: u64,
    active_count: u64,
    wire_count: u64,
    compressor_page_count: u64,
    purgeable_count: u64,
    speculative_count: u64,
    file_backed_count: u64,
}

fn get_vm_stats() -> VmStats {
    let mut stats = VmStats::default();

    let Ok(o) = Command::new("vm_stat").output() else {
        return stats;
    };
    if !o.status.success() {
        return stats;
    }

    let text = String::from_utf8_lossy(&o.stdout);
    for line in text.lines() {
        let line = line.trim();
        parse_vm_stat(line, "Pages free:", &mut stats.free_count);
        parse_vm_stat(line, "Pages active:", &mut stats.active_count);
        parse_vm_stat(line, "Pages wired down:", &mut stats.wire_count);
        parse_vm_stat(line, "Pages speculative:", &mut stats.speculative_count);
        parse_vm_stat(
            line,
            "Pages occupied by compressor:",
            &mut stats.compressor_page_count,
        );
        parse_vm_stat(line, "Pages purgeable:", &mut stats.purgeable_count);
        parse_vm_stat(line, "File-backed pages:", &mut stats.file_backed_count);
    }
    stats
}

fn parse_vm_stat(line: &str, prefix: &str, out: &mut u64) {
    if line.starts_with(prefix) {
        let num_part = line
            .trim_start_matches(prefix)
            .trim()
            .trim_end_matches('.')
            .replace(",", "");
        if let Ok(val) = num_part.parse::<u64>() {
            *out = val;
        }
    }
}

struct SwapInfo {
    total: u64,
    used: u64,
}

fn get_swap_usage() -> SwapInfo {
    let Ok(o) = Command::new("sysctl").arg("vm.swapusage").output() else {
        return SwapInfo { total: 0, used: 0 };
    };
    let text = String::from_utf8_lossy(&o.stdout);
    SwapInfo {
        total: extract_swap_field(&text, "total = "),
        used: extract_swap_field(&text, "used = "),
    }
}

fn extract_swap_field(text: &str, prefix: &str) -> u64 {
    let Some(idx) = text.find(prefix) else {
        return 0;
    };
    let rest = &text[idx + prefix.len()..];
    let val = rest.split_whitespace().next().unwrap_or("0");
    parse_size(val)
}

/// Inverse of `format_size` for tool output such as `1024.00M`. Unknown
/// values parse as 0.
fn parse_size(size_str: &str) -> u64 {
    let size_str = size_str.trim().to_uppercase();
    let (num_str, multiplier) = if size_str.ends_with('G') {
        (size_str.trim_end_matches('G'), 1024 * 1024 * 1024)
    } else if size_str.ends_with('M') {
        (size_str.trim_end_matches('M'), 1024 * 1024)
    } else if size_str.ends_with('K') {
        (size_str.trim_end_matches('K'), 1024)
    } else {
        (size_str.trim_end_matches('B'), 1)
    };
    let num: f64 = num_str.parse().unwrap_or(0.0);
    (num * multiplier as f64) as u64
}
