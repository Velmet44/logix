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
    /// A compiled integrated circuit — defined by its `Component::ic` payload.
    Ic,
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
            Kind::Ic => "IC",
        }
    }

    pub fn inputs(self) -> usize {
        match self {
            Kind::Led | Kind::Not => 1,
            Kind::Seg => 4,
            Kind::And | Kind::Or | Kind::Nand | Kind::Nor | Kind::Xor | Kind::Xnor => 2,
            Kind::Input | Kind::Button | Kind::Clock | Kind::Ic => 0,
        }
    }

    pub fn outputs(self) -> usize {
        match self {
            Kind::Led | Kind::Seg | Kind::Ic => 0,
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
    /// Clock period in ms (legacy field; period_us takes precedence).
    #[serde(default = "default_period")]
    pub period_ms: u64,
    /// Clock period in microseconds (0 = derive from period_ms).
    #[serde(default)]
    pub period_us: u64,
    #[serde(skip)]
    pub acc_ms: u64,
    /// Live input pin values (simulation state).
    #[serde(skip)]
    pub inputs: Vec<bool>,
    /// Live output pin value (simulation state).
    #[serde(skip)]
    pub out: bool,
    /// For Kind::Ic: the compiled definition (serialized with the circuit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ic: Option<Box<IcDef>>,
    /// For Kind::Ic: the live working copy of the inner circuit.
    #[serde(skip)]
    pub inner: Circuit,
    /// For Kind::Ic: live values of the (possibly multiple) output pins.
    #[serde(skip)]
    pub outs: Vec<bool>,
}

impl Component {
    pub fn num_inputs(&self) -> usize {
        match &self.ic {
            Some(ic) => ic.num_inputs(),
            None => self.kind.inputs(),
        }
    }

    pub fn num_outputs(&self) -> usize {
        match &self.ic {
            Some(ic) => ic.num_outputs(),
            None => self.kind.outputs(),
        }
    }

    pub fn size(&self) -> (f32, f32) {
        match &self.ic {
            Some(ic) => ic_size(ic),
            None => kind_size(self.kind),
        }
    }

    /// Centre of a pin relative to the component's top-left corner.
    pub fn pin_at(&self, side: PinSide, ix: usize) -> (f32, f32) {
        match &self.ic {
            Some(ic) => ic_pin_pos(ic, side, ix),
            None => pin_pos(self.kind, side, ix),
        }
    }

    pub fn label(&self) -> String {
        match &self.ic {
            Some(ic) => ic.name.clone(),
            None => self.kind.name().to_string(),
        }
    }
}

fn default_period() -> u64 {
    500
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wire {
    pub from: PinRef,
    pub to: PinRef,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Circuit {
    pub components: BTreeMap<CompId, Component>,
    pub wires: Vec<Wire>,
    pub next_id: CompId,
    #[serde(default)]
    pub tick: u64,
}

/// A compiled integrated circuit: the sub-circuit becomes a black box whose
/// only visible interface are its INPUT/BUTTON components (as input pins) and
/// LED components (as output pins).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IcDef {
    pub name: String,
    pub description: String,
    /// Components inside `inner` that act as input pins, in pin order.
    pub input_ids: Vec<CompId>,
    /// Components inside `inner` that act as output pins, in pin order.
    pub output_ids: Vec<CompId>,
    pub input_labels: Vec<String>,
    pub output_labels: Vec<String>,
    /// The compiled sub-circuit (template for live working copies).
    pub inner: Box<Circuit>,
}

impl IcDef {
    pub fn num_inputs(&self) -> usize {
        self.input_ids.len()
    }

    pub fn num_outputs(&self) -> usize {
        self.output_ids.len()
    }
}

/// External size of an IC body given its pin counts.
pub fn ic_size(ic: &IcDef) -> (f32, f32) {
    let n = ic.num_inputs().max(ic.num_outputs()) as f32;
    (100., (30. * n + 20.).max(80.))
}

/// Centre of an IC pin relative to the body top-left.
pub fn ic_pin_pos(ic: &IcDef, side: PinSide, ix: usize) -> (f32, f32) {
    let (w, h) = ic_size(ic);
    let n = match side {
        PinSide::In => ic.num_inputs(),
        PinSide::Out => ic.num_outputs(),
    } as f32;
    let y = h * (ix as f32 + 1.) / (n + 1.);
    match side {
        PinSide::In => (0., y),
        PinSide::Out => (w, y),
    }
}

/// Compile a circuit into an IC definition. INPUT/BUTTON components become
/// input pins (ordered top-to-bottom, then left-to-right); LEDs become
/// output pins.
pub fn compile_ic(inner: Circuit, name: String, description: String) -> Result<IcDef, String> {
    let mut inputs: Vec<&Component> = inner
        .components
        .values()
        .filter(|c| matches!(c.kind, Kind::Input | Kind::Button))
        .collect();
    if inputs.is_empty() {
        return Err("Add at least one INPUT or BUTTON — they become the IC's input pins".into());
    }
    inputs.sort_by_key(|c| ((c.y / 8.) as i32, (c.x / 8.) as i32));

    let mut outputs: Vec<&Component> = inner
        .components
        .values()
        .filter(|c| c.kind == Kind::Led)
        .collect();
    if outputs.is_empty() {
        return Err("Add at least one LED — it becomes an output pin of the IC".into());
    }
    outputs.sort_by_key(|c| ((c.y / 8.) as i32, (c.x / 8.) as i32));

    let mut input_ids = Vec::new();
    let mut input_labels = Vec::new();
    for (i, c) in inputs.iter().enumerate() {
        input_ids.push(c.id);
        input_labels.push(format!("I{}", i + 1));
    }
    let mut output_ids = Vec::new();
    let mut output_labels = Vec::new();
    for (i, c) in outputs.iter().enumerate() {
        output_ids.push(c.id);
        output_labels.push(format!("O{}", i + 1));
    }

    Ok(IcDef {
        name,
        description,
        input_ids,
        output_ids,
        input_labels,
        output_labels,
        inner: Box::new(inner),
    })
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
            period_us: 500_000,
            acc_ms: 0,
            inputs: vec![false; kind.inputs()],
            out: false,
            ic: None,
            inner: Circuit::empty(),
            outs: Vec::new(),
        };
        self.components.insert(id, comp);
        id
    }

    /// Place an instance of a compiled IC.
    pub fn add_ic(&mut self, def: IcDef, x: f32, y: f32) -> CompId {
        let id = self.next_id;
        self.next_id += 1;
        let n_in = def.num_inputs();
        let n_out = def.num_outputs();
        let mut inner = def.inner.as_ref().clone();
        inner.rebuild_sim_state();
        for &cid in &def.input_ids {
            if let Some(bc) = inner.components.get_mut(&cid) {
                bc.state = false;
            }
        }
        let comp = Component {
            id,
            kind: Kind::Ic,
            x,
            y,
            state: false,
            period_ms: 500,
            period_us: 500_000,
            acc_ms: 0,
            inputs: vec![false; n_in],
            out: false,
            ic: Some(Box::new(def)),
            inner,
            outs: vec![false; n_out],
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
        if from.ix >= fc.num_outputs() || to.ix >= tc.num_inputs() {
            return Err("Pin does not exist".into());
        }
        self.wires.retain(|w| w.to != to);
        self.wires.push(Wire { from, to });
        Ok(())
    }

    pub fn pin_value(&self, r: PinRef) -> Option<bool> {
        let c = self.components.get(&r.comp)?;
        Some(match (r.side, &c.ic) {
            (PinSide::Out, Some(_)) => c.outs.get(r.ix).copied().unwrap_or(false),
            (PinSide::Out, None) => c.out,
            (PinSide::In, _) => c.inputs.get(r.ix).copied().unwrap_or(false),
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
                c.period_us = PERIODS[ix] * 1000;
                c.acc_ms = 0;
            }
        }
    }

    /// One simulation step. `dt_ms` is the elapsed time for clock components.
    pub fn tick(&mut self, dt_ms: u64) {
        self.tick = self.tick.wrapping_add(1);

        // Clocks advance on their own (µs resolution; periods faster than the
        // tick simply toggle every tick — aliasing is documented in the UI).
        for c in self.components.values_mut() {
            if c.kind == Kind::Clock {
                let period_us = if c.period_us > 0 {
                    c.period_us
                } else {
                    c.period_ms.max(1) * 1000
                };
                c.acc_ms += dt_ms * 1000;
                if c.acc_ms >= period_us {
                    c.acc_ms %= period_us.max(1);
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
                let v = match (&src.ic, w.from.side) {
                    (Some(_), PinSide::Out) => src.outs.get(w.from.ix).copied().unwrap_or(false),
                    _ => src.out,
                };
                Some((w.to, v))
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
                Kind::Ic => {
                    // Drive the inner boundary inputs from this tick's inputs,
                    // step the sub-circuit, then latch its LEDs as outputs.
                    let (input_ids, output_ids) = match &c.ic {
                        Some(def) => (def.input_ids.clone(), def.output_ids.clone()),
                        None => (Vec::new(), Vec::new()),
                    };
                    for (i, &cid) in input_ids.iter().enumerate() {
                        if let Some(bc) = c.inner.components.get_mut(&cid) {
                            bc.state = c.inputs.get(i).copied().unwrap_or(false);
                        }
                    }
                    c.inner.tick(dt_ms);
                    for (i, &cid) in output_ids.iter().enumerate() {
                        let v = c
                            .inner
                            .components
                            .get(&cid)
                            .and_then(|oc| oc.inputs.first().copied())
                            .unwrap_or(false);
                        if i < c.outs.len() {
                            c.outs[i] = v;
                        }
                    }
                }
                k if k.is_gate() => c.out = c.kind.eval(&c.inputs),
                k if k.is_stateful() => c.out = c.state,
                _ => {}
            }
        }
    }

    /// Rebuild transient simulation state after loading from disk.
    pub fn rebuild_sim_state(&mut self) {
        for c in self.components.values_mut() {
            c.acc_ms = 0;
            if let Some(def) = &c.ic {
                c.inputs = vec![false; def.num_inputs()];
                c.outs = vec![false; def.num_outputs()];
                c.out = false;
                c.inner = def.inner.as_ref().clone();
                c.inner.rebuild_sim_state();
                for &cid in &def.input_ids {
                    if let Some(bc) = c.inner.components.get_mut(&cid) {
                        bc.state = false;
                    }
                }
            } else {
                c.inputs = vec![false; c.kind.inputs()];
                c.outs.clear();
                c.out = if c.kind.is_stateful() { c.state } else { false };
            }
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

#[cfg(test)]
mod ic_tests {
    use super::*;

    /// A→B AND→LED sub-circuit used as an IC in several tests.
    fn and_circuit() -> Circuit {
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 0., 0.);
        let b = c.add(Kind::Input, 0., 80.);
        let g = c.add(Kind::And, 200., 0.);
        let led = c.add(Kind::Led, 400., 0.);
        c.connect(out_pin(a), in_pin(g, 0)).unwrap();
        c.connect(out_pin(b), in_pin(g, 1)).unwrap();
        c.connect(out_pin(g), in_pin(led, 0)).unwrap();
        c
    }

    #[test]
    fn compile_ic_boundaries() {
        let def = compile_ic(and_circuit(), "AND-CHIP".into(), "two-input and".into()).unwrap();
        assert_eq!(def.num_inputs(), 2);
        assert_eq!(def.num_outputs(), 1);
        assert_eq!(def.name, "AND-CHIP");
        assert_eq!(def.input_labels, vec!["I1", "I2"]);
        assert_eq!(def.output_labels, vec!["O1"]);
        // inner ids point at real components
        for &id in def.input_ids.iter().chain(&def.output_ids) {
            assert!(def.inner.components.contains_key(&id));
        }
    }

    #[test]
    fn compile_requires_boundary() {
        let mut c = Circuit::empty();
        c.add(Kind::And, 0., 0.);
        assert!(compile_ic(c, "X".into(), String::new()).is_err());
    }

    #[test]
    fn ic_simulates_as_black_box() {
        let def = compile_ic(and_circuit(), "AND-CHIP".into(), String::new()).unwrap();
        let mut outer = Circuit::empty();
        let a = outer.add(Kind::Input, 0., 0.);
        let b = outer.add(Kind::Input, 0., 80.);
        let chip = outer.add_ic(def.clone(), 200., 0.);
        outer.connect(out_pin(a), in_pin(chip, 0)).unwrap();
        outer.connect(out_pin(b), in_pin(chip, 1)).unwrap();

        outer.toggle_input(a);
        outer.settle(6);
        eprintln!("DBG after a: outs={:?}", outer.components.get(&chip).unwrap().outs);
        assert_eq!(outer.pin_value(out_pin(chip)), Some(false), "one input high");
        outer.toggle_input(b);
        outer.settle(6);
        eprintln!("DBG after b: outs={:?}", outer.components.get(&chip).unwrap().outs);
        assert_eq!(outer.pin_value(out_pin(chip)), Some(true), "both high");
        outer.toggle_input(a);
        outer.settle(6);
        assert_eq!(outer.pin_value(out_pin(chip)), Some(false), "memory of inputs");
    }

    #[test]
    fn ic_nested_in_ic() {
        let and_def = compile_ic(and_circuit(), "AND-CHIP".into(), String::new()).unwrap();
        // inner2: one INPUT drives an AND-CHIP instance, whose output drives a LED
        let mut inner2 = Circuit::empty();
        let a = inner2.add(Kind::Input, 0., 0.);
        let chip = inner2.add_ic(and_def, 200., 0.);
        let led = inner2.add(Kind::Led, 400., 0.);
        inner2.connect(out_pin(a), in_pin(chip, 0)).unwrap();
        inner2.connect(out_pin(a), in_pin(chip, 1)).unwrap();
        inner2.connect(out_pin(chip), in_pin(led, 0)).unwrap();

        let def2 = compile_ic(inner2, "BIG-CHIP".into(), String::new()).unwrap();
        let mut outer = Circuit::empty();
        let a = outer.add(Kind::Input, 0., 0.);
        let big = outer.add_ic(def2, 200., 0.);
        outer.connect(out_pin(a), in_pin(big, 0)).unwrap();
        outer.toggle_input(a);
        outer.settle(10);
        assert_eq!(outer.pin_value(out_pin(big)), Some(true));
        outer.toggle_input(a);
        outer.settle(10);
        assert_eq!(outer.pin_value(out_pin(big)), Some(false));
    }

    #[test]
    fn ic_survives_json_roundtrip() {
        let def = compile_ic(and_circuit(), "AND-CHIP".into(), String::new()).unwrap();
        let mut outer = Circuit::empty();
        let chip = outer.add_ic(def, 0., 0.);
        let json = serde_json::to_string(&outer).unwrap();
        let mut back: Circuit = serde_json::from_str(&json).unwrap();
        back.rebuild_sim_state();
        assert!(back.components.get(&chip).unwrap().ic.is_some());
        assert_eq!(
            back.components.get(&chip).unwrap().num_inputs(),
            2
        );
    }
}

#[cfg(test)]
mod dbg {
    use super::*;
}
