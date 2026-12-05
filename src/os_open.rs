//! Hand files Logix cannot edit to the operating system's default handler.
//!
//! Used by the project explorer for READMEs, notes, images, archives and the
//! project manifest.
//!
//! On Windows this starts `explorer.exe` with the path instead of calling
//! `ShellExecuteExW` from the UI thread. ShellExecuteEx can run a nested
//! message loop for DDE and association prompts, which re-enters gpui while it
//! is still updating the app and aborts the process. Explorer is the component
//! that implements a double-click, so the target application is the same, and
//! spawning it is asynchronous. macOS and Linux use the `open` crate.

use std::path::Path;

#[cfg(target_os = "windows")]
use std::process::Command;

/// Open `path` with the system's default application.
///
/// Returns `Err` only when the launcher could not be started; the launched
/// application itself runs independently.
pub fn open_in_default_app(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_command(path)?
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("couldn't start Explorer: {e}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        open::that_detached(path).map_err(|e| e.to_string())
    }
}

/// Build the Explorer hand-off used on Windows.
///
/// Explorer parses its own command line, so resolve the path first: an
/// absolute target can never be mistaken for one of its `/select,` style
/// switches.
#[cfg(target_os = "windows")]
fn windows_command(path: &Path) -> Result<Command, String> {
    let path = std::path::absolute(path).map_err(|e| format!("couldn't resolve path: {e}"))?;
    let mut command = Command::new("explorer.exe");
    command.arg(path);
    Ok(command)
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    fn explorer_args(path: &Path) -> (std::ffi::OsString, Vec<std::ffi::OsString>) {
        let command = windows_command(path).unwrap();
        (
            command.get_program().to_os_string(),
            command.get_args().map(|arg| arg.to_os_string()).collect(),
        )
    }

    #[test]
    fn explorer_gets_one_absolute_target() {
        let (program, args) = explorer_args(Path::new("demos/README.txt"));
        assert_eq!(program, "explorer.exe");
        assert_eq!(args.len(), 1);
        assert!(Path::new(&args[0]).is_absolute());
        assert!(Path::new(&args[0]).ends_with("demos/README.txt"));
    }

    #[test]
    fn explorer_target_cannot_look_like_a_switch() {
        let (_, args) = explorer_args(Path::new("-logix open test.txt"));
        assert_eq!(args.len(), 1);
        let target = args[0].to_string_lossy();
        assert!(!target.starts_with('-'));
        assert!(!target.starts_with('/'));
    }
}
