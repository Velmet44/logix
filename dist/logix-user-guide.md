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
- The image is saved inside the circuit file.

### Logic gates  🔵🟣🩷
`AND OR NOT NAND NOR XOR XNOR` — drawn with classic distinctive shapes.
- Inputs on the **left**, output on the **right**.
- Every gate has a **one-tick propagation delay** in normal (LAGGED) mode.
- **Feedback is allowed**: wire a NOT output to its own input and it
  becomes an oscillator. Wire two NANDs into a loop for a memory latch.
- Bubble on the output = inverted (NAND/NOR/XNOR/NOT).

### IC  🟡 (compiled chips)
Three ways to get one:
1. **MAKE IC** — turns the *whole current canvas* into a chip. Give it a
   name + description; every INPUT/BUTTON becomes an input pin (I1, I2…,
   ordered top→bottom) and every LED becomes an output pin (O1, O2…).
   The IC is saved to `~/.logix/ics/<name>.json`, placed on the canvas
   and added to the palette's **IC LIBRARY**.
2. **Built-ins** — the library ships with **MUX-2:1, MUX-4:1, MUX-8:1**
   multiplexers (D0..Dn data, S0..Sn select, S0 = LSB).
3. **Your own** — everything in `~/.logix/ics/` appears in the library on
   startup. ICs can be nested inside other ICs.

---

## Wiring & moving

| Action                          | How                                            |
| ------------------------------- | ---------------------------------------------- |
| Wire two pins                   | **Drag** pin → pin (or click pin, then pin)    |
| Wire direction                  | Either order — output → input is automatic     |
| Replace a wire                  | Connect a new wire to the same input pin       |
| Cut a wire                      | **Right-click** on the wire                    |
| Move a component                | **Drag** its body (snaps to an 8px grid)       |
| Delete a component              | **Right-click** its body, or select + `delete` |
| Duplicate selected              | `d`                                            |
| Pan the view                    | **Drag** empty canvas                          |
| Zoom                            | **Mouse wheel** (anchored at cursor), or `+ / − / 1:1 / FIT` buttons, `f` = fit |
| Deselect / cancel wiring        | `esc` or click empty canvas                    |
| Select                          | Click a body (shows cyan border)               |

Wires are **green when the signal is high**, gray-blue when low.

---

## Simulation

- **RUN / PAUSE** — `space` or the toolbar button.
- **SPD** — tick speed: SLOW (200ms) → NORM (80ms) → FAST (30ms).
- **NO LAG mode** — toolbar toggle. Normal mode gives every gate a
  one-tick delay (great for latches, oscillators and seeing propagation).
  NO LAG settles the whole circuit instantly — combinational outputs
  appear immediately. Feedback loops freeze instead of oscillating in
  this mode; switch back to DELAYED for clock/oscillator demos.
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
| `delete`      | delete selected component    |
| `d`           | duplicate selected           |
| `f`           | fit circuit in view          |
| `esc`         | cancel wiring / selection / menus |
| `ctrl-s`      | save                         |
| `ctrl-o`      | load                         |
| `ctrl-d`      | load the demo                |
| `enter`       | apply open menu/dialog       |
| `tab`         | next field in a dialog       |

## Building ideas

- **Half adder**: A, B → XOR → SUM LED; A, B → AND → CARRY LED.
- **SR latch**: two NANDs cross-coupled, inverted BUTTONs on the inputs.
- **Paint on the matrix**: toggles on X/Y address pins + DATA + a BUTTON
  on WRITE — set the address, flip DATA, press WRITE, repeat.
- **Multiplexer**: MUX-4:1 with 4 toggles on the data pins and 2 toggles
  on the selects.
- **Oscillator**: NOT gate with its output wired back into its input.
