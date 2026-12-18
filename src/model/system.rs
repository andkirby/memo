//! System-wide memory, as a used total plus labelled segments.
//!
//! Each platform fills its own segments (macOS: App, Wired, Compressed,
//! Cache; Linux: Apps, Kernel, Shared, Cache, Compressed). Renderers show
//! segments in order, and pick colors by role.

/// What a segment stands for; decides its color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentRole {
    /// Process memory (macOS App, Linux anonymous pages).
    Apps,
    /// Memory the kernel holds (macOS wired, Linux slab/stacks/page tables).
    Kernel,
    /// Compressed memory (macOS compressor, Linux zswap pool).
    Compressed,
    /// Reclaimable file cache.
    Cache,
    /// Shared memory and tmpfs (Linux `Shmem`).
    #[allow(dead_code)] // not every platform reports every role
    Shared,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub label: &'static str,
    pub bytes: u64,
    pub role: SegmentRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemMemory {
    pub total: u64,
    pub used: u64,
    /// Bytes the TUI's Mem percentage and its warning colors reflect. macOS
    /// counts every segment, cache included; Linux uses `used`, so
    /// reclaimable cache does not read as pressure.
    pub gauge: u64,
    /// "Disk swap" on macOS, "Swap" on Linux.
    pub swap_label: &'static str,
    pub swap_total: u64,
    pub swap_used: u64,
    pub segments: Vec<Segment>,
}

impl SystemMemory {
    pub fn used_pct(&self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        (self.used as f64 / self.total as f64) * 100.0
    }

    pub fn swap_pct(&self) -> f64 {
        if self.swap_total == 0 {
            return 0.0;
        }
        (self.swap_used as f64 / self.swap_total as f64) * 100.0
    }
}
