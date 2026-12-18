//! The scan pipeline: collect processes, measure each alone, then measure
//! every multi-process group. CLI and TUI both run it; results arrive as
//! `ScanEvent`s through a sink (TUI: a channel; CLI: collected maps).
//!
//! A process row uses one probe call for that PID alone. With `Measured`
//! semantics (Apple `footprint`) a group row with several processes uses one
//! call for exactly the group's PIDs, so memory shared inside the group
//! counts once; values are never added across processes and never depend on
//! how PIDs happen to be batched. With `Additive` semantics (Linux PSS) a
//! group is the sum of its members' values, which already split shared pages.

pub mod pool;

use crate::grouping::{GroupMode, Grouper};
use crate::model::{
    GroupDeep, GroupKey, ProcessDeep, ProcessMemory, SetMeasurement, SystemMemory, group_key,
    memory::sum_group,
};
use crate::platform::{MemoryProbe, Platform, SetSemantics};
use pool::run_pool;
use std::collections::HashMap;
use std::thread;
use std::time::{Duration, Instant};

/// Measures one PID set. Production code uses the platform probe.
pub type Measurer<'a> = dyn Fn(&[i32]) -> anyhow::Result<SetMeasurement> + Sync + 'a;

/// Concurrent probe calls for per-process measurements. Each call is
/// small, so this uses every available core.
pub fn process_jobs() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get())
}

/// Concurrent group calls. Apple's tool already spreads one large set over
/// several cores, so a few calls at once are enough.
pub const GROUP_JOBS: usize = 2;

/// Measure each PID alone. `on_result` runs on the calling thread in
/// completion order.
pub fn measure_processes(
    pids: &[i32],
    jobs: usize,
    measure: &Measurer<'_>,
    mut on_result: impl FnMut(i32, ProcessDeep),
) {
    run_pool(
        pids,
        jobs,
        |&pid| measure_process(pid, measure),
        |&pid, deep| on_result(pid, deep),
    );
}

fn measure_process(pid: i32, measure: &Measurer<'_>) -> ProcessDeep {
    match measure(&[pid]) {
        Ok(set) if set.pids == [pid] => ProcessDeep::Measured(set.memory),
        _ => ProcessDeep::Unavailable,
    }
}

/// Measure each group in `groups` (keys from `group_key`) as one PID set.
pub fn measure_groups(
    groups: &[GroupKey],
    jobs: usize,
    measure: &Measurer<'_>,
    mut on_result: impl FnMut(&GroupKey, GroupDeep),
) {
    run_pool(
        groups,
        jobs,
        |key| measure_group(key, measure),
        |key, deep| on_result(key, deep),
    );
}

/// One call over every member, including members that could not be read
/// alone. The probe returns the readable subset, so coverage comes from the
/// PIDs in this call's output: all members is `Measured`, some is `Partial`,
/// none (or a failed call) is `Unavailable`.
pub fn measure_group(members: &[i32], measure: &Measurer<'_>) -> GroupDeep {
    let members = group_key(members.iter().copied());
    if members.is_empty() {
        return GroupDeep::Unavailable;
    }
    let Ok(set) = measure(&members) else {
        return GroupDeep::Unavailable;
    };
    let measured = set
        .pids
        .iter()
        .filter(|pid| members.binary_search(pid).is_ok())
        .count();
    match measured {
        0 => GroupDeep::Unavailable,
        n if n == members.len() => GroupDeep::Measured(set.memory),
        n => GroupDeep::Partial {
            memory: set.memory,
            measured: n,
            members: members.len(),
        },
    }
}

/// Scan events carry the scan id; the TUI drops events from an older scan.
#[derive(Debug)]
pub enum ScanEvent {
    SystemMemory(SystemMemory),
    Processes(u64, Vec<ProcessMemory>),
    Progress(u64, DeepProgress),
    ProcessDeep(u64, Vec<(i32, ProcessDeep)>, DeepProgress),
    GroupDeep(u64, GroupKey, GroupDeep, DeepProgress),
    Done(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeepProgress {
    pub phase: DeepPhase,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeepPhase {
    Processes,
    Groups,
}

/// Per-process results are streamed in batches of this size, or sooner
/// after `BATCH_INTERVAL`.
const BATCH_SIZE: usize = 64;
const BATCH_INTERVAL: Duration = Duration::from_millis(250);

/// Deep results of one scan, keyed for `AppGroup::resolve_deep`.
#[derive(Debug, Default)]
pub struct DeepResults {
    pub processes: HashMap<i32, ProcessDeep>,
    pub groups: HashMap<GroupKey, GroupDeep>,
}

impl DeepResults {
    /// Collect results from events (the CLI's sink).
    pub fn record(&mut self, event: ScanEvent) {
        match event {
            ScanEvent::ProcessDeep(_, batch, _) => self.processes.extend(batch),
            ScanEvent::GroupDeep(_, key, deep, _) => {
                self.groups.insert(key, deep);
            }
            _ => {}
        }
    }

    /// Set each process's own value; unmeasured PIDs are unavailable.
    pub fn apply(&self, processes: &mut [ProcessMemory]) {
        for p in processes {
            p.deep = self
                .processes
                .get(&p.pid)
                .copied()
                .unwrap_or(ProcessDeep::Unavailable);
        }
    }
}

/// Collect → per-process deep → group deep.
pub struct ScanPipeline<'a> {
    pub probe: &'a dyn MemoryProbe,
    pub grouper: Grouper,
    pub process_jobs: usize,
    pub group_jobs: usize,
}

impl ScanPipeline<'static> {
    /// The running platform's probe and grouping.
    pub fn current() -> Self {
        Self::new(crate::platform::current().memory, Grouper::current())
    }
}

impl<'a> ScanPipeline<'a> {
    pub fn new(probe: &'a dyn MemoryProbe, grouper: Grouper) -> Self {
        Self {
            probe,
            grouper,
            process_jobs: process_jobs(),
            group_jobs: GROUP_JOBS,
        }
    }

    /// Full background scan for the TUI: system memory, the process list,
    /// then deep values for `mode` first and the other mode after, so a view
    /// switch needs no new scan.
    pub fn run(
        &self,
        platform: &Platform,
        scan_id: u64,
        mode: GroupMode,
        sink: &mut dyn FnMut(ScanEvent),
    ) {
        sink(ScanEvent::SystemMemory(platform.system.read()));
        // Later phases use this same list, so group PID sets match the rows
        // the TUI builds from it.
        let processes = platform.processes.collect(true);
        sink(ScanEvent::Processes(scan_id, processes.clone()));
        self.measure(scan_id, &processes, &[mode, mode.other()], sink);
        sink(ScanEvent::Done(scan_id));
    }

    /// Measure every process alone, streamed in batches, then every
    /// multi-process group of `modes` once.
    pub fn measure(
        &self,
        scan_id: u64,
        processes: &[ProcessMemory],
        modes: &[GroupMode],
        sink: &mut dyn FnMut(ScanEvent),
    ) {
        let measure = |pids: &[i32]| self.probe.measure_set(pids);
        let progress = |phase, done, total| DeepProgress { phase, done, total };

        // 1. Each process alone.
        let pids: Vec<i32> = processes.iter().map(|p| p.pid).collect();
        sink(ScanEvent::Progress(
            scan_id,
            progress(DeepPhase::Processes, 0, pids.len()),
        ));
        let mut standalone = HashMap::new();
        let mut batch = Vec::new();
        let mut last_sent = Instant::now();
        measure_processes(&pids, self.process_jobs, &measure, |pid, d| {
            standalone.insert(pid, d);
            batch.push((pid, d));
            if batch.len() >= BATCH_SIZE
                || last_sent.elapsed() >= BATCH_INTERVAL
                || standalone.len() == pids.len()
            {
                let done = progress(DeepPhase::Processes, standalone.len(), pids.len());
                sink(ScanEvent::ProcessDeep(
                    scan_id,
                    std::mem::take(&mut batch),
                    done,
                ));
                last_sent = Instant::now();
            }
        });

        // 2. Each multi-process group.
        if modes.is_empty() {
            return;
        }
        let keys = self.grouper.multi_process_keys(processes, modes);
        sink(ScanEvent::Progress(
            scan_id,
            progress(DeepPhase::Groups, 0, keys.len()),
        ));
        let mut done = 0;
        let mut deliver = |key: &GroupKey, d| {
            done += 1;
            sink(ScanEvent::GroupDeep(
                scan_id,
                key.clone(),
                d,
                progress(DeepPhase::Groups, done, keys.len()),
            ));
        };
        match self.probe.semantics() {
            SetSemantics::Measured => {
                measure_groups(&keys, self.group_jobs, &measure, deliver);
            }
            SetSemantics::Additive => {
                for key in &keys {
                    let members = key.iter().map(|pid| {
                        standalone
                            .get(pid)
                            .copied()
                            .unwrap_or(ProcessDeep::Unavailable)
                    });
                    deliver(key, sum_group(members));
                }
            }
        }
    }
}

/// A probe backed by a closure, for tests.
#[cfg(test)]
pub struct FnProbe<F> {
    read: F,
    semantics: SetSemantics,
}

#[cfg(test)]
impl<F> FnProbe<F> {
    pub fn new(read: F, semantics: SetSemantics) -> Self {
        Self { read, semantics }
    }
}

#[cfg(test)]
impl<F: Fn(&[i32]) -> anyhow::Result<SetMeasurement> + Sync> MemoryProbe for FnProbe<F> {
    fn measure_set(&self, pids: &[i32]) -> anyhow::Result<SetMeasurement> {
        (self.read)(pids)
    }

    fn semantics(&self) -> SetSemantics {
        self.semantics
    }

    fn labels(&self) -> &'static crate::platform::MetricLabels {
        &crate::platform::labels::FOOTPRINT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::memory::{Memory, Metric, group_cell, process_cell};
    use std::sync::Mutex;

    const MIB: u64 = 1024 * 1024;

    fn mem(total: u64, swapped: u64) -> Memory {
        Memory { total, swapped }
    }

    /// Fake `footprint`: each PID owns 10 MiB privately (4 MiB compressed);
    /// PIDs 1 and 2 also share one 32 MiB region (20 MiB compressed).
    /// PID 9 is unreadable. PID 7 fails alone but is readable in a larger
    /// set (a transient failure). Records every requested set.
    struct Fake {
        calls: Mutex<Vec<Vec<i32>>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
            }
        }

        fn measure(&self, pids: &[i32]) -> anyhow::Result<SetMeasurement> {
            self.calls.lock().unwrap().push(pids.to_vec());
            let readable: Vec<i32> = pids
                .iter()
                .copied()
                .filter(|p| *p != 9 && !(*p == 7 && pids.len() == 1))
                .collect();
            if readable.is_empty() {
                anyhow::bail!("exit 66");
            }
            let mut m = mem(
                10 * MIB * readable.len() as u64,
                4 * MIB * readable.len() as u64,
            );
            if readable.contains(&1) || readable.contains(&2) {
                m.total += 32 * MIB;
                m.swapped += 20 * MIB;
            }
            Ok(SetMeasurement {
                pids: group_key(readable),
                memory: m,
            })
        }

        fn group(&self, members: &[i32]) -> GroupDeep {
            measure_group(members, &|p| self.measure(p))
        }

        fn last_call(&self) -> Vec<i32> {
            self.calls.lock().unwrap().last().unwrap().clone()
        }
    }

    fn standalone(fake: &Fake, pids: &[i32]) -> HashMap<i32, ProcessDeep> {
        let mut out = HashMap::new();
        measure_processes(pids, 3, &|p| fake.measure(p), |pid, d| {
            out.insert(pid, d);
        });
        out
    }

    #[test]
    fn shared_memory_counts_once_per_group_and_fully_per_process() {
        let fake = Fake::new();
        let alone = standalone(&fake, &[1, 2, 3]);
        // Each sharer alone carries the whole shared region.
        assert_eq!(alone[&1], ProcessDeep::Measured(mem(42 * MIB, 24 * MIB)));
        assert_eq!(alone[&2], ProcessDeep::Measured(mem(42 * MIB, 24 * MIB)));
        assert_eq!(alone[&3], ProcessDeep::Measured(mem(10 * MIB, 4 * MIB)));

        // 10 + 10 private + 32 shared once, not 42 + 42.
        assert_eq!(
            fake.group(&[2, 1]),
            GroupDeep::Measured(mem(52 * MIB, 28 * MIB))
        );
        assert_eq!(fake.last_call(), vec![1, 2], "one call, exact members");
    }

    #[test]
    fn group_value_is_independent_of_other_processes_and_order() {
        let fake = Fake::new();
        standalone(&fake, &[1, 2, 3, 4, 5]);
        assert_eq!(fake.group(&[1, 2]), fake.group(&[2, 1, 2]));
        let calls = fake.calls.lock().unwrap();
        assert!(
            calls
                .iter()
                .filter(|c| c.len() > 1)
                .all(|c| c == &vec![1, 2]),
            "group calls contain only the group: {calls:?}"
        );
        assert!(
            calls.iter().filter(|c| c.len() == 1).count() == 5,
            "one call per process"
        );
    }

    #[test]
    fn the_group_call_requests_every_member_even_unreadable_ones() {
        let fake = Fake::new();
        let alone = standalone(&fake, &[1, 2, 7, 9]);
        assert_eq!(alone[&7], ProcessDeep::Unavailable);
        assert_eq!(alone[&9], ProcessDeep::Unavailable);

        // Unavailable alone, read in the group call: the row is complete.
        assert_eq!(
            fake.group(&[3, 7]),
            GroupDeep::Measured(mem(20 * MIB, 8 * MIB))
        );
        assert_eq!(fake.last_call(), vec![3, 7]);

        // A member missing from the group output makes a lower bound.
        let partial = fake.group(&[1, 2, 9]);
        assert_eq!(
            fake.last_call(),
            vec![1, 2, 9],
            "unreadable members are still requested"
        );
        assert_eq!(
            partial,
            GroupDeep::Partial {
                memory: mem(52 * MIB, 28 * MIB),
                measured: 2,
                members: 3
            }
        );
        assert_eq!(group_cell(partial, Metric::Total), "≥52.0M");
        assert_eq!(
            fake.group(&[3, 9]),
            GroupDeep::Partial {
                memory: mem(10 * MIB, 4 * MIB),
                measured: 1,
                members: 2
            }
        );

        // Nothing readable: footprint exits 66.
        let none = fake.group(&[9]);
        assert_eq!(none, GroupDeep::Unavailable);
        assert_eq!(group_cell(none, Metric::Total), "n/a");
        assert_eq!(process_cell(ProcessDeep::Pending, Metric::Total), "…");
    }

    #[test]
    fn coverage_comes_from_the_group_output_not_earlier_calls() {
        // A process can exit between its own call and the group call.
        let deep = measure_group(&[1, 2], &|_| {
            Ok(SetMeasurement {
                pids: vec![1],
                memory: mem(5, 1),
            })
        });
        assert_eq!(
            deep,
            GroupDeep::Partial {
                memory: mem(5, 1),
                measured: 1,
                members: 2
            }
        );
        let empty = measure_group(&[1, 2], &|_| {
            Ok(SetMeasurement {
                pids: vec![],
                memory: mem(0, 0),
            })
        });
        assert_eq!(empty, GroupDeep::Unavailable);
        let failed = measure_group(&[1, 2], &|_| anyhow::bail!("footprint failed"));
        assert_eq!(failed, GroupDeep::Unavailable);
    }

    #[test]
    fn real_zero_is_a_measurement() {
        let deep = measure_group(&[4, 5], &|pids| {
            Ok(SetMeasurement {
                pids: pids.to_vec(),
                memory: mem(0, 0),
            })
        });
        assert_eq!(deep, GroupDeep::Measured(mem(0, 0)));
        assert_eq!(group_cell(deep, Metric::Swapped), "0B");
    }
}
