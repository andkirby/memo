//! Key handling for the force-quit confirmation.

use super::app::App;
use crate::platform::termination::ProcessIdentity;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::io;

/// Handle `x` (request), `y` (confirm), `n`/`q`/Esc (cancel). Returns true
/// when the key was consumed. `send` delivers SIGKILL to an identity; tests
/// pass a fake.
pub fn handle_termination_key(
    app: &mut App,
    key: KeyEvent,
    send: impl FnOnce(ProcessIdentity) -> io::Result<()>,
) -> bool {
    let plain_press = key.kind == KeyEventKind::Press && key.modifiers == KeyModifiers::NONE;
    if app.pending_termination.is_some() {
        if plain_press {
            match key.code {
                KeyCode::Char('y') => app.confirm_termination(send),
                KeyCode::Esc | KeyCode::Char('n' | 'q') => app.cancel_termination(),
                _ => {}
            }
        }
        return true;
    }
    if plain_press && key.code == KeyCode::Char('x') {
        app.request_termination();
        return true;
    }
    false
}
