// logix — main UI: toolbar, palette, interactive canvas, wiring, simulation HUD
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Context, Div, FocusHandle,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PathBuilder, Pixels, Point, Render, ScrollDelta, ScrollWheelEvent, SharedString, Stateful,
    Window,
};
use std::cell::RefCell;
use std::rc::Rc;

use crate::circuit::*;
use crate::circuit::{addr_bits, bits_to_index, compile_ic, ic_size, ic_pin_pos};
use crate::theme::*;
use crate::{CancelPending, ClearCircuit, DuplicateSelection, LoadCircuit, LoadDemo, SaveCircuit, ToggleRun, DeleteSelection, CycleSpeed};

const PALETTE_W: f32 = 148.;
const TOOLBAR_H: f32 = 46.;
const STATUS_H: f32 = 26.;
const PIN_HIT: f32 = 14.;

pub struct LogixApp {
    circuit: Circuit,
    focus_handle: FocusHandle,
    /// Bounds of the canvas element in window coordinates (captured during prepaint).
    canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    selected: Option<CompId>,
    pending_from: Option<PinRef>,
    pending_end: Point<Pixels>,
    dragging: Option<DragState>,
    /// Window position where the pan gesture started.
    panning_from: Option<Point<Pixels>>,
    /// Pan offset when the pan gesture started (screen pixels).
    panning_start_pan: Point<Pixels>,
    pan: Point<Pixels>,
    running: bool,
    tick_ms: u64,
    instant: bool,
    zoom: f32,
    library: Vec<IcDef>,
    dialog: Option<IcDialog>,
    clock_menu: Option<ClockMenu>,
    matrix_menu: Option<MatrixMenu>,
    last_sim_sig: u64,
    status: SharedString,
    add_offset: usize,
    last_notify: std::time::Instant,
    autosave_json: String,
}

fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(std::path::PathBuf::from))
}

fn autosave_path() -> std::path::PathBuf {
    home_dir()
        .map(|h| h.join(".logix").join("autosave.json"))
        .unwrap_or_else(|| std::path::PathBuf::from(".logix-autosave.json"))
}

pub struct IcDialog {
    pub name: String,
    pub desc: String,
    pub field: usize,
}

pub struct ClockMenu {
    pub id: CompId,
    /// Window position of the popup.
    pub pos: Point<Pixels>,
    pub typed: String,
}

pub struct MatrixMenu {
    pub id: CompId,
    pub pos: Point<Pixels>,
    pub typed: String,
}

struct DragState {
    id: CompId,
    grab: Point<Pixels>,
    /// Pointer position at press (canvas coords) — used for click detection.
    down: Point<Pixels>,
}

#[derive(Clone, Copy)]
struct WireGeom {
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    hi: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum ButtonStyle {
    Primary,
    Default,
    Danger,
}

impl LogixApp {
    pub fn new(demo: bool, open_file: Option<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));

        // Startup circuit: an explicit file wins, then --demo, then autosave.
        let (circuit, status) = if let Some(path) = open_file {
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::from_str::<Circuit>(&s).map_err(|e| e.to_string()))
            {
                Ok(mut loaded) => {
                    loaded.rebuild_sim_state();
                    loaded.settle(1);
                    (loaded, format!("Opened {}", path.display()).into())
                }
                Err(e) => (Circuit::empty(), format!("Couldn't open file: {e}").into()),
            }
        } else if demo {
            (Circuit::demo(), "Demo circuit loaded (half adder + blinker)".into())
        } else if let Ok(json) = std::fs::read_to_string(autosave_path()) {
            match serde_json::from_str::<Circuit>(&json) {
                Ok(mut c) => {
                    c.rebuild_sim_state();
                    c.settle(1);
                    (c, "Restored your last session — DEMO loads the sample circuit".into())
                }
                Err(_) => (Circuit::empty(), "Ready — press DEMO to load a sample circuit".into()),
            }
        } else {
            (Circuit::empty(), "Ready — press DEMO to load a sample circuit".into())
        };

        let autosave_json = serde_json::to_string(&circuit).unwrap_or_default();

        window.focus(&focus_handle);

        let mut app = LogixApp {
            circuit,
            focus_handle,
            canvas_bounds,
            selected: None,
            pending_from: None,
            pending_end: point(px(0.), px(0.)),
            dragging: None,
            panning_from: None,
            panning_start_pan: point(px(0.), px(0.)),
            pan: point(px(0.), px(0.)),
            running: true,
            tick_ms: 80,
            instant: false,
            zoom: std::env::var("LOGIX_ZOOM")
                .ok()
                .and_then(|z| z.parse::<f32>().ok())
                .map(|z| z.clamp(0.1, 3.))
                .unwrap_or(1.),
            library: {
                let mut v = builtin_ics();
                v.extend(load_ic_library());
                v
            },
            dialog: None,
            clock_menu: None,
            matrix_menu: None,
            last_sim_sig: 0,
            status,
            add_offset: 0,
            last_notify: std::time::Instant::now(),
            autosave_json,
        };

        // Test/verification hooks (harmless in normal use).
        if std::env::var("LOGIX_DIALOG").is_ok() {
            app.open_compile_dialog(cx);
        }
        if std::env::var("LOGIX_CLKMENU").is_ok() {
            if let Some(id) = app
                .circuit
                .components
                .values()
                .find(|c| c.kind == Kind::Clock)
                .map(|c| c.id)
            {
                app.clock_menu = Some(ClockMenu {
                    id,
                    pos: point(px(80.), px(520.)),
                    typed: String::new(),
                });
            }
        }

        // Visual-verification hook: matrix with a pattern + a MUX instance.
        if std::env::var("LOGIX_MATRIX").is_ok() {
            let m = app.circuit.add(Kind::Matrix, 700., 420.);
            app.circuit.resize_matrix(m, 16, 16);
            if let Some(comp) = app.circuit.components.get_mut(&m) {
                let w = comp.mx_w as usize;
                for y in 0..comp.mx_h as usize {
                    for x in 0..comp.mx_w as usize {
                        let border = x == 0 || y == 0 || x == w - 1 || y == comp.mx_h as usize - 1;
                        let diag = x == y || x + y == comp.mx_w as usize - 1;
                        comp.frame[y * w + x] = border || diag;
                    }
                }
            }
            if let Some(def) = app.library.iter().find(|d| d.name == "MUX-4:1").cloned() {
                app.circuit.add_ic(def, 700., 140.);
            }
            app.status = "MATRIX/MUX preview loaded".into();
        }

        // Simulation loop: fixed-rate ticks while running + periodic autosave.
        cx.spawn(async move |this, cx| {
            let mut n: u32 = 0;
            loop {
                let (running, tick_ms, instant) = this
                    .update(cx, |a, _| (a.running, a.tick_ms, a.instant))
                    .unwrap_or((false, 100, false));
                let dt = if running { tick_ms } else { 60 };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(dt))
                    .await;
                if this
                    .update(cx, |a, cx| {
                        if a.running {
                            if instant {
                                a.circuit.tick_instant(a.tick_ms);
                            } else {
                                a.circuit.tick(a.tick_ms);
                            }
                            // Only redraw when any signal actually changed —
                            // keeps static circuits perfectly idle.
                            let sig = sim_signature(&a.circuit);
                            if sig != a.last_sim_sig {
                                a.last_sim_sig = sig;
                                cx.notify();
                            }
                        }
                        // Autosave roughly every ~2s of wall time.
                        n += 1;
                        if n % 25 == 0 {
                            a.autosave();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        app
    }

    /// Persist the circuit to disk if it changed since the last write.
    fn autosave(&mut self) {
        self.circuit.sync_frame_data();
        let json = serde_json::to_string(&self.circuit).unwrap_or_default();
        if !json.is_empty() && json != self.autosave_json {
            let path = autosave_path();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::write(&path, &json).is_ok() {
                self.autosave_json = json;
            }
        }
    }

    // ------------------------------------------------------------------
    // Coordinate helpers
    // ------------------------------------------------------------------

    fn canvas_origin(&self) -> Point<Pixels> {
        self.canvas_bounds
            .borrow()
            .map(|b| b.origin)
            .unwrap_or(point(px(0.), px(0.)))
    }

    /// Window position -> canvas coordinates (pan-relative, unscaled model space).
    fn to_canvas(&self, pos: Point<Pixels>) -> Option<Point<Pixels>> {
        let b = (*self.canvas_bounds.borrow())?;
        let c = pos - b.origin - self.pan;
        Some(point(px(f32::from(c.x) / self.zoom), px(f32::from(c.y) / self.zoom)))
    }

    /// Canvas coordinates -> window position.
    /// NOTE: absolute-positioned children of the canvas container are placed
    /// relative to the container, so for element positioning we only need the
    /// pan offset here.
    fn element_pos(&self, p: Point<Pixels>) -> Point<Pixels> {
        point(
            px(f32::from(self.pan.x) + f32::from(p.x) * self.zoom),
            px(f32::from(self.pan.y) + f32::from(p.y) * self.zoom),
        )
    }

    /// Zoom by a multiplicative factor, keeping `mouse` (or the canvas centre)
    /// stationary on screen.
    fn zoom_at(&mut self, factor: f32, mouse: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        const MIN_ZOOM: f32 = 0.1;
        const MAX_ZOOM: f32 = 3.0;
        let new_zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - self.zoom).abs() < f32::EPSILON {
            return;
        }
        if let Some(b) = *self.canvas_bounds.borrow() {
            let window_pos = mouse.unwrap_or_else(|| {
                point(
                    px(f32::from(b.origin.x) + f32::from(b.size.width) / 2.),
                    px(f32::from(b.origin.y) + f32::from(b.size.height) / 2.),
                )
            });
            if let Some(c) = self.to_canvas(window_pos) {
                // Keep the canvas point under the cursor fixed:
                // pan' + c*zoom' = pan + c*zoom  =>  pan' = pan + c*(zoom - zoom')
                self.pan.x = px(
                    (f32::from(self.pan.x) + f32::from(c.x) * (self.zoom - new_zoom)).clamp(-4000., 4000.),
                );
                self.pan.y = px(
                    (f32::from(self.pan.y) + f32::from(c.y) * (self.zoom - new_zoom)).clamp(-4000., 4000.),
                );
            }
        }
        self.zoom = new_zoom;
        self.status = format!("Zoom: {}%", (self.zoom * 100.) as i32).into();
        cx.notify();
    }

    /// Fit the whole circuit in view and centre it.
    fn fit_view(&mut self, cx: &mut Context<Self>) {
        let Some(b) = *self.canvas_bounds.borrow() else { return };
        if self.circuit.components.is_empty() {
            self.zoom = 1.;
            self.pan = point(px(0.), px(0.));
            self.status = "Canvas centred".into();
            cx.notify();
            return;
        }
        let (mut min_x, mut min_y, mut max_x, mut max_y) =
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for comp in self.circuit.components.values() {
            let (w, h) = comp.size();
            min_x = min_x.min(comp.x);
            min_y = min_y.min(comp.y);
            max_x = max_x.max(comp.x + w);
            max_y = max_y.max(comp.y + h);
        }
        let (zoom, pan) = fit_transform(
            (min_x, min_y),
            (max_x, max_y),
            (f32::from(b.size.width), f32::from(b.size.height)),
        );
        self.zoom = zoom;
        self.pan = point(px(pan.0), px(pan.1));
        self.status = "Circuit fitted & centred".into();
        cx.notify();
    }

    /// Routes keystrokes to the compile dialog / clock menu when open.
    fn root_key_down(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_none() && self.clock_menu.is_none() && self.matrix_menu.is_none() {
            return; // normal key handling
        }
        let k = &ev.keystroke;
        let modifier_combo = k.modifiers.control || k.modifiers.alt || k.modifiers.platform;
        let key = k.key.as_str().to_string();
        let mut compile_now = false;

        if self.dialog.is_some() {
            if let Some(d) = self.dialog.as_mut() {
                match key.as_str() {
                    "escape" => {
                        self.dialog = None;
                        self.status = "Compile cancelled".into();
                    }
                    "enter" => {
                        compile_now = true;
                    }
                    "tab" => {
                        d.field = (d.field + 1) % 2;
                    }
                    "backspace" => {
                        let buf = match d.field {
                            0 => &mut d.name,
                            _ => &mut d.desc,
                        };
                        buf.pop();
                    }
                    "space" if !modifier_combo => {
                        let buf = match d.field {
                            0 => &mut d.name,
                            _ => &mut d.desc,
                        };
                        buf.push(' ');
                    }
                    single if single.chars().count() == 1 && !modifier_combo => {
                        let buf = match d.field {
                            0 => &mut d.name,
                            _ => &mut d.desc,
                        };
                        buf.push_str(&key);
                    }
                    _ if !modifier_combo => {
                        cx.stop_propagation(); // swallow plain keys while typing
                        cx.notify();
                        return;
                    }
                    _ => return, // let ctrl combos work as usual
                }
            }
            cx.stop_propagation();
            if compile_now {
                self.do_compile(cx);
            } else {
                cx.notify();
            }
            return;
        }

        if let Some(menu) = self.matrix_menu.as_mut() {
            match key.as_str() {
                "escape" => {
                    self.matrix_menu = None;
                    self.status = "Size menu closed".into();
                }
                "enter" => {
                    cx.stop_propagation();
                    self.apply_matrix_menu(cx);
                    return;
                }
                "backspace" => {
                    menu.typed.pop();
                }
                single if single.chars().count() == 1 && !modifier_combo => {
                    menu.typed.push_str(&key);
                }
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if let Some(menu) = self.clock_menu.as_mut() {
            match key.as_str() {
                "escape" => {
                    self.clock_menu = None;
                    self.status = "Clock menu closed".into();
                }
                "enter" => {
                    cx.stop_propagation();
                    self.apply_clock_menu(cx);
                    return;
                }
                "backspace" => {
                    menu.typed.pop();
                }
                single if single.chars().count() == 1 && !modifier_combo => {
                    menu.typed.push_str(&key);
                }
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Open the compile-IC dialog with a default name.
    fn open_compile_dialog(&mut self, cx: &mut Context<Self>) {
        let n = self.library.len() + self.circuit.components.len() + 1;
        self.dialog = Some(IcDialog {
            name: format!("IC-{}", n),
            desc: String::new(),
            field: 0,
        });
        self.status = "Type a name for the chip…".into();
        cx.notify();
    }

    /// Compile the current canvas into an IC: save it to the ics folder,
    /// register it in the palette and place an instance on the canvas.
    fn do_compile(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.dialog.take() else { return };
        let name = d.name.trim().to_string();
        if name.is_empty() {
            self.dialog = Some(d);
            self.status = "Give the IC a name first".into();
            cx.notify();
            return;
        }
        let desc = d.desc.trim().to_string();
        match compile_ic(self.circuit.clone(), name.clone(), desc.clone()) {
            Err(e) => {
                self.dialog = Some(d);
                self.status = e.into();
            }
            Ok(mut def) => {
                // Fill the working copy's state fields on the template.
                def.inner.rebuild_sim_state();
                for &cid in &def.input_ids {
                    if let Some(bc) = def.inner.components.get_mut(&cid) {
                        bc.state = false;
                    }
                }
                let save_result = save_ic_def(&def);
                self.library.push(def.clone());

                // Place an instance at the centre of the view.
                let (w, h) = ic_size(&def);
                let spot = self.center_spot(w, h);
                let id = self.circuit.add_ic(def, spot.0, spot.1);
                self.selected = Some(id);
                self.status = match save_result {
                    Ok(path) => format!("IC '{}' compiled → {} (placed on canvas)", name, path.display()).into(),
                    Err(e) => format!("IC '{}' compiled & placed — save failed: {e}", name).into(),
                };
            }
        }
        cx.notify();
    }

    /// In NO LAG mode, settle the circuit immediately after an edit.
    fn settle_now(&mut self, cx: &mut Context<Self>) {
        if self.instant {
            self.circuit.tick_instant(0);
            self.last_sim_sig = sim_signature(&self.circuit);
            cx.notify();
        }
    }

    /// A snap-aligned free spot near the centre of the visible canvas.
    fn center_spot(&self, w: f32, h: f32) -> (f32, f32) {
        let b = self
            .canvas_bounds
            .borrow()
            .map(|b| b.size)
            .unwrap_or(size(px(800.), px(600.)));
        let center_x = (f32::from(b.width) / 2. - f32::from(self.pan.x)) / self.zoom;
        let center_y = (f32::from(b.height) / 2. - f32::from(self.pan.y)) / self.zoom;
        (
            Self::snap((center_x - w / 2.).clamp(24., 4000.)),
            Self::snap((center_y - h / 2.).clamp(24., 4000.)),
        )
    }

    /// Apply the typed size from the matrix menu.
    fn apply_matrix_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.matrix_menu.take() {
            match parse_wxh(&menu.typed) {
                Some((w, h)) => {
                    self.circuit.resize_matrix(menu.id, w, h);
                    self.status = format!("Matrix resized to {}x{}", w, h).into();
                }
                None => {
                    self.status = format!(
                        "Couldn't parse \"{}\" — try e.g. 32x32 or 8x8",
                        menu.typed
                    )
                    .into();
                }
            }
        }
        cx.notify();
    }

    /// Apply the typed period from the clock menu.
    fn apply_clock_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.clock_menu.take() {
            match parse_period_us(&menu.typed) {
                Some(us) => {
                    self.set_clock_period_us(menu.id, us);
                    self.status = format!(
                        "Clock set to {} ({})",
                        fmt_period_us(us),
                        hz_string(us)
                    )
                    .into();
                }
                None => {
                    self.status = format!(
                        "Couldn't parse \"{}\" — try e.g. 0.1ms, 250us, 10hz, 2khz",
                        menu.typed
                    )
                    .into();
                }
            }
        }
        cx.notify();
    }

    fn set_clock_period_us(&mut self, id: CompId, us: u64) {
        if let Some(c) = self.circuit.components.get_mut(&id) {
            if c.kind == Kind::Clock {
                c.period_us = us;
                c.period_ms = (us / 1000).max(1);
                c.acc_ms = 0;
            }
        }
    }

    fn canvas_scroll(&mut self, ev: &ScrollWheelEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let dy = match ev.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y),
            ScrollDelta::Lines(l) => l.y,
        };
        if dy == 0. {
            return;
        }
        let factor = if dy > 0. { 1.15 } else { 1. / 1.15 };
        self.zoom_at(factor, Some(ev.position), cx);
    }

    fn snap(v: f32) -> f32 {
        (v / GRID).round() * GRID
    }

    // ------------------------------------------------------------------
    // Canvas interactions
    // ------------------------------------------------------------------

    fn canvas_mouse_down(&mut self, ev: &MouseDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.to_canvas(ev.position) else {
            return;
        };
        match ev.button {
            MouseButton::Right => {
                // Cut a wire when right-clicking near it; otherwise cancel pending wire.
                if let Some(ix) = self.find_wire_at(c) {
                    self.circuit.wires.remove(ix);
                    self.status = "Wire removed".into();
                    cx.notify();
                } else if self.pending_from.is_some() {
                    self.pending_from = None;
                    self.status = "Wire cancelled".into();
                    cx.notify();
                }
            }
            MouseButton::Left => {
                if self.pending_from.is_some() {
                    self.pending_from = None;
                    self.status = "Wire cancelled".into();
                } else {
                    self.selected = None;
                    self.panning_from = Some(ev.position);
                    self.panning_start_pan = self.pan;
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn canvas_mouse_move(&mut self, ev: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        // Nothing to track while idling — avoid triggering redraws on hover.
        if self.dragging.is_none() && self.panning_from.is_none() && self.pending_from.is_none() {
            return;
        }
        let Some(c) = self.to_canvas(ev.position) else {
            return;
        };

        let interactive = self.dragging.is_some() || self.panning_from.is_some();
        if interactive {
            // Throttle redraws during drags to ~60fps even under high event rates.
            let now = std::time::Instant::now();
            if now.duration_since(self.last_notify).as_millis() < 12 {
                return;
            }
            self.last_notify = now;
        }

        if let Some(d) = self.dragging.as_mut() {
            let nx = Self::snap(f32::from((c - d.grab).x));
            let ny = Self::snap(f32::from((c - d.grab).y));
            if let Some(comp) = self.circuit.components.get_mut(&d.id) {
                comp.x = nx.clamp(-8000., 8000.);
                comp.y = ny.clamp(-8000., 8000.);
            }
        } else if let Some(start_pos) = self.panning_from {
            // Pan 1:1 in screen pixels — completely independent of zoom.
            let dx = f32::from(ev.position.x - start_pos.x);
            let dy = f32::from(ev.position.y - start_pos.y);
            self.pan.x = px((f32::from(self.panning_start_pan.x) + dx).clamp(-8000., 8000.));
            self.pan.y = px((f32::from(self.panning_start_pan.y) + dy).clamp(-8000., 8000.));
        } else if self.pending_from.is_some() {
            self.pending_end = c;
        }
        cx.notify();
    }

    fn canvas_mouse_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.dragging.take() {
            if let Some(c) = self.to_canvas(ev.position) {
                // A click = press and release within a few screen pixels.
                let moved = (f32::from(c.x - d.down.x).powi(2) + f32::from(c.y - d.down.y).powi(2)).sqrt();
                if moved < 5. / self.zoom.max(0.1) {
                    let kind = self
                        .circuit
                        .components
                        .get(&d.id)
                        .map(|c| c.kind)
                        .unwrap_or(Kind::Led);
                    match kind {
                        Kind::Input => {
                            self.circuit.toggle_input(d.id);
                            self.status = "Input toggled".into();
                            self.settle_now(cx);
                        }
                        Kind::Clock => {
                            self.circuit.cycle_clock_period(d.id);
                            let us = self
                                .circuit
                                .components
                                .get(&d.id)
                                .map(|c| {
                                    if c.period_us > 0 {
                                        c.period_us
                                    } else {
                                        c.period_ms.max(1) * 1000
                                    }
                                })
                                .unwrap_or(500_000);
                            self.status = format!("Clock period: {}", fmt_period_us(us)).into();
                        }
                        _ => {}
                    }
                }

                // Momentary button: released -> output low again.
                if self.circuit.components.get(&d.id).map(|c| c.kind) == Some(Kind::Button) {
                    if let Some(comp) = self.circuit.components.get_mut(&d.id) {
                        comp.state = false;
                        comp.out = false;
                    }
                }
            }
        }
        self.panning_from = None;

        // Drag-to-connect: if a wire is pending and the pointer was released
        // over a compatible pin, finish the wire here.
        if let Some(p) = self.pending_from {
            if let Some(c) = self.to_canvas(ev.position) {
                if let Some(target) = self.find_pin_at(c) {
                    if target != p {
                        let (from, to) = match (p.side, target.side) {
                            (PinSide::Out, PinSide::In) => (p, target),
                            (PinSide::In, PinSide::Out) => (target, p),
                            _ => (p, target),
                        };
                        if from.side == PinSide::Out && to.side == PinSide::In {
                            match self.circuit.connect(from, to) {
                                Ok(()) => {
                                    self.pending_from = None;
                                    self.status = "Wire connected".into();
                                }
                                Err(e) => {
                                    self.status = e.into();
                                }
                            }
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    fn component_mouse_down(&mut self, id: CompId, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(c) = self.to_canvas(pos) else {
            return;
        };
        self.selected = Some(id);
        if let Some(comp) = self.circuit.components.get(&id) {
            if let Some(def) = &comp.ic {
                self.status = if def.description.is_empty() {
                    format!("IC {} — no description", def.name).into()
                } else {
                    format!("IC {} — {}", def.name, def.description).into()
                };
            }
        }
        if let Some(comp) = self.circuit.components.get_mut(&id) {
            // Momentary button: pressing drives its output high until release.
            if comp.kind == Kind::Button {
                comp.state = true;
                comp.out = true;
            }
            let comp_pos = point(px(comp.x), px(comp.y));
            self.dragging = Some(DragState {
                id,
                grab: c - comp_pos,
                down: c,
            });
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pin_clicked(&mut self, pref: PinRef, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(c) = self.to_canvas(pos) else {
            return;
        };
        self.pending_end = c;
        let Some(p) = self.pending_from else {
            self.pending_from = Some(pref);
            self.status = "Wiring: click the other end…".into();
            cx.notify();
            return;
        };
        if p == pref {
            self.pending_from = None;
            self.status = "Wire cancelled".into();
            cx.notify();
            return;
        }
        let (from, to) = match (p.side, pref.side) {
            (PinSide::Out, PinSide::In) => (p, pref),
            (PinSide::In, PinSide::Out) => (pref, p),
            _ => {
                self.pending_from = Some(pref);
                self.status = "Wire must connect an output to an input".into();
                cx.notify();
                return;
            }
        };
        match self.circuit.connect(from, to) {
            Ok(()) => {
                self.pending_from = None;
                self.status = "Wire connected".into();
                self.settle_now(cx);
            }
            Err(e) => {
                self.pending_from = Some(pref);
                self.status = e.into();
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    fn remove_component(&mut self, id: CompId, cx: &mut Context<Self>) {
        self.circuit.remove_comp(id);
        if self.selected == Some(id) {
            self.selected = None;
        }
        if self.pending_from.map(|p| p.comp) == Some(id) {
            self.pending_from = None;
        }
        self.status = "Component deleted".into();
        cx.notify();
    }

    fn delete_selected(&mut self, _: &DeleteSelection, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected.take() {
            self.remove_component(id, cx);
        }
    }

    fn cancel_pending(&mut self, _: &CancelPending, _w: &mut Window, cx: &mut Context<Self>) {
        self.pending_from = None;
        self.selected = None;
        cx.notify();
    }

    fn duplicate_selected(
        &mut self,
        _: &DuplicateSelection,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.selected {
            if let Some(comp) = self.circuit.components.get(&id).cloned() {
                let kind = comp.kind;
                let new_id = self.circuit.next_id;
                self.circuit.next_id = self.circuit.next_id.wrapping_add(1);
                let mut cloned = comp.clone();
                cloned.id = new_id;
                cloned.x = (comp.x + 32.).clamp(-8000., 8000.);
                cloned.y = (comp.y + 32.).clamp(-8000., 8000.);
                cloned.acc_ms = 0;
                // Fresh simulation state, preserving configuration.
                cloned.inputs = vec![false; cloned.num_inputs()];
                if cloned.ic.is_some() {
                    cloned.outs = vec![false; cloned.num_outputs()];
                    cloned.out = false;
                    if let Some(def) = cloned.ic.as_ref() {
                        cloned.inner = def.inner.as_ref().clone();
                        cloned.inner.rebuild_sim_state();
                    }
                } else {
                    cloned.outs.clear();
                    cloned.out = if kind.is_stateful() { cloned.state } else { false };
                    // Matrix keeps its size; frame is cloned as-is.
                    if kind == Kind::Matrix
                        && cloned.frame.len()
                            != (cloned.mx_w as usize) * (cloned.mx_h as usize)
                    {
                        cloned.frame =
                            vec![false; (cloned.mx_w as usize) * (cloned.mx_h as usize)];
                    }
                }
                self.circuit.components.insert(new_id, cloned);
                self.selected = Some(new_id);
                self.status = format!("Duplicated {}", kind.name()).into();
                self.settle_now(cx);
            }
        }
    }

    fn toggle_run(&mut self, _: &ToggleRun, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_toggle_run(cx);
    }

    fn do_toggle_run(&mut self, cx: &mut Context<Self>) {
        self.running = !self.running;
        self.status = if self.running {
            "Simulation running".into()
        } else {
            "Simulation paused".into()
        };
        cx.notify();
    }

    fn cycle_speed(&mut self, _: &CycleSpeed, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_cycle_speed(cx);
    }

    fn do_cycle_speed(&mut self, cx: &mut Context<Self>) {
        // Ascending so `first ms >= current` + 1 cycles FAST -> NORM -> SLOW.
        const SPEEDS: [(&str, u64); 3] = [("FAST", 30), ("NORM", 80), ("SLOW", 200)];
        let ix = SPEEDS
            .iter()
            .position(|(_, ms)| *ms >= self.tick_ms)
            .map(|p| (p + 1) % SPEEDS.len())
            .unwrap_or(0);
        self.tick_ms = SPEEDS[ix].1;
        self.status = format!("Tick speed: {}", SPEEDS[ix].0).into();
        cx.notify();
    }

    fn clear_circuit(&mut self, _: &ClearCircuit, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_clear(cx);
    }

    fn do_clear(&mut self, cx: &mut Context<Self>) {
        self.circuit = Circuit::empty();
        self.selected = None;
        self.pending_from = None;
        self.status = "Canvas cleared".into();
        cx.notify();
    }

    fn load_demo(&mut self, _: &LoadDemo, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_load_demo(cx);
    }

    fn do_load_demo(&mut self, cx: &mut Context<Self>) {
        self.circuit = Circuit::demo();
        self.selected = None;
        self.pending_from = None;
        self.status = "Demo circuit loaded (half adder + blinker)".into();
        cx.notify();
    }

    fn add_component(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let (w, h) = kind_size(kind);
        let b = self
            .canvas_bounds
            .borrow()
            .map(|b| b.size)
            .unwrap_or(size(px(800.), px(600.)));
        let center_x = (f32::from(b.width) / 2. - f32::from(self.pan.x)) / self.zoom;
        let center_y = (f32::from(b.height) / 2. - f32::from(self.pan.y)) / self.zoom;
        let jitter = (self.add_offset % 5) as f32 * 24.;
        self.add_offset += 1;
        let x = Self::snap((center_x - w / 2.).clamp(24., 4000.) + jitter - 48.);
        let y = Self::snap((center_y - h / 2.).clamp(24., 4000.) + jitter - 48.);
        let id = self.circuit.add(kind, x, y);
        self.selected = Some(id);
        self.status = format!("Added {}", kind.name()).into();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Save / load
    // ------------------------------------------------------------------

    fn save_circuit(&mut self, _: &SaveCircuit, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_save(cx);
    }

    fn do_save(&mut self, cx: &mut Context<Self>) {
        self.status = "Saving…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            use std::path::Path;
            let default_path = default_circuit_path();
            let rx = cx.update(|cx| {
                cx.prompt_for_new_path(Path::new(&default_path), Some("logix-circuit.json"))
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    Ok(Ok(None)) => None, // user cancelled
                    Ok(Err(_)) => None,   // portal unavailable -> fall back to default
                    Err(_) => None,
                },
                Err(_) => None,
            };
            let path = picked.unwrap_or_else(|| {
                let mut p = default_circuit_path();
                p.set_extension("json");
                p
            });
            let json = match this.update(cx, |a, _| {
                a.circuit.sync_frame_data();
                serde_json::to_string_pretty(&a.circuit).unwrap_or_else(|_| "{}".into())
            }) {
                Ok(j) => j,
                Err(_) => return,
            };
            let res = std::fs::write(&path, json);
            let _ = this.update(cx, |a, cx| {
                a.status = match res {
                    Ok(()) => format!("Saved to {}", path.display()).into(),
                    Err(e) => format!("Save failed: {e}").into(),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn load_circuit(&mut self, _: &LoadCircuit, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_load(cx);
    }

    fn do_load(&mut self, cx: &mut Context<Self>) {
        self.status = "Loading…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Load circuit".into()),
                })
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                },
                Err(_) => None,
            };
            let path = picked.unwrap_or_else(default_circuit_path);
            let contents = std::fs::read_to_string(&path);
            let _ = this.update(cx, |a, cx| {
                match contents
                    .as_deref()
                    .map_err(|e| e.to_string())
                    .and_then(|s| serde_json::from_str::<Circuit>(s).map_err(|e| e.to_string()))
                {
                    Ok(mut loaded) => {
                        loaded.rebuild_sim_state();
                        loaded.settle(1);
                        a.circuit = loaded;
                        a.selected = None;
                        a.pending_from = None;
                        a.status = format!("Loaded {}", path.display()).into();
                    }
                    Err(e) => {
                        a.status = format!("Load failed: {e}").into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------------
    // Geometry for rendering
    // ------------------------------------------------------------------

    fn wire_geoms(&self) -> Vec<WireGeom> {
        self.circuit
            .wires
            .iter()
            .filter_map(|w| {
                let fc = self.circuit.components.get(&w.from.comp)?;
                let tc = self.circuit.components.get(&w.to.comp)?;
                let (fx, fy) = fc.pin_at(PinSide::Out, w.from.ix);
                let (tx, ty) = tc.pin_at(PinSide::In, w.to.ix);
                let hi = match (&fc.ic, w.from.side) {
                    (Some(_), PinSide::Out) => fc.outs.get(w.from.ix).copied().unwrap_or(false),
                    _ => fc.out,
                };
                Some(WireGeom {
                    p0: point(px(fc.x + fx), px(fc.y + fy)),
                    p1: point(px(tc.x + tx), px(tc.y + ty)),
                    hi,
                })
            })
            .collect()
    }

    /// Pin centre in canvas coordinates (component pos + pin offset).
    fn pin_canvas_pos(&self, r: PinRef) -> Option<Point<Pixels>> {
        let c = self.circuit.components.get(&r.comp)?;
        let (ox, oy) = c.pin_at(r.side, r.ix);
        Some(point(px(c.x + ox), px(c.y + oy)))
    }

    /// Wire index whose curve passes within ~7 screen px of the canvas position.
    fn find_wire_at(&self, pos: Point<Pixels>) -> Option<usize> {
        // Keep the hit radius constant on screen across zoom levels.
        let tol = 7. / self.zoom.max(0.1);
        for (ix, w) in self.circuit.wires.iter().enumerate() {
            let Some(fc) = self.circuit.components.get(&w.from.comp) else { continue };
            let Some(tc) = self.circuit.components.get(&w.to.comp) else { continue };
            let (fx, fy) = fc.pin_at(PinSide::Out, w.from.ix);
            let (tx, ty) = tc.pin_at(PinSide::In, w.to.ix);
            for pt in wire_points(
                point(px(fc.x + fx), px(fc.y + fy)),
                point(px(tc.x + tx), px(tc.y + ty)),
            ) {
                let dx = f32::from(pt.x - pos.x);
                let dy = f32::from(pt.y - pos.y);
                if (dx * dx + dy * dy).sqrt() <= tol {
                    return Some(ix);
                }
            }
        }
        None
    }

    /// Nearest pin to a canvas position within a small radius.
    fn find_pin_at(&self, pos: Point<Pixels>) -> Option<PinRef> {
        let tol = 8. / self.zoom.max(0.1);
        for c in self.circuit.components.values() {
            for side in [PinSide::In, PinSide::Out] {
                let n = match side {
                    PinSide::In => c.num_inputs(),
                    PinSide::Out => c.num_outputs(),
                };
                for ix in 0..n {
                    let (ox, oy) = c.pin_at(side, ix);
                    let center = point(px(c.x + ox), px(c.y + oy));
                    let dx = f32::from(center.x - pos.x);
                    let dy = f32::from(center.y - pos.y);
                    if (dx * dx + dy * dy).sqrt() <= tol {
                        return Some(PinRef {
                            comp: c.id,
                            side,
                            ix,
                        });
                    }
                }
            }
        }
        None
    }

    // ------------------------------------------------------------------
    // Element builders
    // ------------------------------------------------------------------

    fn tool_button(
        &self,
        id: &'static str,
        label: &'static str,
        style: ButtonStyle,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut LogixApp, &mut Context<LogixApp>) + 'static,
    ) -> Stateful<Div> {
        let mut b = div()
            .id(id)
            .px_2()
            .py(px(3.))
            .rounded_sm()
            .text_size(px(12.))
            .cursor_pointer()
            .active(|s| s.opacity(0.75))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)));
        match style {
            ButtonStyle::Primary => {
                b = b
                    .font_weight(FontWeight::BOLD)
                    .text_color(col(BG))
                    .bg(col(HIGH))
                    .hover(|s| s.bg(alpha(col(HIGH), 0.85)));
            }
            ButtonStyle::Default => {
                b = b
                    .text_color(col(TEXT))
                    .bg(alpha(col(0xffffff), 0.07))
                    .hover(|s| s.bg(alpha(col(0xffffff), 0.14)));
            }
            ButtonStyle::Danger => {
                b = b
                    .text_color(col(TEXT))
                    .bg(alpha(col(DANGER), 0.18))
                    .hover(|s| s.bg(alpha(col(DANGER), 0.3)));
            }
        }
        b
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> Div {
        let running = self.running;
        let speed_label: &'static str = match self.tick_ms {
            0..=49 => "SPD FAST",
            50..=149 => "SPD NORM",
            _ => "SPD SLOW",
        };

        div()
            .h(px(TOOLBAR_H))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(col(PANEL))
            .border_b_1()
            .border_color(col(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .child("LOGIX")
                            .text_size(px(16.))
                            .font_weight(FontWeight::BLACK)
                            .text_color(col(ACCENT)),
                    )
                    .child(
                        div()
                            .child("LOGIC GATE PLAYGROUND")
                            .text_size(px(9.))
                            .text_color(alpha(col(DIM), 0.8)),
                    ),
            )
            .child(div().flex_1())
            .child(self.tool_button(
                "btn-run",
                if running { "PAUSE" } else { "RUN" },
                if running {
                    ButtonStyle::Default
                } else {
                    ButtonStyle::Primary
                },
                cx,
                |this, cx| this.do_toggle_run(cx),
            ))
            .child(self.tool_button("btn-speed", speed_label, ButtonStyle::Default, cx, |this, cx| {
                this.do_cycle_speed(cx);
            }))
            .child(self.tool_button(
                "btn-nolag",
                if self.instant { "NO LAG" } else { "DELAY" },
                if self.instant {
                    ButtonStyle::Primary
                } else {
                    ButtonStyle::Default
                },
                cx,
                |this, cx| {
                    this.instant = !this.instant;
                    this.status = if this.instant {
                        "NO LAG: gates settle instantly (feedback loops freeze)"
                            .into()
                    } else {
                        "DELAYED: one gate delay per tick".into()
                    };
                    this.settle_now(cx);
                },
            ))
            .child(div().w_2())
            .child(self.tool_button("btn-zin", "+", ButtonStyle::Default, cx, |this, cx| {
                this.zoom_at(1.25, None, cx);
            }))
            .child(self.tool_button("btn-zout", "-", ButtonStyle::Default, cx, |this, cx| {
                this.zoom_at(1. / 1.25, None, cx);
            }))
            .child(self.tool_button("btn-z1", "1:1", ButtonStyle::Default, cx, |this, cx| {
                this.zoom = 1.;
                this.pan = point(px(0.), px(0.));
                this.status = "Zoom reset".into();
                cx.notify();
            }))
            .child(self.tool_button("btn-fit", "FIT", ButtonStyle::Default, cx, |this, cx| {
                this.fit_view(cx);
            }))
            .child(div().w_2())
            .child(self.tool_button("btn-demo", "DEMO", ButtonStyle::Default, cx, |this, cx| {
                this.do_load_demo(cx);
            }))
            .child(self.tool_button("btn-clear", "CLEAR", ButtonStyle::Danger, cx, |this, cx| {
                this.do_clear(cx);
            }))
            .child(div().w_2())
            .child(self.tool_button("btn-make-ic", "MAKE IC", ButtonStyle::Primary, cx, |this, cx| {
                this.open_compile_dialog(cx);
            }))
            .child(div().w_2())
            .child(self.tool_button("btn-save", "SAVE", ButtonStyle::Default, cx, |this, cx| {
                this.do_save(cx);
            }))
            .child(self.tool_button("btn-load", "LOAD", ButtonStyle::Default, cx, |this, cx| {
                this.do_load(cx);
            }))
    }

    fn render_palette(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("palette")
            .w(px(PALETTE_W))
            .h_full()
            .flex_shrink()
            .bg(col(PANEL))
            .border_r_1()
            .border_color(col(BORDER))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .child(
                div()
                    .child("COMPONENTS")
                    .text_size(px(10.))
                    .text_color(alpha(col(DIM), 0.9))
                    .px_1()
                    .pb_1(),
            )
            .children(ALL_KINDS.iter().enumerate().map(|(i, &k)| {
                let color = kind_color(k);
                div()
                    .id(("pal", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(col(0xffffff), 0.07)))
                    .active(|s| s.opacity(0.7))
                    .when(k.is_gate(), |row| {
                        row.child(
                            div()
                                .relative()
                                .size(px(22.))
                                .child(
                                    canvas(
                                        move |_, _, _| {},
                                        move |bounds, _, window, _| {
                                            let (w, h) = kind_size(k);
                                            let sc = (22. / w).min(22. / h);
                                            let mut b2 = bounds;
                                            b2.origin = b2.origin
                                                + point(px((22. - w * sc) / 2.), px((22. - h * sc) / 2.));
                                            paint_gate_symbol(window, b2, k, color, sc);
                                        },
                                    )
                                    .absolute()
                                    .inset_0(),
                                ),
                        )
                    })
                    .when(!k.is_gate(), |row| {
                        row.child(div().size(px(9.)).rounded_full().bg(color))
                    })
                    .child(
                        div()
                            .child(k.name())
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(col(TEXT)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.add_component(k, cx)))
            }))
            .when(!self.library.is_empty(), |pal| {
                pal.child(
                        div()
                            .child("IC LIBRARY")
                            .text_size(px(10.))
                            .text_color(alpha(col(0xd29922), 1.0))
                            .px_1()
                            .pt_1(),
                    )
                    .children(self.library.iter().enumerate().map(|(i, def)| {
                        div()
                            .id(("iclib", i))
                            .flex()
                            .flex_col()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|st| st.bg(alpha(col(0xffffff), 0.07)))
                            .active(|st| st.opacity(0.7))
                            .child(
                                div()
                                    .child(def.name.clone())
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(col(0xd29922)),
                            )
                            .child(
                                div()
                                    .child(format!(
                                        "{} in → {} out",
                                        def.num_inputs(),
                                        def.num_outputs()
                                    ))
                                    .text_size(px(9.))
                                    .text_color(alpha(col(DIM), 0.8)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let def = this.library[i].clone();
                                let (w, h) = ic_size(&def);
                                let spot = this.center_spot(w, h);
                                let id = this.circuit.add_ic(def, spot.0, spot.1);
                                this.selected = Some(id);
                                this.status = "IC placed — wire its pins like any gate".into();
                                cx.notify();
                            }))
                    }))
            })
            .child(div().flex_1())
            .child(
                div()
                    .child("Click to place at the canvas centre")
                    .text_size(px(9.))
                    .text_color(alpha(col(DIM), 0.55))
                    .px_1(),
            )
    }

    fn render_components(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let comps: Vec<Component> = self.circuit.components.values().cloned().collect();
        let mut out = Vec::with_capacity(comps.len());
        for c in comps {
            let id = c.id;
            let kind = c.kind;
            let zoom = self.zoom;
            let (w, h) = c.size();
            let pin_hit = (14. * zoom).clamp(8., 18.);
            let is_sel = self.selected == Some(id);
            let color = kind_color(kind);
            let is_dragging = self.dragging.as_ref().map(|d| d.id == id).unwrap_or(false);
            let element_pos = self.element_pos(point(px(c.x), px(c.y)));

            // Body content per kind
            let body = match kind {
                Kind::Input => {
                    let on = c.state;
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .gap(px(1.))
                        .child(
                            div()
                                .child(if on { "1" } else { "0" })
                                .text_size(px((17. * zoom).max(7.)))
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(if on { HIGH } else { LOW })),
                        )
                        .child(
                            div()
                                .child("IN")
                                .text_size(px((8. * zoom).max(6.)))
                                .text_color(alpha(col(DIM), 0.7)),
                        )
                }
                Kind::Led => {
                    let on = c.inputs.first().copied().unwrap_or(false);
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .gap(px(2.))
                        .child(
                            div()
                                .size(px(22. * zoom))
                                .rounded_full()
                                .bg(col(if on { HIGH } else { LOW }))
                                .border_2()
                                .border_color(col(if on { 0x86efac } else { BORDER })),
                        )
                        .child(
                            div()
                                .child("LED")
                                .text_size(px((8. * zoom).max(6.)))
                                .text_color(alpha(col(DIM), 0.7)),
                        )
                }
                Kind::Clock => {
                    let on = c.state;
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .gap(px(1.))
                        .child(
                            div()
                                .child("~")
                                .text_size(px((17. * zoom).max(7.)))
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(if on { HIGH } else { LOW })),
                        )
                        .child(
                            div()
                                .child({
                                    let us = if c.period_us > 0 {
                                        c.period_us
                                    } else {
                                        c.period_ms.max(1) * 1000
                                    };
                                    fmt_period_us(us)
                                })
                                .text_size(px((8. * zoom).max(6.)))
                                .text_color(alpha(col(DIM), 0.7)),
                        )
                }
                Kind::Button => {
                    let on = c.state;
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .gap(px(1.))
                        .child(
                            div()
                                .size(px(20. * zoom))
                                .rounded_full()
                                .bg(col(if on { HIGH } else { LOW }))
                                .border_2()
                                .border_color(col(if on { 0x86efac } else { BORDER })),
                        )
                        .child(
                            div()
                                .child("BTN")
                                .text_size(px((8. * zoom).max(6.)))
                                .text_color(alpha(col(DIM), 0.7)),
                        )
                }
                Kind::Seg => {
                    let bits = [
                        c.inputs.first().copied().unwrap_or(false),
                        c.inputs.get(1).copied().unwrap_or(false),
                        c.inputs.get(2).copied().unwrap_or(false),
                        c.inputs.get(3).copied().unwrap_or(false),
                    ];
                    div().size_full().child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| paint_seg_display(window, bounds, bits, zoom),
                        )
                        .absolute()
                        .inset_0(),
                    )
                }
                Kind::Ic => {
                    // Compiled chip: dark DIP-style body with notch + labels
                    let (def_name, def_desc, n_in, n_out) = match &c.ic {
                        Some(def) => (
                            def.name.clone(),
                            def.description.clone(),
                            def.num_inputs(),
                            def.num_outputs(),
                        ),
                        None => ("IC".into(), String::new(), 0, 0),
                    };
                    let _ = (n_in, n_out);
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .child(
                            div()
                                .child(def_name)
                                .text_size(px((12. * zoom).max(7.)))
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(TEXT)),
                        )
                }
                Kind::Matrix => {
                    // Framebuffer display: pixels painted on a canvas
                    let frame = c.frame.clone();
                    let (mw, mh) = (c.mx_w, c.mx_h);
                    div().size_full().child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| {
                                paint_matrix(window, bounds, mw, mh, &frame, zoom)
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                }
                k => {
                    // Gates: distinctive-shape symbol painted on a canvas
                    div().size_full().child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| paint_gate_symbol(window, bounds, k, color, zoom),
                        )
                        .absolute()
                        .inset_0(),
                    )
                }
            };

            let mut root = div()
                .id(("comp", id as usize))
                .absolute()
                .left(element_pos.x)
                .top(element_pos.y)
                .w(px(w * zoom))
                .h(px(h * zoom))
                .cursor(if kind == Kind::Input || kind == Kind::Clock {
                    gpui::CursorStyle::PointingHand
                } else {
                    gpui::CursorStyle::OpenHand
                })
                .child(
                    div()
                        .size_full()
                        .rounded_md()
                        .bg(col(PANEL_2))
                        .border_2()
                        .border_color(if is_sel {
                            col(ACCENT)
                        } else {
                            alpha(color, 0.45)
                        })
                        .when(is_sel, |d| d.shadow_lg())
                        .when(is_dragging, |d| d.opacity(0.75))
                        .child(body),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.component_mouse_down(id, ev.position, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        let kind = this
                            .circuit
                            .components
                            .get(&id)
                            .map(|c| c.kind)
                            .unwrap_or(Kind::Led);
                        if kind == Kind::Matrix {
                            let vp = window.viewport_size();
                            let x = f32::from(ev.position.x).min(f32::from(vp.width) - 210.);
                            let y = f32::from(ev.position.y).min(f32::from(vp.height) - 230.);
                            this.matrix_menu = Some(MatrixMenu {
                                id,
                                pos: point(px(x.max(0.)), px(y.max(0.))),
                                typed: String::new(),
                            });
                            this.status = "Set the matrix size — Enter applies".into();
                        } else if kind == Kind::Clock {
                            let vp = window.viewport_size();
                            let x = f32::from(ev.position.x).min(f32::from(vp.width) - 220.);
                            let y = f32::from(ev.position.y).min(f32::from(vp.height) - 250.);
                            this.clock_menu = Some(ClockMenu {
                                id,
                                pos: point(px(x.max(0.)), px(y.max(0.))),
                                typed: String::new(),
                            });
                            this.status = "Set the clock speed — Enter applies".into();
                        } else {
                            this.remove_component(id, cx);
                        }
                        cx.stop_propagation();
                    }),
                );

            // Input pins (left side)
            for ix in 0..c.num_inputs() {
                let (ox, oy) = c.pin_at(PinSide::In, ix);
                let v = c.inputs.get(ix).copied().unwrap_or(false);
                let pref = PinRef {
                    comp: id,
                    side: PinSide::In,
                    ix,
                };
                root = root.child(render_pin(ox * zoom, oy * zoom, v, pref, pin_hit, cx));
            }
            // Output pins (right side)
            for ix in 0..c.num_outputs() {
                let (ox, oy) = c.pin_at(PinSide::Out, ix);
                let v = if c.ic.is_some() {
                    c.outs.get(ix).copied().unwrap_or(false)
                } else {
                    c.out
                };
                let pref = PinRef {
                    comp: id,
                    side: PinSide::Out,
                    ix,
                };
                root = root.child(render_pin(ox * zoom, oy * zoom, v, pref, pin_hit, cx));
            }

            // Matrix: pin labels X0.. / Y0.. / D / W
            if kind == Kind::Matrix {
                for ix in 0..c.num_inputs() {
                    let (_, y) = c.pin_at(PinSide::In, ix);
                    let label = c.matrix_pin_label(ix);
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(6. * zoom))
                            .top(px((y * zoom) - 5. * zoom))
                            .child(
                                div()
                                    .child(label)
                                    .text_size(px((9. * zoom).max(6.)))
                                    .text_color(alpha(col(DIM), 0.95)),
                            ),
                    );
                }
            }

            // IC chips: DIP notch on top + pin labels
            if kind == Kind::Ic {
                if let Some(def) = c.ic.as_ref() {
                    root = root.child(
                        div()
                            .absolute()
                            .left(px((w / 2. - 4.5) * zoom))
                            .top(px(-4.5 * zoom))
                            .size(px(9. * zoom))
                            .rounded_full()
                            .bg(col(BG))
                            .border_1()
                            .border_color(col(BORDER)),
                    );
                    for ix in 0..def.num_inputs() {
                        let (_, y) = ic_pin_pos(def, PinSide::In, ix);
                        let label = def.input_labels.get(ix).cloned().unwrap_or_default();
                        root = root.child(
                            div()
                                .absolute()
                                .left(px(6. * zoom))
                                .top(px((y * zoom) - 5. * zoom))
                                .child(
                                    div()
                                        .child(label)
                                        .text_size(px((9. * zoom).max(6.)))
                                        .text_color(alpha(col(DIM), 0.95)),
                                ),
                        );
                    }
                    for ix in 0..def.num_outputs() {
                        let (_, y) = ic_pin_pos(def, PinSide::Out, ix);
                        let label = def.output_labels.get(ix).cloned().unwrap_or_default();
                        root = root.child(
                            div()
                                .absolute()
                                .right(px(6. * zoom))
                                .top(px((y * zoom) - 5. * zoom))
                                .child(
                                    div()
                                        .child(label)
                                        .text_size(px((9. * zoom).max(6.)))
                                        .text_color(alpha(col(DIM), 0.95)),
                                ),
                        );
                    }
                }
            }

            out.push(root.into_any_element());
        }
        out
    }

    fn render_status_bar(&mut self, _cx: &mut Context<Self>) -> Div {
        div()
            .h(px(STATUS_H))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .bg(col(PANEL))
            .border_t_1()
            .border_color(col(BORDER))
            .child(
                div()
                    .child(self.status.clone())
                    .text_size(px(11.))
                    .text_color(col(DIM)),
            )
            .child(div().flex_1())
            .child(
                div()
                    .child(format!(
                        "{}  ·  {} components  ·  {} wires  ·  zoom {}%",
                        if self.running { "RUNNING" } else { "PAUSED" },
                        self.circuit.components.len(),
                        self.circuit.wires.len(),
                        (self.zoom * 100.) as i32
                    ))
                    .text_size(px(11.))
                    .text_color(alpha(col(DIM), 0.7)),
            )
            .child(
                div()
                    .child("click INPUT to toggle · click CLOCK to change speed · drag pin → pin to wire · drag gates to move · drag empty space to pan · right-click deletes · space = run/pause · del = remove")
                    .text_size(px(10.))
                    .text_color(alpha(col(DIM), 0.45)),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_pin(
    ox: f32,
    oy: f32,
    v: bool,
    pref: PinRef,
    hit: f32,
    cx: &mut Context<LogixApp>,
) -> Div {
    div()
        .absolute()
        .left(px(ox - hit / 2.))
        .top(px(oy - hit / 2.))
        .size(px(hit))
        .rounded_full()
        .bg(col(if v { HIGH } else { LOW }))
        .border_1()
        .border_color(col(if v { 0x86efac } else { 0x4b5668 }))
        .cursor_pointer()
        .hover(|s| s.border_color(col(ACCENT)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.pin_clicked(pref, ev.position, cx);
                cx.stop_propagation();
            }),
        )
}

fn paint_scene(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    pan: Point<Pixels>,
    zoom: f32,
    wires: Vec<WireGeom>,
    pending: Option<(Point<Pixels>, Point<Pixels>)>,
) {
    // Grid lines (window coordinates). Step adapts so lines stay >=40px
    // apart on screen — keeps quad counts low at extreme zoom-out.
    let step_screen = (40. * zoom).max(40.);
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let px_x0 = f32::from(pan.x);
    let px_y0 = f32::from(pan.y);
    let m0x = ((0. - px_x0) / step_screen).floor() as i32;
    let m1x = ((f32::from(bounds.size.width) - px_x0) / step_screen).ceil() as i32;
    let m0y = ((0. - px_y0) / step_screen).floor() as i32;
    let m1y = ((f32::from(bounds.size.height) - px_y0) / step_screen).ceil() as i32;
    for m in m0x..=m1x {
        let x = px(x0 + m as f32 * step_screen);
        window.paint_quad(fill(
            Bounds {
                origin: point(x, bounds.origin.y),
                size: size(px(1.), bounds.size.height),
            },
            alpha(col(0xffffff), 0.035),
        ));
    }
    for m in m0y..=m1y {
        let y = px(y0 + m as f32 * step_screen);
        window.paint_quad(fill(
            Bounds {
                origin: point(bounds.origin.x, y),
                size: size(bounds.size.width, px(1.)),
            },
            alpha(col(0xffffff), 0.035),
        ));
    }

    // canvas coords (model space) -> window coords
    let win = |p: Point<Pixels>| {
        point(
            px(f32::from(p.x) * zoom + f32::from(pan.x) + x0),
            px(f32::from(p.y) * zoom + f32::from(pan.y) + y0),
        )
    };

    // Wires as S-curves (culled when fully offscreen)
    let cull_m = 80.;
    let lo_x = x0 - cull_m;
    let hi_x = x0 + f32::from(bounds.size.width) + cull_m;
    let lo_y = y0 - cull_m;
    let hi_y = y0 + f32::from(bounds.size.height) + cull_m;
    for w in wires {
        let raw_a = win(w.p0);
        let raw_b = win(w.p1);
        let off_x = (f32::from(raw_a.x) < lo_x && f32::from(raw_b.x) < lo_x)
            || (f32::from(raw_a.x) > hi_x && f32::from(raw_b.x) > hi_x);
        let off_y = (f32::from(raw_a.y) < lo_y && f32::from(raw_b.y) < lo_y)
            || (f32::from(raw_a.y) > hi_y && f32::from(raw_b.y) > hi_y);
        if off_x || off_y {
            continue;
        }
        let a = clamp_pt(raw_a, bounds);
        let b = clamp_pt(raw_b, bounds);
        let dx = (f32::from(b.x - a.x) * 0.45).max(24. * zoom);
        let m = point(px(f32::from(a.x) + dx.max(0.)), px((f32::from(a.y) + f32::from(b.y)) * 0.5));
        let color = col(if w.hi { HIGH } else { 0x526180 });
        let mut pb = PathBuilder::stroke(px((2. * zoom).max(1.2)));
        pb.move_to(a);
        pb.curve_to(m, point(px(f32::from(a.x) + dx), px(f32::from(a.y))));
        pb.curve_to(b, point(px(f32::from(b.x) - dx), px(f32::from(b.y))));
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }

    // Pending wire preview
    if let Some((start, end)) = pending {
        let a = clamp_pt(win(start), bounds);
        let b = clamp_pt(win(end), bounds);
        let pb = PathBuilder::stroke(px(2.));
        let mut pb = pb.dash_array(&[px(6.), px(4.)]);
        pb.move_to(a);
        let dx = (f32::from(b.x - a.x) * 0.45).max(24.);
        let m = point(px((f32::from(a.x) + f32::from(b.x)) * 0.5), px((f32::from(a.y) + f32::from(b.y)) * 0.5));
        pb.curve_to(m, point(px(f32::from(a.x) + dx), px(f32::from(a.y))));
        pb.curve_to(b, point(px(f32::from(b.x) - dx), px(f32::from(b.y))));
        if let Ok(path) = pb.build() {
            window.paint_path(path, col(ACCENT));
        }
        // endpoint marker
        let msize = 6. * zoom;
        window.paint_quad(fill(
            Bounds {
                origin: b - point(px(msize / 2.), px(msize / 2.)),
                size: size(px(msize), px(msize)),
            },
            col(ACCENT),
        ));
    }
}

/// Draws a classic distinctive-shape logic gate symbol (ANSI/IEEE style)
/// inside the given body bounds. Coordinates are relative to the body's
/// top-left corner; `kind_size(kind)` gives its dimensions.
fn paint_gate_symbol(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    kind: Kind,
    color: gpui::Hsla,
    scale: f32,
) {
    let (w, h) = kind_size(kind);
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let p = |x: f32, y: f32| point(px(ox + x * scale), px(oy + y * scale));

    let two_in = kind.inputs() == 2;
    let y0 = h * 0.33;
    let y1 = h * 0.67;
    let yo = h * 0.5;

    // Connection stubs
    let mut stubs = PathBuilder::stroke(px(2.));
    if two_in {
        stubs.move_to(p(0., y0));
        stubs.line_to(p(24., y0));
        stubs.move_to(p(0., y1));
        stubs.line_to(p(24., y1));
    } else {
        stubs.move_to(p(0., yo));
        stubs.line_to(p(24., yo));
    }
    let out_x: f32 = match kind {
        Kind::Nand | Kind::Nor | Kind::Xnor => 74.,
        Kind::Not => 66.,
        _ => 66.,
    };
    stubs.move_to(p(out_x, yo));
    stubs.line_to(p(w, yo));
    if let Ok(path) = stubs.build() {
        window.paint_path(path, alpha(color, 0.75));
    }

    // Inversion bubble (NAND/NOR/XNOR/NOT)
    if matches!(kind, Kind::Nand | Kind::Nor | Kind::Xnor | Kind::Not) {
        let (bx, by, r) = match kind {
            Kind::Not => (62., yo, 4.),
            _ => (70., yo, 4.),
        };
        let mut b = PathBuilder::fill();
        b.move_to(p(bx + r, by));
        b.arc_to(point(px(r), px(r)), px(0.), false, false, p(bx - r, by));
        b.arc_to(point(px(r), px(r)), px(0.), false, false, p(bx + r, by));
        if let Ok(path) = b.build() {
            window.paint_path(path, col(PANEL_2));
        }
        let mut ring = PathBuilder::stroke(px(1.5));
        ring.move_to(p(bx + r, by));
        ring.arc_to(point(px(r), px(r)), px(0.), false, false, p(bx - r, by));
        ring.arc_to(point(px(r), px(r)), px(0.), false, false, p(bx + r, by));
        if let Ok(path) = ring.build() {
            window.paint_path(path, color);
        }
    }

    // Distinctive shape outline (fill + stroke)
    let shape = |fill_style: bool| -> Option<gpui::Path<Pixels>> {
        let mut b = if fill_style {
            PathBuilder::fill()
        } else {
            PathBuilder::stroke(px(2.))
        };
        match kind {
            Kind::And | Kind::Nand => {
                b.move_to(p(24., 16.));
                b.line_to(p(46., 16.));
                b.curve_to(p(66., yo), p(66., 16.));
                b.curve_to(p(46., 52.), p(66., 52.));
                b.line_to(p(24., 52.));
                b.close();
            }
            Kind::Or | Kind::Nor | Kind::Xor | Kind::Xnor => {
                b.move_to(p(24., 16.));
                b.curve_to(p(66., yo), p(48., 20.));
                b.curve_to(p(24., 52.), p(48., 48.));
                b.curve_to(p(24., 16.), p(11., yo));
                b.close();
            }
            Kind::Not => {
                b.move_to(p(24., 12.));
                b.line_to(p(24., 40.));
                b.line_to(p(58., yo));
                b.close();
            }
            _ => return None,
        }
        b.build().ok()
    };

    if let Some(path) = shape(true) {
        window.paint_path(path, alpha(color, 0.16));
    }
    if let Some(path) = shape(false) {
        window.paint_path(path, color);
    }

    // XOR / XNOR extra input arc
    if matches!(kind, Kind::Xor | Kind::Xnor) {
        let mut arc = PathBuilder::stroke(px(2.));
        arc.move_to(p(16., 16.));
        arc.curve_to(p(16., 52.), p(4., yo));
        if let Ok(path) = arc.build() {
            window.paint_path(path, color);
        }
    }
}

/// Pure math for "fit bounding box into viewport": returns (zoom, pan).
fn fit_transform(min: (f32, f32), max: (f32, f32), viewport: (f32, f32)) -> (f32, (f32, f32)) {
    let margin = 64.;
    let bw = (max.0 - min.0).max(1.);
    let bh = (max.1 - min.1).max(1.);
    let zoom = ((viewport.0 - 2. * margin) / bw)
        .min((viewport.1 - 2. * margin) / bh)
        .clamp(0.1, 2.5);
    let pan = (
        viewport.0 / 2. - (min.0 + max.0) / 2. * zoom,
        viewport.1 / 2. - (min.1 + max.1) / 2. * zoom,
    );
    (zoom, pan)
}

#[cfg(test)]
mod ui_tests {
    use super::{fit_transform, parse_period_us};

    #[test]
    fn parse_periods() {
        assert_eq!(parse_period_us("0.1ms"), Some(100));
        assert_eq!(parse_period_us("1ms"), Some(1000));
        assert_eq!(parse_period_us("250"), Some(250_000));
        assert_eq!(parse_period_us("500us"), Some(500));
        assert_eq!(parse_period_us("2s"), Some(2_000_000));
        assert_eq!(parse_period_us("10hz"), Some(100_000));
        assert_eq!(parse_period_us("2khz"), Some(500));
        assert_eq!(parse_period_us("1mhz"), None); // below the 0.1ms floor
        assert_eq!(parse_period_us("abc"), None);
        assert_eq!(parse_period_us(""), None);
        assert_eq!(parse_period_us("0.05ms"), None); // below the 0.1ms floor
        assert_eq!(parse_period_us("-5"), None);
    }

    #[test]
    fn fit_centers_and_scales() {
        // 100x100 circuit in a 600x400 viewport
        let (zoom, pan) = fit_transform((0., 0.), (100., 100.), (600., 400.));
        assert!((zoom - 2.5).abs() < 1e-3, "clamped to max zoom, got {zoom}");
        assert!((pan.0 - 175.).abs() < 1e-3, "centred horizontally");
        assert!((pan.1 - 75.).abs() < 1e-3, "centred vertically");
        // top-left of the bbox lands at viewport centre minus half its size
        let left = pan.0; // bbox min is (0,0) so screen x of bbox left == pan.0
        let right = pan.0 + 100. * zoom;
        assert!((right - (600. + left)) / 2. - left < 1e-3);
    }

    #[test]
    fn fit_large_circuit_zooms_out() {
        // 10000x1000 circuit in a 1000x600 viewport -> zoom hits the 0.1 floor
        let (zoom, _) = fit_transform((0., 0.), (10000., 1000.), (1000., 600.));
        assert!((zoom - 0.1).abs() < 1e-3, "clamped to min zoom, got {zoom}");
    }
}

/// Draws a 7-segment hex display fed by 4 input bits.
fn paint_seg_display(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    bits: [bool; 4],
    scale: f32,
) {
    use crate::circuit::{seg_value, SEG_PATTERNS};
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let v = seg_value(&bits) as usize;
    let mask = SEG_PATTERNS[v];

    // Bezel
    window.paint_quad(gpui::quad(
        Bounds {
            origin: point(px(ox + 16. * scale), px(oy + 8. * scale)),
            size: size(px(48. * scale), px(96. * scale)),
        },
        px(6. * scale),
        col(0x0b0e14),
        px(0.),
        gpui::transparent_black(),
        Default::default(),
    ));

    // Segment bars: (bit, x, y, w, h) — a,b,c,d,e,f,g
    let segs: [(u8, f32, f32, f32, f32); 7] = [
        (0, 22., 14., 36., 6.), // a  top
        (1, 56., 18., 6., 32.), // b  top right
        (2, 56., 62., 6., 32.), // c  bottom right
        (3, 22., 92., 36., 6.), // d  bottom
        (4, 18., 62., 6., 32.), // e  bottom left
        (5, 18., 18., 6., 32.), // f  top left
        (6, 22., 53., 36., 6.), // g  middle
    ];
    for (bit, x, y, w, h) in segs {
        let lit = mask & (1 << bit) != 0;
        window.paint_quad(gpui::quad(
            Bounds {
                origin: point(px(ox + x * scale), px(oy + y * scale)),
                size: size(px(w * scale), px(h * scale)),
            },
            px(2. * scale),
            col(if lit { 0xff5555 } else { 0x3a1518 }),
            px(0.),
            gpui::transparent_black(),
            Default::default(),
        ));
    }
}

/// Sample points along a wire's S-curve (canvas coords) for hit testing.
fn wire_points(p0: Point<Pixels>, p1: Point<Pixels>) -> Vec<Point<Pixels>> {
    let dx = (f32::from(p1.x - p0.x) * 0.45).max(24.);
    let m = point(
        px(f32::from(p0.x) + dx),
        px((f32::from(p0.y) + f32::from(p1.y)) * 0.5),
    );
    let c1 = point(px(f32::from(p0.x) + dx), px(f32::from(p0.y)));
    let c2 = point(px(f32::from(p1.x) - dx), px(f32::from(p1.y)));
    let quad = |a: Point<Pixels>, c: Point<Pixels>, b: Point<Pixels>, n: usize| -> Vec<Point<Pixels>> {
        (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32;
                let u = 1. - t;
                point(
                    px(u * u * f32::from(a.x) + 2. * t * u * f32::from(c.x) + t * t * f32::from(b.x)),
                    px(u * u * f32::from(a.y) + 2. * t * u * f32::from(c.y) + t * t * f32::from(b.y)),
                )
            })
            .collect()
    };
    let mut pts = quad(p0, c1, m, 14);
    pts.extend(quad(m, c2, p1, 14));
    pts
}

fn dialog_field(
    label: &'static str,
    value: String,
    active: bool,
    ix: usize,
    cx: &mut Context<LogixApp>,
) -> Div {
    let shown = if active {
        format!("{}▏", value.clone())
    } else {
        value.clone()
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .child(label)
                .text_size(px(9.))
                .text_color(alpha(col(DIM), 0.9)),
        )
        .child(
            div()
                .id(("dlg-field", ix))
                .px_2()
                .py(px(4.))
                .rounded_sm()
                .bg(col(0x0d1117))
                .border_1()
                .border_color(if active { col(ACCENT) } else { col(BORDER) })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(d) = this.dialog.as_mut() {
                        d.field = ix;
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .child(shown)
                        .text_size(px(12.5))
                        .text_color(col(if value.is_empty() && !active { DIM } else { TEXT })),
                ),
        )
}

fn render_compile_dialog(
    name: String,
    desc: String,
    field: usize,
    cx: &mut Context<LogixApp>,
) -> Div {
    // Test mode (LOGIX_DIALOG) shifts the dialog left so screenshots are not
    // occluded by system popups that also centre on screen.
    let test_mode = std::env::var("LOGIX_DIALOG").is_ok();
    div()
        .absolute()
        .inset_0()
        .bg(alpha(col(0x000000), 0.6))
        .flex()
        .items_center()
        .when(test_mode, |d| d.justify_start().pl(px(190.)))
        .when(!test_mode, |d| d.justify_center())
        .child(
            div()
                .id("ic-dialog")
                .w(px(430.))
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .rounded_lg()
                .bg(col(PANEL_2))
                .border_1()
                .border_color(col(BORDER))
                .shadow_xl()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .child("COMPILE IC")
                                .text_size(px(15.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(ACCENT)),
                        )
                        .child(
                            div()
                                .child("the whole canvas becomes one chip — INPUT/BUTTONs become its input pins, LEDs become its output pins")
                                .text_size(px(10.))
                                .text_color(alpha(col(DIM), 0.95)),
                        ),
                )
                .child(dialog_field("NAME", name, field == 0, 0, cx))
                .child(dialog_field("DESCRIPTION", desc, field == 1, 1, cx))
                .child(
                    div()
                        .child("type · TAB switches field · ENTER compiles · ESC cancels")
                        .text_size(px(10.))
                        .text_color(alpha(col(DIM), 0.6)),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            div()
                                .id("dlg-cancel")
                                .px_3()
                                .py(px(4.))
                                .rounded_sm()
                                .text_size(px(12.))
                                .cursor_pointer()
                                .text_color(col(TEXT))
                                .bg(alpha(col(DANGER), 0.18))
                                .hover(|st| st.bg(alpha(col(DANGER), 0.3)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dialog = None;
                                    this.status = "Compile cancelled".into();
                                    cx.notify();
                                }))
                                .child("CANCEL"),
                        )
                        .child(
                            div()
                                .id("dlg-compile")
                                .px_3()
                                .py(px(4.))
                                .rounded_sm()
                                .text_size(px(12.))
                                .cursor_pointer()
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(BG))
                                .bg(col(HIGH))
                                .hover(|st| st.bg(alpha(col(HIGH), 0.85)))
                                .on_click(cx.listener(|this, _, _, cx| this.do_compile(cx)))
                                .child("COMPILE"),
                        ),
                ),
        )
}

fn render_clock_menu(
    id: CompId,
    pos: Point<Pixels>,
    typed: String,
    cx: &mut Context<LogixApp>,
) -> Stateful<Div> {
    let presets = [
        ("0.1ms", 100u64),
        ("1ms", 1_000),
        ("10ms", 10_000),
        ("50ms", 50_000),
        ("100ms", 100_000),
        ("500ms", 500_000),
        ("1s", 1_000_000),
        ("5s", 5_000_000),
    ];
    let parsed = parse_period_us(&typed);

    div()
        .id("clock-menu")
        .absolute()
        .left(pos.x)
        .top(pos.y)
        .w(px(210.))
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded_md()
        .bg(col(PANEL_2))
        .border_1()
        .border_color(col(BORDER))
        .shadow_xl()
        .child(
            div()
                .child("CLOCK SPEED")
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(col(ACCENT)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(3.))
                .children(presets.into_iter().map(|(label, us)| {
                    div()
                        .id(("clk-preset", us as usize))
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(10.5))
                        .cursor_pointer()
                        .text_color(col(TEXT))
                        .bg(alpha(col(0xffffff), 0.07))
                        .hover(|st| st.bg(alpha(col(0xffffff), 0.16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_clock_period_us(id, us);
                            this.clock_menu = None;
                            this.status =
                                format!("Clock set to {} ({})", fmt_period_us(us), hz_string(us))
                                    .into();
                            cx.notify();
                        }))
                        .child(label)
                })),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .child("CUSTOM (ms / us / s / hz / khz)")
                        .text_size(px(9.))
                        .text_color(alpha(col(DIM), 0.9)),
                )
                .child(
                    div()
                        .id("clk-custom")
                        .px_2()
                        .py(px(4.))
                        .rounded_sm()
                        .bg(col(0x0d1117))
                        .border_1()
                        .border_color(col(ACCENT))
                        .child(
                            div()
                                .child(if typed.is_empty() {
                                    "type a value…".to_string()
                                } else {
                                    format!("{}▏", typed)
                                })
                                .text_size(px(12.5))
                                .text_color(col(if typed.is_empty() { DIM } else { TEXT })),
                        ),
                ),
        )
        .child(
            div()
                .child(match parsed {
                    Some(us) => format!(
                        "= {} ({})",
                        fmt_period_us(us),
                        hz_string(us)
                    ),
                    None => "e.g. 0.1ms · 250us · 10hz · 2khz".to_string(),
                })
                .text_size(px(10.))
                .text_color(if parsed.is_some() {
                    col(HIGH)
                } else {
                    alpha(col(DIM), 0.8)
                }),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .justify_end()
                .child(
                    div()
                        .id("clk-delete")
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(11.))
                        .cursor_pointer()
                        .text_color(col(TEXT))
                        .bg(alpha(col(DANGER), 0.2))
                        .hover(|st| st.bg(alpha(col(DANGER), 0.35)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_component(id, cx);
                            this.clock_menu = None;
                        }))
                        .child("DELETE"),
                )
                .child(
                    div()
                        .id("clk-apply")
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(11.))
                        .cursor_pointer()
                        .font_weight(FontWeight::BOLD)
                        .text_color(col(BG))
                        .bg(col(HIGH))
                        .hover(|st| st.bg(alpha(col(HIGH), 0.85)))
                        .on_click(cx.listener(move |this, _, _, cx| this.apply_clock_menu(cx)))
                        .child("APPLY"),
                ),
        )
}

/// Paints an LED matrix framebuffer.
fn paint_matrix(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    w: u32,
    h: u32,
    frame: &[bool],
    zoom: f32,
) {
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let cell = 10. * zoom;
    let gx = 34. * zoom;
    // Centre the grid vertically inside the (already zoomed) body bounds.
    let gy = (f32::from(bounds.size.height) - h as f32 * cell) / 2.;

    // Bezel
    window.paint_quad(gpui::quad(
        Bounds {
            origin: point(px(ox + gx - 4. * zoom), px(oy + gy - 4. * zoom)),
            size: size(px(w as f32 * cell + 8. * zoom), px(h as f32 * cell + 8. * zoom)),
        },
        px(4. * zoom),
        col(0x0b0e14),
        px(0.),
        gpui::transparent_black(),
        Default::default(),
    ));

    for y in 0..h as usize {
        for x in 0..w as usize {
            let lit = frame.get(y * w as usize + x).copied().unwrap_or(false);
            window.paint_quad(gpui::quad(
                Bounds {
                    origin: point(
                        px(ox + gx + x as f32 * cell + 1.),
                        px(oy + gy + y as f32 * cell + 1.),
                    ),
                    size: size(px(cell - 2.), px(cell - 2.)),
                },
                px(1.),
                col(if lit { 0x4ade80 } else { 0x101c17 }),
                px(0.),
                gpui::transparent_black(),
                Default::default(),
            ));
        }
    }
}

fn render_matrix_menu(
    id: CompId,
    pos: Point<Pixels>,
    typed: String,
    cx: &mut Context<LogixApp>,
) -> Stateful<Div> {
    let parsed = parse_wxh(&typed);
    let presets = [("8x8", (8u32, 8u32)), ("16x16", (16, 16)), ("32x32", (32, 32)), ("64x64", (64, 64)), ("8x32", (8, 32)), ("32x8", (32, 8))];

    div()
        .id("matrix-menu")
        .absolute()
        .left(pos.x)
        .top(pos.y)
        .w(px(200.))
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded_md()
        .bg(col(PANEL_2))
        .border_1()
        .border_color(col(BORDER))
        .shadow_xl()
        .child(
            div()
                .child("MATRIX SIZE")
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(col(ACCENT)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(3.))
                .children(presets.into_iter().map(|(label, (w, h))| {
                    div()
                        .id(("mx-preset", w as usize * 100 + h as usize))
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(10.5))
                        .cursor_pointer()
                        .text_color(col(TEXT))
                        .bg(alpha(col(0xffffff), 0.07))
                        .hover(|st| st.bg(alpha(col(0xffffff), 0.16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.circuit.resize_matrix(id, w, h);
                            this.matrix_menu = None;
                            this.status = format!("Matrix resized to {}x{}", w, h).into();
                            cx.notify();
                        }))
                        .child(label)
                })),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .child("CUSTOM (WxH, max 64)")
                        .text_size(px(9.))
                        .text_color(alpha(col(DIM), 0.9)),
                )
                .child(
                    div()
                        .id("mx-custom")
                        .px_2()
                        .py(px(4.))
                        .rounded_sm()
                        .bg(col(0x0d1117))
                        .border_1()
                        .border_color(col(ACCENT))
                        .child(
                            div()
                                .child(if typed.is_empty() {
                                    "type a size…".to_string()
                                } else {
                                    format!("{}▏", typed)
                                })
                                .text_size(px(12.5))
                                .text_color(col(if typed.is_empty() { DIM } else { TEXT })),
                        ),
                ),
        )
        .child(
            div()
                .child(match parsed {
                    Some((w, h)) => format!(
                        "= {}x{} ({} pixels)",
                        w,
                        h,
                        w * h
                    ),
                    None => "e.g. 32x32 · 8x8".to_string(),
                })
                .text_size(px(10.))
                .text_color(if parsed.is_some() {
                    col(HIGH)
                } else {
                    alpha(col(DIM), 0.8)
                }),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .justify_end()
                .child(
                    div()
                        .id("mx-apply")
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(11.))
                        .cursor_pointer()
                        .font_weight(FontWeight::BOLD)
                        .text_color(col(BG))
                        .bg(col(HIGH))
                        .hover(|st| st.bg(alpha(col(HIGH), 0.85)))
                        .on_click(cx.listener(move |this, _, _, cx| this.apply_matrix_menu(cx)))
                        .child("APPLY"),
                ),
        )
}

fn clamp_pt(p: Point<Pixels>, bounds: Bounds<Pixels>) -> Point<Pixels> {
    let m = 4.;
    let lo_x = f32::from(bounds.origin.x) - m;
    let hi_x = f32::from(bounds.origin.x) + f32::from(bounds.size.width) + m;
    let lo_y = f32::from(bounds.origin.y) - m;
    let hi_y = f32::from(bounds.origin.y) + f32::from(bounds.size.height) + m;
    point(
        px(f32::from(p.x).clamp(lo_x, hi_x)),
        px(f32::from(p.y).clamp(lo_y, hi_y)),
    )
}

fn fmt_period(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f32 / 1000.)
    }
}

pub fn ics_dir() -> std::path::PathBuf {
    home_dir()
        .map(|h| h.join(".logix").join("ics"))
        .unwrap_or_else(|| std::path::PathBuf::from(".logix-ics"))
}

fn sanitize_filename(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "IC".to_string()
    } else {
        clean
    }
}

fn save_ic_def(def: &IcDef) -> Result<std::path::PathBuf, String> {
    let dir = ics_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", sanitize_filename(&def.name)));
    let json =
        serde_json::to_string_pretty(def).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    Ok(path)
}

fn load_ic_library() -> Vec<IcDef> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(ics_dir()) {
        let mut paths: Vec<_> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
            .collect();
        paths.sort();
        for path in paths {
            if let Ok(json) = std::fs::read_to_string(&path) {
                if let Ok(def) = serde_json::from_str::<IcDef>(&json) {
                    out.push(def);
                }
            }
        }
    }
    out
}

/// Parse a clock period/frequency expression into microseconds.
/// Supports: "250" (ms), "0.1ms", "100us", "100000ns", "2s", "10hz", "2khz", "1mhz".
pub fn parse_period_us(text: &str) -> Option<u64> {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return None;
    }
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let v: f64 = num.trim().parse().ok()?;
    if !(v.is_finite()) || v <= 0. {
        return None;
    }
    let us = match unit.trim() {
        "" | "ms" | "msec" | "millis" => v * 1000.,
        "us" | "µs" | "usec" | "micros" => v,
        "ns" | "nsec" => v / 1000.,
        "s" | "sec" | "secs" => v * 1_000_000.,
        "hz" | "h" => 1_000_000. / v,
        "khz" | "kh" => 1_000. / v,
        "mhz" | "mh" => 1. / v,
        _ => return None,
    };
    if !us.is_finite() || us < 100. {
        return None; // discretion floor: 0.1 ms
    }
    if us > 3_600_000_000. {
        return None; // 1 hour ceiling
    }
    Some(us.round() as u64)
}

fn fmt_period_us(us: u64) -> String {
    if us < 1000 {
        format!("{}µs", us)
    } else if us < 10_000 {
        format!("{:.2}ms", us as f64 / 1000.)
    } else if us < 1_000_000 {
        format!("{:.1}ms", us as f64 / 1000.)
    } else {
        format!("{:.2}s", us as f64 / 1_000_000.)
    }
}

/// FNV-1a signature of all live signal values — cheap change detection.
fn sim_signature(c: &Circuit) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for comp in c.components.values() {
        h ^= comp.out as u64;
        h = h.wrapping_mul(0x100000001b3);
        for &v in &comp.inputs {
            h ^= v as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        for &v in &comp.outs {
            h ^= v as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        if matches!(comp.kind, Kind::Clock | Kind::Input | Kind::Button) {
            h ^= comp.state as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        if comp.kind == Kind::Matrix {
            h ^= comp.mx_w as u64;
            h = h.wrapping_mul(0x100000001b3);
            h ^= comp.mx_h as u64;
            h = h.wrapping_mul(0x100000001b3);
            for &v in &comp.frame {
                h ^= v as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
    }
    h
}

fn hz_string(us: u64) -> String {
    let hz = 1_000_000. / us as f64;
    if hz >= 1000. {
        format!("{:.2}kHz", hz / 1000.)
    } else {
        format!("{:.2}Hz", hz)
    }
}

/// Parse "32x32" / "16,8" / "8 8" into (w, h), clamped 1..=64.
pub fn parse_wxh(text: &str) -> Option<(u32, u32)> {
    let t: String = text
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    let mut nums = t.split_whitespace().filter_map(|n| n.parse::<u32>().ok());
    let w = nums.next()?;
    let h = nums.next().unwrap_or(w);
    if w == 0 || h == 0 || w > 64 || h > 64 {
        return None;
    }
    Some((w, h))
}

fn default_circuit_path() -> std::path::PathBuf {
    home_dir()
        .map(|h| h.join("logix-circuit.json"))
        .unwrap_or_else(|| std::path::PathBuf::from("logix-circuit.json"))
}

impl Render for LogixApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds_rc = self.canvas_bounds.clone();
        let pan = self.pan;
        let zoom = self.zoom;
        // Wire geometry is in canvas coordinates; paint_scene converts to
        // window coordinates (bounds.origin + pan + canvas coords).
        let wires = self.wire_geoms();
        let pending = self.pending_from.and_then(|p| {
            let start = self.pin_canvas_pos(p)?;
            Some((start, self.pending_end))
        });

        let components = self.render_components(cx);

        let canvas_layer = canvas(
            move |bounds, _, _| {
                *bounds_rc.borrow_mut() = Some(bounds);
            },
            move |bounds, _, window, _| {
                let _ = bounds;
                paint_scene(window, bounds, pan, zoom, wires, pending);
            },
        )
        .absolute()
        .inset_0();

        let toolbar = self.render_toolbar(cx);
        let palette = self.render_palette(cx);
        let status_bar = self.render_status_bar(cx);

        let menu_open = self.dialog.is_some()
            || self.clock_menu.is_some()
            || self.matrix_menu.is_some();
        div()
            .id("root")
            .key_context(if menu_open { "Dialog" } else { "Logix" })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::root_key_down))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::duplicate_selected))
            .on_action(cx.listener(Self::cancel_pending))
            .on_action(cx.listener(Self::toggle_run))
            .on_action(cx.listener(Self::cycle_speed))
            .on_action(cx.listener(Self::clear_circuit))
            .on_action(cx.listener(Self::load_demo))
            .on_action(cx.listener(Self::save_circuit))
            .on_action(cx.listener(Self::load_circuit))
            .size_full()
            .flex()
            .flex_col()
            .bg(col(BG))
            .text_color(col(TEXT))
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(palette)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .bg(col(BG))
                            .child(canvas_layer)
                            .children(components)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(Self::canvas_mouse_down),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(Self::canvas_mouse_down),
                            )
                            .on_mouse_move(cx.listener(Self::canvas_mouse_move))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(Self::canvas_mouse_up),
                            )
                            .on_scroll_wheel(cx.listener(Self::canvas_scroll)),
                    ),
            )
            .child(status_bar)
            .when_some(
                self.dialog
                    .as_ref()
                    .map(|d| (d.name.clone(), d.desc.clone(), d.field)),
                |root, (name, desc, field)| {
                    root.child(render_compile_dialog(name, desc, field, cx))
                },
            )
            .when_some(
                self.clock_menu
                    .as_ref()
                    .map(|m| (m.id, m.pos, m.typed.clone())),
                |root, (id, pos, typed)| root.child(render_clock_menu(id, pos, typed, cx)),
            )
            .when_some(
                self.matrix_menu
                    .as_ref()
                    .map(|m| (m.id, m.pos, m.typed.clone())),
                |root, (id, pos, typed)| root.child(render_matrix_menu(id, pos, typed, cx)),
            )
    }
}

