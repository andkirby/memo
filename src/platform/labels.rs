//! Metric labels per probe. Plain data, compiled on every OS so renderers
//! can be tested against either set.

use super::MetricLabels;

/// Apple `footprint` (macOS).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub static FOOTPRINT: MetricLabels = MetricLabels {
    total_header: "FOOTPRINT",
    swapped_header: "COMPRESSED OR SWAPPED",
    swapped_short: "CMP/SWP",
    total_name: "Footprint",
    swapped_name: "Compressed or swapped",
    source: "footprint",
    read: "footprint read",
    scan_intro: "Measuring {n} processes with footprint: one call per process, \
        then one per multi-process row...",
    ps_notes: &[
        "COMPRESSED OR SWAPPED and FOOTPRINT measure each process alone; \
        memory shared with other processes is included in each.",
        "n/a: footprint could not read the process (root processes need sudo).",
    ],
    group_notes: &[
        "COMPRESSED OR SWAPPED and FOOTPRINT: one footprint call over all of a row's \
        processes; memory shared inside the row counts once.",
        "≥: lower bound, that call could not read some processes in the row. \
        n/a: it read none. \"footprint read\" counts processes measured alone.",
    ],
    detail_note: "Footprint includes memory shared with other processes. A group row counts it once, \
                 so it can be less than the sum of its processes.",
    quick_help: "RSS-only process scan (requires --cli, skips footprint)",
    sort_help: "Sort by total (default: Apple footprint), rss, swap (compressed or swapped), \
        or name. `footprint` is accepted for total. With --quick, use rss (default) or name",
};

/// `Pss + SwapPss` from smaps_rollup (Linux).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub static PSS: MetricLabels = MetricLabels {
    total_header: "PSS+SWAP",
    swapped_header: "SWAPPED",
    swapped_short: "SWAP",
    total_name: "PSS + swap",
    swapped_name: "Swapped (SwapPss)",
    source: "smaps_rollup",
    read: "PSS read",
    scan_intro: "Reading PSS for {n} processes from /proc/<pid>/smaps_rollup, \
        then adding up multi-process rows...",
    ps_notes: &[
        "SWAPPED is SwapPss and PSS+SWAP is Pss + SwapPss of each process alone; \
        pages shared with other processes are split evenly among the processes that map them.",
        "n/a: smaps_rollup could not be read (other users' processes need root).",
    ],
    group_notes: &[
        "SWAPPED and PSS+SWAP: the sum over a row's processes. PSS splits shared pages \
        among their mappers, so a row holds its share of pages it shares with other rows.",
        "≥: lower bound, some processes in the row could not be read. \
        n/a: none could. \"PSS read\" counts processes read.",
    ],
    detail_note: "PSS charges each shared page in equal parts to the processes that map it. \
                 A group row adds up its processes' shares.",
    quick_help: "RSS-only process scan (requires --cli, skips the PSS read)",
    sort_help: "Sort by total (default: PSS + SwapPss), rss, swap (SwapPss), or name. \
        `footprint` is accepted for total. With --quick, use rss (default) or name",
};
