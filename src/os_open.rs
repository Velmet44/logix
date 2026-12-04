//! Hand files Logix cannot edit to the operating system's default handler.
//!
//! Used by the project explorer for READMEs, notes, images, archives and the
//! project manifest. On Windows the `open` crate's `shellexecute-on-windows`
//! feature routes this through `ShellExecuteExW` — the same path as
//! double-clicking the file in Explorer. macOS and Linux use `open` /
//! `xdg-open` under the hood.

use std::path::Path;

/// Result of asking the OS to open a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenOutcome {
    /// The launcher accepted the request.
    Opened,
    /// The user dismissed the OS "How do you want to open this file?" chooser.
    Cancelled,
}

/// Open `path` with the system's default application.
///
/// Returns `Err` only when the launcher could not be started; the launched
/// application itself runs independently.
pub fn open_in_default_app(path: &Path) -> Result<OpenOutcome, String> {
    match open::that_detached(path) {
        Ok(()) => Ok(OpenOutcome::Opened),
        // ERROR_CANCELLED from ShellExecuteExW: the user closed the chooser.
        // Treat it as a no-op rather than an error worth showing in red.
        Err(e) if e.raw_os_error() == Some(1223) => Ok(OpenOutcome::Cancelled),
        Err(e) => Err(e.to_string()),
    }
}
