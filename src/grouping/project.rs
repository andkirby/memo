//! Project resolution: cwd → nearest project marker (see ADR 0001).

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
    home: String,
    /// Home-relative internals, made absolute.
    excluded: Vec<String>,
    /// OS system prefixes (`/usr`, `/proc`, …); never projects outside home.
    system: Vec<String>,
}

impl ProjectResolver {
    pub fn new(home: &str, system: &[&str]) -> Self {
        Self {
            home: home.to_string(),
            excluded: HOME_EXCLUDES
                .iter()
                .map(|suffix| format!("{home}{suffix}"))
                .collect(),
            system: system.iter().map(|p| p.to_string()).collect(),
        }
    }

    /// Resolver for the current user's `$HOME`.
    pub fn from_env(system: &[&str]) -> Self {
        Self::new(&std::env::var("HOME").unwrap_or_default(), system)
    }

    fn under_home(&self, path: &str) -> bool {
        path == self.home
            || path
                .strip_prefix(&self.home)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    fn excluded(&self, path: &str) -> bool {
        if self.excluded.iter().any(|prefix| path.starts_with(prefix)) {
            return true;
        }
        // System prefixes apply outside home only, so a home under one of
        // them (root's `/var/root`) still has projects.
        !self.under_home(path) && self.system.iter().any(|prefix| within(path, prefix))
    }

    /// Walk up from `dir` to the nearest project marker. Only considers paths
    /// under home; excludes editor/CLI internals. None if no marker found.
    pub fn find_marker_up(&self, dir: &str) -> Option<String> {
        let home = self.home.as_str();
        if dir.is_empty() || !dir.starts_with('/') {
            return None;
        }
        if self.excluded(dir) {
            return None;
        }
        if !self.under_home(dir) {
            return None;
        }

        let mut d = PathBuf::from(dir);
        loop {
            if has_marker(&d) {
                return Some(d.to_string_lossy().to_string());
            }
            if !d.pop() {
                break;
            }
            if d == Path::new(home) {
                // Check home itself once, then stop — never walk above $HOME.
                if has_marker(&d) {
                    return Some(d.to_string_lossy().to_string());
                }
                break;
            }
        }
        None
    }

    /// Resolve a project root: prefer cwd, fall back to the first home-relative
    /// path in cmdline. None if the process isn't under a project.
    pub fn root(&self, cwd: &str, cmdline: &str) -> Option<String> {
        if let Some(r) = self.find_marker_up(cwd) {
            return Some(r);
        }
        let home_prefix = format!("{}/", self.home);
        for tok in cmdline.split_whitespace() {
            if tok.starts_with(&home_prefix)
                && let Some(r) = self.find_marker_up(tok)
            {
                return Some(r);
            }
        }
        None
    }

    /// Display form: `~/x` under home, the absolute path elsewhere.
    pub fn shorten(&self, path: &str) -> String {
        if path == self.home {
            return "~".into();
        }
        if let Some(rest) = path.strip_prefix(&format!("{}/", self.home)) {
            return format!("~/{}", rest);
        }
        path.to_string()
    }
}

/// Component-wise prefix: `/usr/x` is within `/usr`, `/usrx` is not.
fn within(path: &str, prefix: &str) -> bool {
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
    fn shorten_replaces_home_prefix() {
        let r = ProjectResolver::new("/Users/test", &[]);
        assert_eq!(r.shorten("/Users/test/proj"), "~/proj");
        assert_eq!(r.shorten("/Users/test"), "~");
        assert_eq!(r.shorten("/opt/other"), "/opt/other");
    }
}
