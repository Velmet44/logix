# Smart Traffic Light

A four-phase traffic controller built from a 2-bit counter and a small gate
decoder. Two RGB lamps labeled **NS** and **EW** show the north-south and
east-west lights, and the 7-segment display shows the current phase number.

## Try it

1. Open the project and press **SPACE** if the simulation is paused.
2. Watch the 7-segment display count **0 → 1 → 2 → 3** and repeat.
3. Toggle **RUN** off to freeze the sequence, then on again to resume.
4. Press **RESET** to jump back to phase 0 (north-south green).
5. Click the **CLOCK** to cycle through faster and slower periods.

The controls are labeled **RUN** and **RESET** on the canvas. The LED labeled
**CLK** pulses with the clock.

## What you should see

| Phase | North-South | East-West |
| ----- | ----------- | --------- |
| 0     | Green       | Red       |
| 1     | Amber       | Red       |
| 2     | Red         | Green     |
| 3     | Red         | Amber     |

Amber is red + green on the RGB lamp.

## How it works

- The **CLOCK** toggles continuously. The **COUNTER** advances on each rising
  edge, so it steps through 0, 1, 2, 3 and wraps around.
- **RUN** drives the counter's enable pin. Turn it off and the counter holds
  its value; the lamps stay on the current phase.
- **RESET** drives the counter's reset pin. Press it to return to phase 0.
- Two **NOT** gates invert the counter bits. Four **AND** gates combine the
  true and inverted bits to make a one-hot phase signal: only one AND output
  is high at a time.
- The **OR** gates turn those phase signals into the red, amber and green
  channels for each direction. A **MERGE** bundles the three color bits into
  one bus, which plugs straight into each **RGB** lamp.
- The 7-segment display is wired directly to the two counter bits, so it
  always shows the phase number.

## Build it yourself

1. Place a CLOCK and a 2-bit COUNTER. Wire the clock to CLK and a CONST-HI to
   EN. Add a BUTTON for RESET.
2. Add two NOT gates and four AND gates. Wire them as a 2-to-4 decoder.
3. Add OR gates for each lamp channel:
   - NS red = phase 2 OR phase 3
   - NS amber = phase 1
   - NS green = phase 0
   - EW red = phase 0 OR phase 1
   - EW amber = phase 3
   - EW green = phase 2
4. Remember that amber is red + green, so OR the amber phase into both the
   red and green channels.
5. Add two RGB lamps and two MERGE parts (width 3). Wire R, G, B into the
   merge and the merge bus into the lamp.
6. Add a 7-segment display and wire the counter bits to its first two inputs.

## Parts used

CLOCK · COUNTER (2-bit) · INPUT · BUTTON · NOT · AND · OR · MERGE (3-bit) ·
RGB (1-bit channels) · 7-SEG · LED · CONST-LO
