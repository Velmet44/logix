LOGIX DEMO CIRCUITS
===================
Load any of these with LOAD (ctrl+O) in logix, or run:
  logix demos/09-clock-divider.json

01-half-adder.json          SUM = XOR(A,B), CARRY = AND(A,B). Toggle A/B.
02-sr-latch-memory.json     NAND memory: press SET or RESET once, the LED
                            remembers until you press the other one.
03-full-adder.json          A+B+Cin -> SUM, COUT from gates.
04-mux-selector.json        MUX-4:1 IC (embedded in the file). D1 is on, S0 on -> its LED.
05-led-matrix-painter.json  8x8 framebuffer with a pre-drawn heart. Set X/Y
                            address pins, DATA, then hold the WRITE button.
06-seven-segment.json       7-segment hex display driven by 4 toggles.
07-oscillators.json         A NOT-gate self-loop + clocks at 1s / 200ms / 100ms.
08-ic-inception.json        An IC compiled with MAKE IC (embedded in the file)
                            wired up like any other chip.
09-clock-divider.json       Master-slave D-latch toggle chain: 1 Hz -> /2 -> /4.
                            LEDs blink at 2s and 4s.

SAMPLE PROJECT PACKS
====================
samples/smart-traffic-light.lpr
samples/electronic-combination-lock.lpr
samples/latch-dice-roller.lpr

The app's Start page lists these under TRY SAMPLE PROJECTS, grouped by
tier. Each .lpr is a complete project with its own README tutorial; use
File -> Import Project (.lpr) to import one manually. The Markdown sources
for the READMEs are in samples/readmes/.
