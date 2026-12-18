//! The interactive TUI: event loop, background scans, detail popup.

pub mod app;
mod detail;
mod keys;
pub mod ui;

#[cfg(test)]
mod termination_tests;

use crate::grouping::SortColumn;
use crate::model::ProcessDetail;
use crate::platform::{self, termination};
use crate::scan::{ScanEvent, ScanPipeline};
use anyhow::Result;
use app::{App, ClickAction};
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, MouseEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use keys::handle_termination_key;
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    io,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// Background → main thread.
pub enum Message {
    Scan(ScanEvent),
    Detail(ProcessDetail),
}

/// Start a new background scan; its events carry the new scan id.
fn start_scan(app: &mut App, tx: &mpsc::Sender<Message>) {
    let (scan_id, mode, tx) = (app.start_scan(), app.group_mode, tx.clone());
    thread::spawn(move || {
        ScanPipeline::current().run(platform::current(), scan_id, mode, &mut |event| {
            let _ = tx.send(Message::Scan(event));
        });
    });
}

pub fn run() -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;

    let mut app = App::new();
    let (tx, rx) = mpsc::channel();

    start_scan(&mut app, &tx);

    let tick_rate = Duration::from_millis(100);
    let mut last_tick = Instant::now();

    loop {
        terminal.draw(|f| ui::ui(f, &mut app))?;

        let timeout = tick_rate
            .checked_sub(last_tick.elapsed())
            .unwrap_or(Duration::ZERO);

        if crossterm::event::poll(timeout)?
            && let Ok(ev) = event::read()
        {
            match ev {
                Event::Mouse(mouse) if app.pending_termination.is_none() => match mouse.kind {
                    MouseEventKind::ScrollUp => {
                        if !app.detail_view_open {
                            app.scroll_table(true);
                        }
                    }
                    MouseEventKind::ScrollDown => {
                        if !app.detail_view_open {
                            app.scroll_table(false);
                        }
                    }
                    MouseEventKind::Down(crossterm::event::MouseButton::Left) => {
                        // The detail popup is modal: a click outside dismisses it
                        // and the event is swallowed (no table interaction behind).
                        if app.detail_view_open {
                            app.dismiss_popup_if_outside(mouse.row, mouse.column);
                        } else {
                            // App::click always moves the selection to the
                            // clicked row (even on a double's second click) and
                            // toggles exactly the group under the cursor.
                            if app.click(mouse.row, mouse.column, Instant::now())
                                == ClickAction::OpenDetail
                            {
                                app.detail_view_open = true;
                                app.current_detail = None;
                                detail::show(&app, &tx);
                            }
                        }
                    }
                    MouseEventKind::Down(crossterm::event::MouseButton::Right)
                        if !app.detail_view_open =>
                    {
                        app.toggle_expand();
                    }
                    _ => {}
                },
                Event::Key(key)
                    if !app.detail_view_open
                        && handle_termination_key(&mut app, key, termination::send_sigkill) => {}
                Event::Key(key) => {
                    if app.detail_view_open {
                        match key.code {
                            KeyCode::Char('q') | KeyCode::Esc => app.detail_view_open = false,
                            _ => {}
                        }
                    } else {
                        match key.code {
                            KeyCode::Char('q') => app.quit(),
                            KeyCode::Up | KeyCode::Char('k') => app.prev_group(),
                            KeyCode::Down | KeyCode::Char('j') => app.next_group(),
                            // macOS Fn+↑ / Fn+↓ send PageUp / PageDown
                            KeyCode::PageUp => app.page_up(),
                            KeyCode::PageDown => app.page_down(),
                            KeyCode::Enter => {
                                // If on a leaf process (expanded group sub-row), open detail
                                // If on a group header, toggle expand
                                if let Some((_name, pi)) = app.selected_process() {
                                    if pi.is_some() {
                                        // On a sub-process — open detail
                                        app.detail_view_open = true;
                                        app.current_detail = None;
                                        detail::show(&app, &tx);
                                    } else {
                                        // On a group header — toggle expand
                                        app.toggle_expand();
                                    }
                                }
                            }
                            KeyCode::Char('d') => {
                                app.detail_view_open = true;
                                app.current_detail = None;
                                detail::show(&app, &tx);
                            }
                            KeyCode::Char('r') => {
                                // One scan at a time: deep scans are CPU-heavy.
                                if !app.is_loading && app.deep_settled {
                                    start_scan(&mut app, &tx);
                                }
                            }
                            KeyCode::Char('t') => {
                                app.sort_column = SortColumn::Total;
                                app.sort_desc = true;
                                app.sort_groups();
                            }
                            KeyCode::Char('p') => {
                                app.sort_column = SortColumn::Physical;
                                app.sort_desc = true;
                                app.sort_groups();
                            }
                            KeyCode::Char('s') => {
                                app.sort_column = SortColumn::Swapped;
                                app.sort_desc = true;
                                app.sort_groups();
                            }
                            KeyCode::Char('n') => {
                                app.sort_column = SortColumn::Name;
                                app.sort_desc = false;
                                app.sort_groups();
                            }
                            KeyCode::Tab => app.cycle_group(),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }

        if last_tick.elapsed() >= tick_rate {
            app.on_tick();
            last_tick = Instant::now();
        }

        // Process background events
        while let Ok(event) = rx.try_recv() {
            let current = app.scan_id;
            let event = match event {
                Message::Detail(mut details) => {
                    // Deep values may have arrived while metadata was loading.
                    if let Some(p) = app.all_processes.iter().find(|p| p.pid == details.pid) {
                        details.deep = p.deep;
                    }
                    app.current_detail = Some(details);
                    continue;
                }
                Message::Scan(event) => event,
            };
            match event {
                ScanEvent::SystemMemory(mem) => app.set_system_memory(mem),
                ScanEvent::Processes(id, procs) if id == current => {
                    app.set_processes(procs);
                    app.is_loading = false;
                    app.status_message = Some(format!(
                        "Quick scan done — {} procs",
                        app.all_processes.len()
                    ));
                }
                ScanEvent::Progress(id, progress) if id == current => {
                    app.deep_scan_progress = Some(progress);
                }
                ScanEvent::ProcessDeep(id, results, progress) if id == current => {
                    app.apply_process_deep(&results);
                    app.deep_scan_progress = Some(progress);
                }
                ScanEvent::GroupDeep(id, key, deep, progress) if id == current => {
                    app.apply_group_deep(key, deep);
                    app.deep_scan_progress = Some(progress);
                }
                ScanEvent::Done(id) if id == current => {
                    app.finish_deep_scan();
                    let (measured, unavailable) = app.deep_coverage();
                    app.status_message = Some(format!(
                        "Ready — {} processes, {} {}, unavailable {}",
                        app.all_processes.len(),
                        app.labels.read,
                        measured,
                        unavailable
                    ));
                }
                _ => {} // from an older scan
            }
        }

        if app.should_quit {
            break;
        }
    }

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;
    Ok(())
}
