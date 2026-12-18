//! Grouping is a pure function of the process list (see ADR 0001):
//! `Grouper::group(processes, mode)` buckets processes by app name or by
//! project directory. Platform differences enter only through the app rules
//! and the project resolver a `Grouper` is built with.

pub mod apps;
pub mod project;
pub mod sort;

use crate::model::{GroupDeep, GroupKey, ProcessMemory, group_key};
use apps::AppMatcher;
use project::ProjectResolver;
use std::collections::{HashMap, HashSet};

pub use sort::SortColumn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupMode {
    /// Group by canonical app name (Chrome, Slack, node, …) — the legacy view.
    App,
    /// Group by project directory (cwd marker walkup). Processes with no
    /// project fall back to app-name grouping (hybrid). TUI default.
    Project,
}

impl GroupMode {
    pub fn other(self) -> Self {
        match self {
            Self::App => Self::Project,
            Self::Project => Self::App,
        }
    }
}

/// Whether a group was keyed by a project path or by an app name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    App,
    Project,
}

#[derive(Debug, Clone)]
pub struct AppGroup {
    pub name: String,
    pub kind: GroupKind,
    pub processes: Vec<ProcessMemory>,
    /// Sum of member RSS. Pages shared by members count once per member.
    pub total_rss: u64,
    /// Deep value for exactly this group's PIDs.
    pub deep: GroupDeep,
    /// App groups: the distinct projects of their members (display form),
    /// resolved once when grouping so rendering touches no files.
    pub projects: Vec<String>,
}

impl AppGroup {
    /// The group's PID set, the identity of its deep measurement.
    pub fn key(&self) -> GroupKey {
        group_key(self.processes.iter().map(|p| p.pid))
    }

    pub fn total(&self) -> Option<u64> {
        self.deep.memory().map(|m| m.total)
    }

    pub fn swapped(&self) -> Option<u64> {
        self.deep.memory().map(|m| m.swapped)
    }

    /// Set `deep` from finished measurements. A one-process group is that
    /// process's own measurement. A missing multi-process entry is pending
    /// until the scan settles, then unavailable.
    pub fn resolve_deep(&mut self, groups: &HashMap<GroupKey, GroupDeep>, settled: bool) {
        self.deep = match self.processes.as_slice() {
            [only] => GroupDeep::from_process(only.deep),
            _ => groups.get(&self.key()).copied().unwrap_or(if settled {
                GroupDeep::Unavailable
            } else {
                GroupDeep::Pending
            }),
        };
    }

    fn recalc(&mut self) {
        self.total_rss = self.processes.iter().map(|p| p.rss).sum();
        self.resolve_deep(&HashMap::new(), false);
    }

    /// The bridge column as sorted (family, count) tokens — for width-aware rendering.
    pub fn bridge_tokens(&self, mode: GroupMode) -> Vec<(String, usize)> {
        match (mode, self.kind) {
            // Project group → runtime breakdown, e.g. [("node", 15), ("bun", 3)]
            (GroupMode::Project, GroupKind::Project) => {
                let mut m: HashMap<String, usize> = HashMap::new();
                for p in &self.processes {
                    *m.entry(runtime_family(&p.name)).or_insert(0) += 1;
                }
                let mut counts: Vec<(String, usize)> = m.into_iter().collect();
                counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                counts
            }
            // Everything else has no token form.
            _ => Vec::new(),
        }
    }

    /// The bridge column — the *other* view's key, so switching views loses no
    /// information: in App mode the projects under an app, in Project mode
    /// the runtime breakdown.
    pub fn bridge(&self, mode: GroupMode) -> String {
        // App groups keep their human formatting ("3 projects"), not token counts.
        if mode == GroupMode::App && self.kind == GroupKind::App {
            return match self.projects.as_slice() {
                [] => String::new(),
                [one] => one.clone(),
                many => format!("{} projects", many.len()),
            };
        }
        self.bridge_tokens(mode)
            .iter()
            .map(|(f, c)| format!("{}:{}", f, c))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// App rules plus project resolver: everything grouping needs.
#[derive(Debug, Clone)]
pub struct Grouper {
    pub apps: AppMatcher,
    pub resolver: ProjectResolver,
}

impl Grouper {
    /// The running platform's app rules and the user's `$HOME`.
    pub fn current() -> Self {
        let platform = crate::platform::current();
        Self {
            apps: platform.apps,
            resolver: ProjectResolver::from_env(platform.project_exclusions),
        }
    }

    fn app_name(&self, p: &ProcessMemory) -> String {
        self.apps.canonical(&p.name, &p.exe, &p.cmdline)
    }

    /// Group processes by `mode`, sorted by RSS sum descending. Callers apply
    /// deep measurements with `AppGroup::resolve_deep` and then sort by the
    /// active column.
    pub fn group(&self, processes: &[ProcessMemory], mode: GroupMode) -> Vec<AppGroup> {
        let mut buckets: HashMap<String, (GroupKind, Vec<ProcessMemory>)> = HashMap::new();

        for p in processes {
            let (kind, key) = match mode {
                GroupMode::Project => match self.resolver.root(&p.cwd, &p.cmdline) {
                    Some(root) => (GroupKind::Project, root),
                    None => (GroupKind::App, self.app_name(p)),
                },
                GroupMode::App => (GroupKind::App, self.app_name(p)),
            };
            buckets
                .entry(key)
                .or_insert_with(|| (kind, Vec::new()))
                .1
                .push(p.clone());
        }

        let mut result: Vec<AppGroup> = buckets
            .into_iter()
            .map(|(key, (kind, mut procs))| {
                procs.sort_by_key(|p| std::cmp::Reverse(p.rss));
                let name = if kind == GroupKind::Project {
                    self.resolver.shorten(&key)
                } else {
                    key
                };
                let projects = if mode == GroupMode::App {
                    self.projects_of(&procs)
                } else {
                    Vec::new()
                };
                let mut g = AppGroup {
                    name,
                    kind,
                    processes: procs,
                    total_rss: 0,
                    deep: GroupDeep::Pending,
                    projects,
                };
                g.recalc();
                g
            })
            .collect();

        result.sort_by(|a, b| {
            b.total_rss
                .cmp(&a.total_rss)
                .then_with(|| a.name.cmp(&b.name))
        });
        result
    }

    /// Distinct project roots of `processes`, in display form.
    fn projects_of(&self, processes: &[ProcessMemory]) -> Vec<String> {
        let mut projects: Vec<String> = Vec::new();
        for p in processes {
            if let Some(root) = self.resolver.root(&p.cwd, &p.cmdline) {
                let short = self.resolver.shorten(&root);
                if !projects.contains(&short) {
                    projects.push(short);
                }
            }
        }
        projects
    }

    /// PID sets of every multi-process group in `modes`, largest RSS first,
    /// without duplicates. One-process groups reuse the per-process value.
    pub fn multi_process_keys(
        &self,
        processes: &[ProcessMemory],
        modes: &[GroupMode],
    ) -> Vec<GroupKey> {
        let mut seen = HashSet::new();
        let mut keys = Vec::new();
        for mode in modes {
            for g in self.group(processes, *mode) {
                if g.processes.len() > 1 && seen.insert(g.key()) {
                    keys.push(g.key());
                }
            }
        }
        keys
    }
}

/// Group with the current platform's rules. See `Grouper::group`.
pub fn group_processes(processes: &[ProcessMemory], mode: GroupMode) -> Vec<AppGroup> {
    Grouper::current().group(processes, mode)
}

/// Map a process name to a runtime family label for the bridge column.
fn runtime_family(name: &str) -> String {
    let n = name.trim_start_matches('-').to_lowercase();
    if matches!(
        n.as_str(),
        "node" | "node-repl" | "npm" | "npx" | "yarn" | "pnpm"
    ) {
        return "node".into();
    }
    if n == "bun" {
        return "bun".into();
    }
    if n == "deno" {
        return "deno".into();
    }
    if n == "python" || n == "python2" || n.starts_with("python3") || n == "uv" || n == "poetry" {
        return "python".into();
    }
    if matches!(n.as_str(), "ruby" | "rails" | "bundle" | "rake") {
        return "ruby".into();
    }
    if n == "go" {
        return "go".into();
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Memory, ProcessDeep};
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// A unique temp dir used as a fake $HOME. NOT under the real $HOME, so
    /// tests don't pollute the user's tree and don't race on the env var.
    fn fake_home() -> String {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let mut p = std::env::temp_dir();
        p.push(format!("memo-test-{}/{}", std::process::id(), n));
        fs::create_dir_all(&p).unwrap();
        p.to_string_lossy().to_string()
    }

    fn grouper(home: &str) -> Grouper {
        Grouper {
            apps: AppMatcher::new(&[], false),
            resolver: ProjectResolver::new(home, &[]),
        }
    }

    fn pm(pid: i32, name: &str, rss: u64) -> ProcessMemory {
        ProcessMemory::new(pid, name.into(), rss)
    }

    fn pm_cwd(pid: i32, name: &str, rss: u64, cwd: &str, cmdline: &str) -> ProcessMemory {
        ProcessMemory {
            cmdline: cmdline.into(),
            cwd: cwd.into(),
            ..pm(pid, name, rss)
        }
    }

    #[test]
    fn group_deep_comes_from_its_own_set_not_member_sums() {
        let m = |total| Memory {
            total,
            swapped: total / 2,
        };
        let mut a = pm(1, "Opera", 100);
        a.deep = ProcessDeep::Measured(m(40));
        let mut b = pm(2, "Opera Helper (Renderer)", 100);
        b.deep = ProcessDeep::Measured(m(40));
        let mut c = pm(3, "Telegram", 10);
        c.deep = ProcessDeep::Unavailable;
        let mut groups = grouper(&fake_home()).group(&[a, b, c], GroupMode::App);

        let opera = groups.iter_mut().find(|g| g.name == "Opera").unwrap();
        assert_eq!(opera.key(), vec![1, 2]);
        assert_eq!(
            opera.deep,
            GroupDeep::Pending,
            "multi-process groups wait for their own value"
        );
        let measured = HashMap::from([(vec![1, 2], GroupDeep::Measured(m(50)))]);
        opera.resolve_deep(&measured, true);
        assert_eq!(opera.total(), Some(50), "group value, not 40 + 40");
        opera.resolve_deep(&HashMap::new(), true);
        assert_eq!(
            opera.deep,
            GroupDeep::Unavailable,
            "settled without a value is unavailable"
        );

        let telegram = groups.iter().find(|g| g.name == "Telegram").unwrap();
        assert_eq!(telegram.deep, GroupDeep::Unavailable, "not zero");
        assert_eq!(telegram.total(), None);
    }

    #[test]
    fn multi_process_keys_cover_both_modes_once() {
        let home = fake_home();
        fs::create_dir_all(format!("{}/proj", home)).unwrap();
        fs::write(format!("{}/proj/.git", home), "").unwrap();
        let cwd = format!("{}/proj", home);
        let procs = [
            pm_cwd(1, "node", 10, &cwd, "node a"),
            pm_cwd(2, "node", 30, &cwd, "node b"),
            pm_cwd(3, "bun", 20, &cwd, "bun c"),
            pm_cwd(4, "Slack", 5, "/", ""),
        ];
        let keys = grouper(&home).multi_process_keys(&procs, &[GroupMode::Project, GroupMode::App]);
        assert_eq!(
            keys,
            vec![vec![1, 2, 3], vec![1, 2]],
            "project row, then the node row; singles skipped"
        );
    }

    #[test]
    fn app_mode_groups_chrome_helpers() {
        let groups = grouper(&fake_home()).group(
            &[
                pm(1, "Google Chrome", 100),
                pm(2, "Google Chrome Helper (Renderer)", 200),
                pm(3, "Google Chrome Helper (GPU)", 50),
            ],
            GroupMode::App,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Google Chrome");
        assert_eq!(groups[0].kind, GroupKind::App);
        assert_eq!(groups[0].processes.len(), 3);
        assert_eq!(groups[0].total_rss, 350);
    }

    #[test]
    fn app_mode_merges_node_into_one_row() {
        // Two node procs from different projects collapse to one "node" group;
        // the bridge carries the per-project split.
        let home = fake_home();
        fs::create_dir_all(format!("{}/projA", home)).unwrap();
        fs::create_dir_all(format!("{}/projB", home)).unwrap();
        fs::write(format!("{}/projA/package.json", home), "{}").unwrap();
        fs::write(format!("{}/projB/package.json", home), "{}").unwrap();
        let g = grouper(&home);
        let groups = g.group(
            &[
                pm_cwd(10, "node", 300, &format!("{}/projA", home), "node vite"),
                pm_cwd(11, "node", 200, &format!("{}/projB", home), "node vite"),
            ],
            GroupMode::App,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "node");
        assert_eq!(groups[0].bridge(GroupMode::App), "2 projects");
    }

    #[test]
    fn project_mode_merges_all_runtimes_of_one_project() {
        let home = fake_home();
        fs::create_dir_all(format!("{}/self-calendar", home)).unwrap();
        fs::write(format!("{}/self-calendar/.git", home), "").unwrap();
        let cwd = format!("{}/self-calendar", home);
        let g = grouper(&home);
        let groups = g.group(
            &[
                pm_cwd(1, "node", 500, &cwd, "node vite"),
                pm_cwd(2, "bun", 300, &cwd, "bun start"),
                pm_cwd(3, "-zsh", 10, &cwd, "-zsh"),
            ],
            GroupMode::Project,
        );
        assert_eq!(groups.len(), 1, "all three collapse to one project group");
        assert_eq!(groups[0].kind, GroupKind::Project);
        assert!(groups[0].name.ends_with("self-calendar"));
        assert_eq!(groups[0].processes.len(), 3);
        // runtime breakdown, count-sorted then name-sorted: bun:1 node:1 zsh:1
        assert_eq!(groups[0].bridge(GroupMode::Project), "bun:1 node:1 zsh:1");
        assert_eq!(
            groups[0].bridge_tokens(GroupMode::Project),
            vec![
                ("bun".to_string(), 1),
                ("node".to_string(), 1),
                ("zsh".to_string(), 1)
            ]
        );
    }

    #[test]
    fn project_mode_app_fallback_for_slack() {
        let groups = grouper(&fake_home()).group(
            &[pm_cwd(
                1,
                "Slack Helper (Renderer)",
                200,
                "/nonexistent",
                "",
            )],
            GroupMode::Project,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Slack");
        assert_eq!(groups[0].kind, GroupKind::App);
        assert_eq!(
            groups[0].bridge_tokens(GroupMode::Project),
            Vec::new(),
            "app fallback rows have no token form"
        );
    }

    #[test]
    fn runtime_family_maps_known_runtimes() {
        assert_eq!(runtime_family("node"), "node");
        assert_eq!(runtime_family("node-repl"), "node");
        assert_eq!(runtime_family("python3.11"), "python");
        assert_eq!(runtime_family("-zsh"), "zsh"); // login shell → family zsh
        assert_eq!(runtime_family("vite"), "vite"); // unknown passthrough
    }
}
