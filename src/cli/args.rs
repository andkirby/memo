//! Command-line flags. Flag names and values are the same on every OS.

use crate::grouping::{GroupMode, SortColumn};
use clap::{CommandFactory, Parser, Subcommand, error::ErrorKind};

#[derive(Parser, Debug)]
#[command(
    name = "memo",
    about = "Quick memory usage analysis",
    version,
    disable_version_flag = true,
    args_conflicts_with_subcommands = true
)]
pub struct Args {
    /// Print version
    #[arg(short = 'v', long, action = clap::ArgAction::Version)]
    version: Option<bool>,

    /// CLI mode (dump to stdout and exit)
    #[arg(long)]
    pub cli: bool,

    /// RSS-only process scan (requires --cli, skips footprint)
    #[arg(long, requires = "cli")]
    pub quick: bool,

    /// Show ungrouped process list
    #[arg(long)]
    pub ps: bool,

    /// Sort by total (default: Apple footprint), rss, swap (compressed or
    /// swapped), or name. `footprint` is accepted for total.
    /// With --quick, use rss (default) or name.
    #[arg(long)]
    pub sort: Option<String>,

    /// Group mode for --cli: app, project
    #[arg(long, default_value = "app")]
    pub group: String,

    #[command(subcommand)]
    pub command: Option<Command>,
}

impl Args {
    pub fn sort_column(&self) -> Result<SortColumn, clap::Error> {
        match (self.quick, self.sort.as_deref()) {
            (_, Some("rss")) | (true, None) => Ok(SortColumn::Physical),
            (_, Some("name")) => Ok(SortColumn::Name),
            (false, Some("swap")) => Ok(SortColumn::Swapped),
            (false, _) => Ok(SortColumn::Total),
            (true, Some(value)) => Err(Self::command().error(
                ErrorKind::InvalidValue,
                format!("--sort {value} is unavailable with --quick. Use rss or name."),
            )),
        }
    }

    pub fn group_mode(&self) -> GroupMode {
        match self.group.as_str() {
            "project" => GroupMode::Project,
            _ => GroupMode::App,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Project-scoped memory snapshot for agents (RSS only)
    Inspect {
        /// Machine-readable JSON on stdout (single line)
        #[arg(long)]
        json: bool,

        /// Project directory (default: nearest enclosing .git / marker)
        #[arg(long, value_name = "PATH")]
        project: Option<String>,

        /// Max processes to list, >= 1
        #[arg(long, value_name = "N", default_value = "5")]
        limit: String,
    },
}
