//! App identity: process name (and, where the platform asks for it, the
//! executable basename) → canonical app name. Rules are data, checked in
//! order; the first hit wins. Names are matched lowercased, cmdlines as is.

/// One condition on a lowercased name.
#[derive(Debug, Clone, Copy)]
pub enum Cond {
    Prefix(&'static str),
    Contains(&'static str),
    Exact(&'static str),
    /// Name equals the first value and the cmdline contains the second.
    ExactWithCmd(&'static str, &'static str),
}

impl Cond {
    fn matches(self, lower: &str, cmdline: &str) -> bool {
        match self {
            Self::Prefix(p) => lower.starts_with(p),
            Self::Contains(p) => lower.contains(p),
            Self::Exact(p) => lower == p,
            Self::ExactWithCmd(p, keyword) => lower == p && cmdline.contains(keyword),
        }
    }
}

/// A canonical app name and the conditions that select it (any of them).
#[derive(Debug, Clone, Copy)]
pub struct AppRule {
    pub label: &'static str,
    pub any: &'static [Cond],
}

use Cond::{Contains, Exact, ExactWithCmd, Prefix};

/// Well-known multi-process browsers. Checked before helper suffixes.
const BROWSERS: &[AppRule] = &[
    AppRule {
        label: "Google Chrome",
        any: &[Prefix("google chrome"), Contains("chrome helper")],
    },
    AppRule {
        label: "Firefox",
        any: &[Contains("firefox")],
    },
    AppRule {
        label: "Safari",
        any: &[Prefix("safari"), Contains("safariweb")],
    },
    AppRule {
        label: "Arc",
        any: &[Prefix("arc"), Contains("arc helper")],
    },
    AppRule {
        label: "Microsoft Edge",
        any: &[Prefix("microsoft edge"), Contains("edge helper")],
    },
    AppRule {
        label: "Brave",
        any: &[Prefix("brave"), Contains("brave helper")],
    },
    AppRule {
        label: "Opera",
        any: &[Contains("opera")],
    },
];

/// Electron and Chromium helpers: "X Helper (Renderer)" → "X". Case-sensitive.
const HELPER_SUFFIXES: &[&str] = &[
    " Helper (Renderer)",
    " Helper (GPU)",
    " Helper (Plugin)",
    " Helper (Service)",
    " Helper",
];

/// Everything after helper suffixes: IDEs, editors, chat apps, runtimes.
const APPS: &[AppRule] = &[
    // JetBrains IDEs run as `java` or `launcher`.
    AppRule {
        label: "IntelliJ IDEA",
        any: &[
            ExactWithCmd("java", "idea"),
            ExactWithCmd("launcher", "idea"),
        ],
    },
    AppRule {
        label: "WebStorm",
        any: &[
            ExactWithCmd("java", "webstorm"),
            ExactWithCmd("launcher", "webstorm"),
        ],
    },
    AppRule {
        label: "CLion",
        any: &[
            ExactWithCmd("java", "clion"),
            ExactWithCmd("launcher", "clion"),
        ],
    },
    AppRule {
        label: "PyCharm",
        any: &[
            ExactWithCmd("java", "pycharm"),
            ExactWithCmd("launcher", "pycharm"),
        ],
    },
    AppRule {
        label: "GoLand",
        any: &[
            ExactWithCmd("java", "goland"),
            ExactWithCmd("launcher", "goland"),
        ],
    },
    AppRule {
        label: "RustRover",
        any: &[
            ExactWithCmd("java", "rustrover"),
            ExactWithCmd("launcher", "rustrover"),
        ],
    },
    AppRule {
        label: "DataSpell",
        any: &[
            ExactWithCmd("java", "dataspell"),
            ExactWithCmd("launcher", "dataspell"),
        ],
    },
    AppRule {
        label: "VS Code",
        any: &[Contains("code helper"), ExactWithCmd("electron", "vscode")],
    },
    AppRule {
        label: "Cursor",
        any: &[
            Contains("cursor helper"),
            ExactWithCmd("electron", "cursor"),
        ],
    },
    AppRule {
        label: "Windsurf",
        any: &[
            Contains("windsurf helper"),
            ExactWithCmd("electron", "windsurf"),
        ],
    },
    AppRule {
        label: "Codex",
        any: &[Contains("codex")],
    },
    AppRule {
        label: "Docker",
        any: &[Prefix("docker"), Contains("com.docker")],
    },
    AppRule {
        label: "Slack",
        any: &[Contains("slack")],
    },
    AppRule {
        label: "Discord",
        any: &[Contains("discord")],
    },
    AppRule {
        label: "Telegram",
        any: &[Contains("telegram")],
    },
    AppRule {
        label: "Zoom",
        any: &[Contains("zoom")],
    },
    AppRule {
        label: "Spotify",
        any: &[Contains("spotify")],
    },
];

/// Dev runtimes: one row per runtime. The bridge column carries projects.
/// Matched on the process name only: a script that renames itself
/// (`uvicorn`, `supervisord`) keeps its name rather than becoming `Python`.
const RUNTIMES: &[AppRule] = &[
    AppRule {
        label: "node",
        any: &[Exact("node"), Exact("node-repl")],
    },
    AppRule {
        label: "bun",
        any: &[Exact("bun")],
    },
    AppRule {
        label: "deno",
        any: &[Exact("deno")],
    },
    AppRule {
        label: "Python",
        any: &[Exact("python"), Exact("python2"), Prefix("python3")],
    },
];

/// Per-platform app identity: extra rules after the common ones, and whether
/// the executable basename is tried when the name matches no rule.
#[derive(Debug, Clone, Copy)]
pub struct AppMatcher {
    extra: &'static [AppRule],
    match_exe: bool,
}

impl AppMatcher {
    pub const fn new(extra: &'static [AppRule], match_exe: bool) -> Self {
        Self { extra, match_exe }
    }

    /// Canonical app name of a process. Falls back to `name`.
    pub fn canonical(&self, name: &str, exe: &str, cmdline: &str) -> String {
        if let Some(label) = self.rule_hit(name, cmdline, true) {
            return label;
        }
        if self.match_exe {
            let exe = exe.strip_suffix(" (deleted)").unwrap_or(exe);
            let base = exe.rsplit('/').next().unwrap_or("");
            if !base.is_empty()
                && let Some(label) = self.rule_hit(base, cmdline, false)
            {
                return label;
            }
        }
        name.to_string()
    }

    fn rule_hit(&self, name: &str, cmdline: &str, runtimes: bool) -> Option<String> {
        let lower = name.to_lowercase();
        let first = |rules: &[AppRule]| {
            rules
                .iter()
                .find(|rule| rule.any.iter().any(|c| c.matches(&lower, cmdline)))
                .map(|rule| rule.label.to_string())
        };
        if let Some(label) = first(BROWSERS) {
            return Some(label);
        }
        if let Some(app) = HELPER_SUFFIXES
            .iter()
            .find_map(|suffix| name.strip_suffix(suffix))
        {
            return Some(app.to_string());
        }
        first(APPS)
            .or_else(|| runtimes.then(|| first(RUNTIMES)).flatten())
            .or_else(|| first(self.extra))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, cmdline: &str) -> String {
        AppMatcher::new(&[], false).canonical(name, "", cmdline)
    }

    #[test]
    fn common_rules_keep_their_order_and_labels() {
        assert_eq!(app("Google Chrome Helper (Renderer)", ""), "Google Chrome");
        assert_eq!(app("Slack Helper (GPU)", ""), "Slack");
        assert_eq!(app("Notion Helper (Renderer)", ""), "Notion");
        assert_eq!(app("Opera Helper", ""), "Opera", "browsers before suffixes");
        assert_eq!(app("Electron", "/Applications/Cursor.app cursor"), "Cursor");
        assert_eq!(app("java", "-Didea.home=/x"), "IntelliJ IDEA");
        assert_eq!(app("launcher", "pycharm"), "PyCharm");
        assert_eq!(app("java", "plain"), "java");
        assert_eq!(app("node-repl", ""), "node");
        assert_eq!(app("python3.12", ""), "Python");
        assert_eq!(app("com.docker.backend", ""), "Docker");
        assert_eq!(app("zsh", ""), "zsh", "no rule keeps the name");
    }

    #[test]
    fn extra_rules_and_exe_basename_apply_only_when_enabled() {
        const EXTRA: &[AppRule] = &[AppRule {
            label: "Google Chrome",
            any: &[Exact("chrome")],
        }];
        let linux = AppMatcher::new(EXTRA, true);
        assert_eq!(
            linux.canonical("chrome", "/opt/google/chrome/chrome", ""),
            "Google Chrome"
        );
        assert_eq!(
            linux.canonical("Isolated Web Co", "/usr/lib/firefox/firefox-bin", ""),
            "Firefox"
        );
        assert_eq!(linux.canonical("bash", "/usr/bin/bash", ""), "bash");
        assert_eq!(
            linux.canonical("uvicorn", "/usr/bin/python3.12", ""),
            "uvicorn",
            "runtimes match the name only"
        );
        assert_eq!(
            linux.canonical("python3", "/usr/bin/python3.12", ""),
            "Python"
        );
        assert_eq!(
            AppMatcher::new(&[], false).canonical(
                "Isolated Web Co",
                "/usr/lib/firefox/firefox-bin",
                ""
            ),
            "Isolated Web Co"
        );
    }
}
