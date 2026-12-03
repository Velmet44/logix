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
    /// Addressable LED matrix display (framebuffer persists until rewritten).
    Matrix,
}

pub const ALL_KINDS: [Kind; 13] = [
    Kind::Input,
    Kind::Button,
    Kind::Clock,
    Kind::Led,
    Kind::Seg,
    Kind::Matrix,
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
            Kind::Matrix => "MATRIX",
        }
    }

    pub fn inputs(self) -> usize {
        match self {
            Kind::Led | Kind::Not => 1,
            Kind::Seg => 4,
            Kind::And | Kind::Or | Kind::Nand | Kind::Nor | Kind::Xor | Kind::Xnor => 2,
            Kind::Input | Kind::Button | Kind::Clock | Kind::Ic | Kind::Matrix => 0,
        }
    }

    pub fn outputs(self) -> usize {
        match self {
            Kind::Led | Kind::Seg | Kind::Ic | Kind::Matrix => 0,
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
    /// For Kind::Ic: library reference used for live updates. `None` means
    /// the embedded `ic` is the only definition (legacy / scratch chips).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ic_source: Option<IcSource>,
    /// For Kind::Ic: the live working copy of the inner circuit.
    #[serde(skip)]
    pub inner: Circuit,
    /// For Kind::Ic: live values of the (possibly multiple) output pins.
    #[serde(skip)]
    pub outs: Vec<bool>,
    /// For Kind::Matrix: display width in pixels.
    #[serde(default = "default_mx")]
    pub mx_w: u32,
    /// For Kind::Matrix: display height in pixels.
    #[serde(default = "default_mx")]
    pub mx_h: u32,
    /// For Kind::Matrix: the persistent framebuffer, row-major (y*W + x).
    #[serde(skip)]
    pub frame: Vec<bool>,
    /// For Kind::Matrix: compact serialization of the framebuffer ('0'/'1').
    #[serde(default)]
    pub frame_data: String,
}

fn default_mx() -> u32 {
    8
}

/// Address bits needed to index `n` positions.
pub fn addr_bits(n: u32) -> usize {
    if n <= 1 {
        0
    } else {
        ((n - 1).ilog2() + 1) as usize
    }
}

pub fn bits_to_index(bits: &[bool]) -> usize {
    bits.iter()
        .enumerate()
        .fold(0usize, |acc, (i, &b)| acc | ((b as usize) << i))
}

impl Component {
    pub fn num_inputs(&self) -> usize {
        match &self.ic {
            Some(ic) => ic.num_inputs(),
            None => match self.kind {
                // X bits, Y bits, DATA, WRITE
                Kind::Matrix => 2 + addr_bits(self.mx_w) + addr_bits(self.mx_h),
                k => k.inputs(),
            },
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
            None => match self.kind {
                Kind::Matrix => {
                    let cell = 10.;
                    let n_in = self.num_inputs() as f32;
                    (
                        (34. + self.mx_w as f32 * cell).max(90.),
                        ((34. + self.mx_h as f32 * cell).max(24. + 15. * n_in)).max(90.),
                    )
                }
                _ => kind_size(self.kind),
            },
        }
    }

    /// Centre of a pin relative to the component's top-left corner.
    pub fn pin_at(&self, side: PinSide, ix: usize) -> (f32, f32) {
        match &self.ic {
            Some(ic) => ic_pin_pos(ic, side, ix),
            None => match self.kind {
                Kind::Matrix => {
                    let n = self.num_inputs() as f32;
                    let (_, h) = self.size();
                    (0., h * (ix as f32 + 1.) / (n + 1.))
                }
                _ => pin_pos(self.kind, side, ix),
            },
        }
    }

    /// Label of a matrix input pin by index (X bits, Y bits, D, W).
    pub fn matrix_pin_label(&self, ix: usize) -> String {
        let nxa = addr_bits(self.mx_w);
        let nyb = addr_bits(self.mx_h);
        if ix < nxa {
            format!("X{}", ix)
        } else if ix < nxa + nyb {
            format!("Y{}", ix - nxa)
        } else if ix == nxa + nyb {
            "D".into()
        } else {
            "W".into()
        }
    }

    pub fn label(&self) -> String {
        match &self.ic {
            Some(ic) => ic.name.clone(),
            None => self.kind.name().to_string(),
        }
    }

    /// Swap the embedded definition (e.g. when its library entry was saved).
    /// Outer wires are preserved by the caller; pin vectors are rebuilt.
    pub fn replace_ic_def(&mut self, def: IcDef) {
        if self.kind != Kind::Ic {
            return;
        }
        let mut inner = def.inner.as_ref().clone();
        inner.rebuild_sim_state();
        self.inputs = vec![false; def.num_inputs()];
        self.outs = vec![false; def.num_outputs()];
        self.out = false;
        self.acc_ms = 0;
        self.inner = inner;
        self.ic = Some(Box::new(def));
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

/// Where a placed IC instance resolves its definition from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IcScope {
    /// An IC inside the open project (`*.lic` under the project folder).
    Project,
    /// A globally installed IC (`%USERPROFILE%\.logix\ics\`).
    Global,
    /// Retired scope: no built-ins ship anymore. Kept so old files that
    /// reference one still deserialize — they fall back to their embedded
    /// snapshot.
    Builtin,
}

/// Reference from a placed instance to its library definition. The full
/// definition stays embedded on the component as a fallback so files shared
/// without their library still open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IcSource {
    pub scope: IcScope,
    pub id: String,
}

/// A compiled integrated circuit: the sub-circuit becomes a black box whose
/// only visible interface are its INPUT/BUTTON components (as input pins) and
/// LED components (as output pins).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IcDef {
    /// Stable identity used for library references and live updates.
    /// Legacy files predate this and deserialize it as empty (name matching
    /// is used as a fallback for those).
    #[serde(default)]
    pub id: String,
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
pub fn compile_ic(mut inner: Circuit, name: String, description: String) -> Result<IcDef, String> {
    // Persist any live matrix framebuffers into the template so ICs
    // containing a Matrix keep their pattern.
    inner.sync_frame_data();
    let mut inputs: Vec<&Component> = inner
        .components
        .values()
        .filter(|c| matches!(c.kind, Kind::Input | Kind::Button))
        .collect();
    if inputs.is_empty() {
        return Err("Add at least one INPUT or BUTTON — they become the IC's input pins".into());
    }
    inputs.sort_by_key(|c| ((c.y / 8.).floor() as i32, (c.x / 8.).floor() as i32));

    let mut outputs: Vec<&Component> = inner
        .components
        .values()
        .filter(|c| c.kind == Kind::Led)
        .collect();
    if outputs.is_empty() {
        return Err("Add at least one LED — it becomes an output pin of the IC".into());
    }
    outputs.sort_by_key(|c| ((c.y / 8.).floor() as i32, (c.x / 8.).floor() as i32));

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
        id: uuid::Uuid::new_v4().to_string(),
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
            ic_source: None,
            inner: Circuit::empty(),
            outs: Vec::new(),
            mx_w: 8,
            mx_h: 8,
            frame: Vec::new(),
            frame_data: String::new(),
        };
        self.components.insert(id, comp);
        id
    }

    /// Place an instance of a compiled IC.
    pub fn add_ic(&mut self, def: IcDef, x: f32, y: f32) -> CompId {
        self.add_ic_ref(def, None, x, y)
    }

    /// Place an instance of a compiled IC, optionally linked to a library
    /// entry so it refreshes when that entry is saved.
    pub fn add_ic_ref(&mut self, def: IcDef, source: Option<IcSource>, x: f32, y: f32) -> CompId {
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
            ic_source: source,
            inner,
            outs: vec![false; n_out],
            mx_w: 8,
            mx_h: 8,
            frame: Vec::new(),
            frame_data: String::new(),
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
    /// One simulation step. `dt_ms` is the elapsed time for clock components.
    pub fn tick(&mut self, dt_ms: u64) {
        self.tick_step(dt_ms, true, 1);
    }

    /// NO LAG mode: settle the whole circuit to a fixed point within a single
    /// step. Feedback loops are bounded (they freeze instead of oscillating).
    pub fn tick_instant(&mut self, dt_ms: u64) {
        self.tick_step(dt_ms, true, 64);
    }

    fn tick_step(&mut self, dt_ms: u64, advance_clocks: bool, passes: u32) {
        self.tick = self.tick.wrapping_add(1);

        // Clocks advance exactly once per step.
        if advance_clocks {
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
        }

        for pass in 0..passes {
            let first = pass == 0;
            let changed = self.step_once(dt_ms, advance_clocks && first);
            if !changed {
                break;
            }
        }
    }

    /// One propagate+evaluate pass. Returns true if any signal changed.
    fn step_once(&mut self, dt_ms: u64, advance_inner_clocks: bool) -> bool {
        let mut changed = false;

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
                if to.ix < c.inputs.len() && c.inputs[to.ix] != v {
                    c.inputs[to.ix] = v;
                    changed = true;
                }
            }
        }

        // Re-evaluate outputs from inputs.
        for c in self.components.values_mut() {
            match c.kind {
                Kind::Ic => {
                    let (input_ids, output_ids) = match &c.ic {
                        Some(def) => (def.input_ids.clone(), def.output_ids.clone()),
                        None => (Vec::new(), Vec::new()),
                    };
                    for (i, &cid) in input_ids.iter().enumerate() {
                        if let Some(bc) = c.inner.components.get_mut(&cid) {
                            let v = c.inputs.get(i).copied().unwrap_or(false);
                            if bc.state != v {
                                bc.state = v;
                                changed = true;
                            }
                        }
                    }
                    // One inner pass per outer pass: the outer loop already
                    // iterates to a fixed point, so this stays linear instead
                    // of 64x64 per tick and preserves 1-tick delay in
                    // delayed mode (previously inner always settled instantly).
                    c.inner.tick_step(dt_ms, advance_inner_clocks, 1);
                    for (i, &cid) in output_ids.iter().enumerate() {
                        let v = c
                            .inner
                            .components
                            .get(&cid)
                            .and_then(|oc| oc.inputs.first().copied())
                            .unwrap_or(false);
                        if i < c.outs.len() && c.outs[i] != v {
                            c.outs[i] = v;
                            changed = true;
                        }
                    }
                }
                Kind::Matrix => {
                    let w = c.mx_w as usize;
                    let h = c.mx_h as usize;
                    if c.frame.len() != w * h {
                        c.frame = vec![false; w * h];
                    }
                    let nxa = addr_bits(c.mx_w);
                    let nyb = addr_bits(c.mx_h);
                    if c.inputs.last().copied().unwrap_or(false) && w > 0 && h > 0 {
                        let x = bits_to_index(&c.inputs[0..nxa.min(c.inputs.len())]);
                        let y = bits_to_index(
                            &c.inputs[nxa.min(c.inputs.len())
                                ..(nxa + nyb).min(c.inputs.len())],
                        );
                        let data = c.inputs.get(nxa + nyb).copied().unwrap_or(false);
                        if x < w && y < h {
                            let idx = y * w + x;
                            if c.frame[idx] != data {
                                c.frame[idx] = data;
                                changed = true;
                            }
                        }
                    }
                }
                k if k.is_gate() => {
                    let new_out = c.kind.eval(&c.inputs);
                    if c.out != new_out {
                        c.out = new_out;
                        changed = true;
                    }
                }
                k if k.is_stateful() => {
                    if c.out != c.state {
                        c.out = c.state;
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        changed
    }

    pub fn resize_matrix(&mut self, id: CompId, w: u32, h: u32) {
        let new_len = if let Some(c) = self.components.get(&id) {
            if c.kind != Kind::Matrix {
                return;
            }
            let (w, h) = (w.clamp(1, 64), h.clamp(1, 64));
            2 + addr_bits(w) + addr_bits(h)
        } else {
            return;
        };
        if let Some(c) = self.components.get_mut(&id) {
            let (w, h) = (w.clamp(1, 64), h.clamp(1, 64));
            c.mx_w = w;
            c.mx_h = h;
            c.frame = vec![false; (w as usize) * (h as usize)];
            c.inputs = vec![false; c.num_inputs()];
        }
        // Drop wires that drove pins which no longer exist after the shrink.
        self.wires
            .retain(|w| !(w.to.comp == id && w.to.ix >= new_len));
    }

    /// Encode live matrix framebuffers into their compact serialized form.
    /// Call before serializing the circuit.
    pub fn sync_frame_data(&mut self) {
        for c in self.components.values_mut() {
            if c.kind == Kind::Matrix {
                c.frame_data = c.frame.iter().map(|&b| if b { '1' } else { '0' }).collect();
            }
            // Keep compiled-IC templates serializable: their inner matrices
            // live in `ic.inner`, not in the working copy.
            if let Some(def) = c.ic.as_mut() {
                def.inner.sync_frame_data();
            }
        }
    }

    /// Rebuild transient simulation state after loading from disk.
    pub fn rebuild_sim_state(&mut self) {
        self.rebuild_sim_state_capped(u32::MAX);
    }

    /// Depth-capped rebuild: guards against pathological nesting (e.g. a
    /// hand-made file with deep IC-in-IC chains). Levels past `depth` keep
    /// the template clone, which the simulator reads defensively.
    pub fn rebuild_sim_state_capped(&mut self, depth: u32) {
        for c in self.components.values_mut() {
            c.acc_ms = 0;
            if let Some(def) = &c.ic {
                c.inputs = vec![false; def.num_inputs()];
                c.outs = vec![false; def.num_outputs()];
                c.out = false;
                c.inner = def.inner.as_ref().clone();
                if depth > 0 {
                    c.inner.rebuild_sim_state_capped(depth - 1);
                }
                for &cid in &def.input_ids {
                    if let Some(bc) = c.inner.components.get_mut(&cid) {
                        bc.state = false;
                    }
                }
            } else {
                c.inputs = vec![false; c.num_inputs()];
                c.outs.clear();
                c.out = if c.kind.is_stateful() { c.state } else { false };
                if c.kind == Kind::Matrix {
                    let n = (c.mx_w as usize) * (c.mx_h as usize);
                    c.frame = vec![false; n];
                    if c.frame_data.len() == n {
                        for (i, ch) in c.frame_data.chars().enumerate() {
                            c.frame[i] = ch == '1';
                        }
                    }
                }
            }
        }
    }

    pub fn settle(&mut self, n: u32) {
        // Pure combinational settle: dt=0 so clocks don't advance.
        for _ in 0..n {
            self.tick(0);
        }
    }

    /// UUIDs of every IC definition reachable from this circuit, including
    /// nested ones (depth-bounded). Used to refuse self-containing ICs.
    pub fn transitive_ic_ids(&self) -> std::collections::HashSet<String> {
        fn walk(c: &Circuit, out: &mut std::collections::HashSet<String>, depth: u32) {
            if depth > 32 {
                return;
            }
            for comp in c.components.values() {
                if let Some(def) = comp.ic.as_ref() {
                    if out.insert(def.id.clone()) {
                        walk(&def.inner, out, depth + 1);
                    }
                }
            }
        }
        let mut out = std::collections::HashSet::new();
        walk(self, &mut out, 0);
        out
    }

    /// Copy a set of components (plus internal wires) into a payload that can
    /// be pasted into this or another circuit, possibly in another file.
    pub fn copy_selection(&self, ids: &std::collections::HashSet<CompId>) -> ClipboardPayload {
        let components: Vec<Component> = self
            .components
            .values()
            .filter(|c| ids.contains(&c.id))
            .cloned()
            .collect();
        let wires: Vec<Wire> = self
            .wires
            .iter()
            .filter(|w| ids.contains(&w.from.comp) && ids.contains(&w.to.comp))
            .cloned()
            .collect();
        ClipboardPayload { components, wires }
    }

    /// Paste a payload with fresh ids, offset by (`dx`, `dy`). Returns the
    /// new component ids. IC instances carry their embedded definitions (and
    /// library references) across files; the target file re-resolves them.
    pub fn paste_payload(&mut self, payload: &ClipboardPayload, dx: f32, dy: f32) -> Vec<CompId> {
        use std::collections::HashMap;
        let mut remap: HashMap<CompId, CompId> = HashMap::new();
        for comp in &payload.components {
            remap.insert(comp.id, self.next_id);
            self.next_id = self.next_id.wrapping_add(1);
        }
        let mut new_ids = Vec::with_capacity(payload.components.len());
        for comp in &payload.components {
            let mut cloned = comp.clone();
            cloned.id = remap[&comp.id];
            cloned.x += dx;
            cloned.y += dy;
            cloned.acc_ms = 0;
            cloned.inputs = vec![false; cloned.num_inputs()];
            if cloned.ic.is_some() {
                cloned.outs = vec![false; cloned.num_outputs()];
                cloned.out = false;
                cloned.inner.rebuild_sim_state();
            } else {
                cloned.outs.clear();
                cloned.out = if cloned.kind.is_stateful() {
                    cloned.state
                } else {
                    false
                };
            }
            new_ids.push(cloned.id);
            self.components.insert(cloned.id, cloned);
        }
        for wire in &payload.wires {
            if let (Some(&from), Some(&to)) = (remap.get(&wire.from.comp), remap.get(&wire.to.comp)) {
                self.wires.push(Wire {
                    from: PinRef { comp: from, side: wire.from.side, ix: wire.from.ix },
                    to: PinRef { comp: to, side: wire.to.side, ix: wire.to.ix },
                });
            }
        }
        new_ids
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
        let _ = c.connect(out_pin(and), in_pin(carry, 0));
        let _ = c.connect(out_pin(a), in_pin(xor, 0));
        let _ = c.connect(out_pin(b), in_pin(xor, 1));
        let _ = c.connect(out_pin(xor), in_pin(sum, 0));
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

/// Escape a string for SVG/XML text content.
fn svg_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Export a circuit as a standalone SVG schematic.
///
/// Pure and file-system free so it is cheaply testable. Components become
/// rounded rects with labels, wires become cubic curves coloured by live
/// signal value (green = high, slate = low). The viewBox is the tight
/// bounding box of all components plus padding.
pub fn circuit_to_svg(c: &Circuit) -> String {
    let pad = 24.0;
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for comp in c.components.values() {
        let (w, h) = comp.size();
        min_x = min_x.min(comp.x);
        min_y = min_y.min(comp.y);
        max_x = max_x.max(comp.x + w);
        max_y = max_y.max(comp.y + h);
    }
    if c.components.is_empty() {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 320.0;
        max_y = 200.0;
    }
    min_x -= pad;
    min_y -= pad;
    max_x += pad;
    max_y += pad;
    let vw = (max_x - min_x).max(1.0);
    let vh = (max_y - min_y).max(1.0);

    let mut s = String::new();
    s.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.1} {:.1} {:.1} {:.1}\" width=\"{:.0}\" height=\"{:.0}\" role=\"img\">\n",
        min_x, min_y, vw, vh, vw, vh
    ));
    s.push_str("<rect x=\"");
    s.push_str(&format!("{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"#0d1117\"/>\n", min_x, min_y, vw, vh));
    s.push_str(&format!(
        "<title>Logix circuit — {} components, {} wires</title>\n",
        c.components.len(),
        c.wires.len()
    ));
    // Wires under components.
    for w in &c.wires {
        let (Some(fc), Some(tc)) = (c.components.get(&w.from.comp), c.components.get(&w.to.comp)) else {
            continue;
        };
        let (fx, fy) = fc.pin_at(PinSide::Out, w.from.ix);
        let (tx, ty) = tc.pin_at(PinSide::In, w.to.ix);
        let x0 = fc.x + fx;
        let y0 = fc.y + fy;
        let x1 = tc.x + tx;
        let y1 = tc.y + ty;
        let hi = match (&fc.ic, w.from.side) {
            (Some(_), PinSide::Out) => fc.outs.get(w.from.ix).copied().unwrap_or(false),
            _ => fc.out,
        };
        let dx = ((x1 - x0) * 0.45).max(24.0);
        let color = if hi { "#4ade80" } else { "#526180" };
        s.push_str(&format!(
            "<path d=\"M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2.5\" stroke-linecap=\"round\"/>\n",
            x0, y0, x0 + dx, y0, x1 - dx, y1, x1, y1, color
        ));
        s.push_str(&format!(
            "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"3\" fill=\"{}\"/>\n",
            x1, y1, color
        ));
    }
    // Components.
    let mut ids: Vec<CompId> = c.components.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let comp = &c.components[&id];
        let (w, h) = comp.size();
        let label = svg_escape(&comp.label());
        let sub = match comp.kind {
            Kind::Input | Kind::Button | Kind::Clock => {
                if comp.out { "1" } else { "0" }
            }
            Kind::Led => {
                if comp.inputs.first().copied().unwrap_or(false) {
                    "1"
                } else {
                    "0"
                }
            }
            _ => "",
        };
        s.push_str(&format!(
            "<g><rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"8\" fill=\"#161b22\" stroke=\"#2b3446\" stroke-width=\"1.5\"/>\n",
            comp.x, comp.y, w, h
        ));
        s.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"12\" font-weight=\"bold\" fill=\"#e6edf3\" text-anchor=\"middle\">{}</text>\n",
            comp.x + w / 2.0,
            comp.y + 20.0,
            label
        ));
        if !sub.is_empty() {
            let fill = if sub == "1" { "#4ade80" } else { "#8b949e" };
            s.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"11\" fill=\"{}\" text-anchor=\"middle\">{}</text>\n",
                comp.x + w / 2.0,
                comp.y + h - 10.0,
                fill,
                sub
            ));
        }
        // Pins.
        for ix in 0..comp.num_inputs() {
            let (ox, oy) = comp.pin_at(PinSide::In, ix);
            let v = comp.inputs.get(ix).copied().unwrap_or(false);
            s.push_str(&format!(
                "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\" fill=\"{}\" stroke=\"#0d1117\" stroke-width=\"1\"/>\n",
                comp.x + ox,
                comp.y + oy,
                if v { "#4ade80" } else { "#30363d" }
            ));
        }
        for ix in 0..comp.num_outputs() {
            let (ox, oy) = comp.pin_at(PinSide::Out, ix);
            let v = match &comp.ic {
                Some(_) => comp.outs.get(ix).copied().unwrap_or(false),
                None => comp.out,
            };
            s.push_str(&format!(
                "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\" fill=\"{}\" stroke=\"#0d1117\" stroke-width=\"1\"/>\n",
                comp.x + ox,
                comp.y + oy,
                if v { "#4ade80" } else { "#30363d" }
            ));
        }
        s.push_str("</g>\n");
    }
    s.push_str("</svg>\n");
    s
}

/// A copy/paste payload: components plus the wires internal to the selection.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClipboardPayload {
    pub components: Vec<Component>,
    pub wires: Vec<Wire>,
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
    fn svg_export_contains_schematic() {
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 10., 20.);
        let g = c.add(Kind::Not, 200., 20.);
        let led = c.add(Kind::Led, 400., 20.);
        c.connect(out_pin(a), in_pin(g, 0)).unwrap();
        c.connect(out_pin(g), in_pin(led, 0)).unwrap();
        c.toggle_input(a);
        c.settle(3);
        let svg = circuit_to_svg(&c);
        assert!(svg.starts_with("<svg"), "must be an SVG document");
        assert!(svg.contains("INPUT"), "component label present");
        assert!(svg.contains("NOT"), "gate label present");
        assert!(svg.contains("#4ade80"), "live high signal colour present");
        assert!(svg.contains("viewBox"), "scalable viewBox present");
        // Empty circuit still yields valid SVG.
        let empty = circuit_to_svg(&Circuit::empty());
        assert!(empty.contains("<svg"));
        assert!(empty.contains("0 components"));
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
        assert_eq!(outer.pin_value(out_pin(chip)), Some(false), "one input high");
        outer.toggle_input(b);
        outer.settle(6);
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
mod mux_matrix_tests {
    use super::*;

    #[test]
    fn matrix_writes_pixels() {
        let mut c = Circuit::empty();
        let m = c.add(Kind::Matrix, 0., 0.);
        c.resize_matrix(m, 8, 8);
        let n_in = c.components.get(&m).unwrap().num_inputs();
        // inputs: X0..2, Y0..2, D, W
        let addr_pins: Vec<CompId> = (0..n_in - 2).map(|_| c.add(Kind::Input, 0., 0.)).collect();
        let data = c.add(Kind::Input, 0., 0.);
        let write = c.add(Kind::Input, 0., 0.);
        for (i, &ap) in addr_pins.iter().enumerate() {
            c.connect(out_pin(ap), in_pin(m, i)).unwrap();
        }
        c.connect(out_pin(data), in_pin(m, n_in - 2)).unwrap();
        c.connect(out_pin(write), in_pin(m, n_in - 1)).unwrap();

        // X = 101 (5), Y = 011 (3), D=1, W=1 -> pixel (5,3) lit
        let bits = [true, false, true, true, true, false];
        for (i, &b) in bits.iter().enumerate() {
            if b {
                c.toggle_input(addr_pins[i]);
            }
        }
        c.toggle_input(data);
        c.toggle_input(write);
        c.settle(2);
        let frame = &c.components.get(&m).unwrap().frame;
        assert_eq!(frame[3 * 8 + 5], true);
        assert_eq!(frame.iter().filter(|&&p| p).count(), 1);

        // write a different pixel with D=0: X=1,Y=1 clears nothing else
        for i in 0..3 {
            if c.components.get(&addr_pins[i]).unwrap().state != (i == 0) {
                c.toggle_input(addr_pins[i]);
            }
        }
        for i in 3..5 {
            if c.components.get(&addr_pins[i]).unwrap().state != (i == 3) {
                c.toggle_input(addr_pins[i]);
            }
        }
        c.toggle_input(data); // D=0
        c.settle(2);
        let frame = &c.components.get(&m).unwrap().frame;
        assert_eq!(frame[3 * 8 + 5], true, "previous pixel persists");
        assert_eq!(frame[1 * 8 + 1], false, "cleared pixel stays off");
        assert_eq!(frame.iter().filter(|&&p| p).count(), 1);
    }

    #[test]
    fn matrix_resize_clears() {
        let mut c = Circuit::empty();
        let m = c.add(Kind::Matrix, 0., 0.);
        c.resize_matrix(m, 8, 8);
        c.components.get_mut(&m).unwrap().frame[0] = true;
        c.resize_matrix(m, 16, 16);
        let comp = c.components.get(&m).unwrap();
        assert_eq!(comp.frame.len(), 256);
        assert!(comp.frame.iter().all(|&p| !p));
        assert_eq!(comp.num_inputs(), 2 + addr_bits(16) * 2);
    }
}

#[cfg(test)]
mod instant_tests {
    use super::*;

    #[test]
    fn instant_settles_chain_in_one_tick() {
        let build = || {
            let mut c = Circuit::empty();
            // LED gets the LOWEST id so it is evaluated before the gates:
            // in delayed mode this chain really needs 3 ticks.
            let led = c.add(Kind::Led, 400., 0.);
            let n3 = c.add(Kind::Not, 300., 0.);
            let n2 = c.add(Kind::Not, 200., 0.);
            let n1 = c.add(Kind::Not, 100., 0.);
            let a = c.add(Kind::Input, 0., 0.);
            c.connect(out_pin(a), in_pin(n1, 0)).unwrap();
            c.connect(out_pin(n1), in_pin(n2, 0)).unwrap();
            c.connect(out_pin(n2), in_pin(n3, 0)).unwrap();
            c.connect(out_pin(n3), in_pin(led, 0)).unwrap();
            (c, a, n3)
        };

        // delayed mode: takes 3 ticks to settle
        let (mut c, a, n3) = build();
        c.toggle_input(a);
        c.tick(16);
        c.tick(16);
        c.tick(16);
        assert_eq!(c.pin_value(out_pin(n3)), Some(false), "delayed settles after 3 ticks");

        // instant mode: fully settled in ONE tick
        let (mut c, a, n3) = build();
        c.toggle_input(a);
        c.tick_instant(16);
        assert_eq!(c.pin_value(out_pin(n3)), Some(false), "instant = no gate delay");
    }

    #[test]
    fn instant_latch_holds() {
        let mut c = Circuit::empty();
        let set = c.add(Kind::Button, 0., 0.);
        let reset = c.add(Kind::Button, 0., 80.);
        let ns = c.add(Kind::Not, 100., 0.);
        let nr = c.add(Kind::Not, 100., 80.);
        let l1 = c.add(Kind::Nand, 220., 0.);
        let l2 = c.add(Kind::Nand, 220., 80.);
        c.connect(out_pin(set), in_pin(ns, 0)).unwrap();
        c.connect(out_pin(reset), in_pin(nr, 0)).unwrap();
        c.connect(out_pin(ns), in_pin(l1, 0)).unwrap();
        c.connect(out_pin(nr), in_pin(l2, 1)).unwrap();
        c.connect(out_pin(l1), in_pin(l2, 0)).unwrap();
        c.connect(out_pin(l2), in_pin(l1, 1)).unwrap();

        c.components.get_mut(&set).unwrap().state = true;
        c.tick_instant(16);
        assert_eq!(c.pin_value(out_pin(l1)), Some(true), "instant SET");
        c.components.get_mut(&set).unwrap().state = false;
        c.tick_instant(16);
        assert_eq!(c.pin_value(out_pin(l1)), Some(true), "latch remembers");
    }

    #[test]
    fn instant_bounded_with_oscillator() {
        let mut c = Circuit::empty();
        let n = c.add(Kind::Not, 0., 0.);
        c.connect(out_pin(n), in_pin(n, 0)).unwrap();
        c.tick_instant(16); // must terminate, not hang
        assert!(c.pin_value(out_pin(n)).is_some());
    }
}
