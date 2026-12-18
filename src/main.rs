mod cli;
mod grouping;
mod inspect;
mod model;
mod platform;
mod scan;
mod tui;

use anyhow::Result;
use clap::Parser;
use cli::args::{Args, Command};
use crossterm::{
    event::DisableMouseCapture,
    execute,
    terminal::{LeaveAlternateScreen, disable_raw_mode},
};
use std::{fs::File, io};

fn main() -> Result<()> {
    let raw_args: Vec<_> = std::env::args_os().collect();
    let json_requested =
        raw_args.iter().any(|arg| arg == "inspect") && raw_args.iter().any(|arg| arg == "--json");
    let args = match Args::try_parse_from(&raw_args) {
        Ok(args) => args,
        Err(error) => {
            if json_requested && error.use_stderr() {
                println!(
                    "{}",
                    serde_json::json!({
                        "version": inspect::REPORT_VERSION,
                        "error": { "code": "bad_argument", "message": error.to_string() }
                    })
                );
                std::process::exit(2);
            }
            error.exit();
        }
    };

    if let Some(Command::Inspect {
        json,
        project,
        limit,
    }) = &args.command
    {
        let code = inspect::run(inspect::InspectArgs {
            json: *json,
            project: project.clone(),
            limit: limit.clone(),
        });
        std::process::exit(code);
    }

    if args.cli || args.ps {
        let sort = args.sort_column().unwrap_or_else(|error| error.exit());
        match cli::run(args, sort) {
            // `memo --cli | head` closes stdout early; that is not an error.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
            result => result?,
        }
    } else {
        if let Ok(file) = File::create("/dev/null") {
            use std::os::unix::io::AsRawFd;
            unsafe {
                libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO);
            }
        }
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = disable_raw_mode();
            let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
            hook(info);
        }));
        tui::run()?;
    }
    Ok(())
}
