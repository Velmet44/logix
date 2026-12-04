# Electronic Combination Lock

A four-digit keypad lock. Enter the secret code, press **CHECK**, and the
status lamp turns green and stays green. The secret code is **7-3-9-5**.

## Try it

1. Press **CLEAR** to reset the entry position and lock the lamp.
2. Press and release **7**, **3**, **9**, **5** on the keypad, in that order.
3. Press **CHECK**. The status lamp turns green and latches on.
4. Release **CHECK** — the lamp stays green.
5. Press **CLEAR** to lock it again, then try a wrong code such as 7-3-9-4.

The two **BTN** parts are the controls: **CLEAR** sits below the counter on the
far left, and **CHECK** is the lone button at the bottom right, next to the
status lamp.

## How it works

- The **KEYPAD** outputs a 4-bit key code plus a **VALID** signal while a key
  is held. The key labels are the codes: 0–9, A and B.
- A 4-bit **REGISTER** holds the last key code. Its write enable is **VALID**,
  so it captures the key while it is held and keeps the code after release.
- A 2-bit **COUNTER** tracks which digit you are entering. Its clock is
  **NOT(VALID)**, so it advances when you *release* a key, not while you hold
  it. That keeps the selected slot stable while the key code is being written.
- The counter is preset to 3. While idle, NOT(VALID) is high, so the first
  simulation tick advances it to 0. That makes the first key write slot 0.
- A **DEMUX** turns the counter value into a one-hot write enable. **VALID** is
  its data input, so all four outputs are low whenever no key is held. A
  release can't overwrite the next digit register.
- Four **SWITCH BANK** parts hold `16 − digit` for the secret digits 7, 3, 9
  and 5. That is **9, D, 7 and B** in hex. Adding the complement to the entered
  digit wraps around to zero exactly when the two are equal.
- Four 4-bit **ADDERS** add each stored digit to its switch bank. SUB and CIN
  stay low, so the adder is a plain 4-bit adder. Its **ZERO** output is high
  only when the entered digit matches the secret.
- An **AND** tree combines the four match signals. **CHECK** writes that
  result into a 1-bit **REGISTER** latch, so the green lamp stays on after you
  release the button.
- **CLEAR** resets the counter and writes 0 into the latch. The status lamp
  goes back to red.

## Build it yourself

1. Place a 3×4 KEYPAD. Its code outputs are 4 bits; VALID is the fifth output.
2. Add a 4-bit REGISTER for the last key. Wire the keypad code bus to its D
   bus and VALID to its WE pin. This holds the key code after release.
3. Add a 2-bit COUNTER. Wire NOT(VALID) to CLK, CLEAR to RST and CONST-HI to
   EN. Set the counter's saved value to 3 (the sample pack already does this).
4. Add a 4-way DEMUX. Wire VALID to D and the counter bits to S0/S1. Its four
   outputs are the register write enables.
5. Add four 4-bit REGISTERS. Wire the held-key bus to every register's D bus,
   and each DEMUX output to one register's WE pin.
6. Add four 4-bit SWITCH BANKs and set them to 9, D, 7 and B (16 minus each
   digit of 7-3-9-5).
7. Add four 4-bit ADDERS. Wire register Q to A and switch Q to B. Leave SUB
   and CIN unconnected (they read low). The ZERO output is the digit match.
8. AND the four ZERO signals together. That match signal is the latch's data
   input when CLEAR is low.
9. Add a 1-bit REGISTER latch. Its write enable is CHECK OR CLEAR. Use an RGB
   lamp for the locked/unlocked status: red when the latch is 0, green when it
   is 1.

## Parts used

KEYPAD (3×4) · COUNTER (2-bit) · DEMUX (4-way) · REGISTER (4-bit ×5, 1-bit
latch) · SWITCH BANK (4-bit ×4) · ADDER (4-bit ×4) · NOT · AND · OR ·
BUTTON (×2) · RGB (1-bit channels) · CONST-HI
