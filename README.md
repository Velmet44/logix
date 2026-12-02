# LOGIX ⚡

A logic gate simulator and circuit builder — a native desktop app written in
**Rust** with [gpui](https://crates.io/crates/gpui) (the GPU-accelerated UI
framework behind Zed).

![app](https://img.shields.io/badge/platform-Linux%20%7C%20Windows-blue)

## Features

- **Build circuits** on an infinite, pannable canvas with a snap-to-grid.
- **Components**: INPUT toggle, momentary BUTTON, CLOCK (click to cycle
  100 ms–5 s), LED indicator, 4-bit **7-segment** hex display, and gates with
  classic **distinctive-shape symbols**: AND, OR, NOT, NAND, NOR, XOR, XNOR.
- **Wiring** — drag from any pin to another pin (or click pin → pin).
  Wires are coloured by the live signal (green = high). Feedback wiring
  is allowed: wire a NOT to itself to build an oscillator.
- **Live simulation** — discrete tick-based propagation (one gate delay per
  tick), so latches, oscillators and clocked circuits behave properly.
  Run/pause with SPACE, cycle tick speed with the SPD button.
- **Autosave** — your circuit is saved to `~/.logix/autosave.json` every
  ~2 s and restored on the next launch. SAVE/LOAD (`ctrl-s` / `ctrl-o`)
  manage explicit `.json` files.
- **Demo circuit** (`ctrl-d` or DEMO) — a half adder, a blinking loop and a
  **NAND SR-latch** memory (press SET/RESET, the LED remembers).
- **Compile circuits into ICs** — MAKE IC turns the whole canvas into a named,
  described chip whose pins are just its INPUT/BUTTONs and LEDs. ICs are saved
  to `~/.logix/ics/<name>.json` and appear in the palette's IC LIBRARY on the
  next launch. ICs nest inside other ICs.
- **LED matrix display** — addressable framebuffer output: X/Y address bits,
  DATA and WRITE pins; the image persists until rewritten. Right-click to
  resize to any WxH up to 64x64 (`32x32`, `8x8`, …).
- **Built-in multiplexer ICs** — MUX-2:1, MUX-4:1 and MUX-8:1 in the IC
  library, compiled from real gates (S0 is the LSB).
- **Custom clock speeds** — right-click a CLOCK to open a speed menu with
  presets from 0.1 ms to 5 s, or type any period/frequency
  (`0.1ms`, `250us`, `10hz`, `2khz`…). Periods faster than the simulation
  tick alias to the tick rate.
- Keyboard: `delete`/`backspace` removes the selected component,
  `escape` cancels wiring/selection.

## Controls

| Action                      | Input                                   |
| --------------------------- | --------------------------------------- |
| Place component             | click an entry in the left palette      |
| Move component              | drag it                                 |
| Toggle INPUT (0 ⇄ 1)        | quick click on the component            |
| Change CLOCK period         | quick click on the clock                |
| Wire pins                   | drag pin → pin, or click pin then pin   |
| Cut a wire                  | right-click on the wire                 |
| Duplicate selection         | `d`                                     |
| Cancel wiring               | `esc` or click empty canvas             |
| Pan                         | drag empty canvas                       |
| Zoom                        | mouse wheel (cursor-anchored), + / − / 1:1 / FIT buttons, `f` |
| Delete component            | right-click, or select + `delete`       |
| Run / pause                 | `space` or RUN button                   |

## Building

```sh
cargo build --release          # Linux binary
```

### Windows `.exe` (cross-compiled from Linux)

```sh
# one-time: install llvm-mingw (clang + mingw-w64 CRT)
# https://github.com/mstorsjo/llvm-mingw/releases

export PATH=$HOME/tools/llvm-mingw/bin:$PATH
cargo build --release --target x86_64-pc-windows-gnullvm
# -> target/x86_64-pc-windows-gnullvm/release/logix.exe
```

`.cargo/config.toml` already wires up the gnullvm linker, the static unwinder
(no `libunwind.dll` dependency) and a DPI-awareness manifest
(`vendor/winres/gpui-res.o`, built once with llvm-mingw's `windres`).
gpui is vendored under `vendor/patches/gpui` so its DirectX shaders compile
at runtime on the target (no fxc.exe needed) — see `[patch.crates-io]` in
`Cargo.toml`. Requires Windows 10 1903+ (any 2020s-era Windows).

A ready-made `dist/logix-windows.zip` is included.

## Project layout

```
src/main.rs    app entry, window creation, key bindings
src/circuit.rs data model, geometry, discrete-time simulation engine, JSON
src/theme.rs   colours
src/ui.rs      toolbar, palette, canvas rendering, mouse/wiring interactions
```

## Simulation model

Every simulation tick (default 80 ms):

1. clocks advance by the elapsed time and toggle on their period,
2. every wire copies its source pin's output value into its destination
   input,
3. every gate re-evaluates its output from its current inputs.

Each gate therefore has a **one-tick propagation delay**, which makes
feedback loops (e.g. a NOT gate wired to itself → blinker, SR latches)
well-defined and fun to watch.
