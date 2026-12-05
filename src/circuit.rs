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
use std::sync::Arc;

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
    /// Fixed HIGH source (never changes, not clickable).
    ConstHi,
    /// Fixed LOW source (never changes, not clickable).
    ConstLo,
    /// Single-pulse source: one tick-wide `1` per click, then auto-resets.
    Step,
    /// Row of N toggle switches in one box (width configurable).
    SwitchBank,
    /// Row of N momentary buttons in one box (width configurable).
    BtnBank,
    /// Grid of keys emitting the pressed key as a binary code + VALID.
    Keypad,
    /// W-bit transparent latch array with write-enable.
    Register,
    /// W-bit counter with clock, reset and enable (rising-edge clock).
    Counter,
    /// Addressable RAM: address + data-in + write-enable in, data-out.
    Ram,
    /// N-to-1 selector (data inputs + select pins).
    Mux,
    /// 1-to-N router (data + select in; doubles as address decoder).
    Demux,
    /// W-bit adder/subtractor with carry in/out and zero flag.
    Adder,
    /// W-bit shift register with parallel load and direction select.
    Shift,
    /// N individual wires bundled into one routable bus.
    Merge,
    /// One routable bus fanned out into N individual wires.
    Split,
    /// RGB lamp: 3 x D-bit color buses decoded into a color (no outputs).
    Rgb,
}

pub const ALL_KINDS: [Kind; 29] = [
    Kind::Input,
    Kind::Button,
    Kind::Clock,
    Kind::ConstHi,
    Kind::ConstLo,
    Kind::Step,
    Kind::SwitchBank,
    Kind::BtnBank,
    Kind::Keypad,
    Kind::Led,
    Kind::Seg,
    Kind::Matrix,
    Kind::Rgb,
    Kind::And,
    Kind::Or,
    Kind::Not,
    Kind::Nand,
    Kind::Nor,
    Kind::Xor,
    Kind::Xnor,
    Kind::Register,
    Kind::Counter,
    Kind::Ram,
    Kind::Mux,
    Kind::Demux,
    Kind::Adder,
    Kind::Shift,
    Kind::Merge,
    Kind::Split,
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
            Kind::ConstHi => "CONST-HI",
            Kind::ConstLo => "CONST-LO",
            Kind::Step => "STEP",
            Kind::SwitchBank => "SWITCH BANK",
            Kind::BtnBank => "BTN BANK",
            Kind::Keypad => "KEYPAD",
            Kind::Register => "REGISTER",
            Kind::Counter => "COUNTER",
            Kind::Ram => "RAM",
            Kind::Mux => "MUX",
            Kind::Demux => "DEMUX",
            Kind::Adder => "ADDER",
            Kind::Shift => "SHIFT REG",
            Kind::Merge => "MERGE",
            Kind::Split => "SPLIT",
            Kind::Rgb => "RGB",
        }
    }

    pub fn inputs(self) -> usize {
        match self {
            Kind::Led | Kind::Not => 1,
            Kind::Seg => 4,
            Kind::And | Kind::Or | Kind::Nand | Kind::Nor | Kind::Xor | Kind::Xnor => 2,
            Kind::Input | Kind::Button | Kind::Clock | Kind::Ic | Kind::Matrix => 0,
            // Width-dependent kinds report through `Component::num_inputs`.
            _ => 0,
        }
    }

    pub fn outputs(self) -> usize {
        match self {
            Kind::Led | Kind::Seg | Kind::Ic | Kind::Matrix | Kind::Rgb => 0,
            Kind::Input | Kind::Button | Kind::Clock | Kind::And | Kind::Or | Kind::Not
            | Kind::Nand | Kind::Nor | Kind::Xor | Kind::Xnor | Kind::ConstHi | Kind::ConstLo
            | Kind::Step => 1,
            // Width-dependent kinds report through `Component::num_outputs`.
            _ => 0,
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
    /// Optional user-visible name. Shown instead of the default part label
    /// (IN/BTN/LED/RGB) and reused as the pin name when this boundary part is
    /// compiled into an IC. Empty means "use the default".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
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
    /// Width for single-width parts: Switch/BtnBank, Register, Counter,
    /// Mux/Demux data inputs, Adder/Shift/Register/Counter data width,
    /// Split/Merge bus width. Clamped per kind (see `clamp_widths`).
    #[serde(default = "default_data_w")]
    pub data_w: u32,
    /// Second dimension: Keypad rows (cols live in `data_w`), RAM data bits
    /// (cell count lives in `data_w`).
    #[serde(default = "default_data_h")]
    pub data_h: u32,
    /// Bits per color channel for Kind::Rgb (1/2/4). 0 = unused.
    #[serde(default = "default_rgb_depth")]
    pub rgb_depth: u32,
    /// Bits per color channel for Kind::Matrix (0 = mono legacy behavior).
    #[serde(default)]
    pub cdepth: u32,
    /// Persistent bit state for SwitchBank toggles, Register latches and
    /// Counter value (LSB-first). Sized by `init_state`.
    #[serde(default)]
    pub sbits: Vec<bool>,
    /// Persistent RAM contents (cells * bits, row-major). Sized by `init_state`.
    #[serde(default)]
    pub ram: Vec<bool>,
    /// Persistent color framebuffer for color Matrix (row-major packed RGB).
    /// Empty for mono matrices.
    #[serde(default)]
    pub cframe: Vec<u32>,
    /// Rising-edge memory for Kind::Counter (previous CLK value).
    #[serde(skip)]
    pub edge_prev: bool,
    /// Pressed key index+1 for Kind::Keypad (0 = none). Momentary, not saved.
    #[serde(skip)]
    pub pressed: usize,
}

fn default_mx() -> u32 {
    8
}

fn default_data_w() -> u32 {
    8
}

fn default_data_h() -> u32 {
    8
}

fn default_rgb_depth() -> u32 {
    1
}

/// Clamp dimensions into their per-kind legal ranges.
/// Returns (primary, secondary): primary is the bit/bus width (or keypad
/// cols, or RAM cell count); secondary is keypad rows or RAM data bits.
pub fn clamp_dims(kind: Kind, w: u32, h: u32) -> (u32, u32) {
    match kind {
        Kind::SwitchBank | Kind::BtnBank => (w.clamp(1, 32), h),
        Kind::Keypad => (w.clamp(1, 8), h.clamp(1, 8)),
        Kind::Ram => (w.clamp(1, 1024), h.clamp(1, 16)),
        Kind::Counter | Kind::Register | Kind::Adder | Kind::Shift => (w.clamp(1, 16), h),
        Kind::Mux | Kind::Demux => {
            let n = if w <= 2 { 2 } else if w <= 4 { 4 } else { 8 };
            (n, h)
        }
        Kind::Split | Kind::Merge => (w.clamp(1, 32), h),
        Kind::Rgb => (if w <= 1 { 1 } else if w <= 2 { 2 } else { 4 }, h),
        _ => (w, h),
    }
}

/// Clamp a single width value (menus that only edit the primary dimension).
/// Number of data pins for a keypad of `cols` x `rows` keys.
pub fn keypad_bits(cols: u32, rows: u32) -> usize {
    addr_bits(cols.max(1) * rows.max(1)).max(1)
}

/// Pack R/G/B channel bits (LSB-first per channel) into one u24 value.
pub fn pack_rgb(r: &[bool], g: &[bool], b: &[bool]) -> u32 {
    let ch = |bits: &[bool]| bits.iter().enumerate().fold(0u32, |a, (i, &v)| a | ((v as u32) << i));
    (ch(r) << 16) | (ch(g) << 8) | ch(b)
}

/// Decode a packed RGB value into an (r, g, b) triple of 0..=255.
pub fn unpack_rgb(packed: u32, depth: u32) -> (u8, u8, u8) {
    let max = ((1u32 << depth.max(1)) - 1).max(1) as f32;
    let scale = |v: u32| ((v as f32 / max) * 255.0).round() as u8;
    (
        scale((packed >> 16) & 0xFF),
        scale((packed >> 8) & 0xFF),
        scale(packed & 0xFF),
    )
}

/// Decode an Rgb component's live inputs into a packed RGB value.
pub fn rgb_live(inputs: &[bool], depth: u32) -> u32 {
    let d = depth.max(1) as usize;
    let ch = |off: usize| &inputs[off.min(inputs.len())..(off + d).min(inputs.len())];
    pack_rgb(ch(0), ch(d), ch(2 * d))
}

/// Default on-canvas size for placing a fresh part (default dimensions).
pub fn default_size(kind: Kind) -> (f32, f32) {
    let mut tmp = Circuit::empty();
    let id = tmp.add(kind, 0., 0.);
    tmp.components.get(&id).map(|c| c.size()).unwrap_or((92., 68.))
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
                // X bits, Y bits, DATA (1 or 3*depth), WRITE
                Kind::Matrix => {
                    let nxa = addr_bits(self.mx_w);
                    let nyb = addr_bits(self.mx_h);
                    let d = if self.cdepth == 0 { 1 } else { 3 * self.cdepth as usize };
                    nxa + nyb + d + 1
                }
                Kind::SwitchBank | Kind::BtnBank | Kind::Keypad | Kind::ConstHi
                | Kind::ConstLo | Kind::Step => 0,
                Kind::Register => self.data_w as usize + 1, // D[W] + WE
                Kind::Counter => 3,                          // CLK + RST + EN
                Kind::Ram => {
                    addr_bits(self.data_w) + self.data_h as usize + 1 // A + D + WE
                }
                Kind::Mux => self.data_w as usize + addr_bits(self.data_w), // D[N] + S
                Kind::Demux => 1 + addr_bits(self.data_w), // D + S
                Kind::Adder => 2 * self.data_w as usize + 2, // A + B + SUB + CIN
                Kind::Shift => self.data_w as usize + 4, // D + LD + SH + DIR + SI
                Kind::Split | Kind::Merge => self.data_w as usize,
                Kind::Rgb => 3 * self.rgb_depth.max(1) as usize,
                k => k.inputs(),
            },
        }
    }

    pub fn num_outputs(&self) -> usize {
        match &self.ic {
            Some(ic) => ic.num_outputs(),
            None => match self.kind {
                Kind::SwitchBank | Kind::BtnBank => self.data_w as usize,
                Kind::Keypad => keypad_bits(self.data_w, self.data_h) + 1, // code + VALID
                Kind::Register | Kind::Counter | Kind::Shift => self.data_w as usize,
                Kind::Ram => self.data_h as usize, // Q
                Kind::Mux => 1,
                Kind::Demux => self.data_w as usize,
                Kind::Adder => self.data_w as usize + 2, // S + COUT + ZERO
                Kind::Split | Kind::Merge => self.data_w as usize,
                k => k.outputs(),
            },
        }
    }

    /// Evenly-spaced pin position for multi-pin sides.
    fn spread_pin(&self, side: PinSide, ix: usize, n: usize) -> (f32, f32) {
        let (w, h) = self.size();
        let y = h * (ix as f32 + 1.) / (n as f32 + 1.);
        match side {
            PinSide::In => (0., y),
            PinSide::Out => (w, y),
        }
    }

    /// True when the given pin belongs to a multi-bit bus group
    /// (thick rendering + bundle wiring).
    pub fn pin_is_bus(&self, side: PinSide, ix: usize) -> bool {
        if self.ic.is_some() {
            return false;
        }
        match self.kind {
            Kind::Split | Kind::Merge => true,
            Kind::SwitchBank | Kind::BtnBank => true, // Q bus out
            Kind::Register => true, // D/WE in, Q out (all bus-grouped)
            Kind::Counter => side == PinSide::Out,
            Kind::Ram => {
                let na = addr_bits(self.data_w);
                let nb = self.data_h as usize;
                match side {
                    PinSide::In => ix < na + nb, // A + D (not WE)
                    PinSide::Out => true,       // Q
                }
            }
            Kind::Mux => {
                let n = self.data_w as usize;
                match side {
                    PinSide::In => ix < n, // D (not S)
                    PinSide::Out => false, // single Y
                }
            }
            Kind::Demux => {
                match side {
                    PinSide::In => false, // D + S single
                    PinSide::Out => true, // Y bus
                }
            }
            Kind::Adder => {
                let w = self.data_w as usize;
                match side {
                    PinSide::In => ix < 2 * w, // A + B (not SUB/CIN)
                    PinSide::Out => ix < w,   // S (not COUT/ZERO)
                }
            }
            Kind::Shift => {
                let w = self.data_w as usize;
                match side {
                    PinSide::In => ix < w, // D (not LD/SH/DIR/SI)
                    PinSide::Out => true,  // Q
                }
            }
            Kind::Keypad => side == PinSide::Out && ix < self.num_outputs() - 1, // code, not VALID
            Kind::Rgb => true,
            Kind::Matrix => {
                if self.cdepth == 0 {
                    return false;
                }
                let nxa = addr_bits(self.mx_w);
                let nyb = addr_bits(self.mx_h);
                let d = 3 * self.cdepth as usize;
                matches!(side, PinSide::In) && ix >= nxa + nyb && ix < nxa + nyb + d
            }
            _ => false,
        }
    }

    /// Bus group for bundle wiring: (width, position-in-group) when the pin
    /// is part of a multi-bit group, else None.
    pub fn bus_port(&self, side: PinSide, ix: usize) -> Option<(usize, usize)> {
        if !self.pin_is_bus(side, ix) {
            return None;
        }
        match self.kind {
            Kind::Split | Kind::Merge | Kind::Register | Kind::Counter | Kind::Shift
            | Kind::SwitchBank | Kind::BtnBank => Some((self.data_w as usize, ix)),
            Kind::Ram => {
                let na = addr_bits(self.data_w);
                let nb = self.data_h as usize;
                match side {
                    PinSide::In => {
                        if ix < na {
                            Some((na, ix))
                        } else {
                            Some((nb, ix - na))
                        }
                    }
                    PinSide::Out => Some((nb, ix)),
                }
            }
            Kind::Mux => Some((self.data_w as usize, ix)),
            Kind::Demux => match side {
                PinSide::In => None, // not bus (guarded above, but be explicit)
                PinSide::Out => Some((self.data_w as usize, ix)),
            },
            Kind::Adder => {
                let w = self.data_w as usize;
                match side {
                    PinSide::In => {
                        if ix < w {
                            Some((w, ix))
                        } else {
                            Some((w, ix - w))
                        }
                    }
                    PinSide::Out => Some((w, ix)),
                }
            }
            Kind::Keypad => Some((self.num_outputs() - 1, ix)),
            Kind::Rgb => {
                let d = self.rgb_depth.max(1) as usize;
                Some((3 * d, ix))
            }
            Kind::Matrix => {
                let nxa = addr_bits(self.mx_w);
                let nyb = addr_bits(self.mx_h);
                let d = 3 * self.cdepth.max(1) as usize;
                Some((d, ix - nxa - nyb))
            }
            _ => None,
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
                Kind::SwitchBank | Kind::BtnBank => {
                    let w = self.data_w.max(1) as f32;
                    ((44. + w * 16.).max(76.), 64.)
                }
                Kind::Keypad => {
                    let (cw, rh) = (self.data_w.max(1) as f32, self.data_h.max(1) as f32);
                    (16. + cw * 34., 30. + rh * 34.)
                }
                Kind::Register | Kind::Counter | Kind::Ram | Kind::Mux | Kind::Demux
                | Kind::Adder | Kind::Shift | Kind::Split | Kind::Merge => {
                    let n = self.num_inputs().max(self.num_outputs()).max(1) as f32;
                    (110., (30. * n + 20.).max(80.))
                }
                Kind::Rgb => (92., 96.),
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
                Kind::SwitchBank | Kind::BtnBank | Kind::Keypad | Kind::Register
                | Kind::Counter | Kind::Ram | Kind::Mux | Kind::Demux | Kind::Adder
                | Kind::Shift | Kind::Split | Kind::Merge | Kind::Rgb => {
                    let n = match side {
                        PinSide::In => self.num_inputs(),
                        PinSide::Out => self.num_outputs(),
                    }
                    .max(1);
                    self.spread_pin(side, ix, n)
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
        } else if self.cdepth == 0 {
            if ix == nxa + nyb {
                "D".into()
            } else {
                "W".into()
            }
        } else {
            let d = 3 * self.cdepth as usize;
            let rel = ix - nxa - nyb;
            if rel < d {
                let ch = ["R", "G", "B"][rel / self.cdepth.max(1) as usize];
                format!("{}{}", ch, rel % self.cdepth.max(1) as usize)
            } else {
                "W".into()
            }
        }
    }

    /// Label of an input pin for the multi-bit kinds.
    pub fn bus_pin_label(&self, side: PinSide, ix: usize) -> String {
        let w = self.data_w as usize;
        match self.kind {
            Kind::SwitchBank | Kind::BtnBank => format!("Q{}", ix),
            Kind::Keypad => {
                if ix < self.num_outputs() - 1 {
                    format!("B{}", ix)
                } else {
                    "VLD".into()
                }
            }
            Kind::Register => match side {
                PinSide::In => {
                    if ix < w {
                        format!("D{}", ix)
                    } else {
                        "WE".into()
                    }
                }
                PinSide::Out => format!("Q{}", ix),
            },
            Kind::Counter => match side {
                PinSide::In => ["CLK", "RST", "EN"][ix.min(2)].into(),
                PinSide::Out => format!("Q{}", ix),
            },
            Kind::Ram => {
                let na = addr_bits(self.data_w);
                let nb = self.data_h as usize;
                match side {
                    PinSide::In => {
                        if ix < na {
                            format!("A{}", ix)
                        } else if ix < na + nb {
                            format!("D{}", ix - na)
                        } else {
                            "WE".into()
                        }
                    }
                    PinSide::Out => format!("Q{}", ix),
                }
            }
            Kind::Mux => match side {
                PinSide::In => {
                    if ix < w {
                        format!("D{}", ix)
                    } else {
                        format!("S{}", ix - w)
                    }
                }
                PinSide::Out => "Y".into(),
            },
            Kind::Demux => match side {
                PinSide::In => {
                    if ix == 0 {
                        "D".into()
                    } else {
                        format!("S{}", ix - 1)
                    }
                }
                PinSide::Out => format!("Y{}", ix),
            },
            Kind::Adder => {
                match side {
                    PinSide::In => {
                        if ix < w {
                            format!("A{}", ix)
                        } else if ix < 2 * w {
                            format!("B{}", ix - w)
                        } else if ix == 2 * w {
                            "SUB".into()
                        } else {
                            "CIN".into()
                        }
                    }
                    PinSide::Out => {
                        if ix < w {
                            format!("S{}", ix)
                        } else if ix == w {
                            "COUT".into()
                        } else {
                            "ZERO".into()
                        }
                    }
                }
            }
            Kind::Shift => match side {
                PinSide::In => {
                    if ix < w {
                        format!("D{}", ix)
                    } else {
                        ["LD", "SH", "DIR", "SI"][ix - w.min(ix)].into()
                    }
                }
                PinSide::Out => format!("Q{}", ix),
            },
            Kind::Split => match side {
                PinSide::In => format!("B{}", ix),
                PinSide::Out => format!("D{}", ix),
            },
            Kind::Merge => match side {
                PinSide::In => format!("D{}", ix),
                PinSide::Out => format!("B{}", ix),
            },
            Kind::Rgb => {
                let d = self.rgb_depth.max(1) as usize;
                let ch = ["R", "G", "B"][(ix / d).min(2)];
                format!("{}{}", ch, ix % d)
            }
            _ => String::new(),
        }
    }

    /// User-facing name: the custom label when set, otherwise `fallback`.
    pub fn display_label(&self, fallback: &str) -> String {
        let custom = self.label.trim();
        if custom.is_empty() {
            fallback.to_string()
        } else {
            custom.to_string()
        }
    }

    pub fn label(&self) -> String {
        match &self.ic {
            Some(ic) => self.display_label(&ic.name),
            None => self.display_label(self.kind.name()),
        }
    }

    /// Size persistent + live state vectors for the kind and dimensions.
    /// Persistent vectors (`sbits`, `ram`) are preserved when their size
    /// already matches; otherwise they reset to all-false.
    pub fn init_state(&mut self) {
        let (dw, dh) = clamp_dims(self.kind, self.data_w.max(1), self.data_h);
        self.data_w = dw;
        // Clamp the secondary dimension as well so hand-made files with
        // a zero height can't produce degenerate (but non-crashing) parts.
        match self.kind {
            Kind::Keypad | Kind::Ram => {
                self.data_h = dh.max(1);
            }
            _ => {}
        }
        self.inputs = vec![false; self.num_inputs()];
        // Only multi-output kinds keep a live `outs` vector; single-output
        // parts drive `out` (see `out_bit`).
        if Self::drives_outs(self.kind) {
            self.outs = vec![false; self.num_outputs()];
        } else {
            self.outs.clear();
        }
        self.out = matches!(self.kind, Kind::ConstHi);
        self.edge_prev = false;
        self.pressed = 0;
        let sbits_len = match self.kind {
            Kind::SwitchBank | Kind::BtnBank => self.data_w as usize,
            Kind::Register | Kind::Counter => self.data_w as usize,
            Kind::Shift => self.data_w as usize,
            _ => 0,
        };
        if self.sbits.len() != sbits_len {
            self.sbits = vec![false; sbits_len];
        }
        let ram_len = match self.kind {
            Kind::Ram => self.data_w as usize * self.data_h as usize,
            _ => 0,
        };
        if self.ram.len() != ram_len {
            self.ram = vec![false; ram_len];
        }
        if self.kind == Kind::Matrix {
            let n = (self.mx_w as usize) * (self.mx_h as usize);
            if self.cdepth == 0 {
                self.cframe.clear();
                if self.frame.len() != n {
                    self.frame = vec![false; n];
                    if self.frame_data.len() == n {
                        for (i, ch) in self.frame_data.chars().enumerate() {
                            self.frame[i] = ch == '1';
                        }
                    }
                }
            } else if self.cframe.len() != n {
                self.cframe = vec![0; n];
            }
        }
    }

    /// Live value of an output pin.
    ///
    /// Multi-output native parts (banks, keypads, registers, RAM, …) and
    /// ICs drive `outs`; single-output parts (gates, inputs, constants,
    /// STEP) drive `out`.
    pub fn out_bit(&self, ix: usize) -> bool {
        if self.ic.is_some() {
            return self.outs.get(ix).copied().unwrap_or(false);
        }
        match self.kind {
            Kind::SwitchBank | Kind::BtnBank | Kind::Keypad | Kind::Register
            | Kind::Counter | Kind::Ram | Kind::Mux | Kind::Demux | Kind::Adder
            | Kind::Shift | Kind::Split | Kind::Merge => {
                self.outs.get(ix).copied().unwrap_or(false)
            }
            _ => self.out,
        }
    }

    /// True when this kind drives its outputs through `outs`.
    pub fn drives_outs(kind: Kind) -> bool {
        matches!(
            kind,
            Kind::SwitchBank
                | Kind::BtnBank
                | Kind::Keypad
                | Kind::Register
                | Kind::Counter
                | Kind::Ram
                | Kind::Mux
                | Kind::Demux
                | Kind::Adder
                | Kind::Shift
                | Kind::Split
                | Kind::Merge
        )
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
    /// Annotation layer + per-document grid. Absent in pre-document files;
    /// deserializes to an empty layer with the default grid.
    #[serde(default)]
    pub doc: DocLayer,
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
    // Annotations and the per-document grid never become part of a chip.
    inner.doc = DocLayer::default();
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
        let custom = c.label.trim();
        input_labels.push(if custom.is_empty() {
            format!("I{}", i + 1)
        } else {
            custom.to_string()
        });
    }
    let mut output_ids = Vec::new();
    let mut output_labels = Vec::new();
    for (i, c) in outputs.iter().enumerate() {
        output_ids.push(c.id);
        let custom = c.label.trim();
        output_labels.push(if custom.is_empty() {
            format!("O{}", i + 1)
        } else {
            custom.to_string()
        });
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
            doc: DocLayer::default(),
        }
    }

    pub fn add(&mut self, kind: Kind, x: f32, y: f32) -> CompId {
        let id = self.next_id;
        self.next_id += 1;
        let mut comp = Component {
            id,
            kind,
            x,
            y,
            label: String::new(),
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
            data_w: 8,
            data_h: 8,
            rgb_depth: 1,
            cdepth: 0,
            sbits: Vec::new(),
            ram: Vec::new(),
            cframe: Vec::new(),
            edge_prev: false,
            pressed: 0,
        };
        if kind == Kind::Keypad {
            comp.data_w = 4;
            comp.data_h = 4;
        }
        comp.init_state();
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
            label: String::new(),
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
            data_w: 8,
            data_h: 8,
            rgb_depth: 1,
            cdepth: 0,
            sbits: Vec::new(),
            ram: Vec::new(),
            cframe: Vec::new(),
            edge_prev: false,
            pressed: 0,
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

    /// Bundle-wire two matching bus ports pin-for-pin starting at the given
    /// pins (position `i` to position `i`, for the overlapping tail).
    /// Replaces existing wires on those inputs. The caller pushes a single
    /// undo snapshot for the whole bundle.
    pub fn connect_bus(&mut self, from: PinRef, to: PinRef) -> Result<usize, String> {
        let (fb, tb) = (self.bus_port_of(from), self.bus_port_of(to));
        let (Some((fw, fp)), Some((tw, tp))) = (fb, tb) else {
            return Err("Both ends must be bus pins".into());
        };
        if from.side != PinSide::Out || to.side != PinSide::In {
            return Err("Wire must go from an output pin to an input pin".into());
        }
        let n = (fw.saturating_sub(fp)).min(tw.saturating_sub(tp));
        if n == 0 {
            return Err("Nothing to wire on this bus".into());
        }
        if fw != tw {
            return Err(format!("Bus widths differ ({} vs {})", fw, tw));
        }
        let fc = self.components.get(&from.comp).ok_or("Unknown component")?;
        let tc = self.components.get(&to.comp).ok_or("Unknown component")?;
        if from.ix + n > fc.num_outputs() || to.ix + n > tc.num_inputs() {
            return Err("Pin does not exist".into());
        }
        for i in 0..n {
            let f = PinRef { comp: from.comp, side: PinSide::Out, ix: from.ix + i };
            let t = PinRef { comp: to.comp, side: PinSide::In, ix: to.ix + i };
            self.wires.retain(|w| w.to != t);
            self.wires.push(Wire { from: f, to: t });
        }
        Ok(n)
    }

    /// Bus group of an arbitrary pin, if it belongs to one.
    pub fn bus_port_of(&self, r: PinRef) -> Option<(usize, usize)> {
        self.components.get(&r.comp)?.bus_port(r.side, r.ix)
    }

    pub fn pin_value(&self, r: PinRef) -> Option<bool> {
        let c = self.components.get(&r.comp)?;
        Some(match r.side {
            PinSide::Out => c.out_bit(r.ix),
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
            // Single-pulse sources and edge-triggered counters consume
            // their per-step state once per tick (not per settle pass).
            for c in self.components.values_mut() {
                match c.kind {
                    Kind::Step => {
                        // acc_ms doubles as the armed flag (1 = armed).
                        if c.acc_ms > 0 {
                            c.out = true;
                            c.acc_ms = 0;
                        } else {
                            c.out = false;
                        }
                    }
                    Kind::Counter => {
                        let w = (c.data_w.max(1).min(32)) as usize;
                        let mask = if w >= 32 { u32::MAX } else { (1u32 << w) - 1 };
                        let clk = c.inputs.first().copied().unwrap_or(false);
                        let rst = c.inputs.get(1).copied().unwrap_or(false);
                        let en = c.inputs.get(2).copied().unwrap_or(false);
                        let mut count =
                            c.sbits.iter().enumerate().fold(0u32, |a, (i, &b)| {
                                a | ((b as u32) << i.min(31))
                            });
                        if rst {
                            count = 0;
                        } else if en && clk && !c.edge_prev {
                            count = count.wrapping_add(1) & mask;
                        }
                        c.edge_prev = clk;
                        for (i, bit) in c.sbits.iter_mut().enumerate().take(w) {
                            *bit = (count >> i) & 1 == 1;
                        }
                        if c.outs.len() != w {
                            c.outs = vec![false; w];
                        }
                        for (i, o) in c.outs.iter_mut().enumerate().take(w) {
                            *o = (count >> i) & 1 == 1;
                        }
                    }
                    _ => {}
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
                let v = match w.from.side {
                    PinSide::Out => src.out_bit(w.from.ix),
                    PinSide::In => false,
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
                    let d = if c.cdepth == 0 {
                        1
                    } else {
                        3 * c.cdepth as usize
                    };
                    if c.cdepth > 0 && c.cframe.len() != w * h {
                        c.cframe = vec![0; w * h];
                    }
                    if c.inputs.get(nxa + nyb + d).copied().unwrap_or(false) && w > 0 && h > 0 {
                        let x = bits_to_index(&c.inputs[0..nxa.min(c.inputs.len())]);
                        let y = bits_to_index(
                            &c.inputs[nxa.min(c.inputs.len())
                                ..(nxa + nyb).min(c.inputs.len())],
                        );
                        if x < w && y < h {
                            let idx = y * w + x;
                            if c.cdepth == 0 {
                                let data =
                                    c.inputs.get(nxa + nyb).copied().unwrap_or(false);
                                if c.frame[idx] != data {
                                    c.frame[idx] = data;
                                    changed = true;
                                }
                            } else {
                                let dd = c.cdepth as usize;
                                let base = nxa + nyb;
                                let ch = |off: usize| {
                                    &c.inputs[off.min(c.inputs.len())
                                        ..(off + dd).min(c.inputs.len())]
                                };
                                let v = pack_rgb(ch(base), ch(base + dd), ch(base + 2 * dd));
                                if c.cframe[idx] != v {
                                    c.cframe[idx] = v;
                                    changed = true;
                                }
                            }
                        }
                    }
                }
                Kind::SwitchBank | Kind::BtnBank | Kind::Split | Kind::Merge => {
                    for (i, o) in c.outs.iter_mut().enumerate() {
                        let v = c.inputs.get(i).copied().unwrap_or(false);
                        // Banks drive from latched state; split/merge copy inputs.
                        let v = match c.kind {
                            Kind::SwitchBank | Kind::BtnBank => {
                                c.sbits.get(i).copied().unwrap_or(false)
                            }
                            _ => v,
                        };
                        if *o != v {
                            *o = v;
                            changed = true;
                        }
                    }
                }
                Kind::Keypad => {
                    let k = c.num_outputs().saturating_sub(1);
                    let mut code = vec![false; k];
                    let mut valid = false;
                    if c.pressed > 0 {
                        let keys = (c.data_w.max(1) * c.data_h.max(1)) as usize;
                        let idx = (c.pressed - 1).min(keys.saturating_sub(1));
                        for (i, b) in code.iter_mut().enumerate() {
                            *b = (idx >> i) & 1 == 1;
                        }
                        valid = true;
                    }
                    for (i, o) in c.outs.iter_mut().enumerate() {
                        let v = if i < k { code[i] } else { valid };
                        if *o != v {
                            *o = v;
                            changed = true;
                        }
                    }
                }
                Kind::Register => {
                    let w = c.data_w as usize;
                    let we = c.inputs.get(w).copied().unwrap_or(false);
                    if we {
                        for (i, b) in c.sbits.iter_mut().enumerate().take(w) {
                            let v = c.inputs.get(i).copied().unwrap_or(false);
                            if *b != v {
                                *b = v;
                                changed = true;
                            }
                        }
                    }
                    for (i, o) in c.outs.iter_mut().enumerate().take(w) {
                        let v = c.sbits.get(i).copied().unwrap_or(false);
                        if *o != v {
                            *o = v;
                            changed = true;
                        }
                    }
                }
                Kind::Ram => {
                    let na = addr_bits(c.data_w);
                    let nb = c.data_h as usize;
                    let cells = c.data_w as usize;
                    let addr = bits_to_index(&c.inputs[0..na.min(c.inputs.len())]);
                    let we = c.inputs.get(na + nb).copied().unwrap_or(false);
                    if we && addr < cells {
                        for i in 0..nb {
                            let v = c.inputs.get(na + i).copied().unwrap_or(false);
                            let at = addr * nb + i;
                            if at < c.ram.len() && c.ram[at] != v {
                                c.ram[at] = v;
                                changed = true;
                            }
                        }
                    }
                    for (i, o) in c.outs.iter_mut().enumerate().take(nb) {
                        let v = if addr < cells {
                            c.ram.get(addr * nb + i).copied().unwrap_or(false)
                        } else {
                            false
                        };
                        if *o != v {
                            *o = v;
                            changed = true;
                        }
                    }
                }
                Kind::Mux => {
                    let n = c.data_w as usize;
                    let ns = addr_bits(c.data_w);
                    let sel = bits_to_index(
                        &c.inputs[n.min(c.inputs.len())..(n + ns).min(c.inputs.len())],
                    )
                    .min(n.saturating_sub(1));
                    let v = c.inputs.get(sel).copied().unwrap_or(false);
                    if let Some(o) = c.outs.first_mut() {
                        if *o != v {
                            *o = v;
                            changed = true;
                        }
                    }
                }
                Kind::Demux => {
                    let n = c.data_w as usize;
                    let ns = addr_bits(c.data_w);
                    let sel = bits_to_index(
                        &c.inputs[1.min(c.inputs.len())..(1 + ns).min(c.inputs.len())],
                    )
                    .min(n.saturating_sub(1));
                    let d = c.inputs.first().copied().unwrap_or(false);
                    for (i, o) in c.outs.iter_mut().enumerate().take(n) {
                        let v = d && i == sel;
                        if *o != v {
                            *o = v;
                            changed = true;
                        }
                    }
                }
                Kind::Adder => {
                    let w = c.data_w.max(1) as usize;
                    let mut carry = {
                        let sub = c.inputs.get(2 * w).copied().unwrap_or(false);
                        let cin = c.inputs.get(2 * w + 1).copied().unwrap_or(false);
                        (cin ^ sub) as u32
                    };
                    let sub = c.inputs.get(2 * w).copied().unwrap_or(false);
                    let mut sum = vec![false; w];
                    for i in 0..w {
                        let a = c.inputs.get(i).copied().unwrap_or(false) as u32;
                        let mut b = c.inputs.get(w + i).copied().unwrap_or(false) as u32;
                        if sub {
                            b ^= 1;
                        }
                        let s = a + b + carry;
                        sum[i] = s & 1 == 1;
                        carry = (s >> 1) & 1;
                    }
                    let zero = sum.iter().all(|&b| !b);
                    for (i, o) in c.outs.iter_mut().enumerate().take(w) {
                        if *o != sum[i] {
                            *o = sum[i];
                            changed = true;
                        }
                    }
                    for (i, v) in [carry == 1, zero].into_iter().enumerate() {
                        if let Some(o) = c.outs.get_mut(w + i) {
                            if *o != v {
                                *o = v;
                                changed = true;
                            }
                        }
                    }
                }
                Kind::Shift => {
                    let w = c.data_w as usize;
                    let ld = c.inputs.get(w).copied().unwrap_or(false);
                    let sh = c.inputs.get(w + 1).copied().unwrap_or(false);
                    let dir = c.inputs.get(w + 2).copied().unwrap_or(false);
                    let si = c.inputs.get(w + 3).copied().unwrap_or(false);
                    if ld {
                        for (i, b) in c.sbits.iter_mut().enumerate().take(w) {
                            let v = c.inputs.get(i).copied().unwrap_or(false);
                            if *b != v {
                                *b = v;
                                changed = true;
                            }
                        }
                    } else if sh && w > 0 {
                        if !dir {
                            // Shift left: SI enters bit 0.
                            for i in (1..w).rev() {
                                let v = c.sbits[i - 1];
                                if c.sbits[i] != v {
                                    c.sbits[i] = v;
                                    changed = true;
                                }
                            }
                            if c.sbits[0] != si {
                                c.sbits[0] = si;
                                changed = true;
                            }
                        } else {
                            // Shift right: SI enters the top bit.
                            for i in 0..w - 1 {
                                let v = c.sbits[i + 1];
                                if c.sbits[i] != v {
                                    c.sbits[i] = v;
                                    changed = true;
                                }
                            }
                            if c.sbits[w - 1] != si {
                                c.sbits[w - 1] = si;
                                changed = true;
                            }
                        }
                    }
                    for (i, o) in c.outs.iter_mut().enumerate().take(w) {
                        let v = c.sbits.get(i).copied().unwrap_or(false);
                        if *o != v {
                            *o = v;
                            changed = true;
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
            let d = if c.cdepth == 0 { 1 } else { 3 * c.cdepth as usize };
            addr_bits(w) + addr_bits(h) + d + 1
        } else {
            return;
        };
        if let Some(c) = self.components.get_mut(&id) {
            let (w, h) = (w.clamp(1, 64), h.clamp(1, 64));
            c.mx_w = w;
            c.mx_h = h;
            c.frame = vec![false; (w as usize) * (h as usize)];
            c.cframe = vec![0; (w as usize) * (h as usize)];
            c.inputs = vec![false; c.num_inputs()];
        }
        // Drop wires that drove pins which no longer exist after the shrink.
        self.wires
            .retain(|w| !(w.to.comp == id && w.to.ix >= new_len));
    }

    /// Set a color depth on a Matrix (0 = mono, else bits per channel).
    /// Resizing semantics: the framebuffer clears, inputs resize.
    pub fn set_matrix_depth(&mut self, id: CompId, depth: u32) {
        let new_len = if let Some(c) = self.components.get(&id) {
            if c.kind != Kind::Matrix {
                return;
            }
            let depth = if depth <= 1 { 1 } else if depth == 2 { 2 } else { 4 };
            let d = 3 * depth as usize;
            addr_bits(c.mx_w) + addr_bits(c.mx_h) + d + 1
        } else {
            return;
        };
        if let Some(c) = self.components.get_mut(&id) {
            let depth = if depth <= 1 { 1 } else if depth == 2 { 2 } else { 4 };
            c.cdepth = depth;
            let n = (c.mx_w as usize) * (c.mx_h as usize);
            c.cframe = vec![0; n];
            c.inputs = vec![false; c.num_inputs()];
        }
        self.wires
            .retain(|w| !(w.to.comp == id && w.to.ix >= new_len));
    }

    /// Resize a width-based part (banks, register, counter, mux/demux,
    /// adder, shift, split/merge, rgb depth, keypad grid, RAM geometry).
    /// Clears live state; persistent bit state resets since pin meaning
    /// changed.
    pub fn resize_data(&mut self, id: CompId, w: u32, h: u32) {
        let supported = matches!(
            self.components.get(&id).map(|c| c.kind),
            Some(
                Kind::SwitchBank
                    | Kind::BtnBank
                    | Kind::Register
                    | Kind::Counter
                    | Kind::Mux
                    | Kind::Demux
                    | Kind::Adder
                    | Kind::Shift
                    | Kind::Split
                    | Kind::Merge
                    | Kind::Keypad
                    | Kind::Ram
                    | Kind::Rgb
            )
        );
        if !supported {
            return;
        }
        if let Some(c) = self.components.get_mut(&id) {
            match c.kind {
                Kind::SwitchBank | Kind::BtnBank | Kind::Register | Kind::Counter
                | Kind::Mux | Kind::Demux | Kind::Adder | Kind::Shift | Kind::Split
                | Kind::Merge => {
                    let (dw, _) = clamp_dims(c.kind, w.max(1), h.max(1));
                    c.data_w = dw;
                }
                Kind::Keypad => {
                    let (dw, dh) = clamp_dims(c.kind, w.max(1), h.max(1));
                    c.data_w = dw;
                    c.data_h = dh;
                }
                Kind::Ram => {
                    let (dw, dh) = clamp_dims(c.kind, w.max(1), h.max(1));
                    c.data_w = dw;
                    c.data_h = dh;
                }
                Kind::Rgb => {
                    let (dw, _) = clamp_dims(c.kind, w.max(1), h.max(1));
                    c.rgb_depth = dw;
                }
                _ => return,
            }
            c.init_state();
        }
        // Pin counts changed: drop wires touching pins that no longer exist.
        if let Some(c) = self.components.get(&id) {
            let (ni, no) = (c.num_inputs(), c.num_outputs());
            self.wires.retain(|w| {
                !(w.to.comp == id && w.to.ix >= ni)
                    && !(w.from.comp == id && w.from.ix >= no)
            });
        }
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
                // Clamp any hand-edited dimensions, then size live state.
                // Persistent vectors (sbits/ram/cframe) survive reload;
                // only their *sizes* are validated here.
                let (dw, dh) = clamp_dims(c.kind, c.data_w, c.data_h);
                c.data_w = dw;
                c.data_h = dh;
                if matches!(c.kind, Kind::Rgb) && !(1..=4).contains(&c.rgb_depth) {
                    c.rgb_depth = 1;
                }
                if matches!(c.kind, Kind::Matrix) && c.cdepth > 4 {
                    c.cdepth = 0;
                }
                c.init_state();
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
        ClipboardPayload { components, wires, shapes: Vec::new() }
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
    for s in &c.doc.shapes {
        let (a, b, cx, d) = shape_bbox(&s.kind);
        min_x = min_x.min(a);
        min_y = min_y.min(b);
        max_x = max_x.max(cx);
        max_y = max_y.max(d);
    }
    if c.components.is_empty() && c.doc.shapes.is_empty() {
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
    // Annotation shapes under the circuit.
    for sh in c.doc.sorted() {
        if sh.behind {
            s.push_str(&shape_svg(sh));
        }
    }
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
        let hi = match w.from.side {
            PinSide::Out => fc.out_bit(w.from.ix),
            PinSide::In => false,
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
        // RGB lamp: color swatch decoded from the live inputs.
        if comp.kind == Kind::Rgb {
            let packed = rgb_live(&comp.inputs, comp.rgb_depth);
            let (r, g, b) = unpack_rgb(packed, comp.rgb_depth);
            s.push_str(&format!(
                "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"16\" fill=\"#{:02x}{:02x}{:02x}\" stroke=\"#2b3446\" stroke-width=\"1.5\"/>\n",
                comp.x + w / 2.0,
                comp.y + h / 2.0 + 8.0,
                r,
                g,
                b
            ));
        }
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
    // Annotation shapes above the circuit.
    for sh in c.doc.sorted() {
        if !sh.behind {
            s.push_str(&shape_svg(sh));
        }
    }
    s.push_str("</svg>\n");
    s
}

/// Standard base64 alphabet, used for embedded images in SVG export.
pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// SVG color attribute value for a stored `0xRRGGBB` color.
fn svg_color(c: Rgb) -> String {
    format!("#{c:06x}")
}

/// Serialize one annotation shape as an SVG fragment.
fn shape_svg(sh: &Shape) -> String {
    let st = &sh.style;
    let opacity = if (st.opacity - 1.).abs() < f32::EPSILON {
        String::new()
    } else {
        format!(" fill-opacity=\"{:.2}\"", st.opacity)
    };
    let dash = match st.dash {
        Dash::Dashed => " stroke-dasharray=\"6 4\"",
        Dash::Solid => "",
    };
    let fill_attr = match st.fill {
        Some(c) => format!(" fill=\"{}\"{}", svg_color(c), opacity),
        None => " fill=\"none\"".to_string(),
    };
    let stroke_attr = match st.stroke {
        Some(c) => format!(" stroke=\"{}\" stroke-width=\"{}\"{}", svg_color(c), st.stroke_w, dash),
        None => String::new(),
    };
    let mut s = String::new();
    match &sh.kind {
        ShapeKind::Rect { x, y, w, h } => {
            s.push_str(&format!(
                "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\"{fill_attr}{stroke_attr}/>\n"
            ));
        }
        ShapeKind::Ellipse { cx, cy, rx, ry } => {
            s.push_str(&format!(
                "<ellipse cx=\"{cx:.1}\" cy=\"{cy:.1}\" rx=\"{rx:.1}\" ry=\"{ry:.1}\"{fill_attr}{stroke_attr}/>\n"
            ));
        }
        ShapeKind::Polygon { points } => {
            let d = path_d(points) + " Z";
            s.push_str(&format!("<path d=\"{d}\"{fill_attr}{stroke_attr}/>\n"));
        }
        ShapeKind::Freehand { points } => {
            let d = path_d(points);
            let color = st.stroke.unwrap_or(0xe6edf3);
            s.push_str(&format!(
                "<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}/>\n",
                svg_color(color),
                st.stroke_w.max(1.),
                dash,
            ));
        }
        ShapeKind::Text { x, y, text, size } => {
            let color = st.fill.or(st.stroke).unwrap_or(0xe6edf3);
            s.push_str(&format!(
                "<text x=\"{x:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"{size:.1}\" fill=\"{}\">{}</text>\n",
                y + size,
                svg_color(color),
                svg_escape(text),
            ));
        }
        ShapeKind::Image { x, y, w, h, asset } => {
            let mime = match asset.fmt.as_str() {
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "gif" => "image/gif",
                "bmp" => "image/bmp",
                _ => "image/png",
            };
            s.push_str(&format!(
                "<image x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" href=\"data:{mime};base64,{}\"/>\n",
                base64_encode(&asset.data),
            ));
        }
    }
    s
}

/// Path `d` attribute body for a point list (open path).
fn path_d(points: &[(f32, f32)]) -> String {
    points
        .iter()
        .enumerate()
        .map(|(i, (x, y))| if i == 0 { format!("M {x:.1} {y:.1}") } else { format!(" L {x:.1} {y:.1}") })
        .collect::<Vec<_>>()
        .join("")
}

/// A copy/paste payload: components plus the wires internal to the selection,
/// and any selected annotation shapes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClipboardPayload {
    pub components: Vec<Component>,
    pub wires: Vec<Wire>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<Shape>,
}

// ---------------------------------------------------------------------------
// Document layer: per-document grid + annotation shapes
//
// Shapes are pure annotations. They never enter the simulation, IC
// compilation, palette filters or pin wiring — `compile_ic` strips them.
// Geometry lives in canvas coordinates (same space as components), so all
// zoom/pan/snap math is shared with the rest of the canvas.
// ---------------------------------------------------------------------------

pub type ShapeId = u64;

/// Color stored as `0xRRGGBB` (matches the theme's raw colors).
pub type Rgb = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dash {
    Solid,
    Dashed,
}

impl Default for Dash {
    fn default() -> Self {
        Dash::Solid
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeStyle {
    /// Area color; `None` = hollow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgb>,
    /// Outline color; `None` = borderless (text uses this as its color).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Rgb>,
    #[serde(default = "default_stroke_w")]
    pub stroke_w: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub dash: Dash,
}

fn default_stroke_w() -> f32 {
    2.0
}
fn default_opacity() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}

impl Default for ShapeStyle {
    fn default() -> Self {
        ShapeStyle {
            fill: None,
            stroke: Some(0xe6edf3),
            stroke_w: 2.0,
            opacity: 1.0,
            dash: Dash::Solid,
        }
    }
}

/// Embedded raster image (PNG/JPEG/WebP/GIF/BMP). Shared via `Arc` so undo
/// snapshots and copies don't duplicate megabytes of pixel data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageAsset {
    pub data: Vec<u8>,
    /// Lowercase extension without the dot, e.g. "png".
    pub fmt: String,
}

/// One annotation shape. All geometry is absolute in canvas coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShapeKind {
    /// Freehand polyline (open path, stroked only).
    Freehand { points: Vec<(f32, f32)> },
    Rect { x: f32, y: f32, w: f32, h: f32 },
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32 },
    /// Closed polygon (triangle = three points).
    Polygon { points: Vec<(f32, f32)> },
    /// `y` is the top edge; rendered as a div in the UI layer.
    Text { x: f32, y: f32, text: String, size: f32 },
    Image {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        asset: Arc<ImageAsset>,
    },
}

/// Approximate rendered size of a text shape (the UI draws proportional
/// glyphs; this only needs to be close enough for hit-testing and fits).
pub fn text_dims(text: &str, size: f32) -> (f32, f32) {
    let chars = text.chars().count().max(1);
    (chars as f32 * size * 0.62, size * 1.25)
}

/// Axis-aligned bounding box of a shape: (x0, y0, x1, y1).
pub fn shape_bbox(kind: &ShapeKind) -> (f32, f32, f32, f32) {
    const MIN: f32 = 2.;
    match kind {
        ShapeKind::Freehand { points } | ShapeKind::Polygon { points } => {
            let mut bb = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for &(x, y) in points {
                bb.0 = bb.0.min(x);
                bb.1 = bb.1.min(y);
                bb.2 = bb.2.max(x);
                bb.3 = bb.3.max(y);
            }
            bb
        }
        ShapeKind::Rect { x, y, w, h } => (*x, *y, x + w.max(MIN), y + h.max(MIN)),
        ShapeKind::Ellipse { cx, cy, rx, ry } => (
            cx - rx.max(MIN),
            cy - ry.max(MIN),
            cx + rx.max(MIN),
            cy + ry.max(MIN),
        ),
        ShapeKind::Text { x, y, text, size } => {
            let (w, h) = text_dims(text, *size);
            (*x, *y, x + w.max(MIN), y + h.max(MIN))
        }
        ShapeKind::Image { x, y, w, h, .. } => (*x, *y, x + w.max(MIN), y + h.max(MIN)),
    }
}

/// Distance from a point to a line segment.
pub fn point_seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0., 1.);
    let cx = ax + t * dx;
    let cy = ay + t * dy;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// Even-odd point-in-polygon test.
pub fn point_in_poly(x: f32, y: f32, pts: &[(f32, f32)]) -> bool {
    if pts.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        if (yi > y) != (yj > y) {
            let t = (y - yi) / (yj - yi);
            if x < xi + t * (xj - xi) {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Does a shape contain a point? `tol` is a canvas-space edge tolerance.
pub fn shape_hit(kind: &ShapeKind, x: f32, y: f32, tol: f32) -> bool {
    match kind {
        ShapeKind::Freehand { points } => {
            let mut best = f32::MAX;
            for w in points.windows(2) {
                best = best.min(point_seg_dist(x, y, w[0].0, w[0].1, w[1].0, w[1].1));
            }
            if points.len() == 1 {
                let (px, py) = points[0];
                best = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
            }
            best <= tol.max(6.)
        }
        ShapeKind::Rect { x: rx, y: ry, w, h } => {
            x >= *rx - tol && x <= rx + w + tol && y >= *ry - tol && y <= ry + h + tol
        }
        ShapeKind::Ellipse { cx, cy, rx, ry } => {
            let nx = (x - cx) / rx.max(1.);
            let ny = (y - cy) / ry.max(1.);
            nx * nx + ny * ny <= 1.
        }
        ShapeKind::Polygon { points } => {
            point_in_poly(x, y, points)
                || points.windows(2).any(|w| {
                    point_seg_dist(x, y, w[0].0, w[0].1, w[1].0, w[1].1) <= tol.max(6.)
                })
                || (points.len() > 1
                    && point_seg_dist(
                        x,
                        y,
                        points[0].0,
                        points[0].1,
                        points[points.len() - 1].0,
                        points[points.len() - 1].1,
                    ) <= tol.max(6.))
        }
        ShapeKind::Text { .. } | ShapeKind::Image { .. } => {
            let (x0, y0, x1, y1) = shape_bbox(kind);
            x >= x0 && x <= x1 && y >= y0 && y <= y1
        }
    }
}

/// Per-document grid properties (EasyEDA-style canvas properties).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridProps {
    #[serde(default = "default_true")]
    pub show: bool,
    #[serde(default)]
    pub style: GridStyle,
    /// Distance between minor lines in canvas units.
    #[serde(default = "default_grid_pitch")]
    pub pitch: f32,
    /// A major line every `subdivisions` cells.
    #[serde(default = "default_grid_subdiv")]
    pub subdivisions: u32,
    /// Draw the red origin crosshair at (0, 0).
    #[serde(default = "default_true")]
    pub axes: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridStyle {
    Lines,
    Dots,
    Mixed,
}

impl Default for GridStyle {
    fn default() -> Self {
        GridStyle::Mixed
    }
}

fn default_grid_pitch() -> f32 {
    40.
}
fn default_grid_subdiv() -> u32 {
    5
}

impl Default for GridProps {
    fn default() -> Self {
        GridProps {
            show: true,
            style: GridStyle::Mixed,
            pitch: 40.,
            subdivisions: 5,
            axes: true,
        }
    }
}

impl GridProps {
    /// Pitch of a major line.
    pub fn major_pitch(&self) -> f32 {
        self.pitch * self.subdivisions.max(1) as f32
    }
}

/// Every annotation on a document plus its grid.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocLayer {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<Shape>,
    #[serde(default, skip_serializing_if = "DocLayer::is_zero_id")]
    next_shape_id: ShapeId,
    #[serde(default)]
    pub grid: GridProps,
    /// Hide all annotations without deleting them.
    #[serde(default = "default_true")]
    pub visible: bool,
}

impl Default for DocLayer {
    fn default() -> Self {
        DocLayer {
            shapes: Vec::new(),
            next_shape_id: 0,
            grid: GridProps::default(),
            visible: true,
        }
    }
}

impl DocLayer {
    fn is_zero_id(id: &ShapeId) -> bool {
        *id == 0
    }

    pub fn alloc_shape_id(&mut self) -> ShapeId {
        self.next_shape_id += 1;
        self.next_shape_id
    }

    pub fn shape(&self, id: ShapeId) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    pub fn shape_mut(&mut self, id: ShapeId) -> Option<&mut Shape> {
        self.shapes.iter_mut().find(|s| s.id == id)
    }

    /// Add a shape at the top of the z-order. Returns its id.
    pub fn add(&mut self, kind: ShapeKind, style: ShapeStyle, behind: bool) -> ShapeId {
        let id = self.alloc_shape_id();
        let z = self.top_z() + 1;
        self.shapes.push(Shape { id, kind, style, z, behind, locked: false });
        id
    }

    pub fn remove(&mut self, id: ShapeId) -> Option<Shape> {
        let ix = self.shapes.iter().position(|s| s.id == id)?;
        Some(self.shapes.remove(ix))
    }

    pub fn top_z(&self) -> u32 {
        self.shapes.iter().map(|s| s.z).max().unwrap_or(0)
    }

    pub fn bottom_z(&self) -> u32 {
        self.shapes.iter().map(|s| s.z).min().unwrap_or(0)
    }

    /// Shapes sorted by z (paint order: lowest first).
    pub fn sorted(&self) -> Vec<&Shape> {
        let mut out: Vec<&Shape> = self.shapes.iter().collect();
        out.sort_by_key(|s| (s.z, s.id));
        out
    }

    pub fn bring_to_front(&mut self, ids: &[ShapeId]) {
        let base = self.top_z();
        for (i, id) in ids.iter().enumerate() {
            if let Some(s) = self.shape_mut(*id) {
                s.z = base + 1 + i as u32;
            }
        }
    }

    pub fn send_to_back(&mut self, ids: &[ShapeId]) {
        let base = self.bottom_z();
        for (i, id) in ids.iter().enumerate() {
            if let Some(s) = self.shape_mut(*id) {
                s.z = base - 1 - i as u32;
            }
        }
    }

    /// Topmost shape under a point (highest z wins).
    pub fn shape_at(&self, x: f32, y: f32, tol: f32) -> Option<ShapeId> {
        let mut best: Option<(u32, ShapeId)> = None;
        for s in &self.shapes {
            if s.locked || !shape_hit(&s.kind, x, y, tol) {
                continue;
            }
            let better = best.map_or(true, |(bz, _)| (s.z, s.id) >= (bz, s.id));
            if better {
                best = Some((s.z, s.id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Shapes whose bounding boxes intersect a rect.
    pub fn shapes_in_rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<ShapeId> {
        self.shapes
            .iter()
            .filter(|s| {
                let (a, b, c, d) = shape_bbox(&s.kind);
                a <= x1 && c >= x0 && b <= y1 && d >= y0
            })
            .map(|s| s.id)
            .collect()
    }

    pub fn translate(&mut self, id: ShapeId, dx: f32, dy: f32) {
        if let Some(s) = self.shape_mut(id) {
            match &mut s.kind {
                ShapeKind::Freehand { points } | ShapeKind::Polygon { points } => {
                    for p in points.iter_mut() {
                        p.0 += dx;
                        p.1 += dy;
                    }
                }
                ShapeKind::Rect { x, y, .. }
                | ShapeKind::Text { x, y, .. }
                | ShapeKind::Image { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
                ShapeKind::Ellipse { cx, cy, .. } => {
                    *cx += dx;
                    *cy += dy;
                }
            }
        }
    }

    /// Rotate a shape 90° clockwise around its bounding-box centre.
    pub fn rotate_90(&mut self, id: ShapeId) {
        let Some(s) = self.shape_mut(id) else { return };
        let (bx0, by0, bx1, by1) = shape_bbox(&s.kind);
        let cx = (bx0 + bx1) / 2.;
        let cy = (by0 + by1) / 2.;
        // (dx, dy) -> (-(dy), dx) relative to the centre.
        let rot = |x: f32, y: f32| (cx - (y - cy), cy + (x - cx));
        match &mut s.kind {
            ShapeKind::Freehand { points } | ShapeKind::Polygon { points } => {
                for p in points.iter_mut() {
                    *p = rot(p.0, p.1);
                }
            }
            ShapeKind::Rect { x, y, w, h } => {
                let (nx, ny) = rot(*x + *w, *y + *h);
                let (tx, ty) = rot(*x, *y);
                // Rotated AABB: whichever corner ends up min/max.
                *x = nx.min(tx);
                *y = ny.min(ty);
                std::mem::swap(w, h);
                if *w < 0. {
                    *w = -*w;
                }
                if *h < 0. {
                    *h = -*h;
                }
            }
            ShapeKind::Ellipse { cx: ecx, cy: ecy, rx, ry } => {
                let (nx, ny) = rot(*ecx, *ecy);
                *ecx = nx;
                *ecy = ny;
                std::mem::swap(rx, ry);
            }
            ShapeKind::Image { x, y, w, h, .. } => {
                let (nx, ny) = rot(*x + *w, *y + *h);
                let (tx, ty) = rot(*x, *y);
                *x = nx.min(tx);
                *y = ny.min(ty);
                std::mem::swap(w, h);
                if *w < 0. {
                    *w = -*w;
                }
                if *h < 0. {
                    *h = -*h;
                }
            }
            ShapeKind::Text { .. } => {}
        }
    }

    /// Mirror horizontally around the bounding-box centre.
    pub fn flip_h(&mut self, id: ShapeId) {
        let Some(s) = self.shape_mut(id) else { return };
        let (bx0, _, bx1, _) = shape_bbox(&s.kind);
        let cx = (bx0 + bx1) / 2.;
        let mir = |x: f32| 2. * cx - x;
        match &mut s.kind {
            ShapeKind::Freehand { points } | ShapeKind::Polygon { points } => {
                for p in points.iter_mut() {
                    p.0 = mir(p.0);
                }
            }
            ShapeKind::Rect { x, w, .. } | ShapeKind::Image { x, w, .. } => {
                *x = mir(*x + *w);
            }
            ShapeKind::Ellipse { cx: ecx, .. } => {
                *ecx = mir(*ecx);
            }
            ShapeKind::Text { x, .. } => {
                *x = mir(*x);
            }
        }
    }

    /// Mirror vertically around the bounding-box centre.
    pub fn flip_v(&mut self, id: ShapeId) {
        let Some(s) = self.shape_mut(id) else { return };
        let (_, by0, _, by1) = shape_bbox(&s.kind);
        let cy = (by0 + by1) / 2.;
        let mir = |y: f32| 2. * cy - y;
        match &mut s.kind {
            ShapeKind::Freehand { points } | ShapeKind::Polygon { points } => {
                for p in points.iter_mut() {
                    p.1 = mir(p.1);
                }
            }
            ShapeKind::Rect { y, h, .. } | ShapeKind::Image { y, h, .. } => {
                *y = mir(*y + *h);
            }
            ShapeKind::Ellipse { cy: ecy, .. } => {
                *ecy = mir(*ecy);
            }
            ShapeKind::Text { y, .. } => {
                *y = mir(*y);
            }
        }
    }

    /// Copy the given shapes with fresh ids (for the clipboard).
    pub fn copy_shapes(&self, ids: &std::collections::HashSet<ShapeId>) -> Vec<Shape> {
        self.shapes
            .iter()
            .filter(|s| ids.contains(&s.id))
            .cloned()
            .collect()
    }

    /// Paste shapes with fresh ids, offset by (`dx`, `dy`), placed on top.
    /// Returns the new ids.
    pub fn paste_shapes(&mut self, shapes: &[Shape], dx: f32, dy: f32) -> Vec<ShapeId> {
        let mut top = self.top_z();
        let mut new_ids = Vec::with_capacity(shapes.len());
        for s in shapes {
            let mut cloned = s.clone();
            cloned.id = self.alloc_shape_id();
            top += 1;
            cloned.z = top;
            match &mut cloned.kind {
                ShapeKind::Freehand { points } | ShapeKind::Polygon { points } => {
                    for p in points.iter_mut() {
                        p.0 += dx;
                        p.1 += dy;
                    }
                }
                ShapeKind::Rect { x, y, .. }
                | ShapeKind::Text { x, y, .. }
                | ShapeKind::Image { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
                ShapeKind::Ellipse { cx, cy, .. } => {
                    *cx += dx;
                    *cy += dy;
                }
            }
            new_ids.push(cloned.id);
            self.shapes.push(cloned);
        }
        new_ids
    }
}

/// One annotation shape.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shape {
    pub id: ShapeId,
    pub kind: ShapeKind,
    #[serde(default)]
    pub style: ShapeStyle,
    /// Paint order (higher = on top).
    #[serde(default)]
    pub z: u32,
    /// `true` renders beneath the circuit components.
    #[serde(default = "default_true")]
    pub behind: bool,
    #[serde(default)]
    pub locked: bool,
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
    fn new_kinds_simulate() {
        // CONST-HI is fixed high, CONST-LO fixed low.
        let mut c = Circuit::empty();
        let hi = c.add(Kind::ConstHi, 0., 0.);
        let lo = c.add(Kind::ConstLo, 0., 80.);
        c.settle(2);
        assert_eq!(c.pin_value(out_pin(hi)), Some(true));
        assert_eq!(c.pin_value(out_pin(lo)), Some(false));

        // STEP emits exactly one tick-wide pulse per arm.
        let mut c = Circuit::empty();
        let s = c.add(Kind::Step, 0., 0.);
        let led = c.add(Kind::Led, 200., 0.);
        c.connect(out_pin(s), in_pin(led, 0)).unwrap();
        c.settle(2);
        assert_eq!(c.pin_value(out_pin(s)), Some(false));
        c.components.get_mut(&s).unwrap().acc_ms = 1; // arm
        c.tick(80);
        assert_eq!(c.pin_value(out_pin(s)), Some(true));
        c.tick(80);
        assert_eq!(c.pin_value(out_pin(s)), Some(false));

        // SwitchBank copies latched bits to outputs.
        let mut c = Circuit::empty();
        let b = c.add(Kind::SwitchBank, 0., 0.);
        c.components.get_mut(&b).unwrap().sbits = vec![true, false, true, false, false, false, false, false];
        c.settle(2);
        assert_eq!(c.pin_value(PinRef { comp: b, side: PinSide::Out, ix: 0 }), Some(true));
        assert_eq!(c.pin_value(PinRef { comp: b, side: PinSide::Out, ix: 2 }), Some(true));
        assert_eq!(c.pin_value(PinRef { comp: b, side: PinSide::Out, ix: 1 }), Some(false));

        // Keypad encodes the pressed key + VALID.
        let mut c = Circuit::empty();
        let k = c.add(Kind::Keypad, 0., 0.);
        c.components.get_mut(&k).unwrap().pressed = 6; // key 5 (0-based)
        c.settle(2);
        assert_eq!(c.pin_value(PinRef { comp: k, side: PinSide::Out, ix: 0 }), Some(true));
        assert_eq!(c.pin_value(PinRef { comp: k, side: PinSide::Out, ix: 1 }), Some(false));
        assert_eq!(c.pin_value(PinRef { comp: k, side: PinSide::Out, ix: 2 }), Some(true));
        let valid_ix = c.components.get(&k).unwrap().num_outputs() - 1;
        assert_eq!(
            c.pin_value(PinRef { comp: k, side: PinSide::Out, ix: valid_ix }),
            Some(true)
        );

        // Register follows while WE=1, holds when WE=0.
        let mut c = Circuit::empty();
        let inp = c.add(Kind::Input, 0., 0.);
        let we = c.add(Kind::Input, 0., 80.);
        let reg = c.add(Kind::Register, 200., 0.);
        c.components.get_mut(&reg).unwrap().data_w = 1;
        c.components.get_mut(&reg).unwrap().init_state();
        c.connect(out_pin(inp), in_pin(reg, 0)).unwrap();
        c.connect(out_pin(we), in_pin(reg, 1)).unwrap();
        c.toggle_input(we); // WE=1
        c.settle(3);
        assert_eq!(c.pin_value(out_pin(reg)), Some(false));
        c.toggle_input(inp); // D=1
        c.settle(3);
        assert_eq!(c.pin_value(out_pin(reg)), Some(true));
        c.toggle_input(we); // WE=0, hold
        c.toggle_input(inp); // D=0
        c.settle(3);
        assert_eq!(c.pin_value(out_pin(reg)), Some(true));

        // Counter counts rising edges with enable + reset.
        let mut c = Circuit::empty();
        let clk = c.add(Kind::Input, 0., 0.);
        let ctr = c.add(Kind::Counter, 200., 0.);
        c.components.get_mut(&ctr).unwrap().data_w = 2;
        c.components.get_mut(&ctr).unwrap().init_state();
        assert_eq!(c.components.get(&ctr).unwrap().num_inputs(), 3);
        // Drive EN=1 directly (skip wiring by setting inputs).
        c.components.get_mut(&ctr).unwrap().inputs = vec![false, false, true];
        c.tick(80); // no edge yet
        assert_eq!(c.pin_value(out_pin(ctr)), Some(false));
        c.toggle_input(clk);
        c.connect(out_pin(clk), in_pin(ctr, 0)).unwrap();
        c.tick(80); // wire propagates; per-step still sees CLK=0
        c.tick(80); // rising edge -> count=1
        assert_eq!(c.pin_value(out_pin(ctr)), Some(true));
        c.tick(80); // still high -> no count
        assert_eq!(c.pin_value(out_pin(ctr)), Some(true));
        c.toggle_input(clk);
        c.tick(80); // propagate low
        c.tick(80); // per-step sees low, no edge
        c.toggle_input(clk);
        c.tick(80); // propagate high
        c.tick(80); // rising edge -> count=2
        assert_eq!(c.pin_value(out_pin(ctr)), Some(false));
        assert_eq!(
            c.pin_value(PinRef { comp: ctr, side: PinSide::Out, ix: 1 }),
            Some(true)
        );

        // RAM write then read.
        let mut c = Circuit::empty();
        let ram = c.add(Kind::Ram, 0., 0.);
        {
            let r = c.components.get_mut(&ram).unwrap();
            r.data_w = 4;
            r.data_h = 2;
            r.init_state();
        }
        // addr=1 (A0), din=1 (D0), WE=1
        c.components.get_mut(&ram).unwrap().inputs = vec![true, false, true, false, true];
        c.settle(2);
        assert_eq!(
            c.pin_value(PinRef { comp: ram, side: PinSide::Out, ix: 0 }),
            Some(true)
        );
        // WE=0, din=0 -> still reads 1
        c.components.get_mut(&ram).unwrap().inputs = vec![true, false, false, false, false];
        c.settle(2);
        assert_eq!(
            c.pin_value(PinRef { comp: ram, side: PinSide::Out, ix: 0 }),
            Some(true)
        );

        // MUX selects, DEMUX routes.
        let mut c = Circuit::empty();
        let m = c.add(Kind::Mux, 0., 0.);
        c.components.get_mut(&m).unwrap().data_w = 2;
        c.components.get_mut(&m).unwrap().init_state();
        c.components.get_mut(&m).unwrap().inputs = vec![false, true, true];
        c.settle(2);
        assert_eq!(c.pin_value(out_pin(m)), Some(true));
        let mut c = Circuit::empty();
        let d = c.add(Kind::Demux, 0., 0.);
        c.components.get_mut(&d).unwrap().data_w = 2;
        c.components.get_mut(&d).unwrap().init_state();
        c.components.get_mut(&d).unwrap().inputs = vec![true, true];
        c.settle(2);
        assert_eq!(
            c.pin_value(PinRef { comp: d, side: PinSide::Out, ix: 0 }),
            Some(false)
        );
        assert_eq!(
            c.pin_value(PinRef { comp: d, side: PinSide::Out, ix: 1 }),
            Some(true)
        );

        // Adder: 1 + 1 = 0 with carry, zero flag logic.
        let mut c = Circuit::empty();
        let a = c.add(Kind::Adder, 0., 0.);
        c.components.get_mut(&a).unwrap().data_w = 1;
        c.components.get_mut(&a).unwrap().init_state();
        // A=1, B=1, SUB=0, CIN=0
        c.components.get_mut(&a).unwrap().inputs = vec![true, true, false, false];
        c.settle(2);
        assert_eq!(c.pin_value(out_pin(a)), Some(false));
        assert_eq!(
            c.pin_value(PinRef { comp: a, side: PinSide::Out, ix: 1 }),
            Some(true) // COUT
        );
        // SUB: 1 - 1 = 0, no borrow (COUT=1), ZERO=1
        c.components.get_mut(&a).unwrap().inputs = vec![true, true, true, false];
        c.settle(2);
        assert_eq!(c.pin_value(out_pin(a)), Some(false));
        assert_eq!(
            c.pin_value(PinRef { comp: a, side: PinSide::Out, ix: 2 }),
            Some(true) // ZERO
        );

        // Shift register: parallel load then shift left.
        let mut c = Circuit::empty();
        let sh = c.add(Kind::Shift, 0., 0.);
        c.components.get_mut(&sh).unwrap().data_w = 2;
        c.components.get_mut(&sh).unwrap().init_state();
        // D=01, LD=1
        c.components.get_mut(&sh).unwrap().inputs = vec![true, false, true, false, false, false];
        c.settle(2);
        assert_eq!(c.pin_value(out_pin(sh)), Some(true));
        // LD=0, SH=1, DIR=0(left), SI=0 -> 10 (one tick = one shift)
        c.components.get_mut(&sh).unwrap().inputs = vec![false, false, false, true, false, false];
        c.settle(1);
        assert_eq!(c.pin_value(out_pin(sh)), Some(false));
        assert_eq!(
            c.pin_value(PinRef { comp: sh, side: PinSide::Out, ix: 1 }),
            Some(true)
        );

        // Split/Merge are identity.
        let mut c = Circuit::empty();
        let sp = c.add(Kind::Split, 0., 0.);
        c.components.get_mut(&sp).unwrap().inputs = vec![true, false, false, false, false, false, false, false];
        c.settle(2);
        assert_eq!(c.pin_value(out_pin(sp)), Some(true));

        // RGB decode: R channel bit set at depth 1.
        let mut c = Circuit::empty();
        let rgb = c.add(Kind::Rgb, 0., 0.);
        c.components.get_mut(&rgb).unwrap().inputs = vec![true, false, false];
        let packed = rgb_live(&c.components.get(&rgb).unwrap().inputs, 1);
        let (r, g, b) = unpack_rgb(packed, 1);
        assert_eq!((r, g, b), (255, 0, 0));
    }

    #[test]
    fn new_kinds_serde_defaults() {
        // New fields default on old saves; new parts roundtrip.
        let mut c = Circuit::empty();
        let b = c.add(Kind::SwitchBank, 10., 20.);
        c.components.get_mut(&b).unwrap().sbits = vec![true; 8];
        let r = c.add(Kind::Register, 100., 20.);
        c.components.get_mut(&r).unwrap().sbits = vec![true, false, true, false, false, false, false, false];
        let json = serde_json::to_string(&c).unwrap();
        let mut back: Circuit = serde_json::from_str(&json).unwrap();
        back.rebuild_sim_state();
        assert_eq!(back.components.get(&b).unwrap().sbits, vec![true; 8]);
        assert_eq!(back.components.get(&r).unwrap().sbits[2], true);
        // Legacy JSON without the new fields loads with defaults.
        let legacy = r#"{"components":{"1":{"id":1,"kind":"And","x":0.0,"y":0.0,"state":false,"period_ms":500,"period_us":500000}},"wires":[],"next_id":2,"tick":0}"#;
        let mut old: Circuit = serde_json::from_str(legacy).unwrap();
        old.rebuild_sim_state();
        assert_eq!(old.components.len(), 1);
        // RAM contents and color framebuffers persist.
        let mut c = Circuit::empty();
        let ram = c.add(Kind::Ram, 0., 0.);
        {
            let r = c.components.get_mut(&ram).unwrap();
            r.data_w = 4;
            r.data_h = 2;
            r.init_state();
            r.ram = vec![true, false, true, true, false, false, false, true];
        }
        let m = c.add(Kind::Matrix, 200., 0.);
        {
            let mm = c.components.get_mut(&m).unwrap();
            mm.cdepth = 1;
            mm.init_state();
            mm.cframe[0] = 0xFF0000;
        }
        let json = serde_json::to_string(&c).unwrap();
        let mut back: Circuit = serde_json::from_str(&json).unwrap();
        back.rebuild_sim_state();
        assert_eq!(back.components.get(&ram).unwrap().ram[2], true);
        assert_eq!(back.components.get(&m).unwrap().cframe[0], 0xFF0000);
        assert_eq!(back.components.get(&m).unwrap().num_inputs(), 3 + 3 + 3 + 1);
    }

    #[test]
    fn component_labels_roundtrip_and_fallback() {
        let mut c = Circuit::empty();
        let b = c.add(Kind::Button, 0., 0.);
        c.components.get_mut(&b).unwrap().label = "ROLL".into();
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("\"label\":\"ROLL\""));
        let back: Circuit = serde_json::from_str(&json).unwrap();
        assert_eq!(back.components[&b].label, "ROLL");
        assert_eq!(back.components[&b].label(), "ROLL");
        // An unlabeled part keeps its kind name.
        let a = c.add(Kind::Input, 100., 0.);
        assert_eq!(c.components[&a].label, "");
        assert_eq!(c.components[&a].label(), Kind::Input.name());
        // Labels are optional in saved JSON, so old files still load.
        let legacy = r#"{"components":{"1":{"id":1,"kind":"Button","x":0.0,"y":0.0,"state":false,"period_ms":500,"period_us":500000}},"wires":[],"next_id":2,"tick":0}"#;
        let old: Circuit = serde_json::from_str(legacy).unwrap();
        assert_eq!(old.components[&1].label, "");
    }

    #[test]
    fn bus_wiring_pairs_pins() {
        // Bundle wiring connects pin-for-pin in one call.
        let mut c = Circuit::empty();
        let bank = c.add(Kind::SwitchBank, 0., 0.);
        let reg = c.add(Kind::Register, 200., 0.);
        c.components.get_mut(&bank).unwrap().sbits = vec![true; 8];
        let n = c
            .connect_bus(out_pin(bank), in_pin(reg, 0))
            .expect("bundle wire works");
        assert_eq!(n, 8);
        assert_eq!(c.wires.len(), 8);
        // Raise WE directly (unwired pins keep manual values).
        c.components.get_mut(&reg).unwrap().inputs[8] = true;
        c.settle(3);
        assert_eq!(c.pin_value(out_pin(reg)), Some(true));
        // Width mismatch is rejected without touching existing wires.
        let mut c2 = Circuit::empty();
        let b4 = c2.add(Kind::SwitchBank, 0., 0.);
        c2.components.get_mut(&b4).unwrap().data_w = 4;
        c2.components.get_mut(&b4).unwrap().init_state();
        let r8 = c2.add(Kind::Register, 200., 0.);
        assert!(c2.connect_bus(out_pin(b4), in_pin(r8, 0)).is_err());
        assert!(c2.wires.is_empty());
        // Non-bus pins are not bundle-wireable.
        let mut c3 = Circuit::empty();
        let i1 = c3.add(Kind::Input, 0., 0.);
        let g = c3.add(Kind::And, 200., 0.);
        assert!(c3.connect_bus(out_pin(i1), in_pin(g, 0)).is_err());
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
    fn compile_ic_uses_custom_pin_labels() {
        let mut c = Circuit::empty();
        let a = c.add(Kind::Button, 0., 0.);
        let b = c.add(Kind::Input, 0., 100.);
        let g = c.add(Kind::And, 200., 0.);
        let led = c.add(Kind::Led, 400., 0.);
        c.components.get_mut(&a).unwrap().label = "ROLL".into();
        c.components.get_mut(&b).unwrap().label = "ENABLE".into();
        c.components.get_mut(&led).unwrap().label = "WIN".into();
        c.connect(out_pin(a), in_pin(g, 0)).unwrap();
        c.connect(out_pin(b), in_pin(g, 1)).unwrap();
        c.connect(out_pin(g), in_pin(led, 0)).unwrap();

        let def = compile_ic(c, "DICE".into(), String::new()).unwrap();
        assert_eq!(def.input_labels, vec!["ROLL", "ENABLE"]);
        assert_eq!(def.output_labels, vec!["WIN"]);
        // The labels also survive inside the compiled template.
        let inner_led = def.output_ids[0];
        assert_eq!(def.inner.components[&inner_led].label, "WIN");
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

    // ------------------------------------------------------------------
    // Document layer (shapes + grid)
    // ------------------------------------------------------------------

    fn sample_doc() -> Circuit {
        let mut c = Circuit::empty();
        c.doc.add(
            ShapeKind::Rect { x: 10., y: 20., w: 120., h: 60. },
            ShapeStyle { fill: Some(0x1e3a5f), stroke: Some(0x22d3ee), ..ShapeStyle::default() },
            true,
        );
        c.doc.add(
            ShapeKind::Text { x: 40., y: 30., text: "Title".into(), size: 20. },
            ShapeStyle::default(),
            false,
        );
        c.doc.add(
            ShapeKind::Image {
                x: 200.,
                y: 200.,
                w: 64.,
                h: 32.,
                asset: Arc::new(ImageAsset { data: vec![1, 2, 3], fmt: "png".into() }),
            },
            ShapeStyle::default(),
            true,
        );
        c.doc.grid.style = GridStyle::Dots;
        c.doc.grid.pitch = 20.;
        c
    }

    #[test]
    fn doc_roundtrip_serde() {
        let c = sample_doc();
        let json = serde_json::to_string(&c).unwrap();
        let back: Circuit = serde_json::from_str(&json).unwrap();
        assert_eq!(back.doc.shapes.len(), 3);
        assert_eq!(back.doc.grid.style, GridStyle::Dots);
        assert!((back.doc.grid.pitch - 20.).abs() < f32::EPSILON);
        // Image asset survives the round trip (Arc shared payload).
        match &back.doc.shapes[2].kind {
            ShapeKind::Image { asset, .. } => assert_eq!(asset.data, vec![1, 2, 3]),
            other => panic!("wrong kind: {other:?}"),
        }
    }

    #[test]
    fn old_file_without_doc_loads() {
        // A pre-document save: no "doc" key at all.
        let legacy = r#"{"components":{},"wires":[],"next_id":1}"#;
        let c: Circuit = serde_json::from_str(legacy).unwrap();
        assert!(c.doc.shapes.is_empty());
        assert!(c.doc.grid.show);
        assert!(c.doc.visible);
        // A pre-shapes save that does carry a clipboard payload without shapes.
        let legacy_clip = r#"{"components":[],"wires":[]}"#;
        let clip: ClipboardPayload = serde_json::from_str(legacy_clip).unwrap();
        assert!(clip.shapes.is_empty());
    }

    #[test]
    fn compile_ic_strips_doc() {
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 0., 0.);
        let led = c.add(Kind::Led, 200., 0.);
        c.connect(out_pin(a), in_pin(led, 0)).unwrap();
        c.doc.add(
            ShapeKind::Rect { x: 0., y: 0., w: 50., h: 50. },
            ShapeStyle::default(),
            true,
        );
        let def = compile_ic(c, "chip".into(), String::new()).unwrap();
        assert!(def.inner.doc.shapes.is_empty());
        assert_eq!(def.inner.components.len(), 2);
    }

    #[test]
    fn copy_paste_shapes_remaps_and_offsets() {
        let mut c = sample_doc();
        let ids: std::collections::HashSet<ShapeId> = c.doc.shapes.iter().map(|s| s.id).collect();
        let shapes = c.doc.copy_shapes(&ids);
        assert_eq!(shapes.len(), 3);
        let top = c.doc.top_z();
        let new_ids = c.doc.paste_shapes(&shapes, 100., 100.);
        assert_eq!(new_ids.len(), 3);
        // Fresh ids, all above the old top z.
        for (old, new) in c.doc.shapes.iter().take(3).zip(new_ids.iter()) {
            assert_ne!(old.id, *new);
            assert!(c.doc.shape(*new).unwrap().z > top);
            let (x0, _, x1, _) = shape_bbox(&c.doc.shape(*new).unwrap().kind);
            let (ox0, _, ox1, _) = shape_bbox(&old.kind);
            assert!(((x0 - ox0) - 100.).abs() < 0.01);
            assert!(((x1 - ox1) - 100.).abs() < 0.01);
        }
    }

    #[test]
    fn shape_hit_tests() {
        let rect = ShapeKind::Rect { x: 0., y: 0., w: 100., h: 50. };
        assert!(shape_hit(&rect, 50., 25., 4.));
        assert!(!shape_hit(&rect, 150., 25., 4.));
        let ell = ShapeKind::Ellipse { cx: 50., cy: 25., rx: 50., ry: 25. };
        assert!(shape_hit(&ell, 50., 25., 4.)); // centre
        assert!(shape_hit(&ell, 50., 47., 4.)); // inside near edge
        assert!(!shape_hit(&ell, 50., 70., 4.)); // below
        let tri = ShapeKind::Polygon {
            points: vec![(0., 0.), (100., 0.), (50., 60.)],
        };
        assert!(shape_hit(&tri, 50., 20., 4.)); // inside
        assert!(shape_hit(&tri, 0., 0., 6.)); // on an edge (tolerance)
        assert!(!shape_hit(&tri, 90., 50., 4.)); // outside
        let hand = ShapeKind::Freehand { points: vec![(0., 0.), (100., 0.)] };
        assert!(shape_hit(&hand, 50., 4., 6.)); // near the stroke
        assert!(!shape_hit(&hand, 50., 20., 6.)); // far from it
    }

    #[test]
    fn shape_at_picks_topmost() {
        let mut d = DocLayer::default();
        let a = d.add(ShapeKind::Rect { x: 0., y: 0., w: 100., h: 100. }, ShapeStyle::default(), true);
        let b = d.add(ShapeKind::Ellipse { cx: 50., cy: 50., rx: 40., ry: 40. }, ShapeStyle::default(), true);
        assert_eq!(d.shape_at(50., 50., 4.), Some(b)); // later = higher z
        d.send_to_back(&[b]);
        assert_eq!(d.shape_at(50., 50., 4.), Some(a));
        // Locked shapes are not clickable.
        d.shape_mut(b).unwrap().locked = true;
        assert_eq!(d.shape_at(50., 50., 4.), Some(a));
    }

    #[test]
    fn shape_transforms() {
        let mut d = DocLayer::default();
        let r = d.add(ShapeKind::Rect { x: 0., y: 0., w: 100., h: 50. }, ShapeStyle::default(), true);
        d.rotate_90(r);
        match &d.shape(r).unwrap().kind {
            ShapeKind::Rect { x, y, w, h } => {
                assert!((*w - 50.).abs() < 0.01, "dims swapped");
                assert!((*h - 100.).abs() < 0.01);
                assert!((*x - 25.).abs() < 0.01, "centre kept at (50, 25): {x}");
                assert!((*y + 25.).abs() < 0.01, "centre kept at (50, 25): {y}");
            }
            other => panic!("wrong kind: {other:?}"),
        }
        let p = d.add(
            ShapeKind::Polygon { points: vec![(0., 0.), (100., 0.), (50., 60.)] },
            ShapeStyle::default(),
            true,
        );
        d.flip_h(p);
        match &d.shape(p).unwrap().kind {
            ShapeKind::Polygon { points } => {
                assert!((points[0].0 - 100.).abs() < 0.01);
                assert!((points[1].0 - 0.).abs() < 0.01);
                assert!((points[2].0 - 50.).abs() < 0.01);
            }
            other => panic!("wrong kind: {other:?}"),
        }
    }

    #[test]
    fn grid_props_major_pitch() {
        let g = GridProps::default();
        assert!((g.major_pitch() - 200.).abs() < 0.01);
        let g2 = GridProps { subdivisions: 0, ..g };
        assert!((g2.major_pitch() - 40.).abs() < 0.01, "subdiv 0 clamps to 1");
    }

    #[test]
    fn base64_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn svg_export_includes_shapes() {
        let c = sample_doc();
        let svg = circuit_to_svg(&c);
        assert!(svg.contains("<rect x=\"10.0\""), "behind rect exported: {svg}");
        assert!(svg.contains(">Title</text>"), "text exported");
        assert!(svg.contains("data:image/png;base64,"), "image embedded");
        // Grid is deliberately not exported.
        assert!(!svg.contains("stroke=\"40\""));
    }

    #[test]
    fn svg_export_shapes_only_document() {
        let mut c = Circuit::empty();
        c.doc.add(
            ShapeKind::Ellipse { cx: 50., cy: 50., rx: 40., ry: 40. },
            ShapeStyle::default(),
            false,
        );
        let svg = circuit_to_svg(&c);
        assert!(svg.contains("<ellipse"), "no-components doc still exports shapes: {svg}");
        assert!(svg.contains("viewBox"));
    }
}
