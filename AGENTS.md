# AGENTS.md — Logix

Rust + gpui (vendored) desktop logic-gate simulator. Single binary crate:
`main.rs` (actions/keybindings) · `circuit.rs` (~2.7k lines: model, tick
engine, SVG export) · `project.rs` (files/projects) · `ui.rs` (~8.6k lines,
all UI) · `theme.rs`. 29 placeable `Kind`s (gates + inputs/outputs +
datapath parts: banks, keypad, register, counter, RAM, mux/demux, adder,
shift, split/merge, RGB). Tests are inline `#[cfg(test)]` modules; run
everything with `cargo test --locked`.

## Verify, don't build

- **Never run `cargo build`, `build.bat`, or `build.sh` yourself** — the human
  runs release builds. Verify with `cargo test --locked` (compiles too, and
  matches CI) or `cargo check`.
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
- Keep the key context in mind: typing is routed manually in `root_key_down`
  when a dialog/prompt/search field is open; use `key_char` (the OS-typed
  character), never the physical `key` name, or Shift/symbols/AltGr/IME input breaks.
- `Stateful<Div>` vs `Div`: `.id()` returns `Stateful`; `overflow_y_scroll`
  only exists on it. Never name a loop variable `col` — it shadows the
  `col()` color helper and fails with E0618 (a `for col in …` binding broke
  a whole render arm this way).
- New overlays/popups need four touch points or they linger or swallow
  keys: (1) a field on `LogixApp`, (2) the `menu_open` key-context check +
  `Esc` handling in `root_key_down`, (3) pre-rendered before the element
  chain in `render()` (borrow fix — see the existing overlay block),
  (4) clearing on canvas clicks, pin clicks, and tab switches.
- Render pin values only through `out_bit(ix)` — never `out`/`outs`
  directly, or single- vs multi-output parts will read stale state.

## Data model constraints

- One gate delay per simulation tick (`tick`); `tick_instant` settles to a
  fixed point for NO LAG mode. Nested ICs tick their inner circuits;
  `MAX_IC_DEPTH` caps pathological nesting.
- Once-per-tick logic (clocks, STEP arming, Counter edge detect) lives in
  the `tick_step` advance block, **not** in `step_once` passes — NO LAG runs
  64 passes per tick and would re-fire anything placed there. Everything
  else evaluates per pass.
- Output state is split: single-output parts drive `out`, multi-output
  natives and ICs drive `outs` (`drives_outs()` decides; `init_state`
  sizes `outs` only for those). Persistent vectors (`sbits`, `ram`,
  `cframe`) survive rebuilds when their size still matches — never clear
  them unconditionally.
- Structural edits must `push_undo()` first; drags commit the snapshot on
  the first real move (`DragState::undo_committed`); cell editors push on
  first touch. Momentary presses (Button, BtnBank, Keypad) never push.
- Bus wiring goes through `connect_bus` (pin-for-pin, one undo step) and
  only for matching `bus_port` pairs with equal widths; anything else uses
  `connect`. `convert_plan` rejects SwitchBank/BtnBank/Keypad/Step from IC
  conversion — only INPUT/BUTTON become pins, LEDs become outputs.
- Adding a `Kind` touches: enum + `name`/`inputs`/`outputs`, `num_inputs` /
  `num_outputs`, `size` / `pin_at` (+ `bus_pin_label`, `pin_is_bus`,
  `bus_port` for bus parts), a `step_once` arm (or per-step handling),
  `init_state`, `CompFilter::matches`, `kind_color`, `convert_plan` rules,
  a `render_components` body (+ context-menu entries), and sim + serde
  tests. The compiler catches the matches; the checklist catches the rest.
- `.lcr` / `.lic` files are versioned envelopes with stable UUIDs; always add
  `#[serde(default)]` to new serialized fields so old saves and the demo pack
  keep loading. Bare-JSON legacy circuits load via fallback — don't break it.
- `Circuit.doc` is the annotation layer (shapes + per-document `GridProps`).
  It's documentation only: `compile_ic` strips it, and nothing in the sim
  (`step_once`, `init_state`, filters) may read it. Image bytes live in
  `Arc<ImageAsset>` so undo snapshots don't duplicate megabytes.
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
