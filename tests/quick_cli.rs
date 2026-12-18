use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

/// On macOS the full scan must reach a sentinel `footprint` on PATH and the
/// quick scan must not. Linux reads /proc instead; the output contract and
/// sort rejection are the same.
#[test]
fn quick_cli_skips_the_deep_scan_and_rejects_unavailable_sorts() {
    let deep_uses_footprint = cfg!(target_os = "macos");
    let fixture = env::temp_dir().join(format!("memo-quick-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&fixture).unwrap();
    let marker = fixture.join("footprint-called");
    let footprint = fixture.join("footprint");
    fs::write(
        &footprint,
        "#!/bin/sh\nprintf 'called\\n' >> \"$MEMO_FOOTPRINT_MARKER\"\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&footprint, fs::Permissions::from_mode(0o700)).unwrap();
    let path = env::join_paths(
        std::iter::once(fixture.clone()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_memo"))
            .args(args)
            .env("PATH", &path)
            .env("MEMO_FOOTPRINT_MARKER", &marker)
            .output()
            .expect("run memo")
    };

    // Keep an eligible process resident even on a host with few running processes.
    let resident = vec![1u8; 16 * 1024 * 1024];
    let full = run(&["--cli"]);
    std::hint::black_box(&resident);
    assert!(full.status.success(), "{full:?}");
    if deep_uses_footprint {
        assert!(
            marker.is_file(),
            "the full scan must reach the footprint sentinel"
        );
        fs::remove_file(&marker).unwrap();
    } else {
        assert!(!marker.exists(), "Linux never runs footprint");
    }

    for flags in [
        &["--cli", "--quick"][..],
        &["--cli", "--quick", "--group", "project", "--sort", "name"],
        &["--cli", "--quick", "--ps", "--sort", "rss"],
    ] {
        let output = run(flags);
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("RSS-only process scan."));
        let header = stdout
            .lines()
            .find(|line| {
                line.starts_with("APP ") || line.starts_with("PROJECT ") || line.starts_with("PID ")
            })
            .expect("process table header");
        // Grouped RSS is a sum over member processes.
        let rss_header = if header.starts_with("PID ") {
            "RSS"
        } else {
            "RSS SUM"
        };
        assert!(header.trim_end().ends_with(rss_header), "{header}");
        assert!(
            !marker.exists(),
            "quick scan invoked footprint for {flags:?}"
        );
    }

    for sort in ["total", "swap", "other"] {
        let output = run(&["--cli", "--quick", "--sort", sort]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty(), "the rejected scan printed output");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Use rss or name."));
        assert!(!marker.exists(), "rejected sort invoked footprint");
    }
    assert_eq!(run(&["--quick"]).status.code(), Some(2));
    fs::remove_dir_all(fixture).unwrap();
}
