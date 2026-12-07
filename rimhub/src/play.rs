//! Starting RimWorld. A stub until the launcher lands: another change replaces this file.

use crate::app::App;

/// Starts the installed game with the saved load order; says what happened, or why not.
pub fn launch(app: &mut App) -> Result<String, String> {
    let _ = app;
    Err("Launching RimWorld isn't wired yet".into())
}
