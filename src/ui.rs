// logix — main UI: toolbar, palette, interactive canvas, wiring, simulation HUD
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Context, Div, FocusHandle,
    FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels,
    Point, Render, ScrollDelta, ScrollWheelEvent, SharedString, Stateful, Window,
};
use std::cell::RefCell;
use std::rc::Rc;

use crate::circuit::*;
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
    zoom: f32,
    status: SharedString,
    add_offset: usize,
    last_notify: std::time::Instant,
    autosave_json: String,
}

fn autosave_path() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".logix").join("autosave.json"))
        .unwrap_or_else(|| std::path::PathBuf::from(".logix-autosave.json"))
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
    pub fn new(demo: bool, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));

        // Startup circuit: --demo flag wins, then a restored autosave, else empty.
        let (circuit, status) = if demo {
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

        let app = LogixApp {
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
            zoom: std::env::var("LOGIX_ZOOM")
                .ok()
                .and_then(|z| z.parse::<f32>().ok())
                .map(|z| z.clamp(0.3, 3.))
                .unwrap_or(1.),
            status,
            add_offset: 0,
            last_notify: std::time::Instant::now(),
            autosave_json,
        };

        // Simulation loop: fixed-rate ticks while running + periodic autosave.
        cx.spawn(async move |this, cx| {
            let mut n: u32 = 0;
            loop {
                let (running, tick_ms) = this
                    .update(cx, |a, _| (a.running, a.tick_ms))
                    .unwrap_or((false, 100));
                let dt = if running { tick_ms } else { 60 };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(dt))
                    .await;
                if this
                    .update(cx, |a, cx| {
                        if a.running {
                            a.circuit.tick(a.tick_ms);
                        }
                        // Autosave roughly every ~2s of wall time.
                        n += 1;
                        if n % 25 == 0 {
                            a.autosave();
                        }
                        cx.notify();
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
        let new_zoom = (self.zoom * factor).clamp(0.3, 3.0);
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
            let (w, h) = kind_size(comp.kind);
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
                // Cut a wire when right-clicking near it.
                if let Some(ix) = self.find_wire_at(c) {
                    self.circuit.wires.remove(ix);
                    self.status = "Wire removed".into();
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
                comp.x = nx.clamp(-2000., 4000.);
                comp.y = ny.clamp(-2000., 4000.);
            }
        } else if let Some(start) = self.panning_from {
            let dx = f32::from(c.x - start.x);
            let dy = f32::from(c.y - start.y);
            self.pan.x = px((f32::from(self.pan.x) + dx).clamp(-3000., 3000.));
            self.pan.y = px((f32::from(self.pan.y) + dy).clamp(-3000., 3000.));
            self.panning_from = Some(c);
        } else if self.pending_from.is_some() {
            self.pending_end = c;
        }
        cx.notify();
    }

    fn canvas_mouse_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.dragging.take() {
            if let Some(c) = self.to_canvas(ev.position) {
                // A click = press and release within a few pixels.
                let moved = (f32::from(c.x - d.down.x).powi(2) + f32::from(c.y - d.down.y).powi(2)).sqrt();
                if moved < 5. {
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
                        }
                        Kind::Clock => {
                            self.circuit.cycle_clock_period(d.id);
                            let period = self
                                .circuit
                                .components
                                .get(&d.id)
                                .map(|c| c.period_ms)
                                .unwrap_or(500);
                            self.status = format!("Clock period: {}", fmt_period(period)).into();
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
            if let Some(comp) = self.circuit.components.get(&id) {
                let kind = comp.kind;
                let state = comp.state;
                let period = comp.period_ms;
                let new_id = self.circuit.add(kind, comp.x + 32., comp.y + 32.);
                if let Some(n) = self.circuit.components.get_mut(&new_id) {
                    n.state = state;
                    n.period_ms = period;
                    n.out = if kind.is_stateful() { state } else { false };
                }
                self.selected = Some(new_id);
                self.status = format!("Duplicated {}", kind.name()).into();
                cx.notify();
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
        const SPEEDS: [(&str, u64); 3] = [("SLOW", 200), ("NORM", 80), ("FAST", 30)];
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
                let (fx, fy) = pin_pos(fc.kind, PinSide::Out, w.from.ix);
                let (tx, ty) = pin_pos(tc.kind, PinSide::In, w.to.ix);
                Some(WireGeom {
                    p0: point(px(fc.x + fx), px(fc.y + fy)),
                    p1: point(px(tc.x + tx), px(tc.y + ty)),
                    hi: fc.out,
                })
            })
            .collect()
    }

    /// Pin centre in canvas coordinates (component pos + pin offset).
    fn pin_canvas_pos(&self, r: PinRef) -> Option<Point<Pixels>> {
        let c = self.circuit.components.get(&r.comp)?;
        let (ox, oy) = pin_pos(c.kind, r.side, r.ix);
        Some(point(px(c.x + ox), px(c.y + oy)))
    }

    /// Wire index whose curve passes within ~7px of the canvas position.
    fn find_wire_at(&self, pos: Point<Pixels>) -> Option<usize> {
        for (ix, w) in self.circuit.wires.iter().enumerate() {
            let Some(fc) = self.circuit.components.get(&w.from.comp) else { continue };
            let Some(tc) = self.circuit.components.get(&w.to.comp) else { continue };
            let (fx, fy) = pin_pos(fc.kind, PinSide::Out, w.from.ix);
            let (tx, ty) = pin_pos(tc.kind, PinSide::In, w.to.ix);
            for pt in wire_points(
                point(px(fc.x + fx), px(fc.y + fy)),
                point(px(tc.x + tx), px(tc.y + ty)),
            ) {
                let dx = f32::from(pt.x - pos.x);
                let dy = f32::from(pt.y - pos.y);
                if (dx * dx + dy * dy).sqrt() <= 7. {
                    return Some(ix);
                }
            }
        }
        None
    }

    /// Nearest pin to a canvas position within a small radius.
    fn find_pin_at(&self, pos: Point<Pixels>) -> Option<PinRef> {
        for c in self.circuit.components.values() {
            for side in [PinSide::In, PinSide::Out] {
                let n = match side {
                    PinSide::In => c.kind.inputs(),
                    PinSide::Out => c.kind.outputs(),
                };
                for ix in 0..n {
                    let (ox, oy) = pin_pos(c.kind, side, ix);
                    let center = point(px(c.x + ox), px(c.y + oy));
                    let dx = f32::from(center.x - pos.x);
                    let dy = f32::from(center.y - pos.y);
                    if (dx * dx + dy * dy).sqrt() <= 8. {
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
            let (w, h) = kind_size(kind);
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
                                .child(fmt_period(c.period_ms))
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
                    cx.listener(move |this, _, _, cx| {
                        this.remove_component(id, cx);
                        cx.stop_propagation();
                    }),
                );

            // Input pins (left side)
            for ix in 0..kind.inputs() {
                let (ox, oy) = pin_pos(kind, PinSide::In, ix);
                let v = c.inputs.get(ix).copied().unwrap_or(false);
                let pref = PinRef {
                    comp: id,
                    side: PinSide::In,
                    ix,
                };
                root = root.child(render_pin(ox * zoom, oy * zoom, v, pref, pin_hit, cx));
            }
            // Output pins (right side)
            for ix in 0..kind.outputs() {
                let (ox, oy) = pin_pos(kind, PinSide::Out, ix);
                let v = c.out;
                let pref = PinRef {
                    comp: id,
                    side: PinSide::Out,
                    ix,
                };
                root = root.child(render_pin(ox * zoom, oy * zoom, v, pref, pin_hit, cx));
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
                        "tick #{}  ·  {} components  ·  {} wires  ·  zoom {}%",
                        self.circuit.tick,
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
    // Grid lines (window coordinates)
    let step = 40. * zoom;
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let nx = (f32::from(bounds.size.width) / step).ceil() as i32;
    let ny = (f32::from(bounds.size.height) / step).ceil() as i32;
    for i in 0..=nx {
        let x = px(x0 + i as f32 * step);
        window.paint_quad(fill(
            Bounds {
                origin: point(x, bounds.origin.y),
                size: size(px(1.), bounds.size.height),
            },
            alpha(col(0xffffff), 0.035),
        ));
    }
    for i in 0..=ny {
        let y = px(y0 + i as f32 * step);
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

    // Wires as S-curves
    for w in wires {
        let a = clamp_pt(win(w.p0), bounds);
        let b = clamp_pt(win(w.p1), bounds);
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
        .clamp(0.3, 2.5);
    let pan = (
        viewport.0 / 2. - (min.0 + max.0) / 2. * zoom,
        viewport.1 / 2. - (min.1 + max.1) / 2. * zoom,
    );
    (zoom, pan)
}

#[cfg(test)]
mod ui_tests {
    use super::fit_transform;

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
        // 4000x1000 circuit in a 1000x600 viewport -> zoom hits the 0.3 floor
        let (zoom, _) = fit_transform((0., 0.), (4000., 1000.), (1000., 600.));
        assert!((zoom - 0.3).abs() < 1e-3, "clamped to min zoom, got {zoom}");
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

fn default_circuit_path() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join("logix-circuit.json"))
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

        div()
            .id("root")
            .key_context("Logix")
            .track_focus(&self.focus_handle)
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
                            .on_mouse_move(cx.listener(Self::canvas_mouse_move))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(Self::canvas_mouse_up),
                            )
                            .on_scroll_wheel(cx.listener(Self::canvas_scroll)),
                    ),
            )
            .child(status_bar)
    }
}

