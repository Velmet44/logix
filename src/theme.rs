// logix — visual theme
use gpui::{Hsla, rgb};

// Base surfaces
pub const BG: u32 = 0x0d1117; // deep slate
pub const PANEL: u32 = 0x161b22;
pub const PANEL_2: u32 = 0x1c2330;
pub const BORDER: u32 = 0x2b3446;
pub const TEXT: u32 = 0xe6edf3;
pub const DIM: u32 = 0x8b949e;

// Accents
pub const ACCENT: u32 = 0x22d3ee; // cyan — pending wires, selection
pub const HIGH: u32 = 0x4ade80; // signal high
pub const HIGH_DIM: u32 = 0x166534;
pub const LOW: u32 = 0x30363d; // signal low
pub const DANGER: u32 = 0xf85149;

/// Per-kind accent color.
pub fn kind_color(kind: crate::circuit::Kind) -> Hsla {
    let raw = match kind {
        crate::circuit::Kind::Input => 0xf59e0b,
        crate::circuit::Kind::Button => 0x94a3b8,
        crate::circuit::Kind::Clock => 0xfb7185,
        crate::circuit::Kind::Led => 0x4ade80,
        crate::circuit::Kind::Seg => 0xef4444,
        crate::circuit::Kind::And => 0x60a5fa,
        crate::circuit::Kind::Or => 0xa78bfa,
        crate::circuit::Kind::Not => 0xf472b6,
        crate::circuit::Kind::Nand => 0x38bdf8,
        crate::circuit::Kind::Nor => 0xc084fc,
        crate::circuit::Kind::Xor => 0x2dd4bf,
        crate::circuit::Kind::Xnor => 0x5eead4,
        crate::circuit::Kind::Ic => 0xd29922,
        crate::circuit::Kind::Matrix => 0x34d399,
        crate::circuit::Kind::ConstHi => 0x4ade80,
        crate::circuit::Kind::ConstLo => 0x64748b,
        crate::circuit::Kind::Step => 0xfbbf24,
        crate::circuit::Kind::SwitchBank => 0xf59e0b,
        crate::circuit::Kind::BtnBank => 0x94a3b8,
        crate::circuit::Kind::Keypad => 0xfb923c,
        crate::circuit::Kind::Register => 0x38bdf8,
        crate::circuit::Kind::Counter => 0x22d3ee,
        crate::circuit::Kind::Ram => 0xa78bfa,
        crate::circuit::Kind::Mux => 0x60a5fa,
        crate::circuit::Kind::Demux => 0xc084fc,
        crate::circuit::Kind::Adder => 0x2dd4bf,
        crate::circuit::Kind::Shift => 0x5eead4,
        crate::circuit::Kind::Merge => 0x93c5fd,
        crate::circuit::Kind::Split => 0x93c5fd,
        crate::circuit::Kind::Rgb => 0xf472b6,
    };
    rgb(raw).into()
}

/// Same color with a specific alpha (0.0..=1.0).
pub fn alpha(color: impl Into<Hsla>, a: f32) -> Hsla {
    let mut c: Hsla = color.into();
    c.a = a;
    c
}

pub fn col(raw: u32) -> Hsla {
    rgb(raw).into()
}
