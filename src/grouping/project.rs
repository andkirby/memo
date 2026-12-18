//! Project resolution: cwd → nearest project marker (see ADR 0001).
//!
//! Under `$HOME` the walk stops at home. Projects outside home (`/prj/x`,
//! `/Volumes/dev/x`) resolve too, unless under an OS system prefix.

use std::path::{Path, PathBuf};

pub(crate) const MARKERS: &[&str] = &[
    ".git",
    "package.json",
    "pyproject.toml",
    "bun.lockb",
    "bun.lock",
    "Cargo.toml",
    "go.mod",
    "pom.xml",
    "Makefile",
    "composer.json",
];

/// Paths under home that are NOT projects (editor/CLI internals). Home-relative.
const HOME_EXCLUDES: &[&str] = &[
    "/Library",
    "/.cache",
    "/.local",
    "/.bun/install",
    "/.npm",
    "/.cargo",
    "/.config",
    "/.rustup",
    "/.volta",
    "/.nvm",
];

/// Resolves a process's project root from its cwd (or, failing that, a path
/// in its cmdline). Pure apart from marker existence checks.
#[derive(Debug, Clone)]
pub struct ProjectResolver {
    /// `$HOME` without trailing `/`; None when unset, relative or `/`.
    home: Option<String>,
    /// Home-relative internals, made absolute.
    excluded: Vec<String>,
    /// OS system prefixes (`/usr`, `/proc`, …); never projects outside home.
    system: Vec<String>,
}

impl ProjectResolver {
    pub fn new(home: &str, system: &[&str]) -> Self {
        let home = Some(home.trim_end_matches('/'))
            .filter(|h| h.starts_with('/'))
            .map(str::to_string);
        Self {
            excluded: home
                .iter()
                .flat_map(|home| HOME_EXCLUDES.iter().map(move |s| format!("{home}{s}")))
                .collect(),
            home,
            system: system.iter().map(|p| p.to_string()).collect(),
        }
    }

    /// Resolver for the current user's `$HOME`.
    pub fn from_env(system: &[&str]) -> Self {
        Self::new(&std::env::var("HOME").unwrap_or_default(), system)
    }

    fn under_home(&self, path: &str) -> bool {
        self.home.as_deref().is_some_and(|home| within(path, home))
    }

    fn excluded(&self, path: &str) -> bool {
        if self.excluded.iter().any(|prefix| path.starts_with(prefix)) {
            return true;
        }
        // System prefixes apply outside home only, so a home under one of
        // them (root's `/var/root`) still has projects.
        !self.under_home(path) && self.system.iter().any(|prefix| within(path, prefix))
    }

    /// Walk up from `dir` to the nearest project marker. Under home the walk
    /// stops at home (checked once); elsewhere it stops below `/`, which is
    /// never a project. Excluded paths are never projects. None if no marker
    /// is found.
    pub fn find_marker_up(&self, dir: &str) -> Option<String> {
        if dir.is_empty() || !dir.starts_with('/') || self.excluded(dir) {
            return None;
        }
        let ceiling = self
            .home
            .as_deref()
            .filter(|_| self.under_home(dir))
            .map(Path::new);
        let mut d = PathBuf::from(dir);
        loop {
            d.parent()?; // `/` is never a project
            if has_marker(&d) {
                return Some(d.to_string_lossy().to_string());
            }
            if Some(d.as_path()) == ceiling || !d.pop() {
                return None;
            }
        }
    }

    /// Resolve a project root: prefer cwd, fall back to the first absolute
    /// path in cmdline that resolves. None if the process isn't under a project.
    pub fn root(&self, cwd: &str, cmdline: &str) -> Option<String> {
        if let Some(r) = self.find_marker_up(cwd) {
            return Some(r);
        }
        cmdline
            .split_whitespace()
            .filter(|tok| tok.starts_with('/'))
            .find_map(|tok| self.find_marker_up(tok))
    }

    /// Display form: `~/x` under home, the absolute path elsewhere.
    pub fn shorten(&self, path: &str) -> String {
        let Some(home) = self.home.as_deref() else {
            return path.to_string();
        };
        if path == home {
            return "~".into();
        }
        if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
            return format!("~/{}", rest);
        }
        path.to_string()
    }
}

/// Component-wise prefix: `/usr/x` is within `/usr`, `/usrx` is not. A
/// prefix ending in `*` matches as plain text (`/tmp/.mount_*`).
fn within(path: &str, prefix: &str) -> bool {
    if let Some(raw) = prefix.strip_suffix('*') {
        return path.starts_with(raw);
    }
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn has_marker(dir: &Path) -> bool {
    MARKERS.iter().any(|m| dir.join(m).exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fake_home(name: &str) -> String {
        let p = std::env::temp_dir().join(format!("memo-resolver-{}-{name}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        p.to_string_lossy().to_string()
    }

    #[test]
    fn marker_walkup_collapses_nested_subdir() {
        let home = fake_home("nested");
        fs::create_dir_all(format!("{}/proj/vendor/pkg/deep", home)).unwrap();
        fs::write(format!("{}/proj/.git", home), "").unwrap();
        let root = ProjectResolver::new(&home, &[])
            .find_marker_up(&format!("{}/proj/vendor/pkg/deep", home));
        assert_eq!(root.as_deref(), Some(format!("{}/proj", home).as_str()));
    }

    #[test]
    fn marker_walkup_excludes_editor_internals() {
        let home = fake_home("zed");
        let zed = format!("{}/Library/Application Support/Zed/x", home);
        fs::create_dir_all(&zed).unwrap();
        fs::write(format!("{}/package.json", zed), "{}").unwrap();
        // Even though a marker exists, the path is excluded.
        assert!(
            ProjectResolver::new(&home, &[])
                .find_marker_up(&zed)
                .is_none(),
            "editor internal paths must not become projects"
        );
    }

    #[test]
    fn projects_outside_home_resolve_and_system_prefixes_do_not() {
        let home = fake_home("outside-home");
        let elsewhere = fake_home("outside-elsewhere");
        fs::create_dir_all(format!("{elsewhere}/proj/src")).unwrap();
        fs::write(format!("{elsewhere}/proj/Cargo.toml"), "").unwrap();
        let r = ProjectResolver::new(&home, &[]);
        let proj = format!("{elsewhere}/proj");
        assert_eq!(r.root(&format!("{proj}/src"), ""), Some(proj.clone()));
        assert_eq!(r.shorten(&proj), proj, "outside home stays absolute");
        assert_eq!(
            r.root("/", &format!("/usr/bin/tool {proj}/src/main.rs")),
            Some(proj.clone()),
            "absolute cmdline paths resolve outside home too"
        );

        // The same tree under an excluded system prefix is not a project.
        let parent = std::path::Path::new(&elsewhere).parent().unwrap();
        let r = ProjectResolver::new(&home, &[parent.to_str().unwrap()]);
        assert_eq!(r.root(&format!("{proj}/src"), ""), None);
        assert!(!within("/usrx/a", "/usr") && within("/usr/a", "/usr") && within("/usr", "/usr"));
        assert!(within("/tmp/.mount_bbX1/resources", "/tmp/.mount_*"));
        assert_eq!(r.find_marker_up("/"), None, "/ is never a project");
    }

    #[test]
    fn home_is_a_ceiling_and_system_prefixes_spare_a_home_below_them() {
        let base = fake_home("ceiling");
        fs::write(format!("{base}/package.json"), "{}").unwrap();
        let home = format!("{base}/home");
        fs::create_dir_all(format!("{home}/notes")).unwrap();
        let r = ProjectResolver::new(&home, &[&base]);
        assert_eq!(
            r.find_marker_up(&format!("{home}/notes")),
            None,
            "no walk above home"
        );
        assert_eq!(r.find_marker_up(&home), None);
        fs::write(format!("{home}/notes/Makefile"), "").unwrap();
        assert_eq!(
            r.find_marker_up(&format!("{home}/notes")),
            Some(format!("{home}/notes")),
            "home under an excluded prefix still has projects"
        );
    }

    #[test]
    fn missing_home_means_no_home() {
        let elsewhere = fake_home("no-home");
        fs::create_dir_all(format!("{elsewhere}/proj/src")).unwrap();
        fs::write(format!("{elsewhere}/proj/Makefile"), "").unwrap();
        let proj = format!("{elsewhere}/proj");
        let parent = std::path::Path::new(&elsewhere).parent().unwrap();
        for home in ["", "relative/home", "/"] {
            let r = ProjectResolver::new(home, &[]);
            assert_eq!(
                r.root(&format!("{proj}/src"), ""),
                Some(proj.clone()),
                "{home:?}"
            );
            assert_eq!(r.shorten(&proj), proj, "nothing shortens to ~ ({home:?})");
            let r = ProjectResolver::new(home, &[parent.to_str().unwrap()]);
            assert_eq!(
                r.root(&format!("{proj}/src"), ""),
                None,
                "exclusions hold ({home:?})"
            );
        }
        let r = ProjectResolver::new("/Users/test/", &[]);
        assert_eq!(r.shorten("/Users/test/proj"), "~/proj", "trailing slash");
    }

    #[test]
    fn shorten_replaces_home_prefix() {
        let r = ProjectResolver::new("/Users/test", &[]);
        assert_eq!(r.shorten("/Users/test/proj"), "~/proj");
        assert_eq!(r.shorten("/Users/test"), "~");
        assert_eq!(r.shorten("/opt/other"), "/opt/other");
    }
}
