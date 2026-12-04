LOGIX DEMO CIRCUITS
===================
Load any of these with LOAD (ctrl+O) in logix, or run:
  logix demos/09-clock-divider.json

01-half-adder.json          SUM = XOR(A,B), CARRY = AND(A,B). Toggle labeled A/B.
02-sr-latch-memory.json     NAND memory: press SET or RESET once; the Q LED
                            remembers until you press the other one.
03-full-adder.json          A+B+CIN -> SUM, COUT from gates.
04-mux-selector.json        MUX-4:1 IC (embedded in the file). D1 is on, S0 on
                            -> OUT.
05-led-matrix-painter.json  8x8 framebuffer with a pre-drawn heart. Set X0-X2 /
                            Y0-Y2 and DATA, then hold the WRITE button.
06-seven-segment.json       7-segment hex display driven by labeled D0-D3
                            toggles.
07-oscillators.json         A NOT-gate self-loop + clocks at 1s / 200ms / 100ms.
                            LEDs are labeled OSC, 1s, 200ms and 100ms.
08-ic-inception.json        An IC compiled with MAKE IC (embedded in the file),
                            labeled A/B in and SUM/CARRY out.
09-clock-divider.json       Master-slave D-latch toggle chain: 1 Hz -> /2 -> /4.
                            LEDs are labeled /2 and /4.
demo-circuit.json           Scratch circuit: A/B inputs, XOR/AND/NCLK LEDs, and
                            a SET/RESET NAND latch with a Q LED.

SAMPLE PROJECT PACKS
====================
samples/smart-traffic-light.lpr
samples/electronic-combination-lock.lpr
samples/latch-dice-roller.lpr

The app's Start page lists these under TRY SAMPLE PROJECTS, grouped by
tier. Each .lpr is a complete project with its own README tutorial; use
File -> Import Project (.lpr) to import one manually. The Markdown sources
for the READMEs are in samples/readmes/.
