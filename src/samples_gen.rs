//! Test-only generator + behavior checks for the Tier 1 sample projects.
//!
//! Run `cargo test --locked gen_sample_packs -- --ignored --nocapture` to
//! rebuild `demos/samples/*.lpr` from the builders below. The checked-in
//! packs are what the app embeds; this module exists so the samples can be
//! regenerated and verified without hand-editing JSON.

use crate::circuit::*;
use crate::project::{self, CircuitDoc, Project, ProjectMeta, PROJECT_SCHEMA_VERSION};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

struct GenSample {
    stem: &'static str,
    project_id: &'static str,
    doc_id: &'static str,
    name: &'static str,
    readme: &'static str,
}

const SAMPLES: [GenSample; 3] = [
    GenSample {
        stem: "smart-traffic-light",
        project_id: "11111111-1111-4111-8111-111111111111",
        doc_id: "11111111-1111-4111-8111-111111111112",
        name: "Smart Traffic Light",
        readme: include_str!("../demos/samples/readmes/smart-traffic-light.md"),
    },
    GenSample {
        stem: "electronic-combination-lock",
        project_id: "22222222-2222-4222-8222-222222222222",
        doc_id: "22222222-2222-4222-8222-222222222223",
        name: "Electronic Combination Lock",
        readme: include_str!("../demos/samples/readmes/electronic-combination-lock.md"),
    },
    GenSample {
        stem: "latch-dice-roller",
        project_id: "33333333-3333-4333-8333-333333333333",
        doc_id: "33333333-3333-4333-8333-333333333334",
        name: "Latch Dice Roller",
        readme: include_str!("../demos/samples/readmes/latch-dice-roller.md"),
    },
];

// ---------------------------------------------------------------------------
// Small construction helpers
// ---------------------------------------------------------------------------

fn add(c: &mut Circuit, kind: Kind, x: f32, y: f32) -> CompId {
    c.add(kind, x, y)
}

fn width(c: &mut Circuit, id: CompId, w: u32) {
    c.resize_data(id, w, 0);
}

fn wire(c: &mut Circuit, from: CompId, fi: usize, to: CompId, ti: usize) {
    c.connect(
        PinRef { comp: from, side: PinSide::Out, ix: fi },
        in_pin(to, ti),
    )
    .unwrap();
}

fn bus(c: &mut Circuit, from: CompId, fi: usize, to: CompId, ti: usize) {
    c.connect_bus(
        PinRef { comp: from, side: PinSide::Out, ix: fi },
        in_pin(to, ti),
    )
    .unwrap();
}

fn set_input(c: &mut Circuit, id: CompId, on: bool) {
    if let Some(comp) = c.components.get_mut(&id) {
        comp.state = on;
        comp.out = on;
    }
}

fn label(c: &mut Circuit, id: CompId, text: &str) {
    if let Some(comp) = c.components.get_mut(&id) {
        comp.label = text.into();
    }
}

/// Sample a wire the same way `ui::wire_points` draws it, so layout checks
/// see the curves the user sees.
fn wire_samples(a: (f32, f32), b: (f32, f32)) -> Vec<(f32, f32)> {
    let dx = ((b.0 - a.0) * 0.45).max(24.);
    let m = (a.0 + dx, (a.1 + b.1) * 0.5);
    let c1 = (a.0 + dx, a.1);
    let c2 = (b.0 - dx, b.1);
    let quad = |p0: (f32, f32), c: (f32, f32), p1: (f32, f32)| -> Vec<(f32, f32)> {
        (0..=14)
            .map(|i| {
                let t = i as f32 / 14.;
                let u = 1. - t;
                (
                    u * u * p0.0 + 2. * t * u * c.0 + t * t * p1.0,
                    u * u * p0.1 + 2. * t * u * c.1 + t * t * p1.1,
                )
            })
            .collect()
    };
    let mut pts = quad(a, c1, m);
    pts.extend(quad(m, c2, b));
    pts
}

fn abs_pin(c: &Circuit, pin: PinRef) -> (f32, f32) {
    let comp = &c.components[&pin.comp];
    let (x, y) = comp.pin_at(pin.side, pin.ix);
    (comp.x + x, comp.y + y)
}

/// Count wire samples that pass through a component other than their two
/// endpoints. This catches wires drawn straight through a part's body.
fn wire_hits(c: &Circuit) -> Vec<String> {
    let mut hits = Vec::new();
    for w in &c.wires {
        let pts = wire_samples(abs_pin(c, w.from), abs_pin(c, w.to));
        for comp in c.components.values() {
            if comp.id == w.from.comp || comp.id == w.to.comp {
                continue;
            }
            let (cw, ch) = comp.size();
            if pts.iter().any(|&(x, y)| {
                x > comp.x + 2. && x < comp.x + cw - 2. && y > comp.y + 2. && y < comp.y + ch - 2.
            }) {
                hits.push(format!(
                    "{:?} #{} -> {:?} #{} crosses {:?} #{} at ({}, {})",
                    c.components.get(&w.from.comp).map(|p| p.kind),
                    w.from.comp,
                    c.components.get(&w.to.comp).map(|p| p.kind),
                    w.to.comp,
                    comp.kind,
                    comp.id,
                    comp.x,
                    comp.y
                ));
            }
        }
    }
    hits
}

#[test]
fn sample_wires_avoid_parts() {
    for (name, c) in [
        ("traffic", build_traffic_light().0),
        ("lock", build_lock().0),
        ("dice", build_dice().0),
    ] {
        let hits = wire_hits(&c);
        assert!(
            hits.is_empty(),
            "{name} has wires drawn through parts:\n{}",
            hits.join("\n")
        );
    }
}

fn check_demo_labels(c: &Circuit, path: &Path) {
    for comp in c.components.values() {
        if matches!(comp.kind, Kind::Input | Kind::Button | Kind::Led | Kind::Rgb) {
            assert!(
                !comp.label.trim().is_empty(),
                "{}: {:?} #{} has no label",
                path.display(),
                comp.kind,
                comp.id
            );
        }
        if let Some(ic) = &comp.ic {
            check_demo_labels(&ic.inner, path);
        }
    }
}

#[test]
fn demo_inputs_are_labeled() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demos");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let circuit: Circuit = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        check_demo_labels(&circuit, &path);
        checked += 1;
    }
    assert!(checked >= 10, "expected the demo pack, found {checked} JSON files");
}

fn set_clock(c: &mut Circuit, id: CompId, ms: u64) {
    if let Some(comp) = c.components.get_mut(&id) {
        comp.period_ms = ms;
        comp.period_us = ms * 1000;
        comp.acc_ms = 0;
        comp.state = false;
    }
}

fn set_bank(c: &mut Circuit, id: CompId, value: u32) {
    if let Some(comp) = c.components.get_mut(&id) {
        for (i, bit) in comp.sbits.iter_mut().enumerate() {
            *bit = (value >> i) & 1 == 1;
        }
    }
}

fn set_counter(c: &mut Circuit, id: CompId, value: u32) {
    if let Some(comp) = c.components.get_mut(&id) {
        for (i, bit) in comp.sbits.iter_mut().enumerate() {
            *bit = (value >> i) & 1 == 1;
        }
        for (i, bit) in comp.outs.iter_mut().enumerate() {
            *bit = (value >> i) & 1 == 1;
        }
    }
}

fn out_value(c: &Circuit, id: CompId) -> u32 {
    c.components[&id]
        .outs
        .iter()
        .enumerate()
        .fold(0, |a, (i, &b)| a | ((b as u32) << i))
}

fn sbits_value(c: &Circuit, id: CompId) -> u32 {
    c.components[&id]
        .sbits
        .iter()
        .enumerate()
        .fold(0, |a, (i, &b)| a | ((b as u32) << i))
}

fn rgb_bits(c: &Circuit, id: CompId) -> (bool, bool, bool) {
    let i = &c.components[&id].inputs;
    (i[0], i[1], i[2])
}

// ---------------------------------------------------------------------------
// 1. Smart Traffic Light
// ---------------------------------------------------------------------------

struct TrafficIds {
    clock: CompId,
    counter: CompId,
    run: CompId,
    reset: CompId,
    seg: CompId,
    ns: CompId,
    ew: CompId,
}

fn build_traffic_light() -> (Circuit, TrafficIds) {
    let mut c = Circuit::empty();

    let clock = add(&mut c, Kind::Clock, 40., 80.);
    let blink = add(&mut c, Kind::Led, 150., 20.);
    let counter = add(&mut c, Kind::Counter, 240., 100.);
    let run = add(&mut c, Kind::Input, 40., 200.);
    let reset = add(&mut c, Kind::Button, 40., 300.);
    let seg = add(&mut c, Kind::Seg, 240., 260.);

    // The NOTs sit above and below the decoder so the counter's fan-out
    // wires run around them instead of through their boxes.
    let not_q0 = add(&mut c, Kind::Not, 480., 20.);
    let not_q1 = add(&mut c, Kind::Not, 480., 520.);

    let p0 = add(&mut c, Kind::And, 620., 40.);
    let p1 = add(&mut c, Kind::And, 620., 160.);
    let p2 = add(&mut c, Kind::And, 620., 280.);
    let p3 = add(&mut c, Kind::And, 620., 400.);

    // North-south lamp group (top) and east-west lamp group (bottom).
    // The OR bank leaves a clear vertical channel at x < 820, so phases can
    // drop down to the east-west logic without crossing any boxes.
    let ns_green = add(&mut c, Kind::Or, 820., 100.);
    let ns_red_pre = add(&mut c, Kind::Or, 820., 360.);
    let ns_red = add(&mut c, Kind::Or, 960., 240.);
    let ew_red = add(&mut c, Kind::Or, 820., 480.);
    let ew_red_pre = add(&mut c, Kind::Or, 820., 600.);
    let ew_green = add(&mut c, Kind::Or, 820., 700.);

    let ns_merge = add(&mut c, Kind::Merge, 1080., 120.);
    let ew_merge = add(&mut c, Kind::Merge, 1080., 440.);
    let ns_rgb = add(&mut c, Kind::Rgb, 1240., 120.);
    let ew_rgb = add(&mut c, Kind::Rgb, 1240., 440.);
    let lo = add(&mut c, Kind::ConstLo, 1080., 330.);

    width(&mut c, counter, 2);
    width(&mut c, ns_merge, 3);
    width(&mut c, ew_merge, 3);
    width(&mut c, ns_rgb, 1);
    width(&mut c, ew_rgb, 1);

    set_clock(&mut c, clock, 1000);
    set_input(&mut c, run, true);
    label(&mut c, blink, "CLK");
    label(&mut c, run, "RUN");
    label(&mut c, reset, "RESET");
    label(&mut c, ns_rgb, "NS");
    label(&mut c, ew_rgb, "EW");

    // Clock / counter control.
    wire(&mut c, clock, 0, blink, 0);
    wire(&mut c, clock, 0, counter, 0);
    wire(&mut c, reset, 0, counter, 1);
    wire(&mut c, run, 0, counter, 2);
    wire(&mut c, counter, 0, seg, 0);
    wire(&mut c, counter, 1, seg, 1);

    // 2-to-4 phase decoder.
    wire(&mut c, counter, 0, not_q0, 0);
    wire(&mut c, counter, 1, not_q1, 0);
    wire(&mut c, not_q0, 0, p0, 0);
    wire(&mut c, not_q1, 0, p0, 1);
    wire(&mut c, counter, 0, p1, 0);
    wire(&mut c, not_q1, 0, p1, 1);
    wire(&mut c, not_q0, 0, p2, 0);
    wire(&mut c, counter, 1, p2, 1);
    wire(&mut c, counter, 0, p3, 0);
    wire(&mut c, counter, 1, p3, 1);

    // Lamp channels. Amber is red + green.
    wire(&mut c, p2, 0, ns_red_pre, 0);
    wire(&mut c, p3, 0, ns_red_pre, 1);
    wire(&mut c, p1, 0, ns_red, 0);
    wire(&mut c, ns_red_pre, 0, ns_red, 1);
    wire(&mut c, p0, 0, ns_green, 0);
    wire(&mut c, p1, 0, ns_green, 1);

    wire(&mut c, p0, 0, ew_red_pre, 0);
    wire(&mut c, p1, 0, ew_red_pre, 1);
    wire(&mut c, p3, 0, ew_red, 0);
    wire(&mut c, ew_red_pre, 0, ew_red, 1);
    wire(&mut c, p2, 0, ew_green, 0);
    wire(&mut c, p3, 0, ew_green, 1);

    wire(&mut c, ns_red, 0, ns_merge, 0);
    wire(&mut c, ns_green, 0, ns_merge, 1);
    wire(&mut c, lo, 0, ns_merge, 2);
    wire(&mut c, ew_red, 0, ew_merge, 0);
    wire(&mut c, ew_green, 0, ew_merge, 1);
    wire(&mut c, lo, 0, ew_merge, 2);
    bus(&mut c, ns_merge, 0, ns_rgb, 0);
    bus(&mut c, ew_merge, 0, ew_rgb, 0);

    (
        c,
        TrafficIds { clock, counter, run, reset, seg, ns: ns_rgb, ew: ew_rgb },
    )
}

fn advance_traffic_phase(c: &mut Circuit) {
    // A full clock cycle: high, settle, low, settle. The counter advances on
    // the rising edge (seen one tick later), then the decoder settles.
    c.tick(1000);
    c.settle(8);
    c.tick(1000);
    c.settle(8);
}

#[test]
fn traffic_light_cycles_through_four_phases() {
    let (mut c, ids) = build_traffic_light();
    c.settle(10);
    assert_eq!(out_value(&c, ids.counter), 0);
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), 0);

    let expected = [
        ((false, true, false), (true, false, false)),  // NS green / EW red
        ((true, true, false), (true, false, false)),   // NS amber / EW red
        ((true, false, false), (false, true, false)),  // NS red / EW green
        ((true, false, false), (true, true, false)),   // NS red / EW amber
    ];
    for (phase, (ns, ew)) in expected.iter().enumerate() {
        assert_eq!(seg_value(&c.components[&ids.seg].inputs), phase as u8);
        assert_eq!(rgb_bits(&c, ids.ns), *ns, "NS lamp at phase {phase}");
        assert_eq!(rgb_bits(&c, ids.ew), *ew, "EW lamp at phase {phase}");
        advance_traffic_phase(&mut c);
    }
    // Wrapped back to phase 0.
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), 0);
    assert_eq!(rgb_bits(&c, ids.ns), (false, true, false));
    assert_eq!(rgb_bits(&c, ids.ew), (true, false, false));
}

#[test]
fn traffic_light_run_and_reset() {
    let (mut c, ids) = build_traffic_light();
    c.settle(10);
    advance_traffic_phase(&mut c);
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), 1);

    // RUN low: the clock keeps toggling but the counter must hold.
    set_input(&mut c, ids.run, false);
    c.settle(8);
    for _ in 0..4 {
        c.tick(1000);
        c.settle(8);
    }
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), 1);

    // Resume from a known clock phase, then advance one phase.
    set_input(&mut c, ids.run, true);
    set_clock(&mut c, ids.clock, 1000);
    c.settle(8);
    advance_traffic_phase(&mut c);
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), 2);

    // RESET returns to phase 0.
    set_input(&mut c, ids.reset, true);
    c.settle(8);
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), 0);
}

// ---------------------------------------------------------------------------
// 2. Electronic Combination Lock
// ---------------------------------------------------------------------------

struct LockIds {
    keypad: CompId,
    counter: CompId,
    regs: [CompId; 4],
    adds: [CompId; 4],
    latch: CompId,
    status: CompId,
    clear: CompId,
    submit: CompId,
}

fn build_lock() -> (Circuit, LockIds) {
    let mut c = Circuit::empty();

    // Entry bay on the left. The key bus exits to the right, leaving a clear
    // channel where the four digit registers can be fed in a vertical column.
    let keypad = add(&mut c, Kind::Keypad, 40., 80.);
    let key_latch = add(&mut c, Kind::Register, 240., 80.);
    let not_valid = add(&mut c, Kind::Not, 40., 280.);
    let demux = add(&mut c, Kind::Demux, 200., 280.);
    let counter = add(&mut c, Kind::Counter, 40., 480.);
    let hi = add(&mut c, Kind::ConstHi, 160., 600.);
    let clear = add(&mut c, Kind::Button, 40., 700.);

    let reg0 = add(&mut c, Kind::Register, 900., 40.);
    let reg1 = add(&mut c, Kind::Register, 900., 440.);
    let reg2 = add(&mut c, Kind::Register, 900., 840.);
    let reg3 = add(&mut c, Kind::Register, 900., 1240.);
    let sw0 = add(&mut c, Kind::SwitchBank, 900., 230.);
    let sw1 = add(&mut c, Kind::SwitchBank, 900., 630.);
    let sw2 = add(&mut c, Kind::SwitchBank, 900., 1030.);
    let sw3 = add(&mut c, Kind::SwitchBank, 900., 1430.);
    let add0 = add(&mut c, Kind::Adder, 1080., 40.);
    let add1 = add(&mut c, Kind::Adder, 1080., 440.);
    let add2 = add(&mut c, Kind::Adder, 1080., 840.);
    let add3 = add(&mut c, Kind::Adder, 1080., 1240.);

    // Match tree below the adders, then the latched status at bottom right.
    let and01 = add(&mut c, Kind::And, 1250., 1640.);
    let and23 = add(&mut c, Kind::And, 1600., 1640.);
    let and_all = add(&mut c, Kind::And, 1425., 1790.);
    let not_clear = add(&mut c, Kind::Not, 1425., 2080.);
    let and_clear = add(&mut c, Kind::And, 1600., 1790.);
    let or_we = add(&mut c, Kind::Or, 1600., 1940.);
    let latch = add(&mut c, Kind::Register, 1760., 1790.);
    let not_latch = add(&mut c, Kind::Not, 1890., 1700.);
    let status = add(&mut c, Kind::Rgb, 2000., 1780.);
    let submit = add(&mut c, Kind::Button, 1600., 2100.);

    if let Some(k) = c.components.get_mut(&keypad) {
        k.data_w = 3;
        k.data_h = 4;
        k.init_state();
    }
    width(&mut c, counter, 2);
    width(&mut c, demux, 4);
    width(&mut c, key_latch, 4);
    for reg in [reg0, reg1, reg2, reg3] {
        width(&mut c, reg, 4);
    }
    for sw in [sw0, sw1, sw2, sw3] {
        width(&mut c, sw, 4);
    }
    for ad in [add0, add1, add2, add3] {
        width(&mut c, ad, 4);
    }
    width(&mut c, latch, 1);
    width(&mut c, status, 1);

    // The lock's counter starts at 3; the idle NOT(VALID) clock advances it
    // to 0 before the first key, so the first key writes slot 0.
    set_counter(&mut c, counter, 3);
    // Each switch bank holds 16 minus its secret digit (7-3-9-5 -> 9-D-7-B).
    // Adding that value wraps to zero exactly when the entered digit matches.
    set_bank(&mut c, sw0, 9);
    set_bank(&mut c, sw1, 13);
    set_bank(&mut c, sw2, 7);
    set_bank(&mut c, sw3, 11);
    label(&mut c, clear, "CLEAR");
    label(&mut c, submit, "CHECK");
    label(&mut c, status, "STATUS");

    // Keypad -> counter clock and demux data. VALID is the demux data input,
    // so every write enable is low while no key is held.
    wire(&mut c, keypad, 4, not_valid, 0);
    wire(&mut c, not_valid, 0, counter, 0);
    wire(&mut c, clear, 0, counter, 1);
    wire(&mut c, hi, 0, counter, 2);
    wire(&mut c, keypad, 4, demux, 0);
    wire(&mut c, counter, 0, demux, 1);
    wire(&mut c, counter, 1, demux, 2);

    // Hold the last key code while VALID is high. Digit registers capture
    // from this latch, so the keypad clearing its code on release can never
    // race a still-open write enable and store a zero.
    bus(&mut c, keypad, 0, key_latch, 0);
    wire(&mut c, keypad, 4, key_latch, 4);

    // Four digit registers: held key bus in, one-hot WE straight from the
    // demux. Because VALID feeds the demux data input, releasing a key drops
    // every WE instead of advancing the write into the next slot.
    for (i, reg) in [reg0, reg1, reg2, reg3].iter().enumerate() {
        bus(&mut c, key_latch, 0, *reg, 0);
        wire(&mut c, demux, i, *reg, 4);
    }

    // Four adders compare each stored digit with its complement bank: the
    // zero flag is high only when the two match. SUB and CIN stay low.
    for i in 0..4 {
        let reg = [reg0, reg1, reg2, reg3][i];
        let sw = [sw0, sw1, sw2, sw3][i];
        let ad = [add0, add1, add2, add3][i];
        bus(&mut c, reg, 0, ad, 0);
        bus(&mut c, sw, 0, ad, 4);
    }

    // Match tree: adder ZERO outputs -> AND -> CHECK latch.
    wire(&mut c, add0, 5, and01, 0);
    wire(&mut c, add1, 5, and01, 1);
    wire(&mut c, add2, 5, and23, 0);
    wire(&mut c, add3, 5, and23, 1);
    wire(&mut c, and01, 0, and_all, 0);
    wire(&mut c, and23, 0, and_all, 1);
    wire(&mut c, clear, 0, not_clear, 0);
    wire(&mut c, and_all, 0, and_clear, 0);
    wire(&mut c, not_clear, 0, and_clear, 1);
    wire(&mut c, submit, 0, or_we, 0);
    wire(&mut c, clear, 0, or_we, 1);
    wire(&mut c, and_clear, 0, latch, 0);
    wire(&mut c, or_we, 0, latch, 1);
    wire(&mut c, latch, 0, not_latch, 0);
    wire(&mut c, not_latch, 0, status, 0);
    wire(&mut c, latch, 0, status, 1);

    (
        c,
        LockIds {
            keypad,
            counter,
            regs: [reg0, reg1, reg2, reg3],
            adds: [add0, add1, add2, add3],
            latch,
            status,
            clear,
            submit,
        },
    )
}

fn hold_key(c: &mut Circuit, keypad: CompId, key: usize) {
    if let Some(k) = c.components.get_mut(&keypad) {
        k.pressed = key + 1;
    }
    c.settle(10);
}

fn release_key(c: &mut Circuit, keypad: CompId) {
    if let Some(k) = c.components.get_mut(&keypad) {
        k.pressed = 0;
    }
    c.settle(10);
}

fn set_button(c: &mut Circuit, id: CompId, on: bool) {
    set_input(c, id, on);
}

#[test]
fn combination_lock_accepts_secret_code_and_latches() {
    let (mut c, ids) = build_lock();
    c.settle(12);
    assert_eq!(out_value(&c, ids.counter), 0);

    let code = [7usize, 3, 9, 5];
    for (slot, key) in code.iter().enumerate() {
        hold_key(&mut c, ids.keypad, *key);
        assert_eq!(sbits_value(&c, ids.regs[slot]), *key as u32, "slot {slot} while held");
        release_key(&mut c, ids.keypad);
        assert_eq!(sbits_value(&c, ids.regs[slot]), *key as u32, "slot {slot} after release");
        assert_eq!(out_value(&c, ids.counter), ((slot + 1) % 4) as u32);
    }

    // Every adder reports equality through ZERO (S bits + COUT + ZERO).
    for (slot, adder) in ids.adds.iter().enumerate() {
        let zero = *c.components[adder].outs.last().unwrap();
        assert!(zero, "slot {slot} compares equal");
    }

    // CHECK sets the latch; the lamp stays green after release.
    set_button(&mut c, ids.submit, true);
    c.settle(10);
    assert_eq!(sbits_value(&c, ids.latch), 1);
    assert_eq!(rgb_bits(&c, ids.status), (false, true, false));
    set_button(&mut c, ids.submit, false);
    c.settle(10);
    assert_eq!(sbits_value(&c, ids.latch), 1);

    // CLEAR resets the counter and drops the latch.
    set_button(&mut c, ids.clear, true);
    c.settle(12);
    assert_eq!(sbits_value(&c, ids.latch), 0);
    assert_eq!(out_value(&c, ids.counter), 0);
    assert_eq!(rgb_bits(&c, ids.status), (true, false, false));
    set_button(&mut c, ids.clear, false);
    c.settle(10);
    assert_eq!(out_value(&c, ids.counter), 0);
}

#[test]
fn combination_lock_rejects_wrong_code() {
    let (mut c, ids) = build_lock();
    c.settle(12);
    for key in [7usize, 3, 9, 4] {
        hold_key(&mut c, ids.keypad, key);
        release_key(&mut c, ids.keypad);
    }
    set_button(&mut c, ids.submit, true);
    c.settle(10);
    assert_eq!(sbits_value(&c, ids.latch), 0);
    assert_eq!(rgb_bits(&c, ids.status), (true, false, false));
    set_button(&mut c, ids.submit, false);
    c.settle(8);
}

// ---------------------------------------------------------------------------
// 3. Latch Dice Roller
// ---------------------------------------------------------------------------

struct DiceIds {
    counter: CompId,
    reg: CompId,
    seg: CompId,
    roll: CompId,
    reset: CompId,
}

fn build_dice() -> (Circuit, DiceIds) {
    let mut c = Circuit::empty();

    let clock = add(&mut c, Kind::Clock, 40., 80.);
    let spin_led = add(&mut c, Kind::Led, 40., 160.);
    let counter = add(&mut c, Kind::Counter, 240., 80.);
    let is6 = add(&mut c, Kind::And, 380., 220.);
    let not6 = add(&mut c, Kind::Not, 480., 360.);
    let clamp0 = add(&mut c, Kind::And, 600., 60.);
    let clamp1 = add(&mut c, Kind::And, 600., 140.);
    let clamp2 = add(&mut c, Kind::And, 600., 220.);
    let roll = add(&mut c, Kind::Button, 600., 400.);
    let reg = add(&mut c, Kind::Register, 760., 80.);
    let adder = add(&mut c, Kind::Adder, 980., 80.);
    let seg = add(&mut c, Kind::Seg, 1160., 80.);
    let hi = add(&mut c, Kind::ConstHi, 40., 300.);
    let hi_one = add(&mut c, Kind::ConstHi, 880., 300.);
    let reset_or = add(&mut c, Kind::Or, 240., 320.);
    let reset = add(&mut c, Kind::Button, 240., 420.);

    width(&mut c, counter, 3);
    width(&mut c, reg, 3);
    width(&mut c, adder, 3);
    set_clock(&mut c, clock, 120);
    label(&mut c, spin_led, "SPIN");
    label(&mut c, roll, "ROLL");
    label(&mut c, reset, "RESET");

    wire(&mut c, clock, 0, spin_led, 0);
    wire(&mut c, clock, 0, counter, 0);
    wire(&mut c, hi, 0, counter, 2);

    // Count 6 (110) resets the counter.
    wire(&mut c, counter, 2, is6, 0);
    wire(&mut c, counter, 1, is6, 1);
    wire(&mut c, is6, 0, reset_or, 0);
    wire(&mut c, is6, 0, not6, 0);
    wire(&mut c, reset, 0, reset_or, 1);
    wire(&mut c, reset_or, 0, counter, 1);

    // ROLL latches the counter; three AND gates clamp an in-flight 6 to 0
    // before it reaches the register, so the die only ever stores 0..5.
    wire(&mut c, roll, 0, reg, 3);
    for i in 0..3 {
        let clamp = [clamp0, clamp1, clamp2][i];
        wire(&mut c, counter, i, clamp, 0);
        wire(&mut c, not6, 0, clamp, 1);
        wire(&mut c, clamp, 0, reg, i);
    }

    // Register -> adder -> 7-segment. +1 turns 0..5 into 1..6. B0 is the only
    // adder input that needs a constant; the rest stay low.
    bus(&mut c, reg, 0, adder, 0);
    wire(&mut c, hi_one, 0, adder, 3);
    wire(&mut c, adder, 0, seg, 0);
    wire(&mut c, adder, 1, seg, 1);
    wire(&mut c, adder, 2, seg, 2);

    (c, DiceIds { counter, reg, seg, roll, reset })
}

#[test]
fn dice_roller_spins_freezes_and_stays_in_range() {
    let (mut c, ids) = build_dice();
    c.settle(12);
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), 1);

    set_button(&mut c, ids.roll, true);
    c.settle(10);
    let mut seen = HashSet::new();
    for _ in 0..240 {
        c.tick(120);
        c.settle(10);
        let v = seg_value(&c.components[&ids.seg].inputs);
        assert!((1..=6).contains(&v), "dice showed invalid value {v}");
        seen.insert(v);
    }
    assert!(seen.len() == 6, "dice should spin through all six values, saw {seen:?}");

    set_button(&mut c, ids.roll, false);
    c.settle(10);
    let frozen = seg_value(&c.components[&ids.seg].inputs);
    assert!((1..=6).contains(&frozen));
    assert_eq!(sbits_value(&c, ids.reg), u32::from(frozen - 1));
    for _ in 0..120 {
        c.tick(120);
        c.settle(10);
    }
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), frozen);

    // RESET clears the internal counter, but the latched display holds.
    set_button(&mut c, ids.reset, true);
    c.settle(10);
    assert_eq!(out_value(&c, ids.counter), 0);
    set_button(&mut c, ids.reset, false);
    c.settle(10);
    assert_eq!(seg_value(&c.components[&ids.seg].inputs), frozen);
}

// ---------------------------------------------------------------------------
// Pack generation
// ---------------------------------------------------------------------------

fn write_pack(root: &Path, out_dir: &Path, sample: &GenSample, circuit: Circuit) {
    let dir = root.join(sample.stem);
    std::fs::create_dir_all(dir.join("circuits")).unwrap();
    let meta = ProjectMeta {
        name: sample.name.into(),
        id: sample.project_id.into(),
        schema: PROJECT_SCHEMA_VERSION,
    };
    std::fs::write(
        dir.join(project::PROJECT_MANIFEST),
        serde_json::to_string_pretty(&meta).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("README.md"), sample.readme).unwrap();
    project::save_circuit_doc(
        &dir.join("circuits").join("main.lcr"),
        &CircuitDoc {
            id: sample.doc_id.into(),
            name: sample.name.into(),
            circuit,
        },
    )
    .unwrap();
    let proj = Project::open(dir.clone()).unwrap();
    let dest = out_dir.join(format!("{}.lpr", sample.stem));
    project::export_project(&proj, &dest).unwrap();
    eprintln!("wrote {}", dest.display());
}

#[test]
#[ignore]
fn gen_sample_packs() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out_dir = repo.join("demos").join("samples");
    std::fs::create_dir_all(&out_dir).unwrap();
    let tmp = std::env::temp_dir().join(format!("logix-sample-gen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let (traffic, _) = build_traffic_light();
    let (lock, _) = build_lock();
    let (dice, _) = build_dice();

    write_pack(&tmp, &out_dir, &SAMPLES[0], traffic);
    write_pack(&tmp, &out_dir, &SAMPLES[1], lock);
    write_pack(&tmp, &out_dir, &SAMPLES[2], dice);

    let _ = std::fs::remove_dir_all(&tmp);
}
