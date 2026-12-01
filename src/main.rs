// logix — logic gate simulator & circuit builder
// Hide the console window in release builds on Windows.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
mod circuit;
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
        ClearCircuit,
        LoadDemo,
        CycleSpeed,
        DuplicateSelection
    ]
);

pub fn main() {
    let demo = std::env::args().any(|a| a == "--demo");
    Application::new().run(move |cx| {
        cx.bind_keys([
            KeyBinding::new("backspace", DeleteSelection, None),
            KeyBinding::new("delete", DeleteSelection, None),
            KeyBinding::new("escape", CancelPending, None),
            KeyBinding::new("ctrl-s", SaveCircuit, None),
            KeyBinding::new("ctrl-o", LoadCircuit, None),
            KeyBinding::new("space", ToggleRun, None),
            KeyBinding::new("ctrl-d", LoadDemo, None),
            KeyBinding::new("d", DuplicateSelection, None),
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
            |window, cx| cx.new(|cx| LogixApp::new(demo, window, cx)),
        )
        .unwrap();

        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.activate(true);
    });
}
