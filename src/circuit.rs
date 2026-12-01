// logix — circuit data model + discrete-time simulation
//
// The circuit is a graph of components with input/output pins and wires that
// route an output pin to an input pin. Simulation is tick-based: on every tick
// wire sources are sampled, values are pushed into destination inputs, and
// then every gate re-evaluates its output from its current inputs. That gives
// each gate a one-tick propagation delay, which keeps feedback loops (latches,
// oscillators) well-defined.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type CompId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PinSide {
    In,
    Out,
}

/// Identifies one pin of one component.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PinRef {
    pub comp: CompId,
    pub side: PinSide,
    pub ix: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Input,
    Button,
    Clock,
    Led,
    Seg,
    And,
    Or,
    Not,
    Nand,
    Nor,
    Xor,
    Xnor,
}

pub const ALL_KINDS: [Kind; 12] = [
    Kind::Input,
    Kind::Button,
    Kind::Clock,
    Kind::Led,
    Kind::Seg,
    Kind::And,
    Kind::Or,
    Kind::Not,
    Kind::Nand,
    Kind::Nor,
    Kind::Xor,
    Kind::Xnor,
];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Input => "INPUT",
            Kind::Button => "BUTTON",
            Kind::Clock => "CLOCK",
            Kind::Led => "LED",
            Kind::Seg => "7-SEG",
            Kind::And => "AND",
            Kind::Or => "OR",
            Kind::Not => "NOT",
            Kind::Nand => "NAND",
            Kind::Nor => "NOR",
            Kind::Xor => "XOR",
            Kind::Xnor => "XNOR",
        }
    }

    pub fn inputs(self) -> usize {
        match self {
            Kind::Led | Kind::Not => 1,
            Kind::Seg => 4,
            Kind::And | Kind::Or | Kind::Nand | Kind::Nor | Kind::Xor | Kind::Xnor => 2,
            Kind::Input | Kind::Button | Kind::Clock => 0,
        }
    }

    pub fn outputs(self) -> usize {
        match self {
            Kind::Led | Kind::Seg => 0,
            Kind::Input | Kind::Button | Kind::Clock | Kind::And | Kind::Or | Kind::Not
            | Kind::Nand | Kind::Nor | Kind::Xor | Kind::Xnor => 1,
        }
    }

    /// Components whose output directly mirrors their state.
    pub fn is_stateful(self) -> bool {
        matches!(self, Kind::Input | Kind::Button | Kind::Clock)
    }

    pub fn is_gate(self) -> bool {
        matches!(
            self,
            Kind::And | Kind::Or | Kind::Not | Kind::Nand | Kind::Nor | Kind::Xor | Kind::Xnor
        )
    }

    fn eval(self, i: &[bool]) -> bool {
        let a = i.first().copied().unwrap_or(false);
        let b = i.get(1).copied().unwrap_or(false);
        match self {
            Kind::And => a && b,
            Kind::Or => a || b,
            Kind::Not => !a,
            Kind::Nand => !(a && b),
            Kind::Nor => !(a || b),
            Kind::Xor => a ^ b,
            Kind::Xnor => !(a ^ b),
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Geometry (px, relative to the component's top-left corner)
// ---------------------------------------------------------------------------

pub const GRID: f32 = 8.0;

pub fn kind_size(kind: Kind) -> (f32, f32) {
    match kind {
        Kind::Input | Kind::Button | Kind::Led => (64., 52.),
        Kind::Clock | Kind::Not => (84., 52.),
        Kind::Seg => (80., 112.),
        _ => (92., 68.),
    }
}

/// Center of a pin relative to the component's top-left corner.
pub fn pin_pos(kind: Kind, side: PinSide, ix: usize) -> (f32, f32) {
    let (w, h) = kind_size(kind);
    match side {
        PinSide::Out => (w, h * 0.5),
        PinSide::In => match kind {
            Kind::Seg => match ix {
                0 => (0., 16.),
                1 => (0., 42.),
                2 => (0., 70.),
                _ => (0., 96.),
            },
            _ => match (kind.inputs(), ix) {
                (1, _) => (0., h * 0.5),
                (2, 0) => (0., h * 0.33),
                _ => (0., h * 0.67),
            },
        },
    }
}

/// 7-segment bitmasks (bit 0..6 = segments a..g) for values 0..=15.
pub const SEG_PATTERNS: [u8; 16] = [
    0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F, 0x77, 0x7C, 0x39, 0x5E, 0x79, 0x71,
];

/// 4-bit value from a Seg component's input pins.
pub fn seg_value(inputs: &[bool]) -> u8 {
    let bit = |n: usize| u8::from(inputs.get(n).copied().unwrap_or(false));
    bit(0) | (bit(1) << 1) | (bit(2) << 2) | (bit(3) << 3)
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Component {
    pub id: CompId,
    pub kind: Kind,
    pub x: f32,
    pub y: f32,
    /// Input: current value. Clock: current phase.
    #[serde(default)]
    pub state: bool,
    /// Clock period in ms.
    #[serde(default = "default_period")]
    pub period_ms: u64,
    #[serde(skip)]
    pub acc_ms: u64,
    /// Live input pin values (simulation state).
    #[serde(skip)]
    pub inputs: Vec<bool>,
    /// Live output pin value (simulation state).
    #[serde(skip)]
    pub out: bool,
}

fn default_period() -> u64 {
    500
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wire {
    pub from: PinRef,
    pub to: PinRef,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Circuit {
    pub components: BTreeMap<CompId, Component>,
    pub wires: Vec<Wire>,
    pub next_id: CompId,
    #[serde(default)]
    pub tick: u64,
}

pub fn out_pin(comp: CompId) -> PinRef {
    PinRef {
        comp,
        side: PinSide::Out,
        ix: 0,
    }
}

pub fn in_pin(comp: CompId, ix: usize) -> PinRef {
    PinRef {
        comp,
        side: PinSide::In,
        ix,
    }
}

impl Circuit {
    pub fn empty() -> Self {
        Circuit {
            components: BTreeMap::new(),
            wires: Vec::new(),
            next_id: 1,
            tick: 0,
        }
    }

    pub fn add(&mut self, kind: Kind, x: f32, y: f32) -> CompId {
        let id = self.next_id;
        self.next_id += 1;
        let comp = Component {
            id,
            kind,
            x,
            y,
            state: false,
            period_ms: 500,
            acc_ms: 0,
            inputs: vec![false; kind.inputs()],
            out: false,
        };
        self.components.insert(id, comp);
        id
    }

    pub fn remove_comp(&mut self, id: CompId) {
        self.components.remove(&id);
        self.wires
            .retain(|w| w.from.comp != id && w.to.comp != id);
    }

    /// Wire an output pin to an input pin. Replaces any existing wire driving
    /// the same input.
    pub fn connect(&mut self, from: PinRef, to: PinRef) -> Result<(), String> {
        let fc = self
            .components
            .get(&from.comp)
            .ok_or("Unknown component")?;
        let tc = self.components.get(&to.comp).ok_or("Unknown component")?;
        if from.side != PinSide::Out || to.side != PinSide::In {
            return Err("Wire must go from an output pin to an input pin".into());
        }
        if from.ix >= fc.kind.outputs() || to.ix >= tc.kind.inputs() {
            return Err("Pin does not exist".into());
        }
        self.wires.retain(|w| w.to != to);
        self.wires.push(Wire { from, to });
        Ok(())
    }

    pub fn pin_value(&self, r: PinRef) -> Option<bool> {
        let c = self.components.get(&r.comp)?;
        Some(match r.side {
            PinSide::Out => c.out,
            PinSide::In => c.inputs.get(r.ix).copied().unwrap_or(false),
        })
    }

    pub fn toggle_input(&mut self, id: CompId) {
        if let Some(c) = self.components.get_mut(&id) {
            if c.kind == Kind::Input {
                c.state = !c.state;
                c.out = c.state;
            }
        }
    }

    pub fn cycle_clock_period(&mut self, id: CompId) {
        if let Some(c) = self.components.get_mut(&id) {
            if c.kind == Kind::Clock {
                const PERIODS: [u64; 6] = [100, 250, 500, 1000, 2000, 5000];
                let ix = PERIODS
                    .iter()
                    .position(|p| *p >= c.period_ms)
                    .map(|p| (p + 1) % PERIODS.len())
                    .unwrap_or(0);
                c.period_ms = PERIODS[ix];
                c.acc_ms = 0;
            }
        }
    }

    /// One simulation step. `dt_ms` is the elapsed time for clock components.
    pub fn tick(&mut self, dt_ms: u64) {
        self.tick = self.tick.wrapping_add(1);

        // Clocks advance on their own.
        for c in self.components.values_mut() {
            if c.kind == Kind::Clock {
                c.acc_ms += dt_ms;
                if c.acc_ms >= c.period_ms {
                    c.acc_ms %= c.period_ms.max(1);
                    c.state = !c.state;
                }
            }
        }

        // Push output values through wires into destination inputs.
        let driven: Vec<(PinRef, bool)> = self
            .wires
            .iter()
            .filter_map(|w| {
                let src = self.components.get(&w.from.comp)?;
                Some((w.to, src.out))
            })
            .collect();
        for (to, v) in driven {
            if let Some(c) = self.components.get_mut(&to.comp) {
                if to.ix < c.inputs.len() {
                    c.inputs[to.ix] = v;
                }
            }
        }

        // Re-evaluate outputs from inputs.
        for c in self.components.values_mut() {
            match c.kind {
                k if k.is_gate() => c.out = c.kind.eval(&c.inputs),
                k if k.is_stateful() => c.out = c.state,
                _ => {}
            }
        }
    }

    /// Rebuild transient simulation state after loading from disk.
    pub fn rebuild_sim_state(&mut self) {
        for c in self.components.values_mut() {
            c.inputs = vec![false; c.kind.inputs()];
            c.acc_ms = 0;
            c.out = if c.kind.is_stateful() { c.state } else { false };
        }
    }

    pub fn settle(&mut self, n: u32) {
        for _ in 0..n {
            self.tick(16);
        }
    }

    /// A small demo: half adder, a blinking loop and a NAND SR-latch memory.
    pub fn demo() -> Self {
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 80., 100.);
        let b = c.add(Kind::Input, 80., 200.);
        let clk = c.add(Kind::Clock, 80., 380.);
        let and = c.add(Kind::And, 300., 100.);
        let xor = c.add(Kind::Xor, 300., 220.);
        let not = c.add(Kind::Not, 300., 380.);
        let sum = c.add(Kind::Led, 480., 110.);
        let carry = c.add(Kind::Led, 480., 230.);
        let blink = c.add(Kind::Led, 480., 380.);

        let _ = c.connect(out_pin(a), in_pin(and, 0));
        let _ = c.connect(out_pin(b), in_pin(and, 1));
        let _ = c.connect(out_pin(and), in_pin(sum, 0));
        let _ = c.connect(out_pin(a), in_pin(xor, 0));
        let _ = c.connect(out_pin(b), in_pin(xor, 1));
        let _ = c.connect(out_pin(xor), in_pin(carry, 0));
        let _ = c.connect(out_pin(clk), in_pin(not, 0));
        let _ = c.connect(out_pin(not), in_pin(blink, 0));

        // NAND SR latch (memory): press SET / RESET, the LED remembers.
        let set = c.add(Kind::Button, 80., 520.);
        let reset = c.add(Kind::Button, 80., 640.);
        let not_s = c.add(Kind::Not, 210., 520.);
        let not_r = c.add(Kind::Not, 210., 640.);
        let latch1 = c.add(Kind::Nand, 350., 530.);
        let latch2 = c.add(Kind::Nand, 350., 630.);
        let q_led = c.add(Kind::Led, 520., 550.);

        let _ = c.connect(out_pin(set), in_pin(not_s, 0));
        let _ = c.connect(out_pin(reset), in_pin(not_r, 0));
        let _ = c.connect(out_pin(not_s), in_pin(latch1, 0));
        let _ = c.connect(out_pin(not_r), in_pin(latch2, 1));
        let _ = c.connect(out_pin(latch1), in_pin(latch2, 0)); // Q feedback
        let _ = c.connect(out_pin(latch2), in_pin(latch1, 1)); // Q̄ feedback
        let _ = c.connect(out_pin(latch1), in_pin(q_led, 0));

        c.toggle_input(a);
        c.settle(3);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_counts() {
        assert_eq!(Kind::And.outputs(), 1);
        assert_eq!(Kind::Not.outputs(), 1);
        assert_eq!(Kind::Led.outputs(), 0);
        assert_eq!(Kind::Led.inputs(), 1);
        assert_eq!(Kind::Input.outputs(), 1);
        assert_eq!(Kind::Xor.inputs(), 2);
    }

    #[test]
    fn and_propagates() {
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 0., 0.);
        let b = c.add(Kind::Input, 0., 80.);
        let g = c.add(Kind::And, 200., 0.);
        let led = c.add(Kind::Led, 400., 0.);
        c.connect(out_pin(a), in_pin(g, 0)).unwrap();
        c.connect(out_pin(b), in_pin(g, 1)).unwrap();
        c.connect(out_pin(g), in_pin(led, 0)).unwrap();

        c.toggle_input(a);
        c.settle(4);
        assert_eq!(c.pin_value(out_pin(g)), Some(false)); // only one input high

        c.toggle_input(b);
        c.settle(4);
        assert_eq!(c.pin_value(out_pin(g)), Some(true));
        assert_eq!(c.pin_value(in_pin(led, 0)), Some(true));
    }

    #[test]
    fn not_self_loop_oscillates() {
        let mut c = Circuit::empty();
        let n = c.add(Kind::Not, 0., 0.);
        c.connect(out_pin(n), in_pin(n, 0)).unwrap();
        let first = {
            c.tick(16);
            c.pin_value(out_pin(n)).unwrap()
        };
        let second = {
            c.tick(16);
            c.pin_value(out_pin(n)).unwrap()
        };
        assert_ne!(first, second, "NOT wired to itself must oscillate");
    }

    #[test]
    fn reconnect_replaces_input_wire() {
        let mut c = Circuit::empty();
        let i1 = c.add(Kind::Input, 0., 0.);
        let i2 = c.add(Kind::Input, 0., 80.);
        let led = c.add(Kind::Led, 200., 0.);
        c.connect(out_pin(i1), in_pin(led, 0)).unwrap();
        c.connect(out_pin(i2), in_pin(led, 0)).unwrap();
        assert_eq!(c.wires.len(), 1);
        assert_eq!(c.wires[0].from.comp, i2);
    }

    #[test]
    fn removing_component_drops_wires() {
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 0., 0.);
        let led = c.add(Kind::Led, 100., 0.);
        c.connect(out_pin(a), in_pin(led, 0)).unwrap();
        c.remove_comp(a);
        assert!(c.wires.is_empty());
    }

    #[test]
    fn json_roundtrip() {
        let c = Circuit::demo();
        let json = serde_json::to_string(&c).unwrap();
        let mut back: Circuit = serde_json::from_str(&json).unwrap();
        back.rebuild_sim_state();
        assert_eq!(back.components.len(), c.components.len());
        assert_eq!(back.wires.len(), c.wires.len());
    }
}

    #[test]
    fn nand_sr_latch_remembers() {
        let mut c = Circuit::empty();
        let set = c.add(Kind::Button, 0., 0.);
        let reset = c.add(Kind::Button, 0., 80.);
        let not_s = c.add(Kind::Not, 100., 0.);
        let not_r = c.add(Kind::Not, 100., 80.);
        let latch1 = c.add(Kind::Nand, 200., 0.);
        let latch2 = c.add(Kind::Nand, 200., 80.);

        c.connect(out_pin(set), in_pin(not_s, 0)).unwrap();
        c.connect(out_pin(reset), in_pin(not_r, 0)).unwrap();
        c.connect(out_pin(not_s), in_pin(latch1, 0)).unwrap();
        c.connect(out_pin(not_r), in_pin(latch2, 1)).unwrap();
        c.connect(out_pin(latch1), in_pin(latch2, 0)).unwrap();
        c.connect(out_pin(latch2), in_pin(latch1, 1)).unwrap();

        let q = |c: &Circuit| c.pin_value(out_pin(latch1)).unwrap();

        // Idle: both buttons up -> latch settles (Q=1 from power-up settle here).
        c.settle(4);
        let idle = q(&c);

        // Press SET briefly.
        c.components.get_mut(&set).unwrap().state = true;
        c.settle(4);
        assert!(q(&c), "SET must drive Q high");
        c.components.get_mut(&set).unwrap().state = false;
        c.settle(4);
        assert!(q(&c), "Q must stay high after releasing SET (memory)");

        // Press RESET briefly.
        c.components.get_mut(&reset).unwrap().state = true;
        c.settle(4);
        assert!(!q(&c), "RESET must drive Q low");
        c.components.get_mut(&reset).unwrap().state = false;
        c.settle(4);
        assert!(!q(&c), "Q must stay low after releasing RESET (memory)");

        // Latch still toggleable afterwards.
        c.components.get_mut(&set).unwrap().state = true;
        c.settle(4);
        assert!(q(&c), "latch can still be set after a full cycle");
        let _ = idle;
    }
