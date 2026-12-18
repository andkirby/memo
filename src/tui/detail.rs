//! Detail popup data: memory from the scan, metadata fetched in background.

use super::Message;
use super::app::App;
use crate::platform;
use std::{sync::mpsc, thread};

/// Open the detail popup for the selected row. Memory values come from the
/// already-scanned data; metadata (cmd, exe, cwd, parent) is fetched on a
/// background thread.
pub fn show(app: &App, tx: &mpsc::Sender<Message>) {
    let target = if let Some((gi, pi)) = app.selected_location() {
        if let Some(pidx) = pi {
            app.groups.get(gi).and_then(|g| g.processes.get(pidx))
        } else {
            app.groups.get(gi).and_then(|g| g.processes.first())
        }
    } else {
        None
    };

    if let Some(proc) = target.cloned() {
        let tx = tx.clone();
        thread::spawn(move || {
            let detail = platform::current().processes.detail(&proc);
            let _ = tx.send(Message::Detail(detail));
        });
    }
}
