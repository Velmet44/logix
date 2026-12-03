# AGENTS.md — Logix

Rust + gpui (vendored) desktop logic-gate simulator. Single binary crate:
`main.rs` (actions/keybindings) · `circuit.rs` (sim engine) · `project.rs`
(files/projects) · `ui.rs` (~6k lines, all UI) · `theme.rs`. Tests are inline
`#[cfg(test)]` modules; run everything with `cargo test`.

## Verify, don't build

- **Never run `cargo build`, `build.bat`, or `build.sh` yourself** — the human
  runs release builds. Verify with `cargo test` (compiles too) or `cargo check`.
- Background shell jobs report back on their own — never poll for them.
- `cargo test` compiles the debug profile quickly; a full release build takes
  ~15–20 min. Don't trigger one.
- UI changes can't be screenshot-verified headless; the codebase has env-var
  hooks for it instead: `LOGIX_ZOOM`, `LOGIX_DIALOG`, `LOGIX_CLKMENU`,
  `LOGIX_MATRIX` force dialogs/menus open at startup (see `LogixApp::new`).

## Build system (for reference only — don't invoke it)

- `build.bat` (Windows MSVC) and `build.sh` (Linux/macOS, `--windows` for
  gnullvm cross-compile via llvm-mingw) pin `CARGO_TARGET_DIR` to the repo's
  own `target/`, because a global cargo `target-dir` once silently redirected
  output to `E:/LOREZ-env/target`. Never assume where `target/` lives.
- `Cargo.lock` is committed; CI builds with `--locked`.
- `.cargo/config.toml` paths must stay **workspace-relative** (they were once
  absolute `/home/...` paths and broke every other machine). Per-machine
  overrides go in `.cargo/config.local.toml` (gitignored).

## Vendored gpui (`vendor/patches/`, `[patch.crates-io]`)

- HLSL shaders are `include_str!`'d at compile time and compiled at runtime via
  in-memory `D3DCompile` (`build_shader_blob` in `directx_renderer.rs`); the
  single `#include "alpha_correction.hlsl"` is resolved by textual
  substitution. No fxc.exe needed anywhere. Don't reintroduce
  `D3DCompileFromFile` with a `CARGO_MANIFEST_DIR` path — it can never exist on
  end-user machines and kills startup with "Error creating DirectWriteTextSystem".
- `resources/windows/{gpui.rc,gpui.manifest.xml}` must exist inside the vendored
  crate or native Windows builds fail with `RC1110`.
- `#[implement(...)]` is WinRT-only. For plain COM interfaces (e.g.
  `ID3DInclude`) write the vtable glue manually.
- Never commit build output under `vendor/` (e.g. `vendor/patches/gpui/target/`
  — gitignored) and never commit exe/zip artifacts; releases ship binaries via CI.

## Releases (CI)

- `check.yml`: PR + master push — build + `cargo test` on Windows and Linux
  (Linux needs the XCB/wayland/fontconfig dev packages listed in the workflow).
- `release.yml`: push to `master` only — release builds on both OSes, stages
  exe/binary + `demos/` + docs, then force-moves the rolling **`latest`**
  prerelease tag (delete + recreate) and re-uploads assets. `concurrency:
  cancel-in-progress` keeps only the newest run. Publish job needs
  `contents: write` **and** a checkout step (`gh` resolves the repo from git).
- Demos live in `demos/` (bundled next to the exe by the build scripts).
  There is no `dist/` directory anymore.

## gpui UI gotchas learned the hard way

- Hit-test radii and click thresholds must be divided by zoom, or they break at
  extreme zoom levels (`find_wire_at`, `find_pin_at`, click-vs-drag).
- `on_mouse_down(Right)` on a component swallows the event; canvas-level
  handlers (pan, context menus) only fire if components don't consume it.
- New popups/menus must be dismissible everywhere: close them on canvas clicks,
  pin clicks, tab switches, and `Esc` — otherwise they linger.
- Keep the key context in mind: typing is routed manually in `root_key_down`
  when a dialog/prompt/search field is open; use `key_char` (the OS-typed
  character), never the physical `key` name, or Shift/symbols/AltGr/IME input breaks.
- `Stateful<Div>` vs `Div`: `.id()` returns `Stateful`; `overflow_y_scroll`
  only exists on it. Watch out for `col` shadowing the `col()` color helper.

## Data model constraints

- One gate delay per simulation tick (`tick`); `tick_instant` settles to a
  fixed point for NO LAG mode. Nested ICs tick their inner circuits;
  `MAX_IC_DEPTH` caps pathological nesting.
- `.lcr` / `.lic` files are versioned envelopes with stable UUIDs; always add
  `#[serde(default)]` to new serialized fields so old saves and the demo pack
  keep loading. Bare-JSON legacy circuits load via fallback — don't break it.
- IC references resolve by UUID with embedded-snapshot fallback; the
  `Builtin` `IcScope` variant is retired but must keep deserializing.
- User-data paths must check `HOME` then fall back to `USERPROFILE`
  (Windows has no `HOME`): autosave, `~/.logix/ics`, `~/...Projects`.
- `MAX_IC_DEPTH`-style guards and `HashSet`-based selection replace older
  single-selection code — check all `selected` uses when touching selection.

## Repo habits

- Single `master` branch, push directly; commit messages are short summaries
  ("Fix …", "Add CI: …"). Don't push without being asked.
- `check.log` in the repo root is the scratch verification log (gitignored).
