//! Deep memory values and their measurement states.
//!
//! A deep value is the platform's per-set memory measurement: Apple's
//! `footprint` on macOS, `Pss + SwapPss` on Linux. `total` includes
//! `swapped`. Missing is never zero: rows are `Pending`, `Unavailable`,
//! `Measured`, or (groups) `Partial`, a lower bound.

use super::format::format_size;

/// Memory of one measured PID set, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    /// The set's deep total. Includes `swapped`.
    pub total: u64,
    /// The part of `total` that is not resident: compressed or swapped on
    /// macOS, swapped on Linux.
    pub swapped: u64,
}

/// Result of measuring one PID set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetMeasurement {
    /// PIDs the measurement covers. A probe may leave out requested PIDs it
    /// cannot read, so callers compare this list with the request.
    pub pids: Vec<i32>,
    pub memory: Memory,
}

/// Deep measurement of one process, taken alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessDeep {
    /// Not measured yet.
    #[default]
    Pending,
    /// The probe could not read the process (often a root process) or the
    /// process exited. Not the same as zero.
    Unavailable,
    Measured(Memory),
}

impl ProcessDeep {
    pub fn memory(self) -> Option<Memory> {
        match self {
            Self::Measured(m) => Some(m),
            _ => None,
        }
    }
}

/// Deep measurement of a group row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupDeep {
    #[default]
    Pending,
    /// No member could be measured.
    Unavailable,
    /// Every member was measured.
    Measured(Memory),
    /// Only `measured` of `members` processes were readable. The value covers
    /// that subset: a lower bound for the whole group.
    Partial {
        memory: Memory,
        measured: usize,
        members: usize,
    },
}

impl GroupDeep {
    pub fn memory(self) -> Option<Memory> {
        match self {
            Self::Measured(m) | Self::Partial { memory: m, .. } => Some(m),
            _ => None,
        }
    }

    pub fn from_process(deep: ProcessDeep) -> Self {
        match deep {
            ProcessDeep::Pending => Self::Pending,
            ProcessDeep::Unavailable => Self::Unavailable,
            ProcessDeep::Measured(m) => Self::Measured(m),
        }
    }
}

/// Group value for additive probes (Linux PSS): the sum of the members'
/// own values. PSS charges each shared page proportionally to its mappers,
/// so the sum is the set's share and no second read is needed. Members
/// without a value make the sum a lower bound; none make it unavailable.
pub fn sum_group(members: impl IntoIterator<Item = ProcessDeep>) -> GroupDeep {
    let (mut total, mut swapped, mut measured, mut count) = (0u64, 0u64, 0usize, 0usize);
    for deep in members {
        count += 1;
        if let Some(m) = deep.memory() {
            total = total.saturating_add(m.total);
            swapped = swapped.saturating_add(m.swapped);
            measured += 1;
        }
    }
    let memory = Memory { total, swapped };
    match measured {
        0 => GroupDeep::Unavailable,
        n if n == count => GroupDeep::Measured(memory),
        n => GroupDeep::Partial {
            memory,
            measured: n,
            members: count,
        },
    }
}

/// Which deep value a cell shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Total,
    Swapped,
}

impl Metric {
    pub fn of(self, m: Memory) -> u64 {
        match self {
            Self::Total => m.total,
            Self::Swapped => m.swapped,
        }
    }
}

/// Cell text: a size, `≥size` for a partial group, `n/a` when unreadable,
/// `…` while pending.
pub fn group_cell(deep: GroupDeep, metric: Metric) -> String {
    match deep {
        GroupDeep::Pending => "…".into(),
        GroupDeep::Unavailable => "n/a".into(),
        GroupDeep::Measured(m) => format_size(metric.of(m)),
        GroupDeep::Partial { memory, .. } => format!("≥{}", format_size(metric.of(memory))),
    }
}

pub fn process_cell(deep: ProcessDeep, metric: Metric) -> String {
    group_cell(GroupDeep::from_process(deep), metric)
}

/// Canonical identity of a PID set: sorted, without duplicates.
pub type GroupKey = Vec<i32>;

pub fn group_key(pids: impl IntoIterator<Item = i32>) -> GroupKey {
    let mut key: Vec<i32> = pids.into_iter().collect();
    key.sort_unstable();
    key.dedup();
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn measured(total: u64, swapped: u64) -> ProcessDeep {
        ProcessDeep::Measured(Memory { total, swapped })
    }

    #[test]
    fn sum_group_adds_members_and_reports_coverage() {
        let all = sum_group([measured(32 * MIB, MIB), measured(32 * MIB, 0)]);
        assert_eq!(
            all,
            GroupDeep::Measured(Memory {
                total: 64 * MIB,
                swapped: MIB
            })
        );
        let some = sum_group([
            measured(10 * MIB, 0),
            ProcessDeep::Unavailable,
            ProcessDeep::Pending,
        ]);
        assert_eq!(
            some,
            GroupDeep::Partial {
                memory: Memory {
                    total: 10 * MIB,
                    swapped: 0
                },
                measured: 1,
                members: 3
            }
        );
        assert_eq!(group_cell(some, Metric::Total), "≥10.0M");
        assert_eq!(
            sum_group([ProcessDeep::Unavailable]),
            GroupDeep::Unavailable
        );
        assert_eq!(sum_group([]), GroupDeep::Unavailable);
        assert_eq!(
            sum_group([measured(0, 0)]),
            GroupDeep::Measured(Memory {
                total: 0,
                swapped: 0
            }),
            "a real zero is a value"
        );
    }
}
