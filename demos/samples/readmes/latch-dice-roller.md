# Latch Dice Roller

A digital die that spins while you hold **ROLL** and freezes on release.

## Try it

1. Press and hold **ROLL**. The 7-segment display flickers through 1–6.
2. Release **ROLL**. The display freezes on the last value.
3. Hold **ROLL** again to re-roll.
4. Press **RESET** to send the internal counter back to 0.
5. Click the **CLOCK** to change the spin speed.

**ROLL** is the **BTN** below the three clamp gates. **RESET** is the **BTN**
under the counter on the left.

## How it works

- A fast **CLOCK** drives a 3-bit **COUNTER**.
- The counter counts 0–5 and resets at 6. An **AND** gate detects the 6 state
  (Q2 and Q1 both high) and drives the counter's RST pin.
- The 3-bit **REGISTER** latches the counter while **ROLL** is held. Its write
  enable is just **ROLL**.
- Three clamp **AND** gates combine the counter bits with **NOT(6)**, so an
  in-flight 6 is turned into 0 *before* it reaches the register. The die only
  ever stores 0–5.
- A 3-bit **ADDER** adds 1, turning the stored 0–5 into a display value of 1–6.
- The 7-segment display shows the result. The LED on the clock shows it
  spinning while ROLL is held.

## Build it yourself

1. Place a CLOCK and a 3-bit COUNTER. Wire the clock to CLK and CONST-HI to EN.
2. Add an AND gate from Q2 and Q1. This is the "count is 6" signal. Wire it to
   the counter's RST pin (through an OR gate with a RESET button if you want a
   manual reset).
3. Add a NOT gate for the 6 signal.
4. Add three AND gates, one per counter bit, combining each bit with NOT(6).
   These clamp an in-flight 6 to 0.
5. Add a 3-bit REGISTER. Wire the clamped bits to the register D bus and ROLL
   to its WE pin.
6. Add a 3-bit ADDER. Wire the register Q bus to A and CONST-HI to B0. Leave
   B1, B2, SUB and CIN unconnected (they read low). The sum is the dice value.
7. Wire the sum bits to a 7-segment display. The fourth display input can stay
   unconnected, because the value only uses three bits.
8. Add an LED on the clock so you can see it spinning.

## Parts used

CLOCK · COUNTER (3-bit) · REGISTER (3-bit) · ADDER (3-bit) · BUTTON (×2) ·
NOT · AND · OR · LED · 7-SEG · CONST-HI (×2)
