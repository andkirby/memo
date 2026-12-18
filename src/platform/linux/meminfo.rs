//! System memory from `/proc/meminfo`.
//!
//! used     = MemTotal − MemAvailable
//! Apps     = AnonPages
//! Kernel   = SUnreclaim (Slab − SReclaimable) + KernelStack + PageTables
//! Compressed = Zswap (pool size; only when the kernel reports it)
//! Shared   = Shmem (tmpfs, shared anonymous memory)
//! Cache    = Cached + Buffers + SReclaimable − Shmem
//! Swap     = SwapTotal, SwapTotal − SwapFree

use super::smaps::parse_kib;
use crate::model::{Segment, SegmentRole, SystemMemory};
use crate::platform::SystemMemorySource;
use std::collections::HashMap;

pub struct MemInfo;

impl SystemMemorySource for MemInfo {
    fn read(&self) -> SystemMemory {
        parse_meminfo(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default())
    }
}

pub fn parse_meminfo(text: &str) -> SystemMemory {
    let fields: HashMap<&str, u64> = text
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            Some((key.trim(), parse_kib(value)?))
        })
        .collect();
    let get = |key: &str| fields.get(key).copied().unwrap_or(0);

    let total = get("MemTotal");
    let available = fields
        .get("MemAvailable")
        .copied()
        .unwrap_or_else(|| get("MemFree") + get("Buffers") + get("Cached"));
    let unreclaimable_slab = fields
        .get("SUnreclaim")
        .copied()
        .unwrap_or_else(|| get("Slab").saturating_sub(get("SReclaimable")));
    let shared = get("Shmem");
    let cache = (get("Cached") + get("Buffers") + get("SReclaimable")).saturating_sub(shared);

    let segment = |label, bytes, role| Segment { label, bytes, role };
    let mut segments = vec![
        segment("Apps", get("AnonPages"), SegmentRole::Apps),
        segment(
            "Kernel",
            unreclaimable_slab + get("KernelStack") + get("PageTables"),
            SegmentRole::Kernel,
        ),
    ];
    if let Some(&zswap) = fields.get("Zswap") {
        segments.push(segment("Compressed", zswap, SegmentRole::Compressed));
    }
    segments.push(segment("Shared", shared, SegmentRole::Shared));
    segments.push(segment("Cache", cache, SegmentRole::Cache));

    let swap_total = get("SwapTotal");
    let used = total.saturating_sub(available);
    SystemMemory {
        total,
        used,
        gauge: used,
        swap_label: "Swap",
        swap_total,
        swap_used: swap_total.saturating_sub(get("SwapFree")),
        segments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIB: u64 = 1024;

    #[test]
    fn meminfo_segments_and_swap() {
        let m = parse_meminfo(
            "MemTotal:       32000000 kB
MemFree:         1000000 kB
MemAvailable:    8000000 kB
Buffers:          300000 kB
Cached:          8000000 kB
SwapCached:        10000 kB
SwapTotal:      16000000 kB
SwapFree:       11000000 kB
Zswap:             50000 kB
AnonPages:      20000000 kB
Shmem:            600000 kB
Slab:            1400000 kB
SReclaimable:     800000 kB
SUnreclaim:       600000 kB
KernelStack:       40000 kB
PageTables:       170000 kB
HugePages_Total:       0
",
        );
        assert_eq!(m.total, 32_000_000 * KIB);
        assert_eq!(m.used, 24_000_000 * KIB);
        assert_eq!(m.gauge, m.used, "cache is not pressure");
        assert_eq!(m.swap_label, "Swap");
        assert_eq!(m.swap_total, 16_000_000 * KIB);
        assert_eq!(m.swap_used, 5_000_000 * KIB);
        let seg: Vec<(&str, u64)> = m
            .segments
            .iter()
            .map(|s| (s.label, s.bytes / KIB))
            .collect();
        assert_eq!(
            seg,
            [
                ("Apps", 20_000_000),
                ("Kernel", 810_000),
                ("Compressed", 50_000),
                ("Shared", 600_000),
                ("Cache", 8_500_000),
            ]
        );
    }

    #[test]
    fn missing_optional_fields_fall_back() {
        let m = parse_meminfo(
            "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 250 kB\n\
             Slab: 30 kB\nSReclaimable: 10 kB\n",
        );
        assert_eq!(
            m.used,
            600 * KIB,
            "no MemAvailable: free + buffers + cached"
        );
        assert_eq!(m.segments[1].bytes, 20 * KIB, "Slab − SReclaimable");
        assert!(
            m.segments.iter().all(|s| s.label != "Compressed"),
            "no Zswap line, no segment"
        );
        assert_eq!((m.swap_total, m.swap_used), (0, 0));
        assert_eq!(parse_meminfo("").total, 0);
    }
}
