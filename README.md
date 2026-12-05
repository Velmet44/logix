# LOGIX ⚡

A logic gate simulator and circuit builder — a native desktop app written in
**Rust** with [gpui](https://crates.io/crates/gpui) (the GPU-accelerated UI
framework behind Zed). Place gates, wire them up, watch the live simulation,
compile your circuits into reusable ICs, and drive LED matrices and
7-segment displays.

![logix](docs/screenshot.png)

## Features

- **Build circuits** on an infinite, pannable, zoomable canvas (snap-to-grid)
  with a real **document grid** — lines / dots / mixed styles, major +
  minor hierarchy, red origin axes, per-document pitch, zoom-aware LOD.
- **Components**: INPUT toggle, momentary BUTTON, CLOCK (100 ms–5 s, custom
  speeds via right-click), CONST-HI/LO, STEP pulse, SWITCH/BTN banks,
  KEYPAD, LED, RGB lamp, 4-bit **7-segment** display, addressable
  **LED matrix** (persistent framebuffer, up to 64×64, mono or color),
  classic **distinctive-shape gates** (AND, OR, NOT, NAND, NOR, XOR, XNOR),
  and datapath parts: REGISTER, COUNTER, RAM (with cell editor — preload
  it with WE tied low for a ROM), MUX/DEMUX, ADDER/SUB, SHIFT REG,
  MERGE/SPLIT buses (drag pin→pin to wire a whole bundle at once).
- **Live simulation** — discrete tick-based propagation (one gate delay per
  tick), so latches, oscillators and clocked circuits behave properly.
  **NO LAG mode** settles gates instantly for combinational circuits.
- **Document tools** — an annotation layer with a real drawing toolkit:
  freehand pencil, text, rectangle, ellipse, triangle, free polygon, fill +
  stroke with a swatch panel, opacity, z-order, image import (PNG/JPEG/
  WebP/GIF/BMP) and SVG import (rasterized 4× for sharp zooming). Make the
  project look like a proper datasheet; it exports with the SVG export and
  never touches the simulation.
- **Compile circuits into ICs** — select components and Convert to IC: INPUTs/
  BUTTONs become input pins, LEDs become output pins. Saved as `.lic`
  (global library or inside the open project), opened for editing, and live
  in every circuit that uses it. ICs nest inside ICs.
- **Autosave** every ~2 s to `~/.logix/autosave.json`, restored on launch.
- **Demo pack** — 9 ready-made circuits (half adder, SR-latch memory,
  full adder, mux selector, matrix painter, 7-segment, oscillators,
  embedded-IC usage, clock divider chain).
- **Sample projects** — Start page → **Try Sample Projects**. Three complete
  Tier 1 builds (traffic light, combination lock, dice roller), each shipped
  as an importable `.lpr` project with its own README tutorial.

## Controls

| Action                        | Input                                        |
| ----------------------------- | -------------------------------------------- |
| Place component               | click an entry in PARTS (search + filters)   |
| Move component(s)             | drag any selected component                  |
| Select                        | left-click · marquee-drag empty space        |
| Add to selection              | `ctrl`-click                                 |
| Select all / copy / cut / paste | `ctrl-a` / `ctrl-c` / `ctrl-x` / `ctrl-v`  |
| Toggle INPUT (0 ⇄ 1)          | quick click                                  |
| Hold BUTTON                   | press and hold                               |
| Clock speed / matrix size     | right-click → menu (presets + custom `…`)    |
| Wire pins                     | drag pin → pin (or click pin, then pin)      |
| Delete                        | select + `delete`, or right-click → Delete   |
| Duplicate selection           | `d`                                          |
| Convert selection to IC       | `c` or toolbar button (needs INPUT/LED edge) |
| Pan / zoom                    | right-drag / wheel + `+ − 1:1 FIT`           |
| Context menu                  | right-click (component / wire / canvas)      |
| Run / pause                   | `space`                                      |
| Save / open                   | `ctrl-s` / `ctrl-o` (tabs, `●` = unsaved)    |
| Draw shapes / freehand        | `r` rect · `o` ellipse · `g` polygon · `p` pencil |
| Add text / image / SVG        | `x` · `ctrl-i` · `ctrl-g` (DOC rail has all) |
| Cancel wiring / menus / select| `esc`                                       |

## Demo pack

`demos/` (also bundled next to the exe by `build.bat` / `build.sh`, and zipped
in releases) contains 9 circuits to LOAD, plus `demo-circuit.json`:

`01-half-adder` · `02-sr-latch-memory` · `03-full-adder` · `04-mux-selector`
· `05-led-matrix-painter` · `06-seven-segment` · `07-oscillators`
· `08-ic-inception` · `09-clock-divider`

or run one demo directly: `logix demos/02-sr-latch-memory.json`

Demo inputs and outputs are labeled on the canvas (`A`, `B`, `SET`, `RESET`,
`SUM`, `CARRY`, …), so every control is identifiable at a glance.

It also contains Tier 1 sample **project packs** under `demos/samples/`:

`smart-traffic-light` · `electronic-combination-lock` · `latch-dice-roller`

Open them from **Try Sample Projects** on the Start page, or import an `.lpr`
manually with File → Import Project. Each pack includes a `README.md` tutorial;
the Markdown sources live in `demos/samples/readmes/`.

In the project explorer, clicking a file Logix cannot edit — a README, notes,
image, archive, or `project.json` — opens it in your system's default
application, just like double-clicking it in your file manager.

## Building

```bat
build.bat            :: Windows, native MSVC build -> target\release\logix.exe
```

```sh
./build.sh            # Linux/macOS native build -> target/release/logix
./build.sh --windows  # Windows .exe via MinGW gnullvm
                      # -> target/x86_64-pc-windows-gnullvm/release/logix.exe
```

Both scripts pin `CARGO_TARGET_DIR` to the project's own `target/` (so a
global cargo `target-dir` can't redirect the output elsewhere) and copy
`demos/` next to the built exe.

Or build directly with cargo:

```sh
cargo build --release        # Linux binary -> target/release/logix
```

### Windows `.exe` (cross-compiled from Linux)

```sh
# one-time: install llvm-mingw (clang + mingw-w64 CRT)
# https://github.com/mstorsjo/llvm-mingw/releases

export PATH=$HOME/tools/llvm-mingw/bin:$PATH
cargo build --release --target x86_64-pc-windows-gnullvm
# -> target/x86_64-pc-windows-gnullvm/release/logix.exe
```

`.cargo/config.toml` already wires up the gnullvm linker, the static
unwinder (no `libunwind.dll` dependency) and a DPI-awareness manifest.
gpui is vendored under `vendor/patches/gpui`; its HLSL shaders are embedded
at compile time and compiled on the target at startup via `D3DCompile`
(no fxc.exe needed when cross-compiling).
Requires Windows 10 1903+.

Ready-made Windows builds (exe + `demos/`) are attached to releases.

## Project layout

```
src/main.rs     app entry, window creation, key bindings
src/circuit.rs  data model, geometry, simulation engine, IC compiler, JSON,
                document layer (annotation shapes + per-document grid)
src/theme.rs    colours
src/ui.rs       toolbar, palette, canvas rendering, wiring, menus, dialogs
src/project.rs  projects, .lcr/.lic/.lpr formats, IC library, file watcher
src/samples.rs  embedded Tier 1 sample projects + sample-pack tests
src/samples_gen.rs  test-only sample builders and .lpr pack generator
vendor/patches/ vendored gpui (embedded-shader patch) + xattr fix
demos/          demo circuits + sample .lpr packs (bundled next to the exe)
docs/           user guide + Windows release notes
```

## Workspace & file formats

Logix is a document workspace. A **project** is any folder containing
`project.json` — there is no fixed internal layout, circuits and ICs can
live in any subfolders. Projects live by default in
`%USERPROFILE%\.logix\Projects`, each with its own recursive file tree.

| Ext | Name | Content |
|---|---|---|
| `.lcr` | Logix circuit | versioned circuit document (openable, editable) |
| `.lic` | Logix IC | versioned IC document (openable, editable, nestable) |
| `.lpr` | Logix project | zip of a whole project folder (export / import) |

ICs are referenced by stable UUID and refresh live when their `.lic` is
saved; files shared without their library fall back to an embedded
snapshot. Legacy bare-JSON circuits and old `ics/*.json` files still open.

## Simulation model

Every simulation tick (default 80 ms):

1. clocks advance by the elapsed time and toggle on their period,
2. every wire copies its source pin's output value into its destination
   input,
3. every gate re-evaluates its output from its current inputs.

Each gate therefore has a **one-tick propagation delay**, which makes
feedback loops (NOT loop → blinker, NAND SR-latches) well-defined.
**NO LAG mode** instead iterates the whole circuit to a fixed point so
combinational outputs settle instantly.

## License

MIT — see [LICENSE](LICENSE).
