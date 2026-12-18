# ADR 0002: Platform ports and Linux memory semantics

- **Status:** Accepted — 2026-12-18
- **Deciders:** memo maintainers
- **Touches:** `src/platform/`, `src/model/`, `src/scan/`, `src/grouping/`, `src/cli/`, `src/tui/`, README, ARCHITECTURE, CI, release

## Context and Problem Statement

memo was macOS-only: deep values came from Apple's `footprint`, system
memory from `vm_stat` and `sysctl`, cwd backfill and detail fallbacks from
`lsof` and `ps`, and force-quit from Mach audit tokens. These calls were
spread through `main.rs`, `scanner.rs` and `deep.rs`.

Built on Linux, memo ran but reported wrong data. sysinfo 0.33 lists every
thread as a process, system memory was all zeros, names were truncated to 15
characters, and projects resolved only under `$HOME`. How should memo
support Linux without changing macOS output, and what should its numbers mean
there?

## Decision Drivers

- macOS output, labels and flags stay the same.
- Linux numbers are correct and say what they measure.
- Grouping, deep states, sorting and rendering stay platform-free and
  testable on any OS.
- No root needed for the common case; no per-service instrumentation.

## Considered Options

1. `cfg(target_os)` branches at each call site.
2. Ports and adapters: core code calls small traits, one adapter per OS.
3. For the Linux metric: RSS only, USS (private pages), or PSS
   (`Pss + SwapPss`).
4. For Linux app identity: cgroup / systemd scope, or name rules extended
   with the executable basename.

## Decision Outcome

Chosen: **ports and adapters**, with **PSS + SwapPss** as the Linux deep
value and **name rules plus executable basename** for Linux app identity.

### Ports

`platform::current()` returns a `Platform` with a `MemoryProbe`
(`measure_set`, `semantics`, `labels`), a `ProcessSource` (`collect`,
`detail`), a `SystemMemorySource`, an `AppMatcher` and project exclusions.
`platform::termination` keeps `ProcessIdentity` as a `Copy` type with a
per-OS token. Only `platform/` and real-OS tests use `cfg(target_os)`.

`MetricLabels` carry every string that names the metric (headers, notes,
`--help`), so the same renderer prints FOOTPRINT on macOS and PSS+SWAP on
Linux. `SystemMemory` is a used total plus labelled segments with roles.

### Set semantics

`SetSemantics::Measured` (macOS): a group needs its own `footprint` call over
its PID set, which counts shared memory once. `SetSemantics::Additive`
(Linux): a group is the sum of its members' values (`sum_group`). Both feed
the same scan events, so the TUI and CLI do not branch on the OS.

### Linux semantics

- Deep total `Pss + SwapPss`, swapped part `SwapPss`, from
  `/proc/<pid>/smaps_rollup`. Missing file, `EACCES` or missing fields mean
  `Unavailable`, never zero. A group with some unreadable members is
  `Partial`, a lower bound.
- Processes exclude threads and kernel threads. A `comm` cut at 15 bytes is
  expanded when the exe or `argv[0]` basename starts with it.
- System memory from `/proc/meminfo` (used = MemTotal − MemAvailable).
- Termination identity is `(pid, start time)`; SIGKILL goes through
  `pidfd_open`, a start-time re-check, and `pidfd_send_signal`.
- Projects resolve outside `$HOME` too (also on macOS), except under OS
  system prefixes.

### Consequences

- Good: macOS behaviour is unchanged apart from projects outside `$HOME`
  now resolving and `memo --cli | head` no longer printing a broken-pipe
  error.
- Good: core logic is unit-tested on both OSes with fake probes; CI runs on
  macOS and Linux; releases ship Linux x86_64 and arm64 binaries.
- Good: a Linux full scan reads about 290 processes in under a second; no
  second read for groups.
- Bad: "shared once" is weaker on Linux. PSS charges a shared page `1/N` to
  each of its N mappers, including mappers outside the group, so a group
  carries only its share of memory it shares with other rows. The CLI notes
  and the detail popup say so.
- Bad: PSS includes clean file-backed pages (shared libraries), which Apple's
  dirty footprint leaves out. macOS and Linux values are not comparable.
- Neutral: other users' processes are unreadable without root and show
  `n/a`, as on macOS.

## Pros and Cons of the Options

### `cfg` at call sites

- Good: smallest diff.
- Bad: OS knowledge spread through core code; Linux logic untestable on
  macOS and the reverse.

### Ports and adapters (chosen)

- Good: one place per OS; core tested with fakes.
- Bad: one more layer, and label strings move into data.

### RSS only on Linux

- Good: no `/proc/<pid>/smaps_rollup` reads.
- Bad: counts shared pages once per process; group sums overstate.

### USS (private pages only)

- Good: what a process frees on exit.
- Bad: shared memory disappears from every row; groups understate.

### PSS + SwapPss (chosen)

- Good: additive, so groups need no second read; includes swapped memory.
- Bad: shared pages split across rows, as described above.

### cgroup / systemd scope identity

- Bad: on this desktop GUI apps share `session-*.scope` and terminal children
  sit in per-tab `vte-spawn-*.scope` units, which identify neither app nor
  project.

### Name rules plus exe basename (chosen)

- Good: reuses the macOS rules; Firefox `Isolated Web Co` (exe
  `firefox-bin`) groups as Firefox.
- Bad: needs a small table of Linux executable names (`chrome`, `code`, …).
