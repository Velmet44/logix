// logix — logic gate simulator & circuit builder
// Hide the console window in release builds on Windows.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
mod circuit;
mod os_open;
mod project;
mod samples;
#[cfg(test)]
mod samples_gen;
mod theme;
mod ui;

use gpui::{
    actions, prelude::*, px, size, Application, Bounds, KeyBinding, WindowBounds, WindowOptions,
};
use ui::LogixApp;

actions!(
    logix,
    [
        DeleteSelection,
        CancelPending,
        SaveCircuit,
        LoadCircuit,
        ToggleRun,
        StepOnce,
        ClearCircuit,
        LoadDemo,
        CycleSpeed,
        CycleTurbo,
        DuplicateSelection,
        CopySelection,
        CutSelection,
        PasteSelection,
        SelectAll,
        ConvertSelection,
        UndoEdit,
        RedoEdit,
        TogglePalette,
        ExportSvg,
        ImportLic,
        ExportLic,
        OpenShortcuts,
        OpenSettings,
        ToolPencil,
        ToolText,
        ToolRect,
        ToolEllipse,
        ToolPolygon,
        ImportImage,
        ImportSvg
    ]
);

/// First non-flag command-line argument that names an existing file.
///
/// Accepts any extension: "Open with Logix" on a README or PDF reaches
/// `LogixApp::open_path`, which hands unsupported files to the OS.
fn first_file_arg(args: &[String]) -> Option<std::path::PathBuf> {
    args.iter()
        .skip(1)
        .find(|a| !a.starts_with('-') && std::path::Path::new(a).is_file())
        .map(std::path::PathBuf::from)
}

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    let demo = args.iter().any(|a| a == "--demo");
    let open_file = first_file_arg(&args);
    Application::new().run(move |cx| {
        cx.bind_keys([
            KeyBinding::new("backspace", DeleteSelection, Some("Logix")),
            KeyBinding::new("delete", DeleteSelection, Some("Logix")),
            KeyBinding::new("escape", CancelPending, Some("Logix")),
            KeyBinding::new("ctrl-s", SaveCircuit, Some("Logix")),
            KeyBinding::new("ctrl-o", LoadCircuit, Some("Logix")),
            KeyBinding::new("space", ToggleRun, Some("Logix")),
            KeyBinding::new("n", StepOnce, Some("Logix")),
            KeyBinding::new("ctrl-space", StepOnce, Some("Logix")),
            KeyBinding::new("ctrl-d", LoadDemo, Some("Logix")),
            KeyBinding::new("d", DuplicateSelection, Some("Logix")),
            KeyBinding::new("ctrl-c", CopySelection, Some("Logix")),
            KeyBinding::new("ctrl-x", CutSelection, Some("Logix")),
            KeyBinding::new("ctrl-v", PasteSelection, Some("Logix")),
            KeyBinding::new("ctrl-a", SelectAll, Some("Logix")),
            KeyBinding::new("c", ConvertSelection, Some("Logix")),
            KeyBinding::new("t", CycleSpeed, Some("Logix")),
            KeyBinding::new("shift-t", CycleTurbo, Some("Logix")),
            KeyBinding::new("ctrl-shift-c", ClearCircuit, Some("Logix")),
            KeyBinding::new("ctrl-z", UndoEdit, Some("Logix")),
            KeyBinding::new("ctrl-y", RedoEdit, Some("Logix")),
            KeyBinding::new("ctrl-shift-z", RedoEdit, Some("Logix")),
            KeyBinding::new("ctrl-k", TogglePalette, Some("Logix")),
            KeyBinding::new("ctrl-e", ExportSvg, Some("Logix")),
            KeyBinding::new("f1", OpenShortcuts, Some("Logix")),
            KeyBinding::new("ctrl-,", OpenSettings, Some("Logix")),
            // Document drawing tools (Esc returns to Select).
            KeyBinding::new("p", ToolPencil, Some("Logix")),
            KeyBinding::new("r", ToolRect, Some("Logix")),
            KeyBinding::new("o", ToolEllipse, Some("Logix")),
            KeyBinding::new("g", ToolPolygon, Some("Logix")),
            KeyBinding::new("x", ToolText, Some("Logix")),
            KeyBinding::new("ctrl-i", ImportImage, Some("Logix")),
            KeyBinding::new("ctrl-g", ImportSvg, Some("Logix")),
        ]);

        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("logix — logic gate playground".into()),
                    ..Default::default()
                }),
                focus: true,
                window_min_size: Some(size(px(960.), px(640.))),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| LogixApp::new(demo, open_file, window, cx)),
        )
        .unwrap();

        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::first_file_arg;
    use std::path::PathBuf;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("logix-args-{}-{tag}", std::process::id()))
    }

    #[test]
    fn first_file_arg_accepts_any_extension() {
        let dir = temp_path("ext");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let readme = dir.join("README.md");
        std::fs::write(&readme, "# hi").unwrap();

        let args = vec![
            "logix".to_string(),
            "--demo".to_string(),
            readme.to_string_lossy().to_string(),
        ];
        assert_eq!(first_file_arg(&args), Some(readme));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_file_arg_ignores_directories_and_flags() {
        let dir = temp_path("dir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let args = vec![
            "logix".to_string(),
            "--demo".to_string(),
            dir.to_string_lossy().to_string(),
        ];
        assert_eq!(first_file_arg(&args), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
