//! Text tables for `--cli` and `--ps`.

use super::args::Args;
use crate::grouping::{GroupMode, Grouper, SortColumn};
use crate::model::memory::group_cell;
use crate::model::{GroupDeep, GroupKey, Metric, ProcessMemory, SystemMemory, format_size};
use crate::platform::MetricLabels;
use std::collections::HashMap;
use std::io::{self, Write};

pub fn write_system_memory(out: &mut impl Write, sys_mem: &SystemMemory) -> io::Result<()> {
    writeln!(out, "━━━ System Memory ━━━")?;
    writeln!(
        out,
        "RAM:    {} / {} ({:.1}%)",
        format_size(sys_mem.used),
        format_size(sys_mem.total),
        sys_mem.used_pct()
    )?;
    writeln!(
        out,
        "{}: {} / {} ({:.1}%)",
        sys_mem.swap_label,
        format_size(sys_mem.swap_used),
        format_size(sys_mem.swap_total),
        sys_mem.swap_pct()
    )?;
    let segments: Vec<String> = sys_mem
        .segments
        .iter()
        .map(|s| format!("{}: {}", s.label, format_size(s.bytes)))
        .collect();
    writeln!(out, "  {}", segments.join("  "))?;
    writeln!(out)?;
    Ok(())
}

pub fn write_process_table(
    out: &mut impl Write,
    args: &Args,
    sort: SortColumn,
    processes: Vec<ProcessMemory>,
    group_measurements: &HashMap<GroupKey, GroupDeep>,
    labels: &MetricLabels,
) -> io::Result<()> {
    write_process_table_with(
        out,
        args,
        sort,
        processes,
        group_measurements,
        labels,
        &Grouper::current(),
    )
}

pub fn write_process_table_with(
    out: &mut impl Write,
    args: &Args,
    sort: SortColumn,
    mut processes: Vec<ProcessMemory>,
    group_measurements: &HashMap<GroupKey, GroupDeep>,
    labels: &MetricLabels,
    grouper: &Grouper,
) -> io::Result<()> {
    let descending = sort != SortColumn::Name;
    let extra_columns = if args.quick {
        String::new()
    } else {
        format!(" {:<21} {}", labels.swapped_header, labels.total_header)
    };
    if args.ps {
        processes.sort_by(|a, b| {
            sort.compare_processes(a, b, descending)
                .then_with(|| a.pid.cmp(&b.pid))
        });
        writeln!(
            out,
            "{:<8} {:<35} {:<12}{}",
            "PID", "NAME", "RSS", extra_columns
        )?;
        writeln!(out, "{}", "─".repeat(if args.quick { 57 } else { 92 }))?;
        for p in &processes {
            write!(
                out,
                "{:<8} {:<35} {:<12}",
                p.pid,
                truncate(&p.name, 35),
                format_size(p.rss)
            )?;
            write_deep_scan_columns(out, args.quick, GroupDeep::from_process(p.deep))?;
        }
        if !args.quick {
            writeln!(out)?;
            let (measured, unavailable) = coverage(&processes);
            writeln!(
                out,
                "{} processes • {} {} • unavailable {}",
                processes.len(),
                labels.read,
                measured,
                unavailable
            )?;
            for note in labels.ps_notes {
                writeln!(out, "{note}")?;
            }
        }
    } else {
        let mode = args.group_mode();
        let mut groups = grouper.group(&processes, mode);
        for g in &mut groups {
            g.resolve_deep(group_measurements, true);
        }
        groups.sort_by(|a, b| sort.compare_groups(a, b, descending));
        let total_procs: usize = groups.iter().map(|g| g.processes.len()).sum();
        let (noun, noun_pl) = match mode {
            GroupMode::Project => ("PROJECT", "projects"),
            GroupMode::App => ("APP", "apps"),
        };

        writeln!(
            out,
            "{:<30} {:<7} {:<24} {:<12}{}",
            noun, "PROCS", "BREAKDOWN", "RSS SUM", extra_columns
        )?;
        writeln!(out, "{}", "─".repeat(if args.quick { 76 } else { 112 }))?;
        for g in &groups {
            write!(
                out,
                "{:<30} {:<7} {:<24} {:<12}",
                truncate(&g.name, 30),
                g.processes.len(),
                truncate(&grouper.bridge(g, mode), 24),
                format_size(g.total_rss)
            )?;
            write_deep_scan_columns(out, args.quick, g.deep)?;
        }

        writeln!(out)?;
        let sum_rss: u64 = groups.iter().map(|g| g.total_rss).sum();
        write!(
            out,
            "{} {} • {} processes • {} RSS sum",
            groups.len(),
            noun_pl,
            total_procs,
            format_size(sum_rss),
        )?;
        if !args.quick {
            let (measured, unavailable) = coverage(&processes);
            write!(
                out,
                " • {} {} • unavailable {}",
                labels.read, measured, unavailable
            )?;
            let partial = groups
                .iter()
                .filter(|g| matches!(g.deep, GroupDeep::Partial { .. }))
                .count();
            let missing = groups
                .iter()
                .filter(|g| g.deep == GroupDeep::Unavailable)
                .count();
            writeln!(out)?;
            write!(
                out,
                "Rows: {} complete • {} lower bound (≥) • {} n/a",
                groups.len() - partial - missing,
                partial,
                missing
            )?;
        }
        writeln!(out)?;
        writeln!(
            out,
            "RSS SUM adds member RSS, so pages shared by members count once per process."
        )?;
        if !args.quick {
            for note in labels.group_notes {
                writeln!(out, "{note}")?;
            }
        }
    }
    Ok(())
}

fn coverage(processes: &[ProcessMemory]) -> (usize, usize) {
    let measured = processes
        .iter()
        .filter(|p| p.deep.memory().is_some())
        .count();
    (measured, processes.len() - measured)
}

fn write_deep_scan_columns(out: &mut impl Write, quick: bool, deep: GroupDeep) -> io::Result<()> {
    if !quick {
        write!(
            out,
            " {:<21} {:<12}",
            group_cell(deep, Metric::Swapped),
            group_cell(deep, Metric::Total)
        )?;
    }
    writeln!(out)
}

/// Clip to `max` bytes with a trailing ellipsis, on a character boundary.
fn truncate(s: &str, max: usize) -> String {
    if s.len() > max {
        let mut end = max - 1;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &s[..end])
    } else {
        s.to_string()
    }
}
