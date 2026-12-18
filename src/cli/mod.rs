//! `memo --cli` and `memo --ps`: one scan, printed as text tables.

pub mod args;
pub mod report;

use crate::grouping::{GroupMode, SortColumn};
use crate::model::{GroupDeep, GroupKey, ProcessMemory};
use crate::platform;
use crate::scan::{DeepResults, ScanPipeline};
use args::Args;
use std::collections::HashMap;
use std::io::{self, Write};

pub fn run(args: Args, sort: SortColumn) -> io::Result<()> {
    let platform = platform::current();
    let labels = platform.memory.labels();
    let mut out = io::stdout().lock();

    report::write_system_memory(&mut out, &platform.system.read())?;

    writeln!(out, "Scanning processes...")?;
    let mut processes = platform.processes.collect(false);
    let mut group_measurements = HashMap::new();

    // Quick keeps its RSS-only contract. The deep scan keeps every observed
    // PID: a process the probe cannot read still belongs to its row, and the
    // row's group value decides that row's coverage.
    if args.quick {
        writeln!(out, "RSS-only process scan.")?;
        processes.retain(|p| p.rss > 0);
    } else {
        writeln!(
            out,
            "{}",
            labels
                .scan_intro
                .replace("{n}", &processes.len().to_string())
        )?;
        out.flush()?;
        let mode = (!args.ps).then(|| args.group_mode());
        group_measurements = measure(&mut processes, mode, &ScanPipeline::current());
    }

    report::write_process_table(
        &mut out,
        &args,
        sort,
        processes,
        &group_measurements,
        labels,
    )
}

/// Measure every process alone, then, when `mode` is set, each multi-process
/// group of that mode over all of its members.
fn measure(
    processes: &mut [ProcessMemory],
    mode: Option<GroupMode>,
    pipeline: &ScanPipeline<'_>,
) -> HashMap<GroupKey, GroupDeep> {
    let mut results = DeepResults::default();
    let modes: Vec<GroupMode> = mode.into_iter().collect();
    pipeline.measure(0, processes, &modes, &mut |event| results.record(event));
    results.apply(processes);
    results.groups
}

#[cfg(test)]
mod tests;
