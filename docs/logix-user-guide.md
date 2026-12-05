# LOGIX — User Guide
*Logic gate playground — every component and control explained*

---

## The Components (left palette)

Click any entry to place it in the middle of the canvas.

### INPUT  🟠
A toggle switch. **Quick-click** it to flip between `0` and `1`.
Its output pin (right side) drives whatever it's wired to.

### BUTTON  ⚪
A momentary push-button: output is `1` **only while you hold the mouse
down** on it, and drops back to `0` when you release. Use it for SET /
RESET / WRITE pulses.

### CLOCK  🔴
A square-wave generator.
- **Quick-click** → cycles presets: 100ms, 250ms, 500ms, 1s, 2s, 5s
- **Right-click** → speed menu: presets from **0.1 ms to 5 s**, or type
  any value: `0.1ms`, `250us`, `10hz`, `2khz`, `2s`… (ENTER or APPLY)
- The body shows the current period and pulses with the signal.
- Periods faster than the simulation tick blink at the tick rate.

### LED  🟢
An output indicator. Lights up bright green when its input pin is high.
Wire it to anything to see a live signal.

### 7-SEG  🔴
A 7-segment hex display with **4 input pins** (bit 0 = I1 … bit 3 = I4).
It shows the hexadecimal digit for the 4-bit binary value 0–F.
Classic use: 4 toggles → display.

### MATRIX  🟢
An addressable **LED matrix with memory** (a framebuffer).
Pins (left side): `X0..Xn` address bits, `Y0..Ym` address bits, `D` data,
`W` write.
- While **W = 1**, the pixel at (X, Y) is set to **D** — and *stays* lit
  until you rewrite that pixel. So you can paint persistent images.
- Address width grows automatically: 8×8 needs 3+3 bits, 32×32 needs 5+5.
- **Right-click** → resize menu: presets 8x8, 16x16, 32x32, 64x64, 8x32,
  32x8, or type any `WxH` (max 64×64). Resizing clears the screen.
- **Right-click → Matrix Depth…** switches between mono and color:
  `Mono` (1 data wire per pixel) or 1/2/4 bits per red/green/blue channel
  (3/6/12 data wires). The framebuffer stores packed color per pixel.
- The image is saved inside the circuit file.

### CONST-HI / CONST-LO  🟢⬛
Fixed `1` / fixed `0` sources. Unlike an INPUT left on, they can never be
clicked by accident — use them for enables, select-line tie-offs, and
decoder tricks. One output pin each, no configuration.

### STEP  🟡
A single-pulse source: click it and it emits `1` for exactly one
simulation tick, then goes quiet. Walk a counter, register, or RAM forward
by hand — the debugging companion to the `N` single-step key.

### SWITCH BANK / BTN BANK  🟠⬜
A row of N switches in one box. Click a cell to flip it (SWITCH, saved
with the circuit) or hold it (BTN, momentary — release clears it).
- **Right-click → Width…** or type a number (1–32, default 8).
- A width-4 BTN BANK is a D-pad; a wide SWITCH BANK sets an
  operand/address without placing a dozen INPUTs.

### KEYPAD  🟧
A grid of keys (default 4×4) that outputs the pressed key as a binary
number, plus a `VALID` pin that is high while any key is held. Calculator
digit entry with no hand-built encoder.
- **Right-click → Width…** to set the grid (`WxH`, 1–8 each).

### REGISTER  🔵
W transparent latch bits with one write-enable: while **WE = 1** the
outputs follow the `D` inputs; when WE drops, the values freeze and hold.
Program counter, accumulator, calculator memory, game state.
- **Right-click → Width…** (1–16). Level-sensitive (transparent while
  enabled) — no edge semantics, same as the rest of the engine.

### COUNTER  🔵
W-bit counter with `CLK` + `RST` + `EN`. Counts up on each rising clock
edge while enabled; reset zeroes it. Scores, timers, PC stepping, RAM
address walking. Drive CLK from a CLOCK part or a STEP part for manual
stepping.
- **Right-click → Width…** (1–16).

### RAM  🟣
A real memory: `A` address in, `D` data in, `WE` write-enable in,
`Q` data out. Asynchronous read, level-sensitive write; contents save
with the circuit.
- **Right-click → Width…** for geometry (`cells × bits`, default 8×8,
  max 1024×16), **Edit Cells…** for the cell editor (click cells to set
  bits). Preload values and tie `WE` to CONST-LO and the RAM *is* a ROM.

### MUX / DEMUX  🔵🟣
N-to-1 selector / 1-to-N router with select pins. ALU operand choice,
signal routing, register-file reads — and with data tied to CONST-HI, a
DEMUX is an address/chip-select decoder, no third part needed.
- **Right-click → Width…** snaps to 2/4/8 data inputs.

### ADDER  🩵
W-bit add/subtract with `SUB` select, carry in/out and a zero flag.
Subtraction plus the zero flag also gives you comparison.
- **Right-click → Width…** (1–16).

### SHIFT REG  🩵
W bits that shift left/right one step per tick (`SH` + `DIR`, serial in
`SI`) or parallel-load (`LD` + `D`). Shift-and-add multiply/divide,
scrolling text, dice/randomness with an XOR.
- **Right-click → Width…** (1–16).

### MERGE / SPLIT  🔵
N individual wires bundled into one routable bus (MERGE) and back out
again (SPLIT). Still N boolean wires underneath — purely organizational,
drawn thick so a bus reads as a bus. See Wiring for the one-drag trick.
- **Right-click → Width…** (1–32).

### RGB  🩷
A lamp showing any of 8–4096 colors with no analog system: three input
groups (`R`, `G`, `B`), each 1/2/4 wires — more wires high means a
brighter channel. 1 bit per channel is the classic 8 colors.
- **Right-click → Width…** for bits per channel (1/2/4).

### Logic gates  🔵🟣🩷
`AND OR NOT NAND NOR XOR XNOR` — drawn with classic distinctive shapes.
- Inputs on the **left**, output on the **right**.
- Every gate has a **one-tick propagation delay** in normal (LAGGED) mode.
- **Feedback is allowed**: wire a NOT output to its own input and it
  becomes an oscillator. Wire two NANDs into a loop for a memory latch.
- Bubble on the output = inverted (NAND/NOR/XNOR/NOT).

### IC  🟡 (compiled chips)
Two ways to get one:
1. **Convert selection to IC** — select components and press `C` (or the
   CONVERT button). INPUTs/BUTTONs become input pins, LEDs become output
   pins. You pick the destination: the **global library**
   (`~/.logix/ics/<name>.lic`) or the **open project**. The `.lic` opens
   for editing, and saving it updates every circuit using that IC.
2. **Your own files** — everything in `~/.logix/ics/` plus every `.lic`
   anywhere in the open project appears in the IC browser. ICs can be
   nested inside other ICs.

---

## Wiring & moving

| Action                          | How                                            |
| ------------------------------- | ---------------------------------------------- |
| Wire two pins                   | **Drag** pin → pin (or click pin, then pin)    |
| Wire direction                  | Either order — output → input is automatic     |
| Replace a wire                  | Connect a new wire to the same input pin       |
| Wire a whole bus                | Drag bus pin → bus pin: all matching wires connect in one step (widths must match) |
| Cut a wire                      | **Right-click** on the wire                    |
| Move a component                | **Drag** its body (snaps to an 8px grid)       |
| Delete a component              | **Right-click** its body, or select + `delete` |
| Resize / reconfigure            | **Right-click** its body → Width… / Size… / Depth… / Edit Cells… |
| Duplicate selected              | `d`                                            |
| Undo / redo                     | `ctrl-z` / `ctrl-y`                            |
| Pan the view                    | **Drag** empty canvas                          |
| Zoom                            | **Mouse wheel** (anchored at cursor), or `+ / − / 1:1 / FIT` buttons, `f` = fit |
| Deselect / cancel wiring        | `esc` or click empty canvas                    |
| Select                          | Click a body (shows cyan border)               |

Wires are **green when the signal is high**, gray-blue when low.
Bus wires (touching MERGE/SPLIT or multi-bit ports) draw **thicker**.

---

## Document tools (drawing on the canvas)

The **DOC** rail tab adds an annotation layer on top of the circuit —
title boxes, arrows, logos, screenshots, region highlights. Shapes are
pure documentation: they never simulate, never wire, and are stripped
when you compile an IC.

| Tool | How |
| --- | --- |
| Pencil | `p` — draw freehand, release to finish |
| Text | `x` — click, type, Enter |
| Rectangle | `r` — drag, **or** click two opposite corners |
| Ellipse | `o` — drag or two clicks |
| Triangle | drag from the rail entry |
| Polygon | `g` — click each vertex, **double-click / Enter** closes |
| Image… | `ctrl-i` — pick PNG/JPEG/WebP/GIF/BMP (≤ 4 MB), click to place |
| SVG… | `ctrl-g` — any SVG file, rasterized 4× so it stays sharp when zoomed |

- **Esc** always returns to the Select tool (and backs a polygon out
  vertex by vertex first). Right-click also cancels a draft.
- **Select / move / edit**: with the Select tool, click a shape; drag to
  move, drag the 8 handles to resize (rect / ellipse / image), drag the
  white dots to reshape polygons and freehand paths.
- **Shape style panel** — appears bottom-right when a shape is selected:
  fill + stroke swatches (Ø = none), stroke width, dashed/solid, opacity,
  z-order (front/back), flip, 90° rotation, and *over/under the circuit*.
- **Right-click a shape** for the full menu: z-order, transforms, edit
  text, lock, duplicate, delete.
- **Show/hide annotations** in the DOC rail or View menu — the circuit
  itself is never touched.
- Shapes save inside the circuit (and autosave), copy/paste with
  `ctrl-c`/`ctrl-v`, and export with the SVG export (`ctrl-e`).
- Marquee selection grabs both components and shapes; `ctrl-a` selects all.

### The grid

The grid is a per-document property (View menu or the DOC rail):

- **Style** — lines, dots, or mixed (minor dots + major lines).
- **Pitch** — minor spacing in canvas units (default 40).
- **Major lines** — one every N cells (default 5).
- **Origin axes** — the red crosshair through (0, 0), EasyEDA-style.
- Grid lines/dots drop out automatically as you zoom out so the canvas
  never fills with noise.

---

## Simulation

- **RUN / PAUSE** — `space` or the toolbar button.
- **STEP** — `n` or `ctrl-space` advances exactly one tick while paused
  (the STEP *part* fires a one-tick pulse into the circuit instead).
- **SPD** — tick speed: SLOW (200ms) → NORM (80ms) → FAST (30ms).
- **NO LAG mode** — toolbar toggle. Normal mode gives every gate a
  one-tick delay (great for latches, oscillators and seeing propagation).
  NO LAG settles the whole circuit instantly — combinational outputs
  appear immediately. Feedback loops freeze instead of oscillating in
  this mode; switch back to DELAYED for clock/oscillator demos.
- Sequential parts (REGISTER, COUNTER, RAM, SHIFT) are level-sensitive
  with the same one-tick discipline — no hidden edge semantics.
- The status bar shows run state, component count, wire count and zoom.

---

## Files

- **Autosave** — your circuit is saved every ~2 s to
  `~/.logix/autosave.json` and restored on the next launch.
- **SAVE** (`ctrl-s`) — save the current circuit to a .json file
  (falls back to `~/logix-circuit.json` if no file picker is available).
- **LOAD** (`ctrl-o`) — open a circuit file. The 9 demo circuits in
  `logix-demos.zip` are a good tour.
- **DEMO** (`ctrl-d`) — the built-in sample (half adder + blinker +
  NAND SR-latch).
- **CLEAR** — wipe the canvas.
- **Command line** — `logix path/to/circuit.json` opens a file directly.

## Keyboard

| Key           | Action                       |
| ------------- | ---------------------------- |
| `space`       | run / pause                  |
| `n` / `ctrl-space` | step exactly one tick   |
| `delete`      | delete selected component    |
| `d`           | duplicate selected           |
| `f`           | fit circuit in view          |
| `esc`         | cancel wiring / selection / menus |
| `p` / `x`     | pencil / text tool           |
| `r` / `o` / `g` | rectangle / ellipse / polygon tool |
| `ctrl-i` / `ctrl-g` | add image / add SVG    |
| `ctrl-z` / `ctrl-y` | undo / redo            |
| `ctrl-k`      | command palette              |
| `ctrl-e`      | export circuit as SVG        |
| `ctrl-s`      | save                         |
| `ctrl-o`      | load                         |
| `ctrl-d`      | load the demo                |
| `enter`       | apply open menu/dialog (closes a polygon) |
| `tab`         | next field in a dialog       |

## Building ideas

- **Half adder**: A, B → XOR → SUM LED; A, B → AND → CARRY LED.
- **SR latch**: two NANDs cross-coupled, inverted BUTTONs on the inputs.
- **Paint on the matrix**: toggles on X/Y address pins + DATA + a BUTTON
  on WRITE — set the address, flip DATA, press WRITE, repeat.
- **Multiplexer**: build one from AND/OR/NOT gates, select it, convert to an
  IC — data pins D0..Dn, select pins S0..Sn.
- **Oscillator**: NOT gate with its output wired back into its input.
