use super::args::Args;
use super::measure;
use super::report::{write_process_table, write_system_memory};
use crate::grouping::{GroupMode, Grouper};
use crate::model::{
    GroupDeep, Memory, ProcessDeep, ProcessMemory, Segment, SegmentRole, SetMeasurement,
    SystemMemory,
};
use crate::platform::labels::{FOOTPRINT, PSS};
use crate::platform::{MetricLabels, SetSemantics};
use crate::scan::{FnProbe, ScanPipeline};
use clap::{Parser, error::ErrorKind};
use std::collections::HashMap;

const MIB: u64 = 1024 * 1024;

fn measured(total: u64, swapped: u64) -> ProcessDeep {
    ProcessDeep::Measured(Memory { total, swapped })
}

fn report(
    flags: &[&str],
    processes: Vec<ProcessMemory>,
    groups: &HashMap<Vec<i32>, GroupDeep>,
) -> String {
    report_with(flags, processes, groups, &FOOTPRINT)
}

fn report_with(
    flags: &[&str],
    processes: Vec<ProcessMemory>,
    groups: &HashMap<Vec<i32>, GroupDeep>,
    labels: &MetricLabels,
) -> String {
    let args = Args::try_parse_from(["memo"].iter().chain(flags)).unwrap();
    let mut out = Vec::new();
    write_process_table(
        &mut out,
        &args,
        args.sort_column().unwrap(),
        processes,
        groups,
        labels,
    )
    .unwrap();
    String::from_utf8(out).unwrap()
}

fn macos_system(swap_used: u64) -> SystemMemory {
    let segment = |label, bytes, role| Segment { label, bytes, role };
    SystemMemory {
        total: 1024 * MIB,
        used: 600 * MIB,
        gauge: 3 * MIB,
        swap_label: "Disk swap",
        swap_total: 1024 * MIB,
        swap_used,
        segments: vec![
            segment("App", 0, SegmentRole::Apps),
            segment("Wired", 0, SegmentRole::Kernel),
            segment("Compressed", 3 * MIB, SegmentRole::Compressed),
            segment("Cache", 0, SegmentRole::Cache),
        ],
    }
}

fn row<'a>(report: &'a str, name: &str) -> Vec<&'a str> {
    report
        .lines()
        .find(|line| line.starts_with(name) || line.contains(&format!(" {name} ")))
        .unwrap_or_else(|| panic!("no row {name} in {report}"))
        .split_whitespace()
        .collect()
}

#[test]
fn cli_keeps_process_counter_separate_from_disk_swap() {
    // footprint uses the "swapped" key for compressed pages even when disk
    // swap is zero (see `footprint::parse_set`).
    let mut process = ProcessMemory::new(42, "memo-fixture".into(), 8 * MIB);
    process.deep = measured(11 * MIB, 3 * MIB);

    for flags in [["--cli"], ["--ps"]] {
        for (swap_used, disk_label) in [(0, "0B"), (512 * MIB, "512.0M")] {
            let system = macos_system(swap_used);
            let mut out = Vec::new();
            write_system_memory(&mut out, &system).unwrap();
            let text = String::from_utf8(out).unwrap()
                + &report(&flags, vec![process.clone()], &HashMap::new());
            assert!(text.contains(&format!("Disk swap: {disk_label} / 1.0G")));
            assert!(text.contains("COMPRESSED OR SWAPPED FOOTPRINT"), "{text}");
            assert!(
                row(&text, "memo-fixture").ends_with(&["8.0M", "3.0M", "11.0M"]),
                "{text}"
            );
            assert!(!text.contains("unaccounted"));
            assert!(!text.contains("(system:"));
        }
    }
}

#[test]
fn grouped_rows_use_the_group_measurement_not_member_sums() {
    // Two processes that each measure 42 MiB alone because they share a
    // 32 MiB region. Apple's call over both returns 52 MiB.
    let opera = |pid, name: &str| {
        let mut p = ProcessMemory::new(pid, name.into(), 30 * MIB);
        p.deep = measured(42 * MIB, 24 * MIB);
        p
    };
    let mut daemon = ProcessMemory::new(3, "rootd".into(), 5 * MIB);
    daemon.deep = ProcessDeep::Unavailable;
    let mut helper = ProcessMemory::new(5, "Slack Helper".into(), 2 * MIB);
    helper.deep = ProcessDeep::Unavailable;
    let mut slack = ProcessMemory::new(4, "Slack".into(), 9 * MIB);
    slack.deep = measured(20 * MIB, 0);
    let processes = vec![
        opera(1, "Opera"),
        opera(2, "Opera Helper (Renderer)"),
        daemon,
        slack,
        helper,
    ];
    let groups = HashMap::from([
        (
            vec![1, 2],
            GroupDeep::Measured(Memory {
                total: 52 * MIB,
                swapped: 28 * MIB,
            }),
        ),
        (
            vec![4, 5],
            GroupDeep::Partial {
                memory: Memory {
                    total: 20 * MIB,
                    swapped: 0,
                },
                measured: 1,
                members: 2,
            },
        ),
    ]);

    let text = report(&["--cli"], processes.clone(), &groups);
    assert!(
        row(&text, "Opera").ends_with(&["60.0M", "28.0M", "52.0M"]),
        "{text}"
    );
    assert!(
        row(&text, "Slack").ends_with(&["11.0M", "≥0B", "≥20.0M"]),
        "partial: {text}"
    );
    assert!(
        row(&text, "rootd").ends_with(&["5.0M", "n/a", "n/a"]),
        "unavailable, not zero: {text}"
    );
    let names: Vec<_> = text
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|n| ["Opera", "Slack", "rootd"].contains(n))
        .collect();
    assert_eq!(
        names,
        ["Opera", "Slack", "rootd"],
        "footprint order, unreadable last"
    );
    assert!(text.contains("RSS SUM"), "{text}");
    assert!(text.contains("footprint read 3 • unavailable 2"), "{text}");

    // A multi-process row whose measurement is missing is not shown as a sum.
    let text = report(&["--cli"], processes.clone(), &HashMap::new());
    assert!(
        row(&text, "Opera").ends_with(&["60.0M", "n/a", "n/a"]),
        "{text}"
    );

    // Ungrouped rows show each process alone.
    let text = report(&["--ps"], processes, &groups);
    assert!(
        row(&text, "Opera").ends_with(&["30.0M", "24.0M", "42.0M"]),
        "{text}"
    );
    assert!(
        row(&text, "rootd").ends_with(&["5.0M", "n/a", "n/a"]),
        "{text}"
    );
}

#[test]
fn cli_rows_keep_unreadable_members_and_take_coverage_from_the_group_call() {
    // PID 3 has no RSS (sysinfo cannot read it) and footprint cannot read
    // it alone. It still belongs to the Opera row and its group call.
    let procs = || {
        vec![
            ProcessMemory::new(1, "Opera".into(), 30 * MIB),
            ProcessMemory::new(2, "Opera Helper (Renderer)".into(), 30 * MIB),
            ProcessMemory::new(3, "Opera Helper (GPU)".into(), 0),
        ]
    };
    let run = |group_reads_3: bool| {
        let calls = std::sync::Mutex::new(Vec::new());
        let read_set = |pids: &[i32]| -> anyhow::Result<SetMeasurement> {
            calls.lock().unwrap().push(pids.to_vec());
            let read: Vec<i32> = pids
                .iter()
                .copied()
                .filter(|p| *p != 3 || (pids.len() > 1 && group_reads_3))
                .collect();
            if read.is_empty() {
                anyhow::bail!("footprint exited 66");
            }
            let n = read.len() as u64;
            Ok(SetMeasurement {
                pids: read,
                memory: Memory {
                    total: (10 * n + 32) * MIB,
                    swapped: 4 * n * MIB,
                },
            })
        };
        let probe = FnProbe::new(read_set, SetSemantics::Measured);
        let mut processes = procs();
        let pipeline = ScanPipeline::new(&probe, Grouper::current());
        let groups = measure(&mut processes, Some(GroupMode::App), &pipeline);
        let calls = calls.into_inner().unwrap();
        assert!(
            calls.contains(&vec![1, 2, 3]),
            "the group call holds every member: {calls:?}"
        );
        (processes, groups)
    };

    // footprint reads only 1 and 2: the row is a lower bound, not complete.
    let (processes, groups) = run(false);
    assert_eq!(processes.len(), 3, "no observed PID is dropped");
    assert_eq!(processes[2].deep, ProcessDeep::Unavailable);
    let text = report(&["--cli"], processes.clone(), &groups);
    assert!(row(&text, "Opera").starts_with(&["Opera", "3"]), "{text}");
    assert!(
        row(&text, "Opera").ends_with(&["60.0M", "≥8.0M", "≥52.0M"]),
        "{text}"
    );
    assert!(
        text.contains("Rows: 0 complete • 1 lower bound (≥) • 0 n/a"),
        "{text}"
    );
    let ps = report(&["--ps"], processes, &groups);
    assert!(row(&ps, "3").ends_with(&["0B", "n/a", "n/a"]), "{ps}");

    // Unavailable alone, read in the group call: the row is complete.
    let (processes, groups) = run(true);
    let text = report(&["--cli"], processes, &groups);
    assert!(
        row(&text, "Opera").ends_with(&["60.0M", "12.0M", "62.0M"]),
        "{text}"
    );
    assert!(text.contains("footprint read 2 • unavailable 1"), "{text}");
    assert!(
        text.contains("Rows: 1 complete • 0 lower bound (≥) • 0 n/a"),
        "{text}"
    );
}

#[test]
fn grouped_cli_ranks_by_the_requested_metric() {
    struct ProjectFixture(std::path::PathBuf);
    impl Drop for ProjectFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // Grouping recognizes project markers under the user's home.
    // Keep the common prefix short enough for all row names to fit.
    let home = std::env::var_os("HOME").expect("project grouping needs HOME");
    let id = uuid::Uuid::new_v4().simple().to_string();
    let fixture_name = format!(".memo-{}", &id[..8]);
    let fixture_path = std::path::PathBuf::from(home).join(&fixture_name);
    std::fs::create_dir(&fixture_path).unwrap();
    let project_fixture = ProjectFixture(fixture_path);
    let fixture = [
        ("memo-alpha", 100, 0, 100),
        ("memo-beta", 60, 210, 270),
        ("memo-gamma", 90, 190, 280),
    ];
    let processes: Vec<_> = fixture
        .into_iter()
        .enumerate()
        .map(|(id, (name, rss, counter, footprint))| {
            let root = project_fixture.0.join(name);
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join("package.json"), "{}").unwrap();
            let mut process = ProcessMemory::new(id as i32 + 1, name.into(), rss);
            process.cwd = root.to_str().unwrap().into();
            process.deep = measured(footprint, counter);
            process
        })
        .collect();
    let total = ["memo-gamma", "memo-beta", "memo-alpha"];
    let rss = ["memo-alpha", "memo-gamma", "memo-beta"];
    let counter = ["memo-beta", "memo-gamma", "memo-alpha"];
    let name = ["memo-alpha", "memo-beta", "memo-gamma"];

    for group in ["app", "project"] {
        let prefix = if group == "project" {
            format!("~/{fixture_name}/")
        } else {
            String::new()
        };
        for (flags, expected, header) in [
            (&[][..], total, "FOOTPRINT"),
            (&["--sort", "total"], total, "FOOTPRINT"),
            (&["--sort", "footprint"], total, "FOOTPRINT"),
            (&["--sort", "rss"], rss, "FOOTPRINT"),
            (&["--sort", "swap"], counter, "FOOTPRINT"),
            (&["--sort", "name"], name, "FOOTPRINT"),
            (&["--quick"], rss, "RSS SUM"),
            (&["--quick", "--sort", "rss"], rss, "RSS SUM"),
            (&["--quick", "--sort", "name"], name, "RSS SUM"),
        ] {
            let args = Args::try_parse_from(
                ["memo", "--cli", "--group", group]
                    .into_iter()
                    .chain(flags.iter().copied()),
            )
            .unwrap();
            let mut out = Vec::new();
            write_process_table(
                &mut out,
                &args,
                args.sort_column().unwrap(),
                processes.clone(),
                &HashMap::new(),
                &FOOTPRINT,
            )
            .unwrap();
            let report = String::from_utf8(out).unwrap();
            let columns = report.lines().next().unwrap();
            assert!(columns.trim_end().ends_with(header), "{columns}");
            let names: Vec<_> = report
                .lines()
                .filter_map(|line| line.strip_prefix(&prefix))
                .filter(|line| line.starts_with("memo-"))
                .map(|line| line.split_whitespace().next().unwrap())
                .collect();
            assert_eq!(names, expected, "group {group}, flags {flags:?}");
        }
    }
}

#[test]
fn version_does_not_become_required_for_normal_commands() {
    let tui = Args::try_parse_from(["memo"]).expect("plain startup must parse");
    assert!(!tui.cli && !tui.ps);
    assert!(Args::try_parse_from(["memo", "--cli"]).unwrap().cli);
    assert!(Args::try_parse_from(["memo", "--ps"]).unwrap().ps);
}

#[test]
fn both_version_flags_display_the_package_version() {
    for flag in ["--version", "-v"] {
        let result = Args::try_parse_from(["memo", flag]).unwrap_err();
        assert_eq!(result.kind(), ErrorKind::DisplayVersion);
        assert_eq!(
            result.to_string(),
            format!("memo {}\n", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn inspect_rejects_explicit_legacy_flags_even_with_default_values() {
    for flag in ["--sort", "--group"] {
        let value = if flag == "--sort" { "total" } else { "app" };
        assert!(Args::try_parse_from(["memo", flag, value, "inspect", "--json"]).is_err());
    }
    assert!(Args::try_parse_from(["memo", "--cli", "inspect"]).is_err());
    assert!(Args::try_parse_from(["memo", "inspect", "--ps"]).is_err());
    assert!(Args::try_parse_from(["memo", "inspect", "--json"]).is_ok());
}

#[test]
fn labels_name_the_platform_metric_in_headers_and_coverage() {
    let mut process = ProcessMemory::new(42, "memo-fixture".into(), 8 * MIB);
    process.deep = measured(11 * MIB, 3 * MIB);
    let text = report_with(&["--ps"], vec![process.clone()], &HashMap::new(), &PSS);
    assert!(
        text.contains("RSS          SWAPPED               PSS+SWAP"),
        "{text}"
    );
    assert!(
        text.contains("1 processes • PSS read 1 • unavailable 0"),
        "{text}"
    );
    assert!(!text.to_lowercase().contains("footprint"), "{text}");
    let text = report_with(&["--cli"], vec![process], &HashMap::new(), &PSS);
    assert!(text.contains("PSS read 1"), "{text}");
    assert!(row(&text, "memo-fixture").ends_with(&["8.0M", "3.0M", "11.0M"]));
}

#[test]
fn help_describes_the_platform_metric() {
    use clap::CommandFactory;
    let help = Args::command().render_help().to_string();
    let labels = crate::platform::labels();
    // Clap wraps long help; compare without line breaks.
    let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains(labels.quick_help), "{help}");
    assert!(flat.contains(labels.sort_help), "{help}");
    assert_eq!(
        FOOTPRINT.sort_help,
        "Sort by total (default: Apple footprint), rss, swap (compressed or swapped), or \
         name. `footprint` is accepted for total. With --quick, use rss (default) or name"
    );
    assert!(PSS.sort_help.contains("PSS + SwapPss") && PSS.sort_help.contains("swap (SwapPss)"));
}
