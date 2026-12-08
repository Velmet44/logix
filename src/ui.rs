// logix — main UI: toolbar, palette, interactive canvas, wiring, simulation HUD
use gpui::{
    canvas, div, fill, img, point, prelude::*, px, size, AnyElement, Bounds, Context, Div,
    ElementId, FocusHandle, FontWeight, Image, ImageFormat, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Render, ScrollDelta,
    ScrollWheelEvent, SharedString, Stateful, Window,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use crate::circuit::*;
use crate::circuit::{compile_ic, ic_size, ic_pin_pos};
use crate::project::{self, DocKind, IcEntry, Library, Project, Session};
use crate::samples;
use crate::{
    CancelPending, ClearCircuit, ConvertSelection, CopySelection, CutSelection, CycleSpeed,
    CycleTurbo, DeleteSelection, DuplicateSelection, ExportLic, ExportSvg, ImportImage, ImportLic,
    ImportSvg, LoadCircuit, LoadDemo, OpenSettings, OpenShortcuts, PasteSelection, RedoEdit,
    SaveCircuit, SelectAll, StepOnce, TogglePalette, ToggleRun, ToolEllipse, ToolPencil, ToolPolygon,
    ToolRect, ToolText, UndoEdit,
};
use crate::theme::*;


const RAIL_W: f32 = 208.;
const TOOLBAR_H: f32 = 46.;
const STATUS_H: f32 = 26.;

/// What a document tab holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocFormat {
    /// Pinned start page (no circuit).
    Home,
    /// A `.lcr` circuit (or legacy/unsaved scratch circuit).
    Circuit,
    /// An editable `.lic` IC (canvas edits `def.inner`).
    Ic,
}

/// One open document. The app's working fields (`circuit`, `selected`,
/// `pan`, `zoom`, …) always mirror the active tab; switching tabs swaps
/// them out/in.
#[derive(Clone, Debug)]
pub struct DocTab {
    pub title: String,
    pub path: Option<PathBuf>,
    pub format: DocFormat,
    /// Envelope uuid (new id for scratch docs).
    pub doc_id: String,
    pub dirty: bool,
    pub circuit: Circuit,
    /// Live definition for `.lic` tabs (mirrors `circuit` as its inner).
    pub ic: Option<IcDef>,
    pub ic_desc: String,
    pub selection: HashSet<CompId>,
    /// Selected annotation shapes (parallel to `selection`).
    pub shape_selection: HashSet<ShapeId>,
    pub pan: Point<Pixels>,
    pub zoom: f32,
}

impl DocTab {
    pub fn home() -> Self {
        DocTab {
            title: "Home".into(),
            path: None,
            format: DocFormat::Home,
            doc_id: String::new(),
            dirty: false,
            circuit: Circuit::empty(),
            ic: None,
            ic_desc: String::new(),
            selection: HashSet::new(),
            shape_selection: HashSet::new(),
            pan: point(px(0.), px(0.)),
            zoom: 1.,
        }
    }

    pub fn scratch(name: &str, circuit: Circuit) -> Self {
        DocTab {
            title: name.into(),
            path: None,
            format: DocFormat::Circuit,
            doc_id: uuid::Uuid::new_v4().to_string(),
            dirty: !circuit.components.is_empty(),
            circuit,
            ic: None,
            ic_desc: String::new(),
            selection: HashSet::new(),
            shape_selection: HashSet::new(),
            pan: point(px(0.), px(0.)),
            zoom: 1.,
        }
    }
}

/// Top menu bar entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuId {
    File,
    Edit,
    View,
    Place,
    Project,
    Simulate,
    Help,
}

/// A pending unsaved-changes question.
#[derive(Clone, Debug)]
pub struct ConfirmState {
    pub title: String,
    pub message: String,
    pub action: ConfirmAction,
    /// Destructive confirms (delete) get Delete/Cancel buttons instead of
    /// the save-flow buttons.
    pub destructive: bool,
}

/// What to do after the user answers the confirm dialog.
#[derive(Clone, Debug)]
pub enum ConfirmAction {
    CloseTab(usize),
    CloseProject,
    OpenProject(PathBuf),
    DeletePaths(Vec<PathBuf>),
}

/// A single-line text prompt (new project / new document names).
#[derive(Clone, Debug)]
pub struct TextPrompt {
    pub title: String,
    pub label: String,
    pub value: String,
    pub action: PromptAction,
}

/// Left-rail tabs.
/// Text produced by a keystroke for a text field, if any. Uses the OS-level
/// typed character (Shift/symbol layers and AltGr already applied) rather
/// than the physical key name, which only ever matches unmodified keys.
/// Command combos (Ctrl/Alt/⌘ + key) yield nothing by design.
fn typed_text(key_char: &Option<String>) -> Option<&str> {
    match key_char.as_deref() {
        Some(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailTab {
    Explorer,
    Components,
    Ics,
    Doc,
}

/// Component palette filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompFilter {
    All,
    Inputs,
    Outputs,
    Logic,
}

impl CompFilter {
    fn matches(self, kind: crate::circuit::Kind) -> bool {
        use crate::circuit::Kind;
        match self {
            CompFilter::All => true,
            CompFilter::Inputs => matches!(
                kind,
                Kind::Input
                    | Kind::Button
                    | Kind::Clock
                    | Kind::ConstHi
                    | Kind::ConstLo
                    | Kind::Step
                    | Kind::SwitchBank
                    | Kind::BtnBank
                    | Kind::Keypad
            ),
            CompFilter::Outputs => {
                matches!(kind, Kind::Led | Kind::Seg | Kind::Matrix | Kind::Rgb)
            }
            CompFilter::Logic => {
                kind.is_gate()
                    || matches!(
                        kind,
                        Kind::Register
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
        }
    }

    fn label(self) -> &'static str {
        match self {
            CompFilter::All => "All",
            CompFilter::Inputs => "Inputs",
            CompFilter::Outputs => "Outputs",
            CompFilter::Logic => "Logic",
        }
    }
}

/// Palette kinds matching a search query + filter chip. Pure (tested).
pub fn filter_kinds(query: &str, filter: CompFilter) -> Vec<crate::circuit::Kind> {
    let q = query.trim().to_lowercase();
    ALL_KINDS
        .iter()
        .copied()
        .filter(|k| {
            filter.matches(*k) && (q.is_empty() || k.name().to_lowercase().contains(&q))
        })
        .collect()
}

/// One visible explorer row: relative path, indent depth, dir/file, kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerRow {
    pub rel: PathBuf,
    pub depth: usize,
    pub is_dir: bool,
    pub kind: Option<project::DocKind>,
}

/// Flatten a project tree into indented rows (path-sorted), hiding the
/// contents of collapsed folders. Pure (tested).
pub fn explorer_rows(
    tree: &project::ProjectTree,
    collapsed: &HashSet<PathBuf>,
) -> Vec<ExplorerRow> {
    let mut entries: Vec<_> = tree.entries.iter().collect();
    entries.sort_by(|a, b| {
        a.rel
            .to_string_lossy()
            .to_lowercase()
            .cmp(&b.rel.to_string_lossy().to_lowercase())
    });
    let mut rows = Vec::new();
    for e in entries {
        let mut hidden = false;
        let mut anc = e.rel.parent();
        while let Some(a) = anc {
            if !a.as_os_str().is_empty() && collapsed.contains(a) {
                hidden = true;
                break;
            }
            anc = a.parent();
        }
        if hidden {
            continue;
        }
        rows.push(ExplorerRow {
            rel: e.rel.clone(),
            depth: e.rel.components().count().saturating_sub(1),
            is_dir: e.is_dir,
            kind: e.kind,
        });
    }
    rows
}

/// Which search box owns the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchField {
    Components,
    Ics,
}

/// What confirming a text prompt does.
#[derive(Clone, Debug)]
pub enum PromptAction {
    NewProject,
    NewCircuitIn(PathBuf),
    NewIcIn(PathBuf),
    NewFolderIn(PathBuf),
    RenameFile { from: PathBuf },
    RenameComponent { id: CompId },
    /// Add a new text annotation at a canvas position.
    ShapeText { at: (f32, f32) },
    /// Replace the text content of an existing text shape.
    ShapeTextReplace { id: ShapeId },
}

/// Command-palette state: live query + highlighted row.
#[derive(Clone, Debug, Default)]
pub struct PaletteState {
    pub query: String,
    pub selected: usize,
}

/// One runnable palette row. `action` is applied on confirm.
#[derive(Clone, Debug)]
pub struct PaletteEntry {
    pub label: String,
    pub hint: String,
    pub action: MenuAction,
}

/// Case-insensitive subsequence score for the command palette.
///
/// Returns `Some(score)` when every char of `query` appears in order in
/// `target`; lower scores rank earlier (prefix + contiguous bonus).
/// Pure and tested.
pub fn palette_match_score(query: &str, target: &str) -> Option<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let t = target.to_lowercase();
    let mut ti = 0usize;
    let mut score = 0usize;
    let mut last_hit: Option<usize> = None;
    for qc in q.chars() {
        let mut found = None;
        for (i, tc) in t.chars().enumerate().skip(ti) {
            if tc == qc {
                found = Some(i);
                break;
            }
        }
        match found {
            Some(i) => {
                // Prefer early + contiguous matches.
                score += i;
                if let Some(prev) = last_hit {
                    if i != prev + 1 {
                        score += 5;
                    }
                } else if i != 0 {
                    score += i;
                }
                last_hit = Some(i);
                ti = i + 1;
            }
            None => return None,
        }
    }
    Some(score)
}

/// Filter palette entries by query, best matches first. Pure (tested).
pub fn palette_filter<'a>(query: &str, entries: &'a [PaletteEntry]) -> Vec<&'a PaletteEntry> {
    let mut scored: Vec<(usize, &PaletteEntry)> = entries
        .iter()
        .filter_map(|e| {
            let hay = format!("{} {}", e.label, e.hint);
            palette_match_score(query, &hay).map(|s| (s, e))
        })
        .collect();
    scored.sort_by_key(|(s, _)| *s);
    scored.into_iter().map(|(_, e)| e).collect()
}

struct MenuItem {
    label: String,
    hint: Option<String>,
    enabled: bool,
    action: Option<MenuAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    NewProject,
    NewCircuit,
    NewIc,
    OpenFile,
    OpenProject,
    OpenRecent(usize),
    Save,
    SaveAs,
    SaveAll,
    ImportLpr,
    ExportLpr,
    ExportSvg,
    ImportLic,
    ExportLic,
    CloseTab,
    CloseProject,
    Delete,
    Duplicate,
    Copy,
    Cut,
    Paste,
    SelectAll,
    Convert,
    Undo,
    Redo,
    Palette,
    ZoomIn,
    ZoomOut,
    Zoom11,
    Fit,
    ToggleGrid,
    GridStyleNext,
    GridPitchNext,
    GridSubdivNext,
    ToggleAxes,
    ToggleAnnotations,
    ToolSelect,
    ToolPencil,
    ToolText,
    ToolRect,
    ToolEllipse,
    ToolTriangle,
    ToolPolygon,
    ImportImage,
    ImportSvg,
    StepOnce,
    ToggleRun,
    CycleSpeed,
    CycleTurbo,
    ToggleInstant,
    LoadDemo,
    Clear,
    PlaceKind(usize),
    RefreshLibraries,
    About,
    Shortcuts,
    Settings,
}

pub struct LogixApp {
    circuit: Circuit,
    /// Open documents; `tabs[0]` is always the pinned Home tab.
    tabs: Vec<DocTab>,
    active: usize,
    /// Open project, if any. `None` = scratch mode.
    project: Option<Project>,
    /// Combined IC list for the palette (builtins + global + project).
    /// Resolution (with live-update links) goes through `ic_lib`.
    ic_lib: Library,
    /// File watcher for the open project (explorer auto-refresh).
    watcher: Option<project::FsWatcher>,
    /// Left rail state.
    rail: RailTab,
    rail_collapsed: bool,
    comp_search: String,
    comp_filter: CompFilter,
    ic_search: String,
    search_focus: Option<SearchField>,
    collapsed_dirs: HashSet<PathBuf>,
    explorer_selected: Option<PathBuf>,
    /// Cached explorer snapshot (invalidated by watcher events).
    tree_cache: Option<project::ProjectTree>,
    tree_cache_root: Option<PathBuf>,
    /// Last-saved bytes per open file (external-change detection).
    saved_json: std::collections::HashMap<PathBuf, String>,
    /// Tabs whose file changed on disk while dirty.
    conflict_tabs: HashSet<usize>,
    /// Cached Start-page lists (refreshed lazily).
    home_cache_projects: Vec<Project>,
    home_cache_recent: Vec<PathBuf>,
    home_cache_at: std::time::Instant,
    home_cache_init: bool,
    /// Open top-menu dropdown, if any.
    open_menu: Option<MenuId>,
    /// Unsaved-changes confirmation in flight, if any.
    confirm: Option<ConfirmState>,
    /// Text prompt (new project / document names), if any.
    prompt: Option<TextPrompt>,
    /// Default grid for new/empty documents (mirrors config.json).
    home_grid: GridProps,
    focus_handle: FocusHandle,
    /// Bounds of the canvas element in window coordinates (captured during prepaint).
    canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    selected: HashSet<CompId>,
    /// Selected annotation shapes (parallel to `selected`).
    selected_shapes: HashSet<ShapeId>,
    /// Active canvas tool.
    tool: Tool,
    /// Shape being drawn right now, if any.
    shape_draft: Option<ShapeDraft>,
    /// Shape-set drag in progress.
    shape_drag: Option<ShapeDrag>,
    /// Handle-resize in progress.
    handle_drag: Option<HandleDrag>,
    /// Vertex edit in progress.
    vertex_drag: Option<VertexDrag>,
    /// Imported image waiting to be placed (asset, natural w, natural h).
    place_asset: Option<(Arc<ImageAsset>, f32, f32)>,
    /// Last known cursor position while an image is being placed.
    place_pos: Option<(f32, f32)>,
    /// Decoded gpui image per shape id (avoids re-copying bytes per frame).
    doc_img_cache: std::collections::HashMap<ShapeId, Arc<Image>>,
    /// Marquee selection in progress (canvas coords), if any.
    marquee: Option<(Point<Pixels>, Point<Pixels>)>,
    /// Copy/paste buffer (works across tabs and files).
    clipboard: Option<crate::circuit::ClipboardPayload>,
    paste_count: u32,
    /// Right-click context menu, if any.
    context_menu: Option<ContextMenu>,
    pending_from: Option<PinRef>,
    pending_end: Point<Pixels>,
    dragging: Option<DragState>,
    /// Window position where the pan gesture started.
    panning_from: Option<Point<Pixels>>,
    /// Window position of the right-button press (click vs pan detection).
    right_down_at: Option<Point<Pixels>>,
    /// Pan offset when the pan gesture started (screen pixels).
    panning_start_pan: Point<Pixels>,
    pan: Point<Pixels>,
    running: bool,
    tick_ms: u64,
    /// Simulation turbo multiplier: ticks run per loop wake (1, 2, 5, 10, 100).
    speed_mult: u32,
    instant: bool,
    /// Remove-lag rendering: skip drawing connections entirely.
    show_wires: bool,
    zoom: f32,
    library: Vec<IcDef>,
    dialog: Option<IcDialog>,
    clock_menu: Option<ClockMenu>,
    matrix_menu: Option<MatrixMenu>,
    width_menu: Option<WidthMenu>,
    ram_editor: Option<RamEditor>,
    last_sim_sig: u64,
    status: SharedString,
    add_offset: usize,
    last_notify: std::time::Instant,
    autosave_json: String,
    /// Undo/redo stacks for the active document (circuit snapshots).
    /// Cleared on tab switch; capped at 100 entries.
    undo_stack: Vec<Circuit>,
    redo_stack: Vec<Circuit>,
    /// Command-palette overlay, if open.
    palette: Option<PaletteState>,
    /// Shortcuts overlay, if open.
    shortcuts_open: bool,
    /// Settings overlay, if open.
    settings_open: bool,
    /// Built-in sample-project picker, if open.
    samples_open: bool,
    /// Explicit crash-recovery prompt (autosave found at startup).
    recovery_pending: bool,
    /// When false, placements and drags use raw coordinates.
    snap_enabled: bool,
    /// When false, the background autosave loop is skipped.
    autosave_enabled: bool,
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

#[derive(Clone, Debug)]
pub struct IcDialog {
    pub name: String,
    pub desc: String,
    pub field: usize,
    /// Save destination: `None` = global library, `Some(root)` = that project.
    pub dest_project: Option<PathBuf>,
    /// Projects to choose from (name, root); the open project first.
    pub dest_options: Vec<(String, PathBuf)>,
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

/// Width/size configuration popup for the new multi-bit parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthMode {
    /// Switch/BtnBank width (1..32).
    Bank,
    /// Keypad grid WxH (1..8 each).
    Keypad,
    /// RAM cells x data bits.
    Ram,
    /// Split/Merge bus width (1..32).
    Bus,
    /// Datapath width: register/counter/adder/shift (1..16),
    /// mux/demux (snapped 2/4/8).
    Data,
    /// Rgb bits per channel (1/2/4).
    RgbDepth,
    /// Matrix color depth: Mono/1/2/4 bits per channel.
    MatrixDepth,
}

impl WidthMode {
    fn title(self) -> &'static str {
        match self {
            WidthMode::Bank => "BANK WIDTH",
            WidthMode::Keypad => "KEYPAD SIZE",
            WidthMode::Ram => "RAM SIZE",
            WidthMode::Bus => "BUS WIDTH",
            WidthMode::Data => "DATA WIDTH",
            WidthMode::RgbDepth => "COLOR DEPTH",
            WidthMode::MatrixDepth => "MATRIX DEPTH",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            WidthMode::Bank | WidthMode::Bus | WidthMode::Data | WidthMode::RgbDepth => {
                "type a number…"
            }
            WidthMode::Keypad | WidthMode::Ram => "type WxH…",
            WidthMode::MatrixDepth => "Mono or 1/2/4…",
        }
    }
}

pub struct WidthMenu {
    pub id: CompId,
    /// Window position of the popup.
    pub pos: Point<Pixels>,
    pub typed: String,
    pub mode: WidthMode,
}

/// RAM cell editor overlay (component being edited).
pub struct RamEditor {
    pub id: CompId,
    /// True once the pre-edit undo snapshot has been pushed.
    pub pushed: bool,
}

struct DragState {
    /// All components moving with this drag (grabbed one included).
    ids: Vec<CompId>,
    /// Pointer position at press (canvas coords) — used for click detection.
    down: Point<Pixels>,
    /// Canvas-space top-left of each dragged component at press time.
    origins: std::collections::HashMap<CompId, Point<Pixels>>,
    /// True once the pre-drag snapshot has been pushed (first real move).
    undo_committed: bool,
}

// ---------------------------------------------------------------------------
// Document layer tools (annotation shapes)
// ---------------------------------------------------------------------------

/// Active canvas tool. `Select` is the normal interaction mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pencil,
    Text,
    Rect,
    Ellipse,
    Triangle,
    Polygon,
}

impl Tool {
    fn hint(self) -> &'static str {
        match self {
            Tool::Select => "click INPUT to toggle · drag pin → pin to wire · drag gates to move · left-drag selects · right-drag pans · right-click = menu · C converts selection · space = run/pause · del = remove",
            Tool::Pencil => "PENCIL: draw freehand — release to finish · Esc = select tool",
            Tool::Text => "TEXT: click to place, type the label · Esc = select tool",
            Tool::Rect => "RECTANGLE: drag from corner to corner · Esc = select tool",
            Tool::Ellipse => "ELLIPSE: drag from corner to corner · Esc = select tool",
            Tool::Triangle => "TRIANGLE: drag to size (apex centred on top) · Esc = select tool",
            Tool::Polygon => "POLYGON: click each vertex · double-click or Enter closes · Esc = select tool",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tool::Select => "SELECT",
            Tool::Pencil => "PENCIL",
            Tool::Text => "TEXT",
            Tool::Rect => "RECT",
            Tool::Ellipse => "ELLIPSE",
            Tool::Triangle => "TRIANGLE",
            Tool::Polygon => "POLYGON",
        }
    }
}

/// What a shape draft is drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DraftKind {
    Rect,
    Triangle,
    Ellipse,
    Polygon,
    Pencil,
}

/// In-progress shape being drawn on the canvas.
#[derive(Clone, Debug)]
struct ShapeDraft {
    kind: DraftKind,
    /// First anchor (canvas coords).
    start: (f32, f32),
    /// Live pointer position (canvas coords).
    cur: (f32, f32),
    /// Accumulated vertices (polygon / pencil).
    pts: Vec<(f32, f32)>,
    /// True once the pointer moved with the button held (drag mode).
    dragged: bool,
}

impl ShapeDraft {
    fn new(kind: DraftKind, c: (f32, f32)) -> Self {
        ShapeDraft { kind, start: c, cur: c, pts: vec![c], dragged: false }
    }

    /// Build the finished geometry, or None when the input is degenerate.
    fn finish(&self, snap: bool) -> Option<ShapeKind> {
        let s = |v: f32| if snap { (v / GRID).round() * GRID } else { v };
        match self.kind {
            DraftKind::Rect => {
                let (x0, y0) = self.start;
                let (x1, y1) = self.cur;
                let (x0, x1) = (s(x0.min(x1)), s(x1.max(x0)));
                let (y0, y1) = (s(y0.min(y1)), s(y1.max(y0)));
                (x1 - x0 >= 4. && y1 - y0 >= 4.)
                    .then(|| ShapeKind::Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
            }
            DraftKind::Triangle => {
                let (x0, y0) = self.start;
                let (x1, y1) = self.cur;
                let (lx, rx) = (s(x0.min(x1)), s(x1.max(x0)));
                let (ty, by) = (s(y0.min(y1)), s(y1.max(y0)));
                (rx - lx >= 8. && by - ty >= 8.).then_some(ShapeKind::Polygon {
                    points: vec![
                        ((lx + rx) / 2., ty),
                        (rx, by),
                        (lx, by),
                    ],
                })
            }
            DraftKind::Ellipse => {
                let (x0, y0) = self.start;
                let (x1, y1) = self.cur;
                let cx = s((x0 + x1) / 2.);
                let cy = s((y0 + y1) / 2.);
                let rx = (x1 - x0).abs() / 2.;
                let ry = (y1 - y0).abs() / 2.;
                (rx >= 4. && ry >= 4.).then(|| ShapeKind::Ellipse { cx, cy, rx, ry })
            }
            DraftKind::Polygon => {
                if self.pts.len() >= 3 {
                    Some(ShapeKind::Polygon {
                        points: self.pts.iter().map(|&(x, y)| (s(x), s(y))).collect(),
                    })
                } else {
                    None
                }
            }
            DraftKind::Pencil => {
                if self.pts.len() >= 2 {
                    Some(ShapeKind::Freehand {
                        points: simplify_polyline(&self.pts, 1.5),
                    })
                } else {
                    None
                }
            }
        }
    }

    /// The shape as it looks right now (for the live preview).
    fn preview(&self) -> Option<ShapeKind> {
        match self.kind {
            // The rubber band to the cursor is the last polygon edge.
            DraftKind::Polygon => {
                if self.pts.is_empty() {
                    return None;
                }
                let mut pts = self.pts.clone();
                pts.push(self.cur);
                Some(ShapeKind::Polygon { points: pts })
            }
            _ => self.finish(false),
        }
    }
}

/// Which color a style-panel swatch row edits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ColorTarget {
    Fill,
    Stroke,
}

/// Moving a set of shapes by drag.
#[derive(Clone)]
struct ShapeDrag {
    /// Pointer position at press (canvas coords).
    down: (f32, f32),
    /// Geometry of every dragged shape at press time.
    origins: Vec<Shape>,
    /// True once the pre-drag snapshot has been pushed (first real move).
    undo_committed: bool,
}

/// Resizing a rect / ellipse / image by its handles.
#[derive(Clone)]
struct HandleDrag {
    id: ShapeId,
    handle: usize, // 0..8: NW N NE E SE S SW W
    orig: ShapeKind,
}

/// Dragging one vertex of a polygon / freehand path.
#[derive(Clone, Copy)]
struct VertexDrag {
    id: ShapeId,
    ix: usize,
}

/// Douglas–Peucker polyline simplification (document-tool finishing).
fn simplify_polyline(points: &[(f32, f32)], eps: f32) -> Vec<(f32, f32)> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let (a, b) = (points[0], points[points.len() - 1]);
    let mut max_d = -1.;
    let mut split = 0usize;
    for (i, p) in points.iter().enumerate().skip(1) {
        let d = point_seg_dist(p.0, p.1, a.0, a.1, b.0, b.1);
        if d > max_d {
            max_d = d;
            split = i;
        }
    }
    if max_d > eps {
        let mut left = simplify_polyline(&points[..=split], eps);
        let right = simplify_polyline(&points[split..], eps);
        left.extend(right.into_iter().skip(1));
        left
    } else {
        vec![a, b]
    }
}

/// The 8 resize handles' offsets within a unit rect (0 = top-left … 7 = left).
const HANDLES: [(f32, f32); 8] = [
    (0., 0.),
    (0.5, 0.),
    (1., 0.),
    (1., 0.5),
    (1., 1.),
    (0.5, 1.),
    (0., 1.),
    (0., 0.5),
];

/// Swatch palette for the style panel (annotation colors).
const SHAPE_COLORS: [u32; 14] = [
    0xe6edf3, 0x8b949e, 0x30363d, 0x000000, 0xf85149, 0xf97316, 0xfacc15, 0x22c55e, 0x2dd4bf,
    0x22d3ee, 0x38bdf8, 0x60a5fa, 0xa78bfa, 0xf472b6,
];

/// Normalize two canvas corners into (min_x, min_y, max_x, max_y).
pub fn normalize_rect(a: Point<Pixels>, b: Point<Pixels>) -> (f32, f32, f32, f32) {
    (
        f32::from(a.x).min(f32::from(b.x)),
        f32::from(a.y).min(f32::from(b.y)),
        f32::from(a.x).max(f32::from(b.x)),
        f32::from(a.y).max(f32::from(b.y)),
    )
}

/// True when two canvas-space rects overlap (edges touching counts).
pub fn rects_overlap(ax0: f32, ay0: f32, ax1: f32, ay1: f32, bx0: f32, by0: f32, bx1: f32, by1: f32) -> bool {
    ax0 <= bx1 && ax1 >= bx0 && ay0 <= by1 && ay1 >= by0
}

#[derive(Clone, Copy)]
struct WireGeom {
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    hi: bool,
    bus: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ButtonStyle {
    Primary,
    Default,
    Danger,
}

/// Right-click context menu target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtxTarget {
    Canvas,
    Component(CompId),
    Wire(usize),
    Shape(ShapeId),
}

/// Right-click context menu state (window-space position).
#[derive(Clone, Copy, Debug)]
pub struct ContextMenu {
    pub pos: Point<Pixels>,
    pub target: CtxTarget,
}

/// Context-menu row actions.
pub type CtxAction = fn(&mut LogixApp, &mut Context<LogixApp>);

impl LogixApp {
    pub fn new(demo: bool, open_file: Option<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));

        let zoom = std::env::var("LOGIX_ZOOM")
            .ok()
            .and_then(|z| z.parse::<f32>().ok())
            .map(|z| z.clamp(0.1, 3.))
            .unwrap_or(1.);

        window.focus(&focus_handle);

        let cfg = project::load_config();
        let mut app = LogixApp {
            circuit: Circuit::empty(),
            tabs: vec![DocTab::home()],
            active: 0,
            project: None,
            ic_lib: Library::default(),
            watcher: None,
            open_menu: None,
            confirm: None,
            prompt: None,
            home_grid: GridProps { show: cfg.show_grid, ..GridProps::default() },
            rail: RailTab::Explorer,
            rail_collapsed: false,
            comp_search: String::new(),
            comp_filter: CompFilter::All,
            ic_search: String::new(),
            search_focus: None,
            collapsed_dirs: HashSet::new(),
            explorer_selected: None,
            tree_cache: None,
            tree_cache_root: None,
            saved_json: std::collections::HashMap::new(),
            conflict_tabs: HashSet::new(),
            home_cache_projects: Vec::new(),
            home_cache_recent: Vec::new(),
            home_cache_at: std::time::Instant::now(),
            home_cache_init: false,
            focus_handle,
            canvas_bounds,
            selected: HashSet::new(),
            selected_shapes: HashSet::new(),
            tool: Tool::Select,
            shape_draft: None,
            shape_drag: None,
            handle_drag: None,
            vertex_drag: None,
            place_asset: None,
            place_pos: None,
            doc_img_cache: std::collections::HashMap::new(),
            marquee: None,
            clipboard: None,
            paste_count: 0,
            context_menu: None,
            pending_from: None,
            pending_end: point(px(0.), px(0.)),
            dragging: None,
            panning_from: None,
            right_down_at: None,
            panning_start_pan: point(px(0.), px(0.)),
            pan: point(px(0.), px(0.)),
            running: true,
            tick_ms: cfg.tick_ms.max(1),
            speed_mult: cfg.speed_mult.max(1),
            instant: false,
            zoom,
            show_wires: true,
            library: Vec::new(),
            dialog: None,
            clock_menu: None,
            matrix_menu: None,
            width_menu: None,
            ram_editor: None,
            last_sim_sig: 0,
            status: "Ready".into(),
            add_offset: 0,
            last_notify: std::time::Instant::now(),
            autosave_json: String::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            palette: None,
            shortcuts_open: false,
            settings_open: false,
            samples_open: false,
            recovery_pending: false,
            snap_enabled: cfg.snap_enabled,
            autosave_enabled: cfg.autosave_enabled,
        };
        app.refresh_library();

        // Startup: an explicit file wins, then the saved session
        // (project + tabs), then --demo / legacy autosave / empty scratch.
        if let Some(path) = open_file {
            app.open_path(path, cx);
        } else {
            let session = project::load_session();
            let mut restored_any = false;
            if let Some(root) = session.project.clone() {
                if Project::open(root.clone()).is_ok() {
                    app.do_open_project(root, cx);
                    restored_any = true;
                }
            }
            for tab_path in &session.tabs {
                if tab_path.exists() {
                    app.open_path(tab_path.clone(), cx);
                    restored_any = true;
                }
            }
            if restored_any {
                // Re-activate the previously active tab.
                if let Some(active_path) = session.tabs.get(session.active) {
                    if let Some(ix) = app.tabs.iter().position(|t| t.path.as_ref() == Some(active_path)) {
                        app.switch_tab(ix, cx);
                    }
                }
                app.persist_session();
            } else if demo {
                let mut c = Circuit::demo();
                c.settle(1);
                app.tabs.push(DocTab::scratch("Demo", c));
                app.switch_tab(1, cx);
                app.tabs[1].dirty = false;
                app.status = "Demo circuit loaded (half adder + blinker)".into();
            } else if PathBuf::from(autosave_path()).exists() {
                // Explicit crash-recovery: don't silently restore; ask first.
                let has_content = std::fs::read_to_string(autosave_path())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if has_content {
                    app.recovery_pending = true;
                    app.status = "Previous autosave found — restore or discard?".into();
                } else {
                    app.status = "Ready — open a project or press DEMO for a sample".into();
                    cx.notify();
                }
            } else {
                app.status = "Ready — open a project or press DEMO for a sample".into();
                cx.notify();
            }
        }

        app.autosave_json = serde_json::to_string(&app.circuit).unwrap_or_default();

        // Test/verification hooks (harmless in normal use).
        if std::env::var("LOGIX_DIALOG").is_ok() {
            app.selected = app.circuit.components.keys().copied().collect();
            app.open_convert_dialog(cx);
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

        // Visual-verification hook: matrix with a pattern.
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
            app.status = "MATRIX preview loaded".into();
        }

        // Simulation loop: fixed-rate ticks while running + periodic autosave.
        cx.spawn(async move |this, cx| {
            let mut n: u32 = 0;
            loop {
                let (running, tick_ms, instant, speed_mult) = this
                    .update(cx, |a, _| (a.running, a.tick_ms, a.instant, a.speed_mult))
                    .unwrap_or((false, 100, false, 1));
                let dt = if running { tick_ms } else { 60 };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(dt))
                    .await;
                if this
                    .update(cx, |a, cx| {
                        if a.running && !a.is_home() {
                            for _ in 0..speed_mult.max(1) {
                                if instant {
                                    a.circuit.tick_instant(a.tick_ms);
                                } else {
                                    a.circuit.tick(a.tick_ms);
                                }
                            }
                            // Only redraw when any signal actually changed —
                            // keeps static circuits perfectly idle.
                            let sig = sim_signature(&a.circuit);
                            if sig != a.last_sim_sig {
                                a.last_sim_sig = sig;
                                cx.notify();
                            }
                            // Keep the tab record in sync with the live sim.
                            a.store_active_tab();
                        }
                        // Autosave roughly every ~2s of wall time.
                        n += 1;
                        if n % 25 == 0 {
                            a.autosave();
                            a.persist_session();
                        }
                        // Drain file-watcher events (explorer auto-refresh).
                        let changed: Vec<std::path::PathBuf> = a
                            .watcher
                            .as_ref()
                            .map(|w| w.drain_changed())
                            .unwrap_or_default();
                        if !changed.is_empty() {
                            a.on_project_files_changed(changed, cx);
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

    /// React to on-disk changes (file watcher): rescan, rebuild the library,
    /// and reconcile open tabs. Clean tabs reload silently; dirty tabs are
    /// flagged so the user can decide (save overwrites, close discards).
    fn on_project_files_changed(&mut self, changed: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.tree_cache = None;
        self.refresh_library();
        let mut reloaded = 0;
        let mut conflicts = 0;
        for ix in 0..self.tabs.len() {
            let path = match self.tabs[ix].path.clone() {
                Some(p) => p,
                None => continue,
            };
            let relevant = changed.iter().any(|c| c == &path || path.starts_with(c));
            if !relevant {
                continue;
            }
            if !path.exists() {
                self.status = format!(
                    "\"{}\" was deleted on disk — save to restore it, or close the tab",
                    self.tabs[ix].title
                )
                .into();
                continue;
            }
            let bytes = std::fs::read_to_string(&path).unwrap_or_default();
            let known = self.saved_json.get(&path).cloned().unwrap_or_default();
            if bytes == known {
                continue;
            }
            if self.tabs[ix].dirty {
                self.conflict_tabs.insert(ix);
                conflicts += 1;
                continue;
            }
            // Clean tab: reload in place.
            let reloaded_ok = match self.tabs[ix].format {
                DocFormat::Circuit => project::load_circuit_doc(&path).ok().map(|doc| {
                    self.tabs[ix].circuit = doc.circuit;
                    self.tabs[ix].doc_id = doc.id;
                    true
                }),
                DocFormat::Ic => project::load_ic_doc(&path).ok().map(|doc| {
                    self.tabs[ix].circuit = doc.def.inner.as_ref().clone();
                    self.tabs[ix].ic = Some(doc.def);
                    self.tabs[ix].ic_desc = doc.description;
                    self.tabs[ix].doc_id = doc.id;
                    true
                }),
                DocFormat::Home => None,
            }
            .unwrap_or(false);
            if reloaded_ok {
                self.saved_json.insert(path, bytes);
                if ix == self.active {
                    self.load_tab_state(ix, cx);
                }
                reloaded += 1;
            }
        }
        if reloaded > 0 {
            self.refresh_ic_instances(cx);
            self.status = format!("Reloaded {reloaded} file(s) changed on disk").into();
        }
        if conflicts > 0 {
            self.status = format!(
                "{conflicts} open file(s) changed on disk with unsaved edits (! in tabs)"
            )
            .into();
        }
        if reloaded > 0 || conflicts > 0 {
            cx.notify();
        }
    }

    /// Persist the circuit to disk if it changed since the last write.
    fn autosave(&mut self) {
        if self.is_home() || !self.autosave_enabled {
            return;
        }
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

    /// Write the current UI preferences to `config.json`.
    fn save_prefs(&self) {
        project::save_config(&project::AppConfig {
            tick_ms: self.tick_ms,
            speed_mult: self.speed_mult,
            show_grid: self.home_grid.show,
            snap_enabled: self.snap_enabled,
            autosave_enabled: self.autosave_enabled,
        });
    }

    // ------------------------------------------------------------------
    // Undo / redo (snapshot stack for the active document)
    // ------------------------------------------------------------------

    /// Snapshot cap: keeps memory bounded for large circuits.
    const UNDO_CAP: usize = 100;

    /// Push the current circuit onto the undo stack before a structural edit.
    fn push_undo(&mut self) {
        if self.is_home() {
            return;
        }
        self.undo_stack.push(self.circuit.clone());
        if self.undo_stack.len() > Self::UNDO_CAP {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn do_undo(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        let Some(prev) = self.undo_stack.pop() else {
            self.status = "Nothing to undo".into();
            cx.notify();
            return;
        };
        self.redo_stack.push(self.circuit.clone());
        self.circuit = prev;
        self.circuit.rebuild_sim_state_capped(project::MAX_IC_DEPTH);
        self.last_sim_sig = sim_signature(&self.circuit);
        self.selected.clear();
        self.pending_from = None;
        self.mark_dirty();
        self.settle_now(cx);
        self.status = format!("Undid edit ({} left)", self.undo_stack.len()).into();
        cx.notify();
    }

    fn do_redo(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        let Some(next) = self.redo_stack.pop() else {
            self.status = "Nothing to redo".into();
            cx.notify();
            return;
        };
        self.undo_stack.push(self.circuit.clone());
        if self.undo_stack.len() > Self::UNDO_CAP {
            self.undo_stack.remove(0);
        }
        self.circuit = next;
        self.circuit.rebuild_sim_state_capped(project::MAX_IC_DEPTH);
        self.last_sim_sig = sim_signature(&self.circuit);
        self.selected.clear();
        self.pending_from = None;
        self.mark_dirty();
        self.settle_now(cx);
        self.status = "Redid edit".into();
        cx.notify();
    }

    /// Single-step the simulation by exactly one tick (works paused or running).
    fn do_step_once(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        if self.instant {
            self.circuit.tick_instant(self.tick_ms);
        } else {
            self.circuit.tick(self.tick_ms);
        }
        self.last_sim_sig = sim_signature(&self.circuit);
        self.store_active_tab();
        self.status = format!("Stepped 1 tick (tick #{})", self.circuit.tick).into();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Coordinate helpers
    // ------------------------------------------------------------------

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
        let has_shapes = !self.circuit.doc.shapes.is_empty();
        if self.circuit.components.is_empty() && !has_shapes {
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
        for s in &self.circuit.doc.shapes {
            let (a, b2, c, d) = shape_bbox(&s.kind);
            min_x = min_x.min(a);
            min_y = min_y.min(b2);
            max_x = max_x.max(c);
            max_y = max_y.max(d);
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
        let k = &ev.keystroke;
        let modifier_combo = k.modifiers.control || k.modifiers.alt || k.modifiers.platform;
        let key = k.key.as_str().to_string();

        // Command palette owns the keyboard while open.
        if self.palette.is_some() {
            match key.as_str() {
                "escape" => {
                    self.palette = None;
                    cx.notify();
                }
                "enter" => {
                    if let Some(entry) = self.palette_visible().into_iter().nth(
                        self.palette.as_ref().map(|p| p.selected).unwrap_or(0),
                    ) {
                        self.apply_palette_entry(entry, cx);
                    } else {
                        self.palette = None;
                        cx.notify();
                    }
                }
                "up" | "down" => {
                    let n = self.palette_visible().len().max(1);
                    if let Some(p) = self.palette.as_mut() {
                        if key.as_str() == "up" {
                            p.selected = p.selected.checked_sub(1).unwrap_or(n - 1) % n;
                        } else {
                            p.selected = (p.selected + 1) % n;
                        }
                    }
                    cx.notify();
                }
                "backspace" => {
                    if let Some(p) = self.palette.as_mut() {
                        p.query.pop();
                        p.selected = 0;
                    }
                    cx.notify();
                }
                "space" => {
                    if let Some(p) = self.palette.as_mut() {
                        p.query.push(' ');
                        p.selected = 0;
                    }
                    cx.notify();
                }
                _ => {
                    if let Some(t) = typed_text(&k.key_char) {
                        if let Some(p) = self.palette.as_mut() {
                            p.query.push_str(t);
                            p.selected = 0;
                        }
                        cx.notify();
                    } else if key.as_str() == "tab" {
                        // Tab cycles selection in the palette.
                        let n = self.palette_visible().len().max(1);
                        if let Some(p) = self.palette.as_mut() {
                            p.selected = (p.selected + 1) % n;
                        }
                        cx.notify();
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        // Sample picker is modal: Esc closes, other keys are swallowed.
        if self.samples_open {
            if key.as_str() == "escape" {
                self.samples_open = false;
                self.status = "Sample picker closed".into();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        // Shortcuts / settings overlays: Esc closes.
        if self.shortcuts_open || self.settings_open {
            if key.as_str() == "escape" {
                self.shortcuts_open = false;
                self.settings_open = false;
                cx.notify();
                cx.stop_propagation();
                return;
            }
            // Let ctrl combos (e.g. Ctrl+K) still work; swallow plain typing.
            if !modifier_combo && typed_text(&k.key_char).is_some() {
                cx.stop_propagation();
                return;
            }
        }

        // Unsaved-changes question: Enter = save & continue, D = discard, Esc = cancel.
        if self.confirm.is_some() {
            match key.as_str() {
                "escape" => {
                    self.confirm = None;
                    self.status = "Cancelled".into();
                    cx.notify();
                }
                "enter" => {
                    self.apply_confirm(true, cx);
                }
                "d" if !modifier_combo => {
                    self.apply_confirm(false, cx);
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        // Single-line prompt: type, Enter = OK, Esc = cancel.
        if self.prompt.is_some() {
            match key.as_str() {
                "escape" => self.apply_prompt(false, cx),
                "enter" => self.apply_prompt(true, cx),
                "backspace" => {
                    if let Some(p) = self.prompt.as_mut() {
                        p.value.pop();
                    }
                    cx.notify();
                }
                "space" => {
                    if let Some(p) = self.prompt.as_mut() {
                        p.value.push(' ');
                    }
                    cx.notify();
                }
                _ => {
                    if let Some(t) = typed_text(&k.key_char) {
                        if let Some(p) = self.prompt.as_mut() {
                            p.value.push_str(t);
                        }
                        cx.notify();
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        // Rail search boxes: route typing into the focused field.
        if let Some(field) = self.search_focus {            match key.as_str() {
                "escape" | "enter" => {
                    self.search_focus = None;
                }
                "backspace" => {
                    match field {
                        SearchField::Components => self.comp_search.pop(),
                        SearchField::Ics => self.ic_search.pop(),
                    };
                }
                "space" => {
                    match field {
                        SearchField::Components => self.comp_search.push(' '),
                        SearchField::Ics => self.ic_search.push(' '),
                    };
                }
                _ => {
                    if let Some(t) = typed_text(&k.key_char) {
                        match field {
                            SearchField::Components => self.comp_search.push_str(t),
                            SearchField::Ics => self.ic_search.push_str(t),
                        };
                    }
                }
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }

        // Drawing tools: Enter closes a polygon draft.
        if key.as_str() == "enter"
            && self
                .shape_draft
                .as_ref()
                .map_or(false, |d| d.kind == DraftKind::Polygon)
        {
            cx.stop_propagation();
            self.finish_draft(cx);
            return;
        }

        // Esc closes an open menu without touching anything else.
        if key.as_str() == "escape"
            && (self.open_menu.is_some()
                || self.context_menu.is_some()
                || self.shortcuts_open
                || self.settings_open)
        {
            self.open_menu = None;
            self.context_menu = None;
            self.shortcuts_open = false;
            self.settings_open = false;
            self.width_menu = None;
            self.ram_editor = None;
            cx.notify();
            cx.stop_propagation();
            return;
        }

        if self.dialog.is_none()
            && self.clock_menu.is_none()
            && self.matrix_menu.is_none()
            && self.width_menu.is_none()
        {
            return; // normal key handling
        }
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
                    "space" => {
                        let buf = match d.field {
                            0 => &mut d.name,
                            _ => &mut d.desc,
                        };
                        buf.push(' ');
                    }
                    _ => {
                        if let Some(t) = typed_text(&k.key_char) {
                            let buf = match d.field {
                                0 => &mut d.name,
                                _ => &mut d.desc,
                            };
                            buf.push_str(t);
                        } else if !modifier_combo {
                            cx.stop_propagation(); // swallow plain keys while typing
                            cx.notify();
                            return;
                        } else {
                            return; // let ctrl combos work as usual
                        }
                    }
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
                "space" => {
                    menu.typed.push(' ');
                }
                _ => {
                    if let Some(t) = typed_text(&k.key_char) {
                        menu.typed.push_str(t);
                    }
                }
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
                "space" => {
                    menu.typed.push(' ');
                }
                _ => {
                    if let Some(t) = typed_text(&k.key_char) {
                        menu.typed.push_str(t);
                    }
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if let Some(menu) = self.width_menu.as_mut() {
            match key.as_str() {
                "escape" => {
                    self.width_menu = None;
                    self.status = "Size menu closed".into();
                }
                "enter" => {
                    cx.stop_propagation();
                    self.apply_width_menu(cx);
                    return;
                }
                "backspace" => {
                    menu.typed.pop();
                }
                "space" => {
                    menu.typed.push(' ');
                }
                _ => {
                    if let Some(t) = typed_text(&k.key_char) {
                        menu.typed.push_str(t);
                    }
                }
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Open the convert-to-IC dialog for the current selection.
    /// Returns false (with a status hint) when the selection can't convert.
    fn open_convert_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        match self.convert_plan() {
            Ok(_) => {
                let n = self.library.len() + self.circuit.components.len() + 1;
                let mut options = Vec::new();
                if let Some(p) = self.project.clone() {
                    options.push((p.meta.name.clone(), p.root.clone()));
                }
                for proj in project::list_projects() {
                    if Some(&proj.root) != self.project.as_ref().map(|p| &p.root) {
                        options.push((proj.meta.name.clone(), proj.root.clone()));
                    }
                }
                let dest_project = options.first().map(|(_, r)| r.clone());
                self.dialog = Some(IcDialog {
                    name: format!("IC-{}", n),
                    desc: String::new(),
                    field: 0,
                    dest_project,
                    dest_options: options,
                });
                self.status = "Name the chip, pick where it lives, ENTER converts…".into();
                cx.notify();
                true
            }
            Err(e) => {
                self.status = e.into();
                cx.notify();
                false
            }
        }
    }

    /// Validate the current selection as IC material: needs ≥1 input-side
    /// boundary (INPUT/BUTTON) and ≥1 output-side boundary (LED).
    /// Returns (boundary inputs, boundary LEDs, crossing wires).
    fn convert_plan(&self) -> Result<(Vec<CompId>, Vec<CompId>, usize), String> {
        if self.is_home() || self.selected.is_empty() {
            return Err("Select components first, then convert".into());
        }
        let mut inputs = Vec::new();
        let mut leds = Vec::new();
        for &id in &self.selected {
            match self.circuit.components.get(&id).map(|c| c.kind) {
                Some(Kind::Input) | Some(Kind::Button) => inputs.push(id),
                Some(Kind::Led) => leds.push(id),
                Some(
                    Kind::SwitchBank | Kind::BtnBank | Kind::Keypad | Kind::Step,
                ) => {
                    return Err(
                        "Switch banks, keypads and STEP pulses can't be IC pins — rebuild the selection with plain INPUTs".into(),
                    )
                }
                Some(_) => {}
                None => return Err("Selection changed — try again".into()),
            }
        }
        if inputs.is_empty() {
            return Err("Converting needs at least one INPUT or BUTTON in the selection (they become input pins)".into());
        }
        if leds.is_empty() {
            return Err("Converting needs at least one LED in the selection (it becomes an output pin)".into());
        }
        let crossing = self
            .circuit
            .wires
            .iter()
            .filter(|w| self.selected.contains(&w.from.comp) != self.selected.contains(&w.to.comp))
            .count();
        Ok((inputs, leds, crossing))
    }

    /// One-line summary of what converting the current selection would do.
    fn convert_summary(&self) -> String {
        match self.convert_plan() {
            Ok((ins, leds, crossing)) => format!(
                "{} in · {} out · {} external wire(s) will be cut",
                ins.len(),
                leds.len(),
                crossing
            ),
            Err(e) => e,
        }
    }

    /// Convert the current selection into a `.lic` IC: build the subcircuit,
    /// save it (global library or a project), replace the selection with a
    /// linked instance, and open the new file for editing.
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
        let selected: std::collections::HashSet<CompId> = self.selected.clone();
        let (boundary_in, boundary_led, crossing) = match self.convert_plan() {
            Ok(plan) => plan,
            Err(e) => {
                // Selection changed while typing: keep the dialog open.
                self.dialog = Some(d);
                self.status = e.into();
                cx.notify();
                return;
            }
        };
        let _ = (boundary_in, boundary_led);
        // Build the sub-circuit from the selection (internal wires travel).
        let mut sub = Circuit::empty();
        let mut next = 1u32;
        for &id in &selected {
            if let Some(comp) = self.circuit.components.get(&id).cloned() {
                let mut cloned = comp;
                cloned.id = id;
                sub.components.insert(id, cloned);
                next = next.max(id + 1);
            }
        }
        sub.next_id = next;
        for w in &self.circuit.wires {
            if selected.contains(&w.from.comp) && selected.contains(&w.to.comp) {
                sub.wires.push(w.clone());
            }
        }
        let def = match compile_ic(sub, name.clone(), desc.clone()) {
            Ok(def) => def,
            Err(e) => {
                self.dialog = Some(d);
                self.status = e.into();
                cx.notify();
                return;
            }
        };
        // Destination: global library or inside a project.
        let (scope, dest_path) = match &d.dest_project {
            None => (IcScope::Global, project::unique_doc_path(&ics_dir(), &sanitize_filename(&name), project::IC_EXT)),
            Some(root) => (IcScope::Project, project::unique_doc_path(root, &sanitize_filename(&name), project::IC_EXT)),
        };
        let doc = project::IcDoc { id: def.id.clone(), name: name.clone(), description: desc, def: def.clone() };
        if let Err(e) = project::save_ic_doc(&dest_path, &doc) {
            self.dialog = Some(d);
            self.status = format!("Save failed: {e}").into();
            cx.notify();
            return;
        }
        self.refresh_library();
        // Replace the selection with a linked instance at its centre.
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &id in &selected {
            if let Some(c) = self.circuit.components.get(&id) {
                let (w, h) = c.size();
                min_x = min_x.min(c.x);
                min_y = min_y.min(c.y);
                max_x = max_x.max(c.x + w);
                max_y = max_y.max(c.y + h);
            }
        }
        self.push_undo();
        for &id in &selected {
            self.circuit.remove_comp(id);
        }
        let source = Some(IcSource { scope, id: def.id.clone() });
        let (w, h) = ic_size(&def);
        let cx0 = ((min_x + max_x) / 2. - w / 2.).clamp(24., 4000.);
        let cy0 = ((min_y + max_y) / 2. - h / 2.).clamp(24., 4000.);
        let new_id = self.circuit.add_ic_ref(def.clone(), source, Self::snap(cx0), Self::snap(cy0));
        self.selected.clear();
        self.selected.insert(new_id);
        self.pending_from = None;
        self.mark_dirty();
        let done_msg = match crossing {
            0 => format!("IC '{}' created → {} (opened for editing)", name, dest_path.display()),
            n => format!("IC '{}' created → {} — {n} external wire(s) removed", name, dest_path.display()),
        };
        self.open_path(dest_path, cx);
        // open_path sets its own status; restore the more informative one.
        self.status = done_msg.into();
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

    /// Cycle the convert dialog's save destination: global → each project → global.
    fn cycle_ic_dest(&mut self) {
        let Some(d) = self.dialog.as_mut() else { return };
        let next = match d
            .dest_project
            .as_ref()
            .and_then(|r| d.dest_options.iter().position(|(_, rr)| rr == r))
        {
            None => d.dest_options.first().map(|(_, r)| r.clone()),
            Some(i) if i + 1 < d.dest_options.len() => Some(d.dest_options[i + 1].1.clone()),
            _ => None,
        };
        d.dest_project = next;
    }

    /// Apply the typed size from the matrix menu.
    fn apply_matrix_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.matrix_menu.take() {
            match parse_wxh(&menu.typed) {
                Some((w, h)) => {
                    self.push_undo();
                    self.circuit.resize_matrix(menu.id, w, h);
                    self.status = format!("Matrix resized to {}x{}", w, h).into();
                    self.mark_dirty();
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

    /// Parse one positive integer from menu text (ignores trailing junk).
    fn parse_width_number(text: &str) -> Option<u32> {
        let digits: String = text
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let v: u32 = digits.parse().ok()?;
        if v == 0 {
            None
        } else {
            Some(v)
        }
    }

    /// Apply the typed value from the width/size menu.
    fn apply_width_menu(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.width_menu.take() else {
            cx.notify();
            return;
        };
        let id = menu.id;
        let ok: Option<String> = match menu.mode {
            WidthMode::Bank | WidthMode::Bus | WidthMode::Data | WidthMode::RgbDepth => {
                Self::parse_width_number(&menu.typed).map(|w| {
                    let h = self
                        .circuit
                        .components
                        .get(&id)
                        .map(|c| c.data_h)
                        .unwrap_or(8);
                    self.push_undo();
                    self.circuit.resize_data(id, w, h);
                    self.mark_dirty();
                    match menu.mode {
                        WidthMode::RgbDepth => {
                            let d = self
                                .circuit
                                .components
                                .get(&id)
                                .map(|c| c.rgb_depth)
                                .unwrap_or(1);
                            format!("Color depth set to {} bit{}", d, if d == 1 { "" } else { "s" })
                        }
                        _ => {
                            let w = self
                                .circuit
                                .components
                                .get(&id)
                                .map(|c| c.data_w)
                                .unwrap_or(w);
                            format!("Width set to {}", w)
                        }
                    }
                })
            }
            WidthMode::Keypad | WidthMode::Ram => parse_wxh(&menu.typed).map(|(w, h)| {
                self.push_undo();
                self.circuit.resize_data(id, w, h);
                self.mark_dirty();
                if menu.mode == WidthMode::Ram {
                    format!("RAM resized to {}x{}", w, h)
                } else {
                    format!("Keypad resized to {}x{}", w, h)
                }
            }),
            WidthMode::MatrixDepth => {
                let t = menu.typed.trim().to_lowercase();
                let depth = if t == "mono" || t == "0" {
                    Some(0)
                } else {
                    Self::parse_width_number(&t).map(|d| if d <= 1 { 1 } else if d == 2 { 2 } else { 4 })
                };
                depth.map(|d| {
                    self.push_undo();
                    self.circuit.set_matrix_depth(id, d);
                    self.mark_dirty();
                    if d == 0 {
                        "Matrix set to mono".to_string()
                    } else {
                        format!("Matrix color depth set to {} bits/channel", d)
                    }
                })
            }
        };
        match ok {
            Some(msg) => self.status = msg.into(),
            None => {
                self.status = format!("Couldn't parse \"{}\" — try a plain number", menu.typed).into();
            }
        }
        cx.notify();
    }

    fn set_clock_period_us(&mut self, id: CompId, us: u64) {
        if let Some(c) = self.circuit.components.get(&id) {
            if c.kind != Kind::Clock {
                return;
            }
        } else {
            return;
        }
        self.push_undo();
        if let Some(c) = self.circuit.components.get_mut(&id) {
            if c.kind == Kind::Clock {
                c.period_us = us;
                c.period_ms = (us / 1000).max(1);
                c.acc_ms = 0;
                self.mark_dirty();
            }
        }
    }

    fn canvas_scroll(&mut self, ev: &ScrollWheelEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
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

    /// Snap honoring the `snap_enabled` preference (grid snap toggle).
    fn snap_v(&self, v: f32) -> f32 {
        if self.snap_enabled {
            Self::snap(v)
        } else {
            v
        }
    }

    // ------------------------------------------------------------------
    // Document layer: grid + shapes
    // ------------------------------------------------------------------

    /// Grid properties of the active view (documents carry their own grid;
    /// Home falls back to the configured default).
    fn grid(&self) -> GridProps {
        if self.is_home() {
            self.home_grid
        } else {
            self.circuit.doc.grid
        }
    }

    fn toggle_grid(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            self.home_grid.show = !self.home_grid.show;
        } else {
            self.circuit.doc.grid.show = !self.circuit.doc.grid.show;
        }
        self.save_prefs();
        let g = self.grid();
        self.status = if g.show {
            format!("Grid on ({}, pitch {})", grid_style_name(g.style), g.pitch).into()
        } else {
            "Grid off".into()
        };
        cx.notify();
    }

    fn set_grid_style(&mut self, style: GridStyle, cx: &mut Context<Self>) {
        if self.is_home() {
            self.home_grid.style = style;
        } else {
            self.circuit.doc.grid.style = style;
        }
        self.save_prefs();
        self.status = format!("Grid: {}", grid_style_name(style)).into();
        cx.notify();
    }

    fn cycle_grid_style(&mut self, cx: &mut Context<Self>) {
        let next = match self.grid().style {
            GridStyle::Lines => GridStyle::Dots,
            GridStyle::Dots => GridStyle::Mixed,
            GridStyle::Mixed => GridStyle::Lines,
        };
        self.set_grid_style(next, cx);
    }

    /// Cycle the minor pitch through Logix-compatible values (multiples of
    /// the 8-unit snap).
    fn cycle_grid_pitch(&mut self, cx: &mut Context<Self>) {
        const PITCHES: [f32; 4] = [20., 40., 80., 160.];
        let cur = self.grid().pitch;
        let ix = PITCHES.iter().position(|p| (*p - cur).abs() < f32::EPSILON).map_or(0, |p| (p + 1) % PITCHES.len());
        let pitch = PITCHES[ix];
        if self.is_home() {
            self.home_grid.pitch = pitch;
        } else {
            self.circuit.doc.grid.pitch = pitch;
        }
        self.status = format!("Grid pitch: {}", pitch).into();
        cx.notify();
    }

    fn cycle_grid_subdiv(&mut self, cx: &mut Context<Self>) {
        const SUBS: [u32; 4] = [5, 10, 2, 1];
        let cur = self.grid().subdivisions;
        let ix = SUBS.iter().position(|s| *s == cur).map_or(0, |p| (p + 1) % SUBS.len());
        let sub = SUBS[ix];
        if self.is_home() {
            self.home_grid.subdivisions = sub;
        } else {
            self.circuit.doc.grid.subdivisions = sub;
        }
        self.status = format!("Major line every {} cells", sub).into();
        cx.notify();
    }

    fn toggle_axes(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            self.home_grid.axes = !self.home_grid.axes;
        } else {
            self.circuit.doc.grid.axes = !self.circuit.doc.grid.axes;
        }
        self.status = if self.grid().axes { "Origin axes on" } else { "Origin axes off" }.into();
        cx.notify();
    }

    /// Show/hide all annotation shapes (circuit stays untouched).
    fn toggle_annotations(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        self.circuit.doc.visible = !self.circuit.doc.visible;
        self.status = if self.circuit.doc.visible {
            "Annotations shown".into()
        } else {
            "Annotations hidden".into()
        };
        self.mark_dirty();
        cx.notify();
    }

    /// Switch the active canvas tool.
    fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        self.shape_draft = None;
        self.tool = tool;
        self.status = tool.hint().into();
        cx.notify();
    }

    /// Topmost annotation shape at a canvas point (tolerance scales with zoom).
    fn find_shape_at(&self, pos: Point<Pixels>) -> Option<ShapeId> {
        if !self.circuit.doc.visible {
            return None;
        }
        self.circuit.doc.shape_at(f32::from(pos.x), f32::from(pos.y), 6. / self.zoom.max(0.1))
    }

    fn shapes_sorted(&self) -> Vec<Shape> {
        self.circuit.doc.sorted().into_iter().cloned().collect()
    }

    /// Shape geometry after a handle resize: rebuild the kind from the
    /// original geometry and the new pointer position.
    fn handle_resize(orig: &ShapeKind, handle: usize, mx: f32, my: f32) -> Option<ShapeKind> {
        let (x0, y0, x1, y1) = shape_bbox(orig);
        let (mut nx0, mut ny0, mut nx1, mut ny1) = (x0, y0, x1, y1);
        match handle {
            0 | 6 | 7 => nx0 = mx, // W side
            2 | 3 | 4 => nx1 = mx, // E side
            _ => {}
        }
        match handle {
            0 | 1 | 2 => ny0 = my, // N side
            4 | 5 | 6 => ny1 = my, // S side
            _ => {}
        }
        let (lx, rx) = (nx0.min(nx1), nx0.max(nx1));
        let (ty, by) = (ny0.min(ny1), ny0.max(ny1));
        if rx - lx < 4. || by - ty < 4. {
            return None; // don't collapse the shape
        }
        Some(match orig {
            ShapeKind::Rect { .. } => ShapeKind::Rect { x: lx, y: ty, w: rx - lx, h: by - ty },
            ShapeKind::Image { asset, .. } => ShapeKind::Image {
                x: lx,
                y: ty,
                w: rx - lx,
                h: by - ty,
                asset: asset.clone(),
            },
            ShapeKind::Ellipse { .. } => ShapeKind::Ellipse {
                cx: (lx + rx) / 2.,
                cy: (ty + by) / 2.,
                rx: (rx - lx) / 2.,
                ry: (by - ty) / 2.,
            },
            _ => return None,
        })
    }

    /// Pure marquee hit-test for shapes (also used by tests).
    fn marquee_select_shapes_at(
        doc: &DocLayer,
        start: Point<Pixels>,
        cur: Point<Pixels>,
    ) -> HashSet<ShapeId> {
        let (x0, y0, x1, y1) = normalize_rect(start, cur);
        doc.shapes_in_rect(x0, y0, x1, y1).into_iter().collect()
    }

    // -- Style operations on the current shape selection ----------------

    fn shapes_sel_mut(&mut self, f: impl Fn(&mut Shape, ShapeId)) {
        let ids: Vec<ShapeId> = self.selected_shapes.iter().copied().collect();
        for id in ids {
            if let Some(s) = self.circuit.doc.shape_mut(id) {
                f(s, id);
            }
        }
    }

    fn apply_fill(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        self.push_undo();
        self.shapes_sel_mut(|s, _| s.style.fill = color);
        self.mark_dirty();
        cx.notify();
    }

    fn apply_stroke(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        self.push_undo();
        self.shapes_sel_mut(|s, _| {
            if matches!(s.kind, ShapeKind::Text { .. }) {
                s.style.fill = color; // text has no outline; color the glyphs
            } else {
                s.style.stroke = color;
            }
        });
        self.mark_dirty();
        cx.notify();
    }

    fn cycle_stroke_w(&mut self, cx: &mut Context<Self>) {
        const WIDTHS: [f32; 4] = [1., 2., 4., 8.];
        self.push_undo();
        self.shapes_sel_mut(|s, _| {
            let cur = s.style.stroke_w;
            let ix = WIDTHS.iter().position(|w| (*w - cur).abs() < f32::EPSILON).map_or(0, |p| (p + 1) % WIDTHS.len());
            s.style.stroke_w = WIDTHS[ix];
        });
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_dash(&mut self, cx: &mut Context<Self>) {
        self.push_undo();
        self.shapes_sel_mut(|s, _| {
            s.style.dash = match s.style.dash {
                Dash::Solid => Dash::Dashed,
                Dash::Dashed => Dash::Solid,
            }
        });
        self.mark_dirty();
        cx.notify();
    }

    fn cycle_opacity(&mut self, cx: &mut Context<Self>) {
        const LEVELS: [f32; 4] = [1., 0.75, 0.5, 0.25];
        self.push_undo();
        self.shapes_sel_mut(|s, _| {
            let cur = s.style.opacity;
            let ix = LEVELS.iter().position(|o| (*o - cur).abs() < 0.01).map_or(0, |p| (p + 1) % LEVELS.len());
            s.style.opacity = LEVELS[ix];
        });
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_behind(&mut self, cx: &mut Context<Self>) {
        self.push_undo();
        self.shapes_sel_mut(|s, _| s.behind = !s.behind);
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_lock(&mut self, cx: &mut Context<Self>) {
        self.push_undo();
        self.shapes_sel_mut(|s, _| s.locked = !s.locked);
        self.mark_dirty();
        cx.notify();
    }

    fn transform_selection(&mut self, t: fn(&mut DocLayer, ShapeId), cx: &mut Context<Self>) {
        if self.selected_shapes.is_empty() {
            return;
        }
        self.push_undo();
        let ids: Vec<ShapeId> = self.selected_shapes.iter().copied().collect();
        for id in ids {
            t(&mut self.circuit.doc, id);
        }
        self.mark_dirty();
        cx.notify();
    }

    fn z_order_selection(&mut self, front: bool, cx: &mut Context<Self>) {
        if self.selected_shapes.is_empty() {
            return;
        }
        self.push_undo();
        let ids: Vec<ShapeId> = self.selected_shapes.iter().copied().collect();
        if front {
            self.circuit.doc.bring_to_front(&ids);
        } else {
            self.circuit.doc.send_to_back(&ids);
        }
        self.mark_dirty();
        cx.notify();
    }

    // -- Importing images ------------------------------------------------

    /// Pick an image file and enter placement mode.
    fn pick_import_image(&mut self, cx: &mut Context<Self>) {
        self.status = "Choose an image…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Add Image to Document".into()),
                })
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                },
                Err(_) => None,
            };
            let Some(path) = picked else {
                let _ = this.update(cx, |a, cx| {
                    a.status = "Import cancelled".into();
                    cx.notify();
                });
                return;
            };
            let result = this.update(cx, |a, cx| a.load_image_asset(&path, cx));
            if let Err(e) = result {
                let _ = this.update(cx, |a, _cx| {
                    a.status = format!("Couldn't add image: {e}").into();
                });
            }
        })
        .detach();
    }

    /// Read + validate an image file and arm placement mode.
    fn load_image_asset(&mut self, path: &PathBuf, cx: &mut Context<Self>) -> Result<(), String> {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        if data.len() > 4 * 1024 * 1024 {
            return Err("file is larger than 4 MB".into());
        }
        let fmt = detect_image_format(&data).ok_or("unsupported image format")?;
        let (w, h) = image_dims(&data).ok_or("couldn't read image dimensions")?;
        let ext = match fmt {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Webp => "webp",
            ImageFormat::Gif => "gif",
            ImageFormat::Bmp => "bmp",
            // SVGs are rasterized to PNG at import time.
            _ => "png",
        };
        let asset = Arc::new(ImageAsset { data, fmt: ext.to_string() });
        // Scale to fit a comfortable placing box (canvas units ≈ px @ 1:1).
        let max_edge = 480.;
        let scale = (max_edge / w.max(1.)).min(max_edge / h.max(1.)).min(1.);
        self.place_asset = Some((asset, w * scale, h * scale));
        self.place_pos = None;
        self.status = "Click to place the image · Esc cancels".into();
        cx.notify();
        Ok(())
    }

    /// Pick an SVG file, rasterize it, and enter placement mode.
    fn pick_import_svg(&mut self, cx: &mut Context<Self>) {
        self.status = "Choose an SVG…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Add SVG to Document".into()),
                })
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                },
                Err(_) => None,
            };
            let Some(path) = picked else {
                let _ = this.update(cx, |a, cx| {
                    a.status = "Import cancelled".into();
                    cx.notify();
                });
                return;
            };
            let result = this.update(cx, |a, cx| a.load_svg_asset(&path, cx));
            if let Err(e) = result {
                let _ = this.update(cx, |a, _cx| {
                    a.status = format!("Couldn't add SVG: {e}").into();
                });
            }
        })
        .detach();
    }

    /// Rasterize an SVG (4× bake for zoom sharpness) and arm placement.
    fn load_svg_asset(&mut self, path: &PathBuf, cx: &mut Context<Self>) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err("file is larger than 4 MB".into());
        }
        let (png, w, h) = rasterize_svg(&bytes)?;
        let asset = Arc::new(ImageAsset { data: png, fmt: "png".into() });
        let max_edge = 480.;
        let scale = (max_edge / w.max(1.)).min(max_edge / h.max(1.)).min(1.);
        self.place_asset = Some((asset, w * scale, h * scale));
        self.place_pos = None;
        self.status = "Click to place the graphic · Esc cancels".into();
        cx.notify();
        Ok(())
    }

    /// Drop the armed image asset at a canvas position.
    fn place_image_at(&mut self, c: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((asset, w, h)) = self.place_asset.take() else { return };
        let x = self.snap_v(f32::from(c.x) - w / 2.);
        let y = self.snap_v(f32::from(c.y) - h / 2.);
        self.push_undo();
        let id = self.circuit.doc.add(
            ShapeKind::Image { x, y, w, h, asset },
            ShapeStyle::default(),
            false,
        );
        self.selected.clear();
        self.selected_shapes = HashSet::from([id]);
        self.place_pos = None;
        self.status = "Image placed — drag to move, handles resize".into();
        self.mark_dirty();
        cx.notify();
    }

    // -- Shape editing ----------------------------------------------------

    /// Insert a finished shape from the active draft.
    fn finish_draft(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.shape_draft.take() else { return };
        if self.is_home() {
            return;
        }
        match draft.finish(self.snap_enabled) {
            Some(kind) => {
                self.push_undo();
                let id = self.circuit.doc.add(kind, ShapeStyle::default(), false);
                self.selected.clear();
                self.selected_shapes = HashSet::from([id]);
                self.status = "Shape added — drag to move, style panel to restyle".into();
                self.mark_dirty();
            }
            None => {
                self.status = "Too small — nothing added".into();
            }
        }
        cx.notify();
    }

    /// Add a text shape (prompt flow). Geometry is finalized on confirm.
    fn add_text_shape(&mut self, at: (f32, f32), text: &str, cx: &mut Context<Self>) {
        if self.is_home() || text.trim().is_empty() {
            return;
        }
        self.push_undo();
        let id = self.circuit.doc.add(
            ShapeKind::Text {
                x: self.snap_v(at.0),
                y: self.snap_v(at.1),
                text: text.trim().to_string(),
                size: 18.,
            },
            ShapeStyle::default(),
            false,
        );
        self.selected.clear();
        self.selected_shapes = HashSet::from([id]);
        self.status = "Text added — drag to move, right-click to edit".into();
        self.mark_dirty();
        cx.notify();
    }

    /// Delete the selected shapes (part of the Delete action).
    fn delete_selected_shapes(&mut self, cx: &mut Context<Self>) {
        if self.is_home() || self.selected_shapes.is_empty() {
            return;
        }
        self.push_undo();
        let ids: Vec<ShapeId> = self.selected_shapes.iter().copied().collect();
        for id in ids {
            self.circuit.doc.remove(id);
        }
        self.selected_shapes.clear();
        self.status = "Deleted".into();
        self.mark_dirty();
        cx.notify();
    }

    /// Duplicate the selected shapes, offset down-right, on top.
    fn duplicate_selected_shapes(&mut self, cx: &mut Context<Self>) {
        if self.is_home() || self.selected_shapes.is_empty() {
            return;
        }
        let ids: HashSet<ShapeId> = self.selected_shapes.iter().copied().collect();
        let shapes = self.circuit.doc.copy_shapes(&ids);
        if shapes.is_empty() {
            return;
        }
        self.push_undo();
        let new_ids = self.circuit.doc.paste_shapes(&shapes, 32., 32.);
        self.selected_shapes = new_ids.into_iter().collect();
        self.status = format!("Duplicated {} shape(s)", shapes.len()).into();
        self.mark_dirty();
        cx.notify();
    }

    /// Clear shape selection state (used by canvas interactions).
    fn clear_shape_state(&mut self) {
        self.shape_draft = None;
        self.shape_drag = None;
        self.handle_drag = None;
        self.vertex_drag = None;
        self.place_asset = None;
        self.place_pos = None;
    }

    // ------------------------------------------------------------------
    // Canvas interactions
    // ------------------------------------------------------------------

    fn canvas_mouse_down(&mut self, ev: &MouseDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.context_menu = None;
        self.search_focus = None;
        self.samples_open = false;
        if self.is_home() {
            cx.notify();
            return;
        }
        let Some(c) = self.to_canvas(ev.position) else {
            return;
        };
        let cc = (f32::from(c.x), f32::from(c.y));
        match ev.button {
            MouseButton::Right => {
                // Drawing gets first dibs: right-click backs out of it.
                if self.shape_draft.take().is_some() {
                    self.status = "Drawing cancelled".into();
                    cx.notify();
                } else if self.place_asset.take().is_some() {
                    self.status = "Image placement cancelled".into();
                    cx.notify();
                } else if self.pending_from.is_some() {
                    // Right-click cancels a pending wire.
                    self.pending_from = None;
                    self.status = "Wire cancelled".into();
                    cx.notify();
                } else {
                    // Right-drag pans; a plain right-click opens the menu on release.
                    self.panning_from = Some(ev.position);
                    self.panning_start_pan = self.pan;
                    self.right_down_at = Some(ev.position);
                }
            }
            MouseButton::Left => {
                if self.place_asset.is_some() {
                    self.place_image_at(c, cx);
                } else if self.pending_from.is_some() {
                    self.pending_from = None;
                    self.status = "Wire cancelled".into();
                    cx.notify();
                } else if self.tool != Tool::Select {
                    self.start_draft(cc, ev.click_count, cx);
                } else if let Some(id) = self.find_shape_at(c) {
                    self.begin_shape_interaction(id, c, ev.modifiers.control, cx);
                } else {
                    // Left-drag on empty space is a marquee selection.
                    self.marquee = Some((c, c));
                }
            }
            _ => {}
        }
    }

    /// Begin a shape draft with the active tool (or add a polygon vertex /
    /// close on double-click).
    fn start_draft(&mut self, cc: (f32, f32), click_count: usize, cx: &mut Context<Self>) {
        if self.tool == Tool::Polygon && click_count >= 2 {
            // Double-click closes the polygon.
            self.finish_draft(cx);
            return;
        }
        // Click-click mode: a second press finalizes the pending draft.
        let rect_pending = self.shape_draft.as_ref().map_or(false, |d| d.kind == DraftKind::Rect);
        let ellipse_pending = self.shape_draft.as_ref().map_or(false, |d| d.kind == DraftKind::Ellipse);
        let tri_pending = self.shape_draft.as_ref().map_or(false, |d| d.kind == DraftKind::Triangle);
        match self.tool {
            Tool::Rect => {
                if rect_pending {
                    self.finish_draft(cx);
                } else {
                    self.shape_draft = Some(ShapeDraft::new(DraftKind::Rect, cc));
                }
            }
            Tool::Ellipse => {
                if ellipse_pending {
                    self.finish_draft(cx);
                } else {
                    self.shape_draft = Some(ShapeDraft::new(DraftKind::Ellipse, cc));
                }
            }
            Tool::Triangle => {
                if tri_pending {
                    self.finish_draft(cx);
                } else {
                    self.shape_draft = Some(ShapeDraft::new(DraftKind::Triangle, cc));
                }
            }
            Tool::Pencil => self.shape_draft = Some(ShapeDraft::new(DraftKind::Pencil, cc)),
            Tool::Polygon => match &mut self.shape_draft {
                Some(d) if d.kind == DraftKind::Polygon => {
                    d.pts.push(cc);
                    d.cur = cc;
                }
                _ => self.shape_draft = Some(ShapeDraft::new(DraftKind::Polygon, cc)),
            },
            Tool::Text => {
                self.prompt = Some(TextPrompt {
                    title: "Add Text".into(),
                    label: "TEXT".into(),
                    value: String::new(),
                    action: PromptAction::ShapeText { at: cc },
                });
            }
            Tool::Select => {}
        }
        cx.notify();
    }

    /// Start moving/resizing the shape under the pointer.
    fn begin_shape_interaction(&mut self, id: ShapeId, c: Point<Pixels>, ctrl: bool, cx: &mut Context<Self>) {
        let single = self.selected_shapes.len() == 1 && self.selected_shapes.contains(&id);
        if single && !ctrl {
            if let Some(h) = self.handle_at(id, c) {
                if let Some(orig) = self.circuit.doc.shape(id).map(|s| s.kind.clone()) {
                    self.handle_drag = Some(HandleDrag { id, handle: h, orig });
                    cx.notify();
                    return;
                }
            }
            if let Some(v) = self.vertex_at(id, c) {
                self.vertex_drag = Some(v);
                cx.notify();
                return;
            }
        }
        if ctrl {
            if self.selected_shapes.contains(&id) {
                self.selected_shapes.remove(&id);
            } else {
                self.selected_shapes.insert(id);
            }
            self.status = format!("{} selected", self.selected_shapes.len()).into();
            cx.notify();
            return;
        }
        if !self.selected_shapes.contains(&id) {
            self.selected.clear();
            self.selected_shapes = HashSet::from([id]);
        }
        let origins = self
            .circuit
            .doc
            .shapes
            .iter()
            .filter(|s| self.selected_shapes.contains(&s.id))
            .cloned()
            .collect();
        // Undo snapshot is pushed on the first real move, like component drags.
        self.shape_drag = Some(ShapeDrag {
            down: (f32::from(c.x), f32::from(c.y)),
            origins,
            undo_committed: false,
        });
        cx.notify();
    }

    /// Resize handle index under the pointer for the single selected shape.
    fn handle_at(&self, id: ShapeId, c: Point<Pixels>) -> Option<usize> {
        let s = self.circuit.doc.shape(id)?;
        if s.locked || !matches!(s.kind, ShapeKind::Rect { .. } | ShapeKind::Ellipse { .. } | ShapeKind::Image { .. }) {
            return None;
        }
        let (x0, y0, x1, y1) = shape_bbox(&s.kind);
        let w = x1 - x0;
        let h = y1 - y0;
        let hit = 8. / self.zoom.max(0.1);
        for (ix, (fx, fy)) in HANDLES.iter().enumerate() {
            let hx = x0 + fx * w;
            let hy = y0 + fy * h;
            if (f32::from(c.x) - hx).abs() <= hit && (f32::from(c.y) - hy).abs() <= hit {
                return Some(ix);
            }
        }
        None
    }

    /// Vertex index under the pointer for the single selected polygon/freehand.
    fn vertex_at(&self, id: ShapeId, c: Point<Pixels>) -> Option<VertexDrag> {
        let s = self.circuit.doc.shape(id)?;
        if s.locked {
            return None;
        }
        let points: &Vec<(f32, f32)> = match &s.kind {
            ShapeKind::Polygon { points } | ShapeKind::Freehand { points } => points,
            _ => return None,
        };
        let hit = 7. / self.zoom.max(0.1);
        for (ix, (vx, vy)) in points.iter().enumerate() {
            if (f32::from(c.x) - vx).abs() <= hit && (f32::from(c.y) - vy).abs() <= hit {
                return Some(VertexDrag { id, ix });
            }
        }
        None
    }

    fn canvas_mouse_move(&mut self, ev: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        // Nothing to track while idling — avoid triggering redraws on hover.
        if self.dragging.is_none()
            && self.panning_from.is_none()
            && self.pending_from.is_none()
            && self.marquee.is_none()
            && self.shape_draft.is_none()
            && self.shape_drag.is_none()
            && self.handle_drag.is_none()
            && self.vertex_drag.is_none()
            && self.place_asset.is_none()
        {
            return;
        }
        let Some(c) = self.to_canvas(ev.position) else {
            return;
        };
        let cc = (f32::from(c.x), f32::from(c.y));

        if self.place_asset.is_some() {
            self.place_pos = Some(cc);
            cx.notify();
            return;
        }

        let interactive = self.dragging.is_some()
            || self.panning_from.is_some()
            || self.marquee.is_some()
            || self.shape_drag.is_some()
            || self.handle_drag.is_some()
            || self.vertex_drag.is_some();
        if interactive {
            // Throttle redraws during drags to ~60fps even under high event rates.
            let now = std::time::Instant::now();
            if now.duration_since(self.last_notify).as_millis() < 12 {
                return;
            }
            self.last_notify = now;
        }

        let need_drag_undo = match &self.dragging {
            Some(d) => {
                let dx = f32::from(c.x - d.down.x);
                let dy = f32::from(c.y - d.down.y);
                !d.undo_committed && (dx * dx + dy * dy).sqrt() >= 5. / self.zoom.max(0.1)
            }
            None => match &self.shape_drag {
                Some(d) => {
                    let dx = cc.0 - d.down.0;
                    let dy = cc.1 - d.down.1;
                    !d.undo_committed && (dx * dx + dy * dy).sqrt() >= 5. / self.zoom.max(0.1)
                }
                None => false,
            },
        };
        if need_drag_undo {
            self.push_undo();
            if let Some(d) = self.dragging.as_mut() {
                d.undo_committed = true;
            }
            if let Some(d) = self.shape_drag.as_mut() {
                d.undo_committed = true;
            }
        }
        if let Some(d) = self.shape_drag.as_mut() {
            let dx = cc.0 - d.down.0;
            let dy = cc.1 - d.down.1;
            let (snap_dx, snap_dy) = if self.snap_enabled {
                let nx = Self::snap(d.down.0 + dx);
                let ny = Self::snap(d.down.1 + dy);
                (nx - d.down.0, ny - d.down.1)
            } else {
                (dx, dy)
            };
            // Rebuild every dragged shape from its press-time geometry.
            for orig in &d.origins.clone() {
                let id = orig.id;
                if let Some(s) = self.circuit.doc.shape_mut(id) {
                    s.kind = orig.kind.clone();
                }
            }
            for orig in &d.origins {
                self.circuit.doc.translate(orig.id, snap_dx, snap_dy);
            }
        } else if let Some(hd) = self.handle_drag.as_ref() {
            let (hid, hhandle) = (hd.id, hd.handle);
            let orig = hd.orig.clone();
            if let Some(kind) = Self::handle_resize(&orig, hhandle, cc.0, cc.1) {
                if let Some(s) = self.circuit.doc.shape_mut(hid) {
                    s.kind = kind;
                }
            }
        } else if let Some(vd) = self.vertex_drag {
            let nx = if self.snap_enabled { Self::snap(cc.0) } else { cc.0 };
            let ny = if self.snap_enabled { Self::snap(cc.1) } else { cc.1 };
            if let Some(s) = self.circuit.doc.shape_mut(vd.id) {
                if let Some(points) = match &mut s.kind {
                    ShapeKind::Polygon { points } | ShapeKind::Freehand { points } => Some(points),
                    _ => None,
                } {
                    if let Some(p) = points.get_mut(vd.ix) {
                        *p = (nx, ny);
                    }
                }
            }
        } else if let Some(d) = self.shape_draft.as_mut() {
            if ev.pressed_button == Some(MouseButton::Left) {
                d.dragged = true;
            }
            match d.kind {
                DraftKind::Pencil => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        if let Some(last) = d.pts.last() {
                            let dist = ((cc.0 - last.0).powi(2) + (cc.1 - last.1).powi(2)).sqrt();
                            if dist >= 3. / self.zoom.max(0.1) {
                                d.pts.push(cc);
                            }
                        }
                    }
                }
                _ => d.cur = cc,
            }
        } else if let Some(d) = self.dragging.as_mut() {
            let dx = f32::from(c.x - d.down.x);
            let dy = f32::from(c.y - d.down.y);
            // Commit the undo snapshot on the first real move (not a click).
            let snap_on = self.snap_enabled;
            for (id, origin) in d.origins.clone() {
                let raw_x = f32::from(origin.x) + dx;
                let raw_y = f32::from(origin.y) + dy;
                let nx = if snap_on { Self::snap(raw_x) } else { raw_x };
                let ny = if snap_on { Self::snap(raw_y) } else { raw_y };
                if let Some(comp) = self.circuit.components.get_mut(&id) {
                    comp.x = nx.clamp(-8000., 8000.);
                    comp.y = ny.clamp(-8000., 8000.);
                }
            }
        } else if let Some(start_pos) = self.panning_from {
            // Pan 1:1 in screen pixels — completely independent of zoom.
            let dx = f32::from(ev.position.x - start_pos.x);
            let dy = f32::from(ev.position.y - start_pos.y);
            self.pan.x = px((f32::from(self.panning_start_pan.x) + dx).clamp(-8000., 8000.));
            self.pan.y = px((f32::from(self.panning_start_pan.y) + dy).clamp(-8000., 8000.));
        } else if self.marquee.is_some() {
            // Live marquee selection (components and shapes).
            self.marquee = Some((self.marquee.unwrap().0, c));
            self.selected = self.marquee_select(c);
            self.selected_shapes = Self::marquee_select_shapes_at(&self.circuit.doc, self.marquee.unwrap().0, c);
        } else if self.pending_from.is_some() {
            self.pending_end = c;
        }
        cx.notify();
    }

    /// Topmost component whose body contains a canvas point, if any.
    fn comp_at(&self, pos: Point<Pixels>) -> Option<CompId> {
        // Later components paint on top.
        let mut found = None;
        for c in self.circuit.components.values() {
            let (w, h) = c.size();
            if f32::from(pos.x) >= c.x
                && f32::from(pos.x) <= c.x + w
                && f32::from(pos.y) >= c.y
                && f32::from(pos.y) <= c.y + h
            {
                found = Some(c.id);
            }
        }
        found
    }

    /// True when placing `def` here would create an IC containment loop:
    /// the IC already (transitively) contains the document being edited.
    pub fn would_create_loop(&self, def: &IcDef) -> bool {
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        if tab.format != DocFormat::Ic {
            return false;
        }
        def.inner.transitive_ic_ids().contains(&tab.doc_id)
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        self.selected = self.circuit.components.keys().copied().collect();
        self.selected_shapes = self.circuit.doc.shapes.iter().map(|s| s.id).collect();
        let n = self.selected.len() + self.selected_shapes.len();
        self.status = format!("{} selected", n).into();
        cx.notify();
    }

    fn do_copy(&mut self, cx: &mut Context<Self>) {
        if self.is_home() || (self.selected.is_empty() && self.selected_shapes.is_empty()) {
            return;
        }
        let mut payload = self.circuit.copy_selection(&self.selected);
        payload.shapes = self.circuit.doc.copy_shapes(&self.selected_shapes);
        self.clipboard = Some(payload);
        self.paste_count = 0;
        let n = self.selected.len() + self.selected_shapes.len();
        self.status = format!("Copied {} item(s)", n).into();
        cx.notify();
    }

    fn do_cut(&mut self, cx: &mut Context<Self>) {
        if self.is_home() || (self.selected.is_empty() && self.selected_shapes.is_empty()) {
            return;
        }
        let mut payload = self.circuit.copy_selection(&self.selected);
        payload.shapes = self.circuit.doc.copy_shapes(&self.selected_shapes);
        self.clipboard = Some(payload);
        self.paste_count = 0;
        self.push_undo();
        let ids: Vec<CompId> = self.selected.iter().copied().collect();
        for id in &ids {
            self.circuit.remove_comp(*id);
            if self.pending_from.map(|p| p.comp) == Some(*id) {
                self.pending_from = None;
            }
        }
        let shape_ids: Vec<ShapeId> = self.selected_shapes.iter().copied().collect();
        for id in shape_ids {
            self.circuit.doc.remove(id);
        }
        self.selected.clear();
        self.selected_shapes.clear();
        self.mark_dirty();
        self.status = "Cut".into();
        self.settle_now(cx);
    }

    fn do_paste(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        let Some(payload) = self.clipboard.clone() else {
            self.status = "Clipboard is empty".into();
            cx.notify();
            return;
        };
        if payload.components.is_empty() && payload.shapes.is_empty() {
            self.status = "Clipboard is empty".into();
            cx.notify();
            return;
        }
        self.paste_count += 1;
        let d = 32. * self.paste_count.min(8) as f32;
        self.push_undo();
        let new_ids = self.circuit.paste_payload(&payload, d, d);
        let new_shapes = self.circuit.doc.paste_shapes(&payload.shapes, d, d);
        self.selected = new_ids.into_iter().collect();
        self.selected_shapes = new_shapes.into_iter().collect();
        project::refresh_instances(&mut self.circuit, &self.ic_lib);
        self.mark_dirty();
        let n = self.selected.len() + self.selected_shapes.len();
        self.status = format!("Pasted {} item(s)", n).into();
        self.settle_now(cx);
    }

    /// Components whose bodies intersect the marquee rect ending at `cur`.
    /// The rect starts where the drag began.
    fn marquee_select(&self, cur: Point<Pixels>) -> HashSet<CompId> {
        let Some((start, _)) = self.marquee else {
            return HashSet::new();
        };
        Self::marquee_select_at(&self.circuit, start, cur)
    }

    /// Pure marquee hit-test (also used by tests).
    pub fn marquee_select_at(
        circuit: &Circuit,
        start: Point<Pixels>,
        cur: Point<Pixels>,
    ) -> HashSet<CompId> {
        let (x0, y0, x1, y1) = normalize_rect(start, cur);
        circuit
            .components
            .values()
            .filter(|c| {
                let (w, h) = c.size();
                rects_overlap(c.x, c.y, c.x + w, c.y + h, x0, y0, x1, y1)
            })
            .map(|c| c.id)
            .collect()
    }

    /// Bank cell index at a canvas position, if inside the cell strip.
    fn bank_cell_at(comp: &Component, pos: Point<Pixels>) -> Option<usize> {
        if !matches!(comp.kind, Kind::SwitchBank | Kind::BtnBank) {
            return None;
        }
        let w = comp.data_w.max(1) as usize;
        let (bw, _) = comp.size();
        let lx = f32::from(pos.x) - comp.x;
        if lx < 8. || lx > bw - 8. {
            return None;
        }
        let ix = ((lx - 8.) / (bw - 16.) * w as f32).floor() as usize;
        if ix < w { Some(ix) } else { None }
    }

    /// Keypad key index at a canvas position, if inside the key grid.
    fn keypad_cell_at(comp: &Component, pos: Point<Pixels>) -> Option<usize> {
        if comp.kind != Kind::Keypad {
            return None;
        }
        let cols = comp.data_w.max(1) as usize;
        let rows = comp.data_h.max(1) as usize;
        let lx = f32::from(pos.x) - comp.x - 8.;
        let ly = f32::from(pos.y) - comp.y - 22.;
        if lx < 0. || ly < 0. {
            return None;
        }
        let col = (lx / 34.) as usize;
        let row = (ly / 34.) as usize;
        if col < cols && row < rows {
            Some(row * cols + col)
        } else {
            None
        }
    }

    fn canvas_mouse_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        match ev.button {
            MouseButton::Right => {
                self.panning_from = None;
                // Plain right-click (no pan) opens the context menu.
                let moved = self.right_down_at.map(|down| {
                    let dx = f32::from(ev.position.x - down.x);
                    let dy = f32::from(ev.position.y - down.y);
                    (dx * dx + dy * dy).sqrt()
                }).unwrap_or(f32::MAX);
                self.right_down_at = None;
                if moved < 5. {
                    self.open_context_menu(ev.position, cx);
                } else {
                    cx.notify();
                }
                return;
            }
            MouseButton::Left => {}
            _ => return,
        }
        if let Some(_hd) = self.handle_drag.take() {
            self.mark_dirty();
        } else if self.vertex_drag.take().is_some() {
            self.mark_dirty();
        } else if let Some(sd) = self.shape_drag.take() {
            if let Some(c) = self.to_canvas(ev.position) {
                // A click = press and release within a few screen pixels.
                let moved = ((f32::from(c.x) - sd.down.0).powi(2) + (f32::from(c.y) - sd.down.1).powi(2)).sqrt();
                if moved >= 5. / self.zoom.max(0.1) {
                    // An actual drag-move: the document changed.
                    self.mark_dirty();
                }
            }
        } else if self.shape_draft.as_ref().map_or(false, |d| d.kind != DraftKind::Polygon) {
            // Drag-drawn drafts (rect / ellipse / triangle) finish on a drag
            // release; a plain click keeps the draft for click-click mode.
            // Pencil always finishes (points only accumulate while pressed).
            if self.shape_draft.as_ref().map_or(false, |d| d.dragged || d.kind == DraftKind::Pencil) {
                self.finish_draft(cx);
            }
        } else if let Some(d) = self.dragging.take() {
            if let Some(c) = self.to_canvas(ev.position) {
                // A click = press and release within a few screen pixels.
                let moved = (f32::from(c.x - d.down.x).powi(2) + f32::from(c.y - d.down.y).powi(2)).sqrt();
                if moved < 5. / self.zoom.max(0.1) {
                    // Click on a component: toggle inputs/clocks.
                    if let Some(&grabbed) = d.ids.first() {
                        let kind = self
                            .circuit
                            .components
                            .get(&grabbed)
                            .map(|c| c.kind)
                            .unwrap_or(Kind::Led);
                        match kind {
                            Kind::Input => {
                                self.circuit.toggle_input(grabbed);
                                self.status = "Input toggled".into();
                                self.mark_dirty();
                                self.settle_now(cx);
                            }
                            Kind::Clock => {
                                self.circuit.cycle_clock_period(grabbed);
                                let us = self
                                    .circuit
                                    .components
                                    .get(&grabbed)
                                    .map(|c| {
                                        if c.period_us > 0 {
                                            c.period_us
                                        } else {
                                            c.period_ms.max(1) * 1000
                                        }
                                    })
                                    .unwrap_or(500_000);
                                self.status = format!("Clock period: {}", fmt_period_us(us)).into();
                                self.mark_dirty();
                            }
                            Kind::Step => {
                                // Arm a one-tick pulse; it fires on the next
                                // sim tick. No settle here — settling would
                                // consume the pulse invisibly.
                                if let Some(comp) =
                                    self.circuit.components.get_mut(&grabbed)
                                {
                                    comp.acc_ms = 1;
                                }
                                self.status = "STEP armed — fires on the next tick".into();
                                self.mark_dirty();
                            }
                            Kind::SwitchBank => {
                                let cell = self
                                    .circuit
                                    .components
                                    .get(&grabbed)
                                    .and_then(|comp| Self::bank_cell_at(comp, c));
                                if let Some(ix) = cell {
                                    self.push_undo();
                                    if let Some(comp) =
                                        self.circuit.components.get_mut(&grabbed)
                                    {
                                        if ix < comp.sbits.len() {
                                            comp.sbits[ix] = !comp.sbits[ix];
                                        }
                                    }
                                    self.status =
                                        format!("Switch {} toggled", ix + 1).into();
                                    self.mark_dirty();
                                    self.settle_now(cx);
                                }
                            }
                            _ => {}
                        }
                    }
                } else {
                    // An actual drag-move: the document changed.
                    self.mark_dirty();
                }
            }
            // Momentary parts: releasing the mouse always drops the held
            // state, whether it was a click or the end of a drag-press.
            // (Clearing lived in the click branch only, so press-drag-release
            // left Button/BtnBank/Keypad stuck on.)
            let mut touched = false;
            for id in &d.ids {
                if let Some(comp) = self.circuit.components.get_mut(id) {
                    match comp.kind {
                        Kind::Button => {
                            if comp.state || comp.out {
                                comp.state = false;
                                comp.out = false;
                                touched = true;
                            }
                        }
                        Kind::BtnBank => {
                            for b in comp.sbits.iter_mut() {
                                touched |= *b;
                                *b = false;
                            }
                        }
                        Kind::Keypad => {
                            if comp.pressed != 0 {
                                comp.pressed = 0;
                                touched = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if touched {
                self.mark_dirty();
            }
        } else if let Some((start, _)) = self.marquee.take() {
            // Marquee finished on release (selection was updated live).
            if let Some(c) = self.to_canvas(ev.position) {
                self.selected = Self::marquee_select_at(&self.circuit, start, c);
                self.selected_shapes = Self::marquee_select_shapes_at(&self.circuit.doc, start, c);
            }
            let n = self.selected.len() + self.selected_shapes.len();
            self.status = if n == 0 {
                "Selection cleared".into()
            } else {
                format!("{} selected", n).into()
            };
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
                            let pre = self.circuit.clone();
                            let bus = self.circuit.bus_port_of(from).is_some()
                                && self.circuit.bus_port_of(to).is_some();
                            let result = if bus {
                                self.circuit
                                    .connect_bus(from, to)
                                    .map(|n| format!("Wired bus ({} wires)", n))
                            } else {
                                self.circuit.connect(from, to).map(|_| "Wire connected".into())
                            };
                            match result {
                                Ok(msg) => {
                                    self.undo_stack.push(pre);
                                    if self.undo_stack.len() > Self::UNDO_CAP {
                                        self.undo_stack.remove(0);
                                    }
                                    self.redo_stack.clear();
                                    self.pending_from = None;
                                    self.status = msg.into();
                                    self.mark_dirty();
                                    self.settle_now(cx);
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

    fn component_mouse_down(&mut self, id: CompId, pos: Point<Pixels>, ctrl: bool, cx: &mut Context<Self>) {
        // Drawing tools and image placement let clicks fall through to the
        // canvas — components must not swallow them (same rule as the
        // right-click context menu gotcha).
        if self.tool != Tool::Select || self.place_asset.is_some() {
            return;
        }
        let Some(c) = self.to_canvas(pos) else {
            return;
        };
        self.search_focus = None;
        self.context_menu = None;
        self.open_menu = None;
        // Ctrl+click toggles membership without starting a drag.
        if ctrl {
            if self.selected.contains(&id) {
                self.selected.remove(&id);
                self.status = format!("{} selected", self.selected.len()).into();
            } else {
                self.selected.insert(id);
                self.status = format!("{} selected", self.selected.len()).into();
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        // Plain click: select only this one, unless it's already part of a
        // group (then the whole group moves together).
        if !self.selected.contains(&id) {
            self.selected.clear();
            self.selected.insert(id);
        }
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
            // Momentary bank cell: pressing latches that bit until release.
            // Keypad: pressing records the held key until release.
            let mut touched = false;
            if comp.kind == Kind::BtnBank {
                if let Some(cell) = Self::bank_cell_at(comp, c) {
                    if cell < comp.sbits.len() {
                        comp.sbits[cell] = true;
                        touched = true;
                    }
                }
            } else if comp.kind == Kind::Keypad {
                if let Some(cell) = Self::keypad_cell_at(comp, c) {
                    comp.pressed = cell + 1;
                    touched = true;
                }
            }
            let mut origins = std::collections::HashMap::new();
            for &mid in &self.selected.clone() {
                if let Some(m) = self.circuit.components.get(&mid) {
                    origins.insert(mid, point(px(m.x), px(m.y)));
                }
            }
            // Undo snapshot is pushed on the first real move (see
            // canvas_mouse_move), so plain clicks don't pollute history.
            self.dragging = Some(DragState {
                ids: self.selected.iter().copied().collect(),
                down: c,
                origins,
                undo_committed: false,
            });
            if touched {
                self.mark_dirty();
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pin_clicked(&mut self, pref: PinRef, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(c) = self.to_canvas(pos) else {
            return;
        };
        self.search_focus = None;
        self.context_menu = None;
        self.samples_open = false;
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
        // Snapshot BEFORE mutating so undo restores the pre-wire state.
        // Bus ports on both ends wire the whole bundle in one undo step.
        let pre = self.circuit.clone();
        let bus = self.circuit.bus_port_of(from).is_some()
            && self.circuit.bus_port_of(to).is_some();
        let result = if bus {
            self.circuit
                .connect_bus(from, to)
                .map(|n| format!("Wired bus ({} wires)", n))
        } else {
            self.circuit.connect(from, to).map(|_| "Wire connected".into())
        };
        match result {
            Ok(msg) => {
                self.undo_stack.push(pre);
                if self.undo_stack.len() > Self::UNDO_CAP {
                    self.undo_stack.remove(0);
                }
                self.redo_stack.clear();
                self.pending_from = None;
                self.status = msg.into();
                self.mark_dirty();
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
        self.push_undo();
        self.remove_component_nosel(id, cx);
        self.selected.remove(&id);
        self.status = "Component deleted".into();
        self.mark_dirty();
        cx.notify();
    }

    fn delete_selected(&mut self, _: &DeleteSelection, _w: &mut Window, cx: &mut Context<Self>) {
        self.delete_selected_now(cx);
    }

    fn copy_selection(&mut self, _: &CopySelection, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_copy(cx);
    }

    fn cut_selection(&mut self, _: &CutSelection, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_cut(cx);
    }

    fn paste_selection(&mut self, _: &PasteSelection, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_paste(cx);
    }

    fn select_all_action(&mut self, _: &SelectAll, _w: &mut Window, cx: &mut Context<Self>) {
        self.select_all(cx);
    }

    fn convert_selection(&mut self, _: &ConvertSelection, _w: &mut Window, cx: &mut Context<Self>) {
        self.open_convert_dialog(cx);
    }

    fn step_once(&mut self, _: &StepOnce, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_step_once(cx);
    }

    fn undo_edit(&mut self, _: &UndoEdit, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_undo(cx);
    }

    fn redo_edit(&mut self, _: &RedoEdit, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_redo(cx);
    }

    fn toggle_palette(&mut self, _: &TogglePalette, _w: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.palette = None;
        } else {
            self.palette = Some(PaletteState { query: String::new(), selected: 0 });
            self.open_menu = None;
            self.context_menu = None;
        }
        cx.notify();
    }

    fn export_svg(&mut self, _: &ExportSvg, _w: &mut Window, cx: &mut Context<Self>) {
        self.pick_export_svg(cx);
    }

    fn import_lic(&mut self, _: &ImportLic, _w: &mut Window, cx: &mut Context<Self>) {
        self.pick_import_lic(cx);
    }

    fn export_lic(&mut self, _: &ExportLic, _w: &mut Window, cx: &mut Context<Self>) {
        self.pick_export_lic(cx);
    }

    fn open_shortcuts(&mut self, _: &OpenShortcuts, _w: &mut Window, cx: &mut Context<Self>) {
        self.shortcuts_open = true;
        cx.notify();
    }

    fn open_settings(&mut self, _: &OpenSettings, _w: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = true;
        cx.notify();
    }

    fn cancel_pending(&mut self, _: &CancelPending, _w: &mut Window, cx: &mut Context<Self>) {        // Esc cascade: finish/cancel the drawing state first, then the
        // overlays and selection.
        if let Some(d) = self.shape_draft.as_ref() {
            if d.kind == DraftKind::Polygon && d.pts.len() > 1 {
                // Back out the last polygon vertex.
                if let Some(d) = self.shape_draft.as_mut() {
                    d.pts.pop();
                    if let Some(last) = d.pts.last() {
                        d.cur = *last;
                    }
                }
                self.status = "Vertex removed".into();
                cx.notify();
                return;
            }
            self.shape_draft = None;
            self.status = "Drawing cancelled".into();
            cx.notify();
            return;
        }
        if self.tool != Tool::Select {
            self.set_tool(Tool::Select, cx);
            return;
        }
        if self.place_asset.take().is_some() {
            self.place_pos = None;
            self.status = "Image placement cancelled".into();
            cx.notify();
            return;
        }
        self.pending_from = None;
        self.selected.clear();
        self.selected_shapes.clear();
        self.marquee = None;
        self.context_menu = None;
        self.palette = None;
        self.shortcuts_open = false;
        self.settings_open = false;
        cx.notify();
    }

    fn duplicate_selected(
        &mut self,
        _: &DuplicateSelection,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.duplicate_selected_now(cx);
    }

    // Document tool / import actions.
    fn tool_pencil(&mut self, _: &ToolPencil, _w: &mut Window, cx: &mut Context<Self>) {
        self.set_tool(Tool::Pencil, cx);
    }
    fn tool_text(&mut self, _: &ToolText, _w: &mut Window, cx: &mut Context<Self>) {
        self.set_tool(Tool::Text, cx);
    }
    fn tool_rect(&mut self, _: &ToolRect, _w: &mut Window, cx: &mut Context<Self>) {
        self.set_tool(Tool::Rect, cx);
    }
    fn tool_ellipse(&mut self, _: &ToolEllipse, _w: &mut Window, cx: &mut Context<Self>) {
        self.set_tool(Tool::Ellipse, cx);
    }
    fn tool_polygon(&mut self, _: &ToolPolygon, _w: &mut Window, cx: &mut Context<Self>) {
        self.set_tool(Tool::Polygon, cx);
    }
    fn import_image(&mut self, _: &ImportImage, _w: &mut Window, cx: &mut Context<Self>) {
        self.pick_import_image(cx);
    }
    fn import_svg(&mut self, _: &ImportSvg, _w: &mut Window, cx: &mut Context<Self>) {
        self.pick_import_svg(cx);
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

    fn cycle_turbo(&mut self, _: &CycleTurbo, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_cycle_turbo(cx);
    }

    /// Cycle the simulation turbo multiplier: 1x -> 2x -> 5x -> 10x -> 100x.
    fn do_cycle_turbo(&mut self, cx: &mut Context<Self>) {
        const MULTS: [u32; 5] = [1, 2, 5, 10, 100];
        let ix = MULTS
            .iter()
            .position(|m| *m >= self.speed_mult)
            .map(|p| (p + 1) % MULTS.len())
            .unwrap_or(0);
        self.speed_mult = MULTS[ix];
        self.save_prefs();
        self.status = format!(
            "Sim turbo: \u{d7}{} ({} ticks per frame)",
            MULTS[ix], MULTS[ix]
        )
        .into();
        cx.notify();
    }

    fn turbo_label(&self) -> String {
        format!("\u{d7}{}", self.speed_mult)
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
        self.save_prefs();
        self.status = format!("Tick speed: {}", SPEEDS[ix].0).into();
        cx.notify();
    }

    fn clear_circuit(&mut self, _: &ClearCircuit, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_clear(cx);
    }

    fn do_clear(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            return;
        }
        self.push_undo();
        self.circuit = Circuit::empty();
        self.selected.clear();
        self.selected_shapes.clear();
        self.doc_img_cache.clear();
        self.pending_from = None;
        self.status = "Canvas cleared".into();
        self.mark_dirty();
        cx.notify();
    }

    fn load_demo(&mut self, _: &LoadDemo, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_load_demo(cx);
    }

    fn do_load_demo(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            // Open the demo in its own tab instead of clobbering Home.
            self.tabs.push(DocTab::scratch("Demo", Circuit::demo()));
            self.active = self.tabs.len() - 1;
            self.load_tab_state(self.active, cx);
            self.status = "Demo circuit loaded (half adder + blinker)".into();
            self.persist_session();
            return;
        }
        self.circuit = Circuit::demo();
        self.selected.clear();
        self.selected_shapes.clear();
        self.doc_img_cache.clear();
        self.pending_from = None;
        self.status = "Demo circuit loaded (half adder + blinker)".into();
        self.mark_dirty();
        cx.notify();
    }

    fn add_component(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.is_home() {
            self.status = "Open a circuit tab first".into();
            cx.notify();
            return;
        }
        let (w, h) = default_size(kind);
        let b = self
            .canvas_bounds
            .borrow()
            .map(|b| b.size)
            .unwrap_or(size(px(800.), px(600.)));
        let center_x = (f32::from(b.width) / 2. - f32::from(self.pan.x)) / self.zoom;
        let center_y = (f32::from(b.height) / 2. - f32::from(self.pan.y)) / self.zoom;
        let jitter = (self.add_offset % 5) as f32 * 24.;
        self.add_offset += 1;
        let raw_x = (center_x - w / 2.).clamp(24., 4000.) + jitter - 48.;
        let raw_y = (center_y - h / 2.).clamp(24., 4000.) + jitter - 48.;
        let x = self.snap_v(raw_x);
        let y = self.snap_v(raw_y);
        self.push_undo();
        let id = self.circuit.add(kind, x, y);
        self.selected.clear();
        self.selected.insert(id);
        self.status = format!("Added {}", kind.name()).into();
        self.mark_dirty();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Save / load
    // ------------------------------------------------------------------

    fn save_circuit(&mut self, _: &SaveCircuit, _w: &mut Window, cx: &mut Context<Self>) {
        self.do_save(cx);
    }

    fn do_save(&mut self, cx: &mut Context<Self>) {
        self.save_active_tab(cx);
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
                    multiple: true,
                    prompt: Some("Open circuits / ICs".into()),
                })
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(paths))) => paths,
                    _ => Vec::new(),
                },
                Err(_) => Vec::new(),
            };
            let _ = this.update(cx, |a, cx| {
                if picked.is_empty() {
                    a.status = "Open cancelled".into();
                    cx.notify();
                    return;
                }
                for path in picked {
                    a.open_path(path, cx);
                }
            });
        })
        .detach();
    }

    // ------------------------------------------------------------------
    // Documents & tabs
    // ------------------------------------------------------------------

    fn is_home(&self) -> bool {
        self.tabs.get(self.active).map(|t| t.format == DocFormat::Home).unwrap_or(true)
    }

    /// Push the live working state into the active tab record.
    fn store_active_tab(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if tab.format == DocFormat::Home {
                return;
            }
            tab.circuit = self.circuit.clone();
            tab.selection = self.selected.clone();
            tab.shape_selection = self.selected_shapes.clone();
            tab.pan = self.pan;
            tab.zoom = self.zoom;
            if tab.path.is_none() && tab.circuit.components.is_empty() && tab.format == DocFormat::Circuit {
                tab.dirty = false;
            }
        }
    }

    /// Pull a tab record into the live working state.
    fn load_tab_state(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(ix) {
            self.circuit = tab.circuit.clone();
            self.selected = tab.selection.clone();
            self.selected_shapes = tab.shape_selection.clone();
            self.pan = tab.pan;
            self.zoom = tab.zoom;
            self.pending_from = None;
            self.pending_end = point(px(0.), px(0.));
            self.dragging = None;
            self.panning_from = None;
            self.clock_menu = None;
            self.matrix_menu = None;
            self.width_menu = None;
            self.ram_editor = None;
            self.dialog = None;
            self.doc_img_cache.clear();
            self.clear_shape_state();
            self.undo_stack.clear();
            self.redo_stack.clear();
            self.circuit.rebuild_sim_state_capped(project::MAX_IC_DEPTH);
            self.last_sim_sig = sim_signature(&self.circuit);
            cx.notify();
        }
    }

    fn switch_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() || ix == self.active {
            return;
        }
        self.store_active_tab();
        self.active = ix;
        self.open_menu = None;
        self.search_focus = None;
        self.context_menu = None;
        self.samples_open = false;
        self.palette = None;
        self.dragging = None;
        self.panning_from = None;
        self.marquee = None;
        self.pending_from = None;
        self.load_tab_state(ix, cx);
        self.persist_session();
    }

    fn mark_dirty(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if tab.format != DocFormat::Home {
                tab.dirty = true;
            }
        }
    }

    /// Absolute pin for the tab row / menus: file tabs only.
    fn file_tabs(&self) -> Vec<usize> {
        self.tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.path.is_some())
            .map(|(i, _)| i)
            .collect()
    }

    fn open_circuit_doc(&mut self, path: PathBuf, doc: project::CircuitDoc, cx: &mut Context<Self>) {
        self.store_active_tab();
        // Focus the tab if it's already open.
        if let Some(ix) = self.tabs.iter().position(|t| t.path.as_ref() == Some(&path)) {
            self.active = ix;
            self.load_tab_state(ix, cx);
            self.status = format!("Already open: {}", path.display()).into();
            return;
        }
        let title = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled").to_string();
        self.tabs.push(DocTab {
            title,
            path: Some(path.clone()),
            format: DocFormat::Circuit,
            doc_id: doc.id,
            dirty: false,
            circuit: doc.circuit,
            ic: None,
            ic_desc: String::new(),
            selection: HashSet::new(),
            shape_selection: HashSet::new(),
            pan: point(px(0.), px(0.)),
            zoom: self.zoom,
        });
        self.active = self.tabs.len() - 1;
        self.load_tab_state(self.active, cx);
        self.push_recent(path.clone());
        self.saved_json.insert(path.clone(), std::fs::read_to_string(&path).unwrap_or_default());
        self.status = format!("Opened {}", self.tabs[self.active].title).into();
        self.persist_session();
    }

    /// Open any supported file by extension (`.lcr` circuits incl. legacy
    /// `.json`, `.lic` editable ICs). Anything else is handed to the OS
    /// default application, matching a double-click in the file manager.
    fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match project::doc_kind_for(&path) {
            Some(DocKind::Ic) => match project::load_ic_doc(&path) {
                Ok(doc) => self.open_ic_doc(path, doc, cx),
                Err(e) => {
                    self.status = format!("Couldn't open IC: {e}").into();
                    cx.notify();
                }
            },
            Some(DocKind::Circuit) => match project::load_circuit_doc(&path) {
                Ok(doc) => self.open_circuit_doc(path, doc, cx),
                Err(e) => {
                    // A `.json` file in a project is often unrelated
                    // (package.json, tsconfig.json, …). Only fall back to the
                    // OS when it doesn't look like a circuit, so a malformed
                    // circuit still reports its parse error.
                    let is_json = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("json"))
                        .unwrap_or(false);
                    if is_json && !project::looks_like_circuit_json(&path) {
                        self.open_external(path, cx);
                    } else {
                        self.status = format!("Couldn't open: {e}").into();
                        cx.notify();
                    }
                }
            },
            _ => self.open_external(path, cx),
        }
    }

    /// Hand a file Logix cannot edit to the OS default application.
    fn open_external(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file").to_string();
        if !path.is_file() {
            self.status = format!("{name} no longer exists").into();
            cx.notify();
            return;
        }
        match crate::os_open::open_in_default_app(&path) {
            Ok(()) => {
                self.status = format!("Opening {name} in your default app").into();
            }
            Err(e) => {
                self.status = format!("Couldn't open {name}: {e}").into();
            }
        }
        cx.notify();
    }

    fn open_ic_doc(&mut self, path: PathBuf, doc: project::IcDoc, cx: &mut Context<Self>) {
        self.store_active_tab();
        if let Some(ix) = self.tabs.iter().position(|t| t.path.as_ref() == Some(&path)) {
            self.active = ix;
            self.load_tab_state(ix, cx);
            self.status = format!("Already open: {}", path.display()).into();
            return;
        }
        let title = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled").to_string();
        let mut inner = doc.def.inner.as_ref().clone();
        inner.rebuild_sim_state_capped(project::MAX_IC_DEPTH);
        self.tabs.push(DocTab {
            title,
            path: Some(path.clone()),
            format: DocFormat::Ic,
            doc_id: doc.id,
            dirty: false,
            circuit: inner,
            ic: Some(doc.def),
            ic_desc: doc.description,
            selection: HashSet::new(),
            shape_selection: HashSet::new(),
            pan: point(px(0.), px(0.)),
            zoom: self.zoom,
        });
        self.active = self.tabs.len() - 1;
        self.load_tab_state(self.active, cx);
        self.push_recent(path.clone());
        self.saved_json.insert(path.clone(), std::fs::read_to_string(&path).unwrap_or_default());
        self.status = format!("Opened IC {}", self.tabs[self.active].title).into();
        self.persist_session();
    }

    /// Save the active tab. Returns false when there was nothing to do or a
    /// Save-As dialog was opened instead.
    fn save_active_tab(&mut self, cx: &mut Context<Self>) -> bool {
        let ix = self.active;
        self.save_tab(ix, cx)
    }

    fn save_tab(&mut self, ix: usize, cx: &mut Context<Self>) -> bool {
        let (format, path, title) = match self.tabs.get(ix) {
            Some(t) => (t.format, t.path.clone(), t.title.clone()),
            None => return false,
        };
        if format == DocFormat::Home {
            return false;
        }
        let Some(path) = path else {
            self.prompt_save_as(ix, cx);
            return false;
        };
        // Sync the live canvas back into the tab record first.
        if ix == self.active {
            self.store_active_tab();
        }
        let ok = match format {
            DocFormat::Circuit => {
                let tab = &self.tabs[ix];
                let doc = project::CircuitDoc { id: tab.doc_id.clone(), name: title.clone(), circuit: tab.circuit.clone() };
                match project::save_circuit_doc(&path, &doc) {
                    Ok(()) => true,
                    Err(e) => {
                        self.status = format!("Save failed: {e}").into();
                        cx.notify();
                        false
                    }
                }
            }
            DocFormat::Ic => self.save_ic_tab_compiled(ix, &path, cx),
            DocFormat::Home => false,
        };
        if ok {
            if let Some(tab) = self.tabs.get_mut(ix) {
                tab.dirty = false;
                tab.title = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled").to_string();
            }
            // IC saves refresh every live instance (project + global + open docs).
            if format == DocFormat::Ic {
                self.refresh_ic_instances(cx);
            }
            self.push_recent(path.clone());
            self.saved_json.insert(path.clone(), std::fs::read_to_string(&path).unwrap_or_default());
            self.conflict_tabs.remove(&ix);
            self.status = format!("Saved {}", path.display()).into();
            self.persist_session();
            cx.notify();
        }
        ok
    }

    /// Recompile an IC tab's canvas into its definition (keeping its stable
    /// id) and write the `.lic` file.
    fn save_ic_tab_compiled(&mut self, ix: usize, path: &PathBuf, cx: &mut Context<Self>) -> bool {
        let (old_id, old_name) = match self.tabs.get(ix).and_then(|t| t.ic.as_ref()) {
            Some(def) => (def.id.clone(), def.name.clone()),
            None => (uuid::Uuid::new_v4().to_string(), String::new()),
        };
        let name = if old_name.is_empty() {
            path.file_stem().and_then(|s| s.to_str()).unwrap_or("IC").to_string()
        } else {
            old_name
        };
        let circuit = self.tabs[ix].circuit.clone();
        match compile_ic(circuit, name.clone(), self.tabs[ix].ic_desc.clone()) {
            Ok(mut def) => {
                def.id = old_id.clone();
                let doc = project::IcDoc { id: old_id, name, description: self.tabs[ix].ic_desc.clone(), def };
                match project::save_ic_doc(path, &doc) {
                    Ok(()) => {
                        // Keep the tab's live def in sync with what we saved.
                        if let Some(tab) = self.tabs.get_mut(ix) {
                            tab.ic = Some(doc.def.clone());
                            tab.ic_desc = doc.description.clone();
                        }
                        true
                    }
                    Err(e) => {
                        self.status = format!("Save failed: {e}").into();
                        cx.notify();
                        false
                    }
                }
            }
            Err(e) => {
                self.status = format!("Can't save IC: {e}").into();
                cx.notify();
                false
            }
        }
    }

    /// Save-As via the native file picker (default name = tab title).
    fn prompt_save_as(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        if tab.format == DocFormat::Home {
            return;
        }
        let ext = match tab.format {
            DocFormat::Ic => project::IC_EXT,
            _ => project::CIRCUIT_EXT,
        };
        let default_name = format!("{}.{}", tab.title, ext);
        let start = self.project.as_ref().map(|p| p.root.clone()).unwrap_or_else(default_circuit_path);
        self.status = "Choose where to save…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            use std::path::Path;
            let rx = cx.update(|cx| cx.prompt_for_new_path(Path::new(&start), Some(default_name.as_str())));
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    _ => None,
                },
                Err(_) => None,
            };
            let _ = this.update(cx, |a, cx| {
                if let Some(mut path) = picked {
                    if path.extension().is_none() {
                        path.set_extension(ext);
                    }
                    if let Some(tab) = a.tabs.get_mut(ix) {
                        tab.path = Some(path.clone());
                        tab.title = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled").to_string();
                    }
                    a.save_tab(ix, cx);
                } else {
                    a.status = "Save cancelled".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_all_tabs(&mut self, cx: &mut Context<Self>) {
        // Save-As prompts are async; save what has a path now, prompt for the rest.
        let mut pending_as = Vec::new();
        for ix in 0..self.tabs.len() {
            let needs_as = self.tabs[ix].path.is_none() && self.tabs[ix].format != DocFormat::Home;
            if needs_as && self.tabs[ix].dirty {
                pending_as.push(ix);
            } else if self.tabs[ix].dirty {
                self.save_tab(ix, cx);
            }
        }
        if let Some(ix) = pending_as.into_iter().next() {
            self.prompt_save_as(ix, cx);
        } else {
            self.status = "All saved".into();
            cx.notify();
        }
    }

    /// Close a tab, asking about unsaved changes first.
    fn close_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix == 0 || ix >= self.tabs.len() {
            return; // Home is pinned
        }
        if self.tabs[ix].dirty {
            let title = self.tabs[ix].title.clone();
            self.confirm = Some(ConfirmState {
                title: "Unsaved changes".into(),
                message: format!("Save \"{title}\" before closing?"),
                action: ConfirmAction::CloseTab(ix),
                destructive: false,
            });
            cx.notify();
            return;
        }
        self.close_tab_force(ix, cx);
    }

    fn close_tab_force(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix == 0 || ix >= self.tabs.len() {
            return;
        }
        let was_active = ix == self.active;
        self.tabs.remove(ix);
        if was_active {
            self.active = ix.min(self.tabs.len() - 1);
            self.load_tab_state(self.active, cx);
        } else if ix < self.active {
            self.active -= 1;
        }
        self.persist_session();
        cx.notify();
    }

    /// Run `action` only when no dirty state blocks it; otherwise raise the
    /// confirm dialog (file-backed tabs are saved first on confirm).
    fn guard_dirty(&mut self, make_action: impl FnOnce() -> ConfirmAction, cx: &mut Context<Self>) -> bool {
        if let Some(ix) = self.tabs.iter().position(|t| t.dirty && t.format != DocFormat::Home && t.path.is_none()) {
            // Point the user at the first unsaved scratch doc.
            self.status = format!("Save \"{}\" first — it has no file yet", self.tabs[ix].title).into();
            self.prompt_save_as(ix, cx);
            return false;
        }
        if self.tabs.iter().any(|t| t.dirty && t.format != DocFormat::Home) {
            let n = self.tabs.iter().filter(|t| t.dirty && t.format != DocFormat::Home).count();
            self.confirm = Some(ConfirmState {
                title: "Unsaved changes".into(),
                message: format!("{n} file(s) have unsaved changes. Save them first?"),
                action: make_action(),
                destructive: false,
            });
            cx.notify();
            return false;
        }
        true
    }

    fn apply_confirm(&mut self, save_first: bool, cx: &mut Context<Self>) {
        let Some(state) = self.confirm.take() else { return };
        if state.destructive {
            if save_first {
                if let ConfirmAction::DeletePaths(paths) = state.action {
                    self.delete_paths(paths, cx);
                }
            } else {
                self.status = "Cancelled".into();
                cx.notify();
            }
            return;
        }
        if save_first {
            for ix in 0..self.tabs.len() {
                if self.tabs[ix].dirty && self.tabs[ix].path.is_some() {
                    self.save_tab(ix, cx);
                }
            }
        }
        match state.action {
            ConfirmAction::CloseTab(ix) => {
                let still_dirty = self.tabs.get(ix).map(|t| t.dirty).unwrap_or(false);
                if save_first && still_dirty {
                    // A save failed or its Save As was cancelled: don't lose work.
                    self.status = "Close cancelled — file is still unsaved".into();
                    cx.notify();
                } else {
                    self.close_tab_force(ix, cx);
                }
            }
            ConfirmAction::CloseProject => self.do_close_project(cx),
            ConfirmAction::OpenProject(path) => {
                self.do_open_project(path, cx);
                self.schedule_fit(cx);
            }
            ConfirmAction::DeletePaths(_) => {
                // Handled in the destructive branch above; reaching here
                // means it was already processed or cancelled.
            }
        }
    }

    /// Delete project files/folders (from a destructive confirm).
    fn delete_paths(&mut self, rels: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(proj_root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        // Refuse while an affected tab has unsaved work.
        for rel in &rels {
            let abs = proj_root.join(rel);
            for tab in &self.tabs {
                if let Some(tp) = tab.path.as_ref() {
                    let inside = tp == &abs || tp.starts_with(&abs);
                    if inside && tab.dirty {
                        self.status = format!(
                            "Delete cancelled — \"{}\" has unsaved changes",
                            tab.title
                        )
                        .into();
                        cx.notify();
                        return;
                    }
                }
            }
        }
        // Close affected tabs, then delete.
        let mut doomed: Vec<usize> = Vec::new();
        for rel in &rels {
            let abs = proj_root.join(rel);
            for (ix, tab) in self.tabs.iter().enumerate() {
                if let Some(tp) = tab.path.as_ref() {
                    if tp == &abs || tp.starts_with(&abs) {
                        doomed.push(ix);
                    }
                }
            }
        }
        doomed.sort_unstable();
        doomed.dedup();
        for ix in doomed.into_iter().rev() {
            if ix != 0 {
                self.close_tab_force(ix, cx);
            }
        }
        let mut ok = 0;
        for rel in &rels {
            let abs = proj_root.join(rel);
            let res = if abs.is_dir() {
                std::fs::remove_dir_all(&abs)
            } else {
                std::fs::remove_file(&abs)
            };
            if res.is_ok() {
                ok += 1;
                self.saved_json.remove(&abs);
                if self.explorer_selected.as_ref() == Some(rel) {
                    self.explorer_selected = None;
                }
            }
        }
        self.tree_cache = None;
        self.refresh_library();
        self.persist_session();
        self.status = format!("Deleted {ok} item(s)").into();
        cx.notify();
    }

    fn push_recent(&mut self, path: PathBuf) {
        let mut recent = {
            let s = project::load_session();
            s.recent
        };
        recent.retain(|p| p != &path);
        recent.insert(0, path);
        recent.truncate(12);
        let mut s = project::load_session();
        s.recent = recent;
        project::save_session(&s);
    }

    fn persist_session(&mut self) {
        let tabs: Vec<PathBuf> = self.file_tabs().iter().map(|&i| self.tabs[i].path.clone().unwrap()).collect();
        let active_path = self.tabs.get(self.active).and_then(|t| t.path.clone());
        let active = active_path.as_ref().and_then(|p| tabs.iter().position(|q| q == p)).unwrap_or(0);
        let recent = project::load_session().recent;
        project::save_session(&Session {
            project: self.project.as_ref().map(|p| p.root.clone()),
            tabs,
            active,
            recent,
        });
    }

    // ------------------------------------------------------------------
    // Project & library
    // ------------------------------------------------------------------

    /// Rebuild the palette list and the resolving library.
    fn refresh_library(&mut self) {
        let lib = Library::load(self.project.as_ref(), &ics_dir());
        self.library = lib.entries.iter().map(|e| e.def.clone()).collect();
        self.ic_lib = lib;
    }

    fn refresh_ic_instances(&mut self, cx: &mut Context<Self>) {
        // Sync the active canvas into its tab record, refresh everywhere.
        self.store_active_tab();
        for tab in self.tabs.iter_mut() {
            if tab.format == DocFormat::Home {
                continue;
            }
            if project::refresh_instances(&mut tab.circuit, &self.ic_lib) > 0 {
                tab.dirty = true;
            }
        }
        self.load_tab_state(self.active, cx);
        self.refresh_library();
    }

    fn do_open_project(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        match Project::open(root.clone()) {
            Ok(proj) => {
                // Close all doc tabs (they were vetted by guard_dirty).
                self.tabs.retain(|t| t.format == DocFormat::Home);
                self.active = 0;
                self.selected.clear();
                self.marquee = None;
                self.pending_from = None;
                self.dragging = None;
                self.panning_from = None;
                self.context_menu = None;
                self.prompt = None;
                self.dialog = None;
                self.clock_menu = None;
                self.matrix_menu = None;
                self.width_menu = None;
                self.ram_editor = None;
                self.samples_open = false;
                self.project = Some(proj);
                self.watcher = project::FsWatcher::watch_project(&root).ok();
                self.refresh_library();
                // Open the first circuit, or offer a fresh scratch doc.
                let first_lcr = self.project.as_ref().and_then(|p| {
                    p.scan().files().filter(|e| e.kind == Some(DocKind::Circuit)).map(|e| p.root.join(&e.rel)).next()
                });
                if let Some(path) = first_lcr {
                    self.open_path(path, cx);
                } else {
                    self.status = format!(
                        "Project \"{}\" opened — no circuits yet, create one with File → New Circuit",
                        self.project.as_ref().map(|p| p.meta.name.clone()).unwrap_or_default()
                    )
                    .into();
                }
                self.persist_session();
                cx.notify();
            }
            Err(e) => {
                self.status = e.into();
                cx.notify();
            }
        }
    }

    fn do_close_project(&mut self, cx: &mut Context<Self>) {
        self.tabs.retain(|t| t.format == DocFormat::Home);
        self.active = 0;
        self.project = None;
        self.watcher = None;
        self.circuit = Circuit::empty();
        self.selected.clear();
        self.pending_from = None;
        self.pan = point(px(0.), px(0.));
        self.zoom = 1.;
        self.refresh_library();
        self.persist_session();
        self.status = "Project closed".into();
        cx.notify();
    }

    fn do_new_project(&mut self, name: String, cx: &mut Context<Self>) {
        let dir = project::projects_dir().join(&name);
        match Project::create(dir.clone(), &name) {
            Ok(_) => {
                // Seed it with a starter circuit so it opens onto something.
                let starter = dir.join("main.lcr");
                let doc = project::CircuitDoc {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: "main".into(),
                    circuit: Circuit::empty(),
                };
                let _ = project::save_circuit_doc(&starter, &doc);
                self.do_open_project(dir, cx);
            }
            Err(e) => {
                self.status = e.into();
                cx.notify();
            }
        }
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
                let hi = fc.out_bit(w.from.ix);
                let bus = fc.pin_is_bus(PinSide::Out, w.from.ix)
                    || tc.pin_is_bus(PinSide::In, w.to.ix);
                Some(WireGeom {
                    p0: point(px(fc.x + fx), px(fc.y + fy)),
                    p1: point(px(tc.x + tx), px(tc.y + ty)),
                    hi,
                    bus,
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
    // Menu bar, tabs, home, dialogs
    // ------------------------------------------------------------------

    const MENUS: [(&'static str, MenuId); 7] = [
        ("File", MenuId::File),
        ("Edit", MenuId::Edit),
        ("View", MenuId::View),
        ("Place", MenuId::Place),
        ("Project", MenuId::Project),
        ("Simulate", MenuId::Simulate),
        ("Help", MenuId::Help),
    ];

    fn render_menubar(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(28.))
            .flex()
            .items_center()
            .px_2()
            .gap_1()
            .bg(col(PANEL))
            .border_b_1()
            .border_color(col(BORDER))
            .children(Self::MENUS.into_iter().map(|(label, id)| {
                let open = self.open_menu == Some(id);
                div()
                    .id(("menu", id as usize))
                    .px_2()
                    .py(px(2.))
                    .rounded_sm()
                    .text_size(px(12.))
                    .text_color(col(if open { ACCENT } else { TEXT }))
                    .bg(if open { alpha(col(0xffffff), 0.08) } else { alpha(col(0xffffff), 0.) })
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(col(0xffffff), 0.07)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_menu = if this.open_menu == Some(id) { None } else { Some(id) };
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child(
                div()
                    .child(self.project.as_ref().map(|p| p.meta.name.clone()).unwrap_or_else(|| "No project".to_string()))
                    .text_size(px(11.))
                    .text_color(alpha(col(DIM), 0.8)),
            )
    }

    fn render_menu_dropdown(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.open_menu?;
        let items = self.menu_items(id);
        let mut menu = div()
            .id("menu-dropdown")
            .absolute()
            .top(px(28.))
            .left(px(8.))
            .min_w(px(230.))
            .flex()
            .flex_col()
            .py_1()
            .rounded_md()
            .bg(col(PANEL_2))
            .border_1()
            .border_color(col(BORDER))
            .shadow_xl();
        for (ix, item) in items.into_iter().enumerate() {
            if item.action.is_none() {
                // Separator row.
                menu = menu.child(
                    div()
                        .mx_2()
                        .my(px(3.))
                        .h(px(1.))
                        .bg(alpha(col(BORDER), 0.7)),
                );
                continue;
            }
            let action = item.action.unwrap();
            let enabled = item.enabled;
            menu = menu.child(
                div()
                    .id(("menuitem", id as usize * 100 + ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(col(if enabled { TEXT } else { DIM }))
                    .hover(|s| {
                        if enabled {
                            s.bg(alpha(col(ACCENT), 0.15))
                        } else {
                            s
                        }
                    })
                    .child(item.label)
                    .when_some(item.hint, |row, hint| {
                        row.child(div().flex_1()).child(
                            div().child(hint).text_size(px(10.)).text_color(alpha(col(DIM), 0.7)),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_menu = None;
                        if enabled {
                            this.do_menu_action(action, cx);
                        } else {
                            cx.notify();
                        }
                    })),
            );
        }
        Some(menu.into_any_element())
    }

    fn menu_items(&self, id: MenuId) -> Vec<MenuItem> {
        let no_home = !self.is_home();
        let has_project = self.project.is_some();
        let dirty_tabs = self.tabs.iter().any(|t| t.dirty && t.format != DocFormat::Home);
        let recent = project::load_session().recent;
        let mut items = Vec::new();
        let it = |label: &str, hint: &str, enabled: bool, action: MenuAction| MenuItem {
            label: label.into(),
            hint: if hint.is_empty() { None } else { Some(hint.into()) },
            enabled,
            action: Some(action),
        };
        let sep = || MenuItem {
            label: String::new(),
            hint: None,
            enabled: false,
            action: None,
        };
        match id {
            MenuId::File => {
                items.push(it("New Project…", "", true, MenuAction::NewProject));
                items.push(it("New Circuit", "", true, MenuAction::NewCircuit));
                items.push(it("New IC", "", true, MenuAction::NewIc));
                items.push(sep());
                items.push(it("Open File…", "Ctrl+O", true, MenuAction::OpenFile));
                items.push(it("Open Project…", "", true, MenuAction::OpenProject));
                for (i, path) in recent.iter().take(5).enumerate() {
                    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("?").to_string();
                    items.push(it(&format!("  {name}"), "", true, MenuAction::OpenRecent(i)));
                }
                items.push(sep());
                items.push(it("Save", "Ctrl+S", no_home, MenuAction::Save));
                items.push(it("Save As…", "", no_home, MenuAction::SaveAs));
                items.push(it("Save All", "", dirty_tabs, MenuAction::SaveAll));
                items.push(sep());
                items.push(it("Export Circuit as SVG…", "Ctrl+E", no_home, MenuAction::ExportSvg));
                items.push(it("Import Project (.lpr)…", "", true, MenuAction::ImportLpr));
                items.push(it("Export Project as .lpr…", "", has_project, MenuAction::ExportLpr));
                items.push(it("Import IC (.lic)…", "", true, MenuAction::ImportLic));
                items.push(it("Export IC (.lic)…", "", no_home, MenuAction::ExportLic));
                items.push(sep());
                items.push(it("Close Tab", "Ctrl+W", self.active != 0, MenuAction::CloseTab));
                items.push(it("Close Project", "", has_project, MenuAction::CloseProject));
            }
            MenuId::Edit => {
                items.push(it("Undo", "Ctrl+Z", !self.undo_stack.is_empty(), MenuAction::Undo));
                items.push(it("Redo", "Ctrl+Y", !self.redo_stack.is_empty(), MenuAction::Redo));
                items.push(sep());
                items.push(it("Command Palette…", "Ctrl+K", true, MenuAction::Palette));
                items.push(sep());
                items.push(it("Delete", "Del", no_home, MenuAction::Delete));
                items.push(it("Duplicate", "D", no_home, MenuAction::Duplicate));
                items.push(sep());
                items.push(it("Copy", "Ctrl+C", no_home, MenuAction::Copy));
                items.push(it("Cut", "Ctrl+X", no_home, MenuAction::Cut));
                items.push(it("Paste", "Ctrl+V", no_home, MenuAction::Paste));
                items.push(sep());
                items.push(it("Select All", "Ctrl+A", no_home, MenuAction::SelectAll));
                items.push(it("Convert Selection to IC", "C", no_home, MenuAction::Convert));
            }
            MenuId::View => {
                items.push(it("Command Palette…", "Ctrl+K", true, MenuAction::Palette));
                items.push(it("Settings…", "Ctrl+,", true, MenuAction::Settings));
                items.push(sep());
                items.push(it("Zoom In", "+", no_home, MenuAction::ZoomIn));
                items.push(it("Zoom Out", "-", no_home, MenuAction::ZoomOut));
                items.push(it("Zoom 1:1", "", no_home, MenuAction::Zoom11));
                items.push(it("Fit Circuit", "F", no_home, MenuAction::Fit));
                items.push(it(if self.grid().show { "✓ Grid" } else { "Grid" }, "", true, MenuAction::ToggleGrid));
                items.push(it("Grid Style", "", true, MenuAction::GridStyleNext));
                items.push(it("Grid Pitch", "", true, MenuAction::GridPitchNext));
                items.push(it("Major Line Every", "", true, MenuAction::GridSubdivNext));
                items.push(it(if self.grid().axes { "✓ Origin Axes" } else { "Origin Axes" }, "", true, MenuAction::ToggleAxes));
                items.push(sep());
                items.push(it(if self.is_home() || self.circuit.doc.visible { "✓ Annotations" } else { "Annotations" }, "", !self.is_home(), MenuAction::ToggleAnnotations));
                items.push(it(if self.tool == Tool::Pencil { "● Pencil" } else { "Pencil" }, "P", no_home, MenuAction::ToolPencil));
                items.push(it(if self.tool == Tool::Text { "● Text" } else { "Text" }, "X", no_home, MenuAction::ToolText));
                items.push(it(if self.tool == Tool::Rect { "● Rectangle" } else { "Rectangle" }, "R", no_home, MenuAction::ToolRect));
                items.push(it(if self.tool == Tool::Ellipse { "● Ellipse" } else { "Ellipse" }, "O", no_home, MenuAction::ToolEllipse));
                items.push(it(if self.tool == Tool::Triangle { "● Triangle" } else { "Triangle" }, "", no_home, MenuAction::ToolTriangle));
                items.push(it(if self.tool == Tool::Polygon { "● Polygon" } else { "Polygon" }, "G", no_home, MenuAction::ToolPolygon));
                items.push(it("Add Image…", "Ctrl+I", no_home, MenuAction::ImportImage));
                items.push(it("Add SVG…", "Ctrl+G", no_home, MenuAction::ImportSvg));
            }
            MenuId::Place => {
                for (i, k) in ALL_KINDS.iter().enumerate() {
                    items.push(it(k.name(), "", no_home, MenuAction::PlaceKind(i)));
                }
            }
            MenuId::Project => {
                items.push(it("New Project…", "", true, MenuAction::NewProject));
                items.push(it("Open Project…", "", true, MenuAction::OpenProject));
                items.push(it("Refresh Libraries", "", true, MenuAction::RefreshLibraries));
                items.push(it("Save All", "", dirty_tabs, MenuAction::SaveAll));
                items.push(it("Close Project", "", has_project, MenuAction::CloseProject));
            }
            MenuId::Simulate => {
                items.push(it(if self.running { "Pause" } else { "Run" }, "Space", true, MenuAction::ToggleRun));
                items.push(it("Step Once", "N", true, MenuAction::StepOnce));
                items.push(it("Tick Speed", "T", true, MenuAction::CycleSpeed));
                items.push(it("Sim Turbo \u{d7}N", "shift-T", true, MenuAction::CycleTurbo));
                items.push(it(if self.instant { "✓ No-Lag Mode" } else { "No-Lag Mode" }, "", true, MenuAction::ToggleInstant));
                items.push(it("Load Demo Circuit", "Ctrl+D", no_home, MenuAction::LoadDemo));
                items.push(it("Clear Canvas", "", no_home, MenuAction::Clear));
            }
            MenuId::Help => {
                items.push(it("Command Palette…", "Ctrl+K", true, MenuAction::Palette));
                items.push(it("Keyboard Shortcuts", "F1", true, MenuAction::Shortcuts));
                items.push(it("Settings…", "Ctrl+,", true, MenuAction::Settings));
                items.push(it("About Logix", "", true, MenuAction::About));
            }
        }
        let _ = (dirty_tabs, recent);
        items
    }

    fn do_menu_action(&mut self, action: MenuAction, cx: &mut Context<Self>) {
        match action {
            MenuAction::LoadDemo => self.do_load_demo(cx),
            MenuAction::Clear => self.do_clear(cx),
            MenuAction::NewProject => {
                self.prompt = Some(TextPrompt {
                    title: "New Project".into(),
                    label: "PROJECT NAME".into(),
                    value: String::new(),
                    action: PromptAction::NewProject,
                });
                cx.notify();
            }
            MenuAction::NewCircuit => {
                if let Some(proj) = self.project.clone() {
                    self.prompt = Some(TextPrompt {
                        title: "New Circuit".into(),
                        label: "CIRCUIT NAME (.lcr)".into(),
                        value: "untitled".into(),
                        action: PromptAction::NewCircuitIn(proj.root),
                    });
                    cx.notify();
                } else {
                    self.store_active_tab();
                    self.tabs.push(DocTab::scratch("Untitled", Circuit::empty()));
                    self.active = self.tabs.len() - 1;
                    self.load_tab_state(self.active, cx);
                    self.persist_session();
                }
            }
            MenuAction::NewIc => {
                if let Some(proj) = self.project.clone() {
                    self.prompt = Some(TextPrompt {
                        title: "New IC".into(),
                        label: "IC NAME (.lic)".into(),
                        value: "untitled".into(),
                        action: PromptAction::NewIcIn(proj.root),
                    });
                    cx.notify();
                } else {
                    self.status = "Open or create a project first — blank ICs live in projects (or select parts and press C to convert)".into();
                    cx.notify();
                }
            }
            MenuAction::OpenFile => self.do_load(cx),
            MenuAction::OpenProject => self.pick_project_folder(cx),
            MenuAction::OpenRecent(i) => {
                if let Some(path) = project::load_session().recent.into_iter().nth(i) {
                    if path.exists() {
                        self.open_path(path, cx);
                    } else {
                        self.status = "File no longer exists".into();
                        cx.notify();
                    }
                }
            }
            MenuAction::Save => {
                self.save_active_tab(cx);
            }
            MenuAction::SaveAs => {
                let ix = self.active;
                self.prompt_save_as(ix, cx);
            }
            MenuAction::SaveAll => self.save_all_tabs(cx),
            MenuAction::ImportLpr => self.pick_import_lpr(cx),
            MenuAction::ExportLpr => self.pick_export_lpr(cx),
            MenuAction::CloseTab => self.close_tab(self.active, cx),
            MenuAction::CloseProject => {
                if self.guard_dirty(|| ConfirmAction::CloseProject, cx) {
                    self.do_close_project(cx);
                }
            }
            MenuAction::Delete => self.delete_selected_now(cx),
            MenuAction::Duplicate => self.duplicate_selected_now(cx),
            MenuAction::Copy => self.do_copy(cx),
            MenuAction::Cut => self.do_cut(cx),
            MenuAction::Paste => self.do_paste(cx),
            MenuAction::SelectAll => self.select_all(cx),
            MenuAction::Convert => {
                self.open_convert_dialog(cx);
            }
            MenuAction::ZoomIn => self.zoom_at(1.25, None, cx),
            MenuAction::ZoomOut => self.zoom_at(1. / 1.25, None, cx),
            MenuAction::Zoom11 => {
                self.zoom = 1.;
                self.pan = point(px(0.), px(0.));
                self.status = "Zoom reset".into();
                cx.notify();
            }
            MenuAction::Fit => self.fit_view(cx),
            MenuAction::ToggleGrid => {
                self.toggle_grid(cx);
            }
            MenuAction::GridStyleNext => self.cycle_grid_style(cx),
            MenuAction::GridPitchNext => self.cycle_grid_pitch(cx),
            MenuAction::GridSubdivNext => self.cycle_grid_subdiv(cx),
            MenuAction::ToggleAxes => self.toggle_axes(cx),
            MenuAction::ToggleAnnotations => self.toggle_annotations(cx),
            MenuAction::ToolSelect => self.set_tool(Tool::Select, cx),
            MenuAction::ToolPencil => self.set_tool(Tool::Pencil, cx),
            MenuAction::ToolText => self.set_tool(Tool::Text, cx),
            MenuAction::ToolRect => self.set_tool(Tool::Rect, cx),
            MenuAction::ToolEllipse => self.set_tool(Tool::Ellipse, cx),
            MenuAction::ToolTriangle => self.set_tool(Tool::Triangle, cx),
            MenuAction::ToolPolygon => self.set_tool(Tool::Polygon, cx),
            MenuAction::ImportImage => self.pick_import_image(cx),
            MenuAction::ImportSvg => self.pick_import_svg(cx),
            MenuAction::ToggleRun => self.do_toggle_run(cx),
            MenuAction::CycleSpeed => self.do_cycle_speed(cx),
            MenuAction::CycleTurbo => self.do_cycle_turbo(cx),
            MenuAction::ToggleInstant => {
                self.instant = !self.instant;
                self.status = if self.instant {
                    "NO LAG: gates settle instantly (feedback loops freeze)".into()
                } else {
                    "DELAYED: one gate delay per tick".into()
                };
                self.settle_now(cx);
            }
            MenuAction::PlaceKind(i) => {
                if let Some(&k) = ALL_KINDS.get(i) {
                    self.add_component(k, cx);
                }
            }
            MenuAction::RefreshLibraries => {
                self.refresh_library();
                self.status = format!("Libraries refreshed — {} ICs", self.library.len()).into();
                cx.notify();
            }
            MenuAction::About => {
                self.status = "LOGIX — logic gate playground (workspace build)".into();
                cx.notify();
            }
            MenuAction::Shortcuts => {
                self.shortcuts_open = true;
                self.open_menu = None;
                cx.notify();
            }
            MenuAction::Settings => {
                self.settings_open = true;
                self.open_menu = None;
                cx.notify();
            }
            MenuAction::StepOnce => self.do_step_once(cx),
            MenuAction::Undo => self.do_undo(cx),
            MenuAction::Redo => self.do_redo(cx),
            MenuAction::Palette => {
                self.palette = Some(PaletteState { query: String::new(), selected: 0 });
                self.open_menu = None;
                cx.notify();
            }
            MenuAction::ExportSvg => self.pick_export_svg(cx),
            MenuAction::ImportLic => self.pick_import_lic(cx),
            MenuAction::ExportLic => self.pick_export_lic(cx),
        }
    }

    // ------------------------------------------------------------------
    // Command palette (Ctrl+K)
    // ------------------------------------------------------------------

    /// Every runnable command, for the palette + tests.
    pub fn palette_commands() -> Vec<PaletteEntry> {
        vec![
            PaletteEntry { label: "Run / Pause simulation".into(), hint: "Space".into(), action: MenuAction::ToggleRun },
            PaletteEntry { label: "Step Once (single tick)".into(), hint: "N".into(), action: MenuAction::StepOnce },
            PaletteEntry { label: "Undo".into(), hint: "Ctrl+Z".into(), action: MenuAction::Undo },
            PaletteEntry { label: "Redo".into(), hint: "Ctrl+Y".into(), action: MenuAction::Redo },
            PaletteEntry { label: "Command Palette".into(), hint: "Ctrl+K".into(), action: MenuAction::Palette },
            PaletteEntry { label: "Save".into(), hint: "Ctrl+S".into(), action: MenuAction::Save },
            PaletteEntry { label: "Save As…".into(), hint: "".into(), action: MenuAction::SaveAs },
            PaletteEntry { label: "Save All".into(), hint: "".into(), action: MenuAction::SaveAll },
            PaletteEntry { label: "Open File…".into(), hint: "Ctrl+O".into(), action: MenuAction::OpenFile },
            PaletteEntry { label: "Export Circuit as SVG…".into(), hint: "Ctrl+E".into(), action: MenuAction::ExportSvg },
            PaletteEntry { label: "Import IC (.lic)…".into(), hint: "".into(), action: MenuAction::ImportLic },
            PaletteEntry { label: "Export IC (.lic)…".into(), hint: "".into(), action: MenuAction::ExportLic },
            PaletteEntry { label: "Import Project (.lpr)…".into(), hint: "".into(), action: MenuAction::ImportLpr },
            PaletteEntry { label: "Export Project as .lpr…".into(), hint: "".into(), action: MenuAction::ExportLpr },
            PaletteEntry { label: "Copy".into(), hint: "Ctrl+C".into(), action: MenuAction::Copy },
            PaletteEntry { label: "Cut".into(), hint: "Ctrl+X".into(), action: MenuAction::Cut },
            PaletteEntry { label: "Paste".into(), hint: "Ctrl+V".into(), action: MenuAction::Paste },
            PaletteEntry { label: "Duplicate".into(), hint: "D".into(), action: MenuAction::Duplicate },
            PaletteEntry { label: "Delete".into(), hint: "Del".into(), action: MenuAction::Delete },
            PaletteEntry { label: "Select All".into(), hint: "Ctrl+A".into(), action: MenuAction::SelectAll },
            PaletteEntry { label: "Convert Selection to IC".into(), hint: "C".into(), action: MenuAction::Convert },
            PaletteEntry { label: "Tick Speed".into(), hint: "T".into(), action: MenuAction::CycleSpeed },
            PaletteEntry { label: "Sim Turbo".into(), hint: "shift-T".into(), action: MenuAction::CycleTurbo },
            PaletteEntry { label: "No-Lag Mode".into(), hint: "".into(), action: MenuAction::ToggleInstant },
            PaletteEntry { label: "Fit Circuit".into(), hint: "F".into(), action: MenuAction::Fit },
            PaletteEntry { label: "Zoom In".into(), hint: "+".into(), action: MenuAction::ZoomIn },
            PaletteEntry { label: "Zoom Out".into(), hint: "-".into(), action: MenuAction::ZoomOut },
            PaletteEntry { label: "Toggle Grid".into(), hint: "".into(), action: MenuAction::ToggleGrid },
            PaletteEntry { label: "Grid Style (lines / dots / mixed)".into(), hint: "".into(), action: MenuAction::GridStyleNext },
            PaletteEntry { label: "Grid Pitch".into(), hint: "".into(), action: MenuAction::GridPitchNext },
            PaletteEntry { label: "Toggle Origin Axes".into(), hint: "".into(), action: MenuAction::ToggleAxes },
            PaletteEntry { label: "Show/Hide Annotations".into(), hint: "".into(), action: MenuAction::ToggleAnnotations },
            PaletteEntry { label: "Select Tool".into(), hint: "Esc".into(), action: MenuAction::ToolSelect },
            PaletteEntry { label: "Pencil Tool".into(), hint: "P".into(), action: MenuAction::ToolPencil },
            PaletteEntry { label: "Text Tool".into(), hint: "X".into(), action: MenuAction::ToolText },
            PaletteEntry { label: "Rectangle Tool".into(), hint: "R".into(), action: MenuAction::ToolRect },
            PaletteEntry { label: "Ellipse Tool".into(), hint: "O".into(), action: MenuAction::ToolEllipse },
            PaletteEntry { label: "Triangle Tool".into(), hint: "".into(), action: MenuAction::ToolTriangle },
            PaletteEntry { label: "Polygon Tool".into(), hint: "G".into(), action: MenuAction::ToolPolygon },
            PaletteEntry { label: "Add Image…".into(), hint: "Ctrl+I".into(), action: MenuAction::ImportImage },
            PaletteEntry { label: "Add SVG…".into(), hint: "Ctrl+G".into(), action: MenuAction::ImportSvg },
            PaletteEntry { label: "Settings…".into(), hint: "Ctrl+,".into(), action: MenuAction::Settings },
            PaletteEntry { label: "Keyboard Shortcuts".into(), hint: "F1".into(), action: MenuAction::Shortcuts },
            PaletteEntry { label: "About Logix".into(), hint: "".into(), action: MenuAction::About },
            PaletteEntry { label: "Load Demo Circuit".into(), hint: "Ctrl+D".into(), action: MenuAction::LoadDemo },
            PaletteEntry { label: "Clear Canvas".into(), hint: "".into(), action: MenuAction::Clear },
            PaletteEntry { label: "New Project…".into(), hint: "".into(), action: MenuAction::NewProject },
            PaletteEntry { label: "New Circuit".into(), hint: "".into(), action: MenuAction::NewCircuit },
            PaletteEntry { label: "New IC".into(), hint: "".into(), action: MenuAction::NewIc },
            PaletteEntry { label: "Refresh Libraries".into(), hint: "".into(), action: MenuAction::RefreshLibraries },
        ]
    }

    fn palette_all_entries(&self) -> Vec<PaletteEntry> {
        let mut out = Self::palette_commands();
        for (i, k) in ALL_KINDS.iter().enumerate() {
            out.push(PaletteEntry {
                label: format!("Place {}", k.name()),
                hint: "component".into(),
                action: MenuAction::PlaceKind(i),
            });
        }
        // Recent files for quick jumping (real OpenRecent indices).
        for (i, path) in project::load_session().recent.iter().take(5).enumerate() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("?")
                .to_string();
            out.push(PaletteEntry {
                label: format!("Open recent: {name}"),
                hint: path.to_string_lossy().to_string(),
                action: MenuAction::OpenRecent(i),
            });
        }
        // Open tabs for quick jumping.
        for tab in self.tabs.iter() {
            if tab.format == DocFormat::Home {
                continue;
            }
            out.push(PaletteEntry {
                label: format!("Open tab: {}", tab.title),
                hint: tab.path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
                action: MenuAction::OpenRecent(usize::MAX),
            });
        }
        out
    }

    fn palette_visible(&self) -> Vec<PaletteEntry> {
        let all = self.palette_all_entries();
        let q = self.palette.as_ref().map(|p| p.query.clone()).unwrap_or_default();
        if q.trim().is_empty() {
            return all.into_iter().take(30).collect();
        }
        palette_filter(&q, &all).into_iter().take(30).cloned().collect()
    }

    fn apply_palette_entry(&mut self, entry: PaletteEntry, cx: &mut Context<Self>) {
        // "Open tab:" rows are informational in this pass: focus the tab by title.
        if entry.label.starts_with("Open tab: ") {
            let title = entry.label.trim_start_matches("Open tab: ").to_string();
            if let Some(ix) = self.tabs.iter().position(|t| t.title == title) {
                self.switch_tab(ix, cx);
                self.palette = None;
                return;
            }
            self.palette = None;
            cx.notify();
            return;
        }
        self.palette = None;
        // OpenRecent(MAX) is a tab-jump placeholder; anything else runs directly.
        if let MenuAction::OpenRecent(i) = entry.action {
            if i == usize::MAX {
                cx.notify();
                return;
            }
        }
        self.do_menu_action(entry.action, cx);
    }

    // ------------------------------------------------------------------
    // Export circuit as SVG + single-.lic share
    // ------------------------------------------------------------------

    /// Native save dialog for exporting the active circuit as `.svg`.
    fn pick_export_svg(&mut self, cx: &mut Context<Self>) {
        if self.is_home() {
            self.status = "Open a circuit first".into();
            cx.notify();
            return;
        }
        self.store_active_tab();
        let title = self.tabs.get(self.active).map(|t| t.title.clone()).unwrap_or_else(|| "circuit".into());
        let default_name = format!("{}.svg", sanitize_filename(&title));
        let svg = crate::circuit::circuit_to_svg(&self.circuit);
        self.status = "Choose where to save the SVG…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            use std::path::Path;
            let rx = cx.update(|cx| cx.prompt_for_new_path(Path::new(""), Some(default_name.as_str())));
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    _ => None,
                },
                Err(_) => None,
            };
            let _ = this.update(cx, |a, cx| match picked {
                Some(mut path) => {
                    if path.extension().is_none() {
                        path.set_extension("svg");
                    }
                    match std::fs::write(&path, &svg) {
                        Ok(()) => a.status = format!("Exported SVG to {}", path.display()).into(),
                        Err(e) => a.status = format!("Export failed: {e}").into(),
                    }
                    cx.notify();
                }
                None => {
                    a.status = "Export cancelled".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Native file picker for importing a single `.lic` IC file.
    /// The file is copied into the open project (or the global library).
    fn pick_import_lic(&mut self, cx: &mut Context<Self>) {
        self.status = "Choose a .lic file…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Import Logix IC".into()),
                })
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                },
                Err(_) => None,
            };
            let _ = this.update(cx, |a, cx| {
                let Some(src) = picked else {
                    a.status = "Import cancelled".into();
                    cx.notify();
                    return;
                };
                match project::load_ic_doc(&src) {
                    Ok(doc) => {
                        let dest_dir = a
                            .project
                            .as_ref()
                            .map(|p| p.root.clone())
                            .unwrap_or_else(ics_dir);
                        let dest = project::unique_doc_path(&dest_dir, &sanitize_filename(&doc.name), project::IC_EXT);
                        match project::save_ic_doc(&dest, &doc) {
                            Ok(()) => {
                                a.refresh_library();
                                a.status = format!("Imported IC '{}' → {}", doc.name, dest.display()).into();
                            }
                            Err(e) => a.status = format!("Import failed: {e}").into(),
                        }
                    }
                    Err(e) => a.status = format!("Not a Logix IC: {e}").into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Export the active IC tab (or selected IC instance) as a single `.lic`.
    fn pick_export_lic(&mut self, cx: &mut Context<Self>) {
        // Source 1: an open IC tab — export its current definition.
        let ic_tab_doc: Option<project::IcDoc> = match self.tabs.get(self.active) {
            Some(tab) if tab.format == DocFormat::Ic => tab.ic.clone().map(|def| project::IcDoc {
                id: tab.doc_id.clone(),
                name: tab.title.clone(),
                description: tab.ic_desc.clone(),
                def,
            }),
            _ => None,
        };
        // Source 2: a selected IC instance in a circuit tab.
        let embedded: Option<project::IcDoc> = if ic_tab_doc.is_none() {
            self.selected
                .iter()
                .filter_map(|id| self.circuit.components.get(id))
                .filter(|c| c.kind == Kind::Ic)
                .filter_map(|c| {
                    c.ic.as_ref().map(|def| project::IcDoc {
                        id: def.id.clone(),
                        name: def.name.clone(),
                        description: def.description.clone(),
                        def: def.as_ref().clone(),
                    })
                })
                .next()
        } else {
            None
        };
        let Some(doc) = ic_tab_doc.or(embedded) else {
            self.status = "Open an IC tab or select an IC instance to export".into();
            cx.notify();
            return;
        };
        let default_name = format!("{}.{}", sanitize_filename(&doc.name), project::IC_EXT);
        self.status = "Choose where to save the .lic…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            use std::path::Path;
            let rx = cx.update(|cx| cx.prompt_for_new_path(Path::new(""), Some(default_name.as_str())));
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    _ => None,
                },
                Err(_) => None,
            };
            let _ = this.update(cx, |a, cx| match picked {
                Some(mut path) => {
                    if path.extension().is_none() {
                        path.set_extension(project::IC_EXT);
                    }
                    match project::save_ic_doc(&path, &doc) {
                        Ok(()) => a.status = format!("Exported IC to {}", path.display()).into(),
                        Err(e) => a.status = format!("Export failed: {e}").into(),
                    }
                    cx.notify();
                }
                None => {
                    a.status = "Export cancelled".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ------------------------------------------------------------------
    // Crash recovery (explicit prompt for the autosave file)
    // ------------------------------------------------------------------

    fn restore_autosave(&mut self, cx: &mut Context<Self>) {
        let path = autosave_path();
        match project::load_circuit_doc(&path) {
            Ok(doc) => {
                self.store_active_tab();
                self.tabs.push(DocTab::scratch("Restored", doc.circuit));
                self.active = self.tabs.len() - 1;
                self.load_tab_state(self.active, cx);
                self.recovery_pending = false;
                self.status = "Autosave restored — DEMO loads the sample circuit".into();
                self.persist_session();
            }
            Err(e) => {
                self.recovery_pending = false;
                self.status = format!("Couldn't restore autosave: {e}").into();
                cx.notify();
            }
        }
    }

    fn discard_autosave(&mut self, cx: &mut Context<Self>) {
        let _ = std::fs::remove_file(autosave_path());
        self.autosave_json = String::new();
        self.recovery_pending = false;
        self.status = "Autosave discarded — starting fresh".into();
        cx.notify();
    }

    /// Delete via menu or action (shared body).
    fn delete_selected_now(&mut self, cx: &mut Context<Self>) {
        if self.is_home() || (self.selected.is_empty() && self.selected_shapes.is_empty()) {
            return;
        }
        self.push_undo();
        let ids: Vec<CompId> = self.selected.iter().copied().collect();
        for id in ids {
            self.remove_component_nosel(id, cx);
        }
        self.selected.clear();
        self.delete_selected_shapes(cx);
        self.status = "Deleted".into();
        self.mark_dirty();
        cx.notify();
    }

    /// Remove without touching the selection set (multi-delete bookkeeping
    /// is done by the caller).
    fn remove_component_nosel(&mut self, id: CompId, cx: &mut Context<Self>) {
        self.circuit.remove_comp(id);
        if self.pending_from.map(|p| p.comp) == Some(id) {
            self.pending_from = None;
        }
        cx.notify();
    }

    /// Duplicate via menu or action (shared body).
    /// Duplicate via menu or action (shared body). Duplicates the whole
    /// selection at once, preserving internal wires.
    fn duplicate_selected_now(&mut self, cx: &mut Context<Self>) {
        if self.is_home() || (self.selected.is_empty() && self.selected_shapes.is_empty()) {
            return;
        }
        if self.selected_shapes.is_empty() {
            let payload = self.circuit.copy_selection(&self.selected);
            if payload.components.is_empty() {
                return;
            }
            self.push_undo();
            let new_ids = self.circuit.paste_payload(&payload, 32., 32.);
            self.selected = new_ids.into_iter().collect();
            self.mark_dirty();
            self.status = format!("Duplicated {} component(s)", payload.components.len()).into();
            self.settle_now(cx);
        } else {
            self.duplicate_selected_shapes(cx);
        }
    }

    /// Import an embedded sample pack into the user's projects folder and open
    /// it. The pack is written to a temporary `.lpr` so the normal importer
    /// (including zip-slip checks and folder naming) does the work.
    fn open_sample(&mut self, sample: &'static samples::Sample, cx: &mut Context<Self>) {
        self.samples_open = false;
        let tmp_dir = std::env::temp_dir().join(format!("logix-samples-{}", std::process::id()));
        let tmp = tmp_dir.join(format!("{}.lpr", sample.slug));
        let imported = (|| -> Result<PathBuf, String> {
            std::fs::create_dir_all(&tmp_dir)
                .map_err(|e| format!("Couldn't prepare the sample folder: {e}"))?;
            std::fs::write(&tmp, sample.bytes)
                .map_err(|e| format!("Couldn't write the sample pack: {e}"))?;
            let proj = project::import_project(&tmp, &project::projects_dir())?;
            Ok(proj.root)
        })();
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_dir(&tmp_dir);
        match imported {
            Ok(root) => {
                self.status = format!("Opening sample \"{}\"", sample.name).into();
                self.open_project_guarded(root, cx);
            }
            Err(e) => {
                self.status = format!("Couldn't open sample: {e}").into();
                cx.notify();
            }
        }
    }

    /// Fit the first painted frame of a newly opened project. The canvas
    /// bounds are not ready until after the open state renders, so wait one
    /// short frame before fitting.
    fn schedule_fit(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(80))
                .await;
            let _ = this.update(cx, |a, cx| {
                if !a.is_home() {
                    a.fit_view(cx);
                }
            });
        })
        .detach();
    }

    /// Open a project, asking about unsaved work first.
    fn open_project_guarded(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if Project::open(path.clone()).is_err() {
            self.status = format!("Not a Logix project (no project.json): {}", path.display()).into();
            cx.notify();
            return;
        }
        if self.guard_dirty(|| ConfirmAction::OpenProject(path.clone()), cx) {
            self.do_open_project(path, cx);
            self.schedule_fit(cx);
        }
    }

    /// Native folder picker for opening a project.
    fn pick_project_folder(&mut self, cx: &mut Context<Self>) {
        self.status = "Choose a project folder…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Open Logix Project".into()),
                })
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                },
                Err(_) => None,
            };
            let _ = this.update(cx, |a, cx| match picked {
                Some(path) => a.open_project_guarded(path, cx),
                None => {
                    a.status = "Open cancelled".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Native file picker for importing a `.lpr` archive.
    fn pick_import_lpr(&mut self, cx: &mut Context<Self>) {
        self.status = "Choose a .lpr file…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Import Logix Project".into()),
                })
            });
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                },
                Err(_) => None,
            };
            let _ = this.update(cx, |a, cx| match picked {
                Some(path) => {
                    let dir = project::projects_dir();
                    match project::import_project(&path, &dir) {
                        Ok(proj) => {
                            a.status = format!("Imported project \"{}\"", proj.meta.name).into();
                            let root = proj.root.clone();
                            drop(proj);
                            a.open_project_guarded(root, cx);
                        }
                        Err(e) => {
                            a.status = format!("Import failed: {e}").into();
                            cx.notify();
                        }
                    }
                }
                None => {
                    a.status = "Import cancelled".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Native save dialog for exporting the open project as `.lpr`.
    fn pick_export_lpr(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.clone() else {
            self.status = "No project open".into();
            cx.notify();
            return;
        };
        let default_name = format!("{}.{}", proj.meta.name, project::PROJECT_EXPORT_EXT);
        self.status = "Choose where to save…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            use std::path::Path;
            let rx = cx.update(|cx| cx.prompt_for_new_path(Path::new(""), Some(default_name.as_str())));
            let picked = match rx {
                Ok(rx) => match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    _ => None,
                },
                Err(_) => None,
            };
            let _ = this.update(cx, |a, cx| match picked {
                Some(mut path) => {
                    if path.extension().is_none() {
                        path.set_extension(project::PROJECT_EXPORT_EXT);
                    }
                    match project::export_project(&proj, &path) {
                        Ok(()) => {
                            a.status = format!("Exported to {}", path.display()).into();
                        }
                        Err(e) => {
                            a.status = format!("Export failed: {e}").into();
                        }
                    }
                    cx.notify();
                }
                None => {
                    a.status = "Export cancelled".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Open the right-click context menu for a window position.
    fn open_context_menu(&mut self, window_pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(c) = self.to_canvas(window_pos) else {
            return;
        };
        // Pick the most specific target: component body, then wire, then
        // annotation shape, then canvas. (Right-clicking a pin opens its
        // component's menu.)
        let target = if let Some(id) = self.comp_at(c) {
            CtxTarget::Component(id)
        } else if let Some(ix) = self.find_wire_at(c) {
            CtxTarget::Wire(ix)
        } else if let Some(id) = self.find_shape_at(c) {
            CtxTarget::Shape(id)
        } else {
            CtxTarget::Canvas
        };
        self.context_menu = Some(ContextMenu { pos: window_pos, target });
        cx.notify();
    }

    fn render_context_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu?;
        let items = self.context_menu_items(menu.target);
        let mut dropdown = div()
            .id("ctx-menu")
            .absolute()
            .left(menu.pos.x)
            .top(menu.pos.y)
            .min_w(px(200.))
            .flex()
            .flex_col()
            .py_1()
            .rounded_md()
            .bg(col(PANEL_2))
            .border_1()
            .border_color(col(BORDER))
            .shadow_xl();
        for (ix, (label, enabled, action)) in items.into_iter().enumerate() {
            dropdown = dropdown.child(
                div()
                    .id(("ctxitem", ix))
                    .px_3()
                    .py(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(col(if enabled { TEXT } else { DIM }))
                    .hover(|s| {
                        if enabled {
                            s.bg(alpha(col(ACCENT), 0.15))
                        } else {
                            s
                        }
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if enabled {
                            action(this, cx);
                        }
                        // Clear after the action: shims resolve their target
                        // (and popup anchors) from `context_menu`, which must
                        // still be set while the action runs.
                        this.context_menu = None;
                        cx.notify();
                    })),
            );
        }
        Some(dropdown.into_any_element())
    }

    /// (label, enabled, action) rows for a context menu target.
    fn context_menu_items(&self, target: CtxTarget) -> Vec<(String, bool, CtxAction)> {
        let conv_ok = self.convert_plan().is_ok();
        let paste_ok = self.clipboard.as_ref().map(|p| !p.components.is_empty()).unwrap_or(false);
        let sel_n = self.selected.len();
        match target {
            CtxTarget::Canvas => vec![
                ("Paste".into(), paste_ok, Self::do_paste as CtxAction),
                ("Select All".into(), true, Self::select_all_ctx as CtxAction),
            ],
            CtxTarget::Component(id) => {
                let kind = self.circuit.components.get(&id).map(|c| c.kind);
                let is_input = kind == Some(Kind::Input);
                let is_clock = kind == Some(Kind::Clock);
                let is_matrix = kind == Some(Kind::Matrix);
                let is_ic = kind == Some(Kind::Ic);
                let is_ram = kind == Some(Kind::Ram);
                let can_label = matches!(
                    kind,
                    Some(Kind::Input) | Some(Kind::Button) | Some(Kind::Led) | Some(Kind::Rgb)
                );
                let width_mode = kind.and_then(|k| match k {
                    Kind::SwitchBank | Kind::BtnBank => Some(WidthMode::Bank),
                    Kind::Keypad => Some(WidthMode::Keypad),
                    Kind::Ram => Some(WidthMode::Ram),
                    Kind::Split | Kind::Merge => Some(WidthMode::Bus),
                    Kind::Register | Kind::Counter | Kind::Mux | Kind::Demux
                    | Kind::Adder | Kind::Shift => Some(WidthMode::Data),
                    Kind::Rgb => Some(WidthMode::RgbDepth),
                    _ => None,
                });
                vec![
                    ("Toggle Input".into(), is_input, Self::toggle_comp_ctx as CtxAction),
                    ("Rename Label…".into(), can_label, Self::rename_label_ctx as CtxAction),
                    ("Clock Speed…".into(), is_clock, Self::clock_speed_ctx as CtxAction),
                    ("Matrix Size…".into(), is_matrix, Self::matrix_size_ctx as CtxAction),
                    ("Matrix Depth…".into(), is_matrix, Self::matrix_depth_ctx as CtxAction),
                    (
                        "Width…".into(),
                        width_mode.is_some(),
                        Self::width_ctx as CtxAction,
                    ),
                    ("Edit Cells…".into(), is_ram, Self::ram_edit_ctx as CtxAction),
                    ("Open IC Source".into(), is_ic, Self::open_ic_ctx as CtxAction),
                    (
                        "Convert Selection to IC".into(),
                        conv_ok && sel_n > 0,
                        Self::convert_ctx as CtxAction,
                    ),
                    ("Copy".into(), sel_n > 0, Self::do_copy as CtxAction),
                    ("Cut".into(), sel_n > 0, Self::do_cut as CtxAction),
                    ("Duplicate".into(), sel_n > 0, Self::duplicate_ctx as CtxAction),
                    ("Delete".into(), sel_n > 0, Self::delete_ctx as CtxAction),
                ]
            }
            CtxTarget::Wire(_) => vec![("Delete Wire".into(), true, Self::delete_wire_ctx as CtxAction)],
            CtxTarget::Shape(id) => {
                let is_text = self.circuit.doc.shape(id).map_or(false, |s| matches!(s.kind, ShapeKind::Text { .. }));
                let locked = self.circuit.doc.shape(id).map_or(false, |s| s.locked);
                vec![
                    ("Bring to Front".into(), true, Self::shape_front_ctx as CtxAction),
                    ("Send to Back".into(), true, Self::shape_back_ctx as CtxAction),
                    ("Rotate 90°".into(), true, Self::shape_rotate_ctx as CtxAction),
                    ("Flip Horizontal".into(), true, Self::shape_flip_h_ctx as CtxAction),
                    ("Flip Vertical".into(), true, Self::shape_flip_v_ctx as CtxAction),
                    ("Edit Text…".into(), is_text, Self::shape_edit_text_ctx as CtxAction),
                    ("Thicker Stroke".into(), true, Self::shape_stroke_w_ctx as CtxAction),
                    ("Toggle Dash".into(), true, Self::shape_dash_ctx as CtxAction),
                    ("More Transparent".into(), true, Self::shape_opacity_ctx as CtxAction),
                    ("Place Behind Circuit".into(), true, Self::shape_behind_ctx as CtxAction),
                    (if locked { "Unlock".into() } else { "Lock".into() }, true, Self::shape_lock_ctx as CtxAction),
                    ("Duplicate".into(), true, Self::shape_duplicate_ctx as CtxAction),
                    ("Delete".into(), true, Self::shape_delete_ctx as CtxAction),
                ]
            }
        }
    }

    // Context-menu action shims (plain fns so they fit in the item table).
    fn select_all_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        this.select_all(cx);
    }
    fn toggle_comp_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            if this.circuit.components.get(&id).map(|c| c.kind) == Some(Kind::Input) {
                this.circuit.toggle_input(id);
                this.mark_dirty();
                this.settle_now(cx);
            }
        }
        cx.notify();
    }
    fn rename_label_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            this.open_label_prompt(id, cx);
        }
    }
    fn clock_speed_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            this.open_clock_menu(id, cx);
        }
    }
    fn matrix_size_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            this.open_matrix_menu(id, cx);
        }
    }
    fn matrix_depth_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            this.open_width_menu(id, WidthMode::MatrixDepth, cx);
        }
    }
    fn width_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            let mode = this.circuit.components.get(&id).and_then(|c| match c.kind {
                Kind::SwitchBank | Kind::BtnBank => Some(WidthMode::Bank),
                Kind::Keypad => Some(WidthMode::Keypad),
                Kind::Ram => Some(WidthMode::Ram),
                Kind::Split | Kind::Merge => Some(WidthMode::Bus),
                Kind::Register | Kind::Counter | Kind::Mux | Kind::Demux | Kind::Adder
                | Kind::Shift => Some(WidthMode::Data),
                Kind::Rgb => Some(WidthMode::RgbDepth),
                _ => None,
            });
            if let Some(mode) = mode {
                this.open_width_menu(id, mode, cx);
            } else {
                cx.notify();
            }
        }
    }
    fn ram_edit_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            this.open_ram_editor(id, cx);
        }
    }
    fn open_ic_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Component(id) = this.context_menu_target() {
            this.open_ic_source(id, cx);
        } else {
            cx.notify();
        }
    }
    fn convert_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        this.open_convert_dialog(cx);
    }
    fn duplicate_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        this.duplicate_selected_now(cx);
    }
    fn delete_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        this.delete_selected_now(cx);
    }
    fn delete_wire_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let CtxTarget::Wire(ix) = this.context_menu_target() {
            if ix < this.circuit.wires.len() {
                this.push_undo();
                this.circuit.wires.remove(ix);
                this.mark_dirty();
                this.status = "Wire removed".into();
            }
        }
        cx.notify();
    }

    // Shape context-menu shims: select the target, then run the shared op.
    fn ctx_shape_id(this: &LogixApp) -> Option<ShapeId> {
        match this.context_menu_target() {
            CtxTarget::Shape(id) => Some(id),
            _ => None,
        }
    }
    fn shape_front_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.z_order_selection(true, cx);
        }
    }
    fn shape_back_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.z_order_selection(false, cx);
        }
    }
    fn shape_rotate_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.transform_selection(DocLayer::rotate_90, cx);
        }
    }
    fn shape_flip_h_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.transform_selection(DocLayer::flip_h, cx);
        }
    }
    fn shape_flip_v_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.transform_selection(DocLayer::flip_v, cx);
        }
    }
    fn shape_stroke_w_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.cycle_stroke_w(cx);
        }
    }
    fn shape_dash_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.toggle_dash(cx);
        }
    }
    fn shape_opacity_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.cycle_opacity(cx);
        }
    }
    fn shape_behind_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.toggle_behind(cx);
        }
    }
    fn shape_lock_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.toggle_lock(cx);
        }
    }
    fn shape_duplicate_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.duplicate_selected_shapes(cx);
        }
    }
    fn shape_delete_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        if let Some(id) = Self::ctx_shape_id(this) {
            this.selected_shapes = HashSet::from([id]);
            this.delete_selected_shapes(cx);
        }
    }
    fn shape_edit_text_ctx(this: &mut LogixApp, cx: &mut Context<LogixApp>) {
        let Some(id) = Self::ctx_shape_id(this) else { return };
        let text = this
            .circuit
            .doc
            .shape(id)
            .and_then(|s| match &s.kind {
                ShapeKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default();
        this.prompt = Some(TextPrompt {
            title: "Edit Text".into(),
            label: "TEXT".into(),
            value: text,
            action: PromptAction::ShapeTextReplace { id },
        });
        cx.notify();
    }

    fn context_menu_target(&self) -> CtxTarget {
        self.context_menu.map(|m| m.target).unwrap_or(CtxTarget::Canvas)
    }

    /// Position a popup menu at the stored context-menu anchor, if any.
    /// (Clock/matrix size popups still anchor at the mouse via their own
    /// right-click path; from the context menu we centre them instead.)
    fn open_matrix_menu(&mut self, id: CompId, cx: &mut Context<Self>) {
        let pos = self.context_menu.map(|m| m.pos).unwrap_or(point(px(400.), px(300.)));
        self.matrix_menu = Some(MatrixMenu { id, pos, typed: String::new() });
        self.status = "Set the matrix size — Enter applies".into();
        cx.notify();
    }

    /// Open the label prompt for an input/output part.
    fn open_label_prompt(&mut self, id: CompId, cx: &mut Context<Self>) {
        let Some(comp) = self.circuit.components.get(&id) else {
            return;
        };
        if !matches!(comp.kind, Kind::Input | Kind::Button | Kind::Led | Kind::Rgb) {
            return;
        }
        let current = comp.label.clone();
        self.prompt = Some(TextPrompt {
            title: "Rename Label".into(),
            label: "LABEL (BLANK = DEFAULT)".into(),
            value: current,
            action: PromptAction::RenameComponent { id },
        });
        self.status = "Name this part — Enter applies".into();
        cx.notify();
    }

    /// Open the clock speed popup for a component (context menu entry point).
    fn open_clock_menu(&mut self, id: CompId, cx: &mut Context<Self>) {
        let pos = self.context_menu.map(|m| m.pos).unwrap_or(point(px(400.), px(300.)));
        self.clock_menu = Some(ClockMenu { id, pos, typed: String::new() });
        self.status = "Set the clock speed — Enter applies".into();
        cx.notify();
    }

    /// Open the width/size popup for a multi-bit part.
    fn open_width_menu(&mut self, id: CompId, mode: WidthMode, cx: &mut Context<Self>) {
        let pos = self.context_menu.map(|m| m.pos).unwrap_or(point(px(400.), px(300.)));
        self.width_menu = Some(WidthMenu { id, pos, typed: String::new(), mode });
        self.status = format!("Set the {} — Enter applies", mode.title().to_lowercase()).into();
        cx.notify();
    }

    /// Open the RAM cell editor for a component.
    fn open_ram_editor(&mut self, id: CompId, cx: &mut Context<Self>) {
        if self.circuit.components.get(&id).map(|c| c.kind) != Some(Kind::Ram) {
            return;
        }
        self.ram_editor = Some(RamEditor { id, pushed: false });
        self.status = "Click cells to set bits — CLOSE when done".into();
        cx.notify();
    }

    /// Toggle one RAM bit from the cell editor (first touch pushes undo).
    fn toggle_ram_cell(&mut self, id: CompId, addr: usize, bit: usize, cx: &mut Context<Self>) {
        let touched = self
            .circuit
            .components
            .get(&id)
            .filter(|c| c.kind == Kind::Ram)
            .map(|c| {
                let nb = c.data_h as usize;
                addr * nb + bit < c.ram.len()
            })
            .unwrap_or(false);
        if !touched {
            return;
        }
        let needs_push = self.ram_editor.as_ref().map(|e| !e.pushed).unwrap_or(false);
        if needs_push {
            self.push_undo();
            if let Some(e) = self.ram_editor.as_mut() {
                e.pushed = true;
            }
        }
        if let Some(c) = self.circuit.components.get_mut(&id) {
            let nb = c.data_h as usize;
            let at = addr * nb + bit;
            if at < c.ram.len() {
                let v = !c.ram[at];
                c.ram[at] = v;
                self.mark_dirty();
                self.status = format!("RAM[{:#X}] bit {} = {}", addr, bit, v as u8).into();
                self.settle_now(cx);
            }
        }
        cx.notify();
    }

    /// Zero all RAM cells (first touch pushes undo).
    fn clear_ram(&mut self, id: CompId, cx: &mut Context<Self>) {
        if self.circuit.components.get(&id).map(|c| c.kind) != Some(Kind::Ram) {
            return;
        }
        let needs_push = self.ram_editor.as_ref().map(|e| !e.pushed).unwrap_or(false);
        if needs_push {
            self.push_undo();
            if let Some(e) = self.ram_editor.as_mut() {
                e.pushed = true;
            }
        }
        if let Some(c) = self.circuit.components.get_mut(&id) {
            for b in c.ram.iter_mut() {
                *b = false;
            }
            self.mark_dirty();
            self.status = "RAM cleared".into();
            self.settle_now(cx);
        }
        cx.notify();
    }

    /// Open the `.lic` source of an IC instance, if resolvable.
    fn open_ic_source(&mut self, id: CompId, cx: &mut Context<Self>) {
        let source = self.circuit.components.get(&id).and_then(|c| c.ic_source.clone());
        let embedded_id = self.circuit.components.get(&id).and_then(|c| c.ic.as_ref().map(|d| d.id.clone()));
        // Prefer an already-open tab for the same IC.
        if let Some(doc_id) = source.as_ref().map(|s| s.id.clone()).or(embedded_id.clone()) {
            if let Some(ix) = self.tabs.iter().position(|t| t.format == DocFormat::Ic && t.doc_id == doc_id) {
                self.switch_tab(ix, cx);
                return;
            }
        }
        if let Some(path) = source
            .as_ref()
            .and_then(|s| self.ic_lib.resolve(s))
            .and_then(|e| e.path.clone())
        {
            self.open_path(path, cx);
            return;
        }
        if let Some(name) = embedded_id {
            // Fall back to the embedded snapshot from the library.
            if let Some(entry) = self.ic_lib.entries.iter().find(|e| e.def.name == name).cloned() {
                if let Some(path) = entry.path {
                    self.open_path(path, cx);
                    return;
                }
            }
        }
        self.status = "IC source not found in any library".into();
        cx.notify();
    }

    fn render_tabrow(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(32.))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .bg(col(PANEL))
            .border_b_1()
            .border_color(col(BORDER))
            .children({
                let conflicts = &self.conflict_tabs;
                self.tabs.iter().enumerate().map(|(ix, t)| {
                    let active = ix == self.active;
                    let mut label = if t.dirty && t.format != DocFormat::Home {
                        format!("● {}", t.title)
                    } else {
                        t.title.clone()
                    };
                    if conflicts.contains(&ix) {
                        label.push_str(" !");
                    }
                div()
                    .id(("tab", ix))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py(px(3.))
                    .rounded_sm()
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(col(if active { TEXT } else { DIM }))
                    .bg(if active {
                        col(PANEL_2)
                    } else {
                        alpha(col(0xffffff), 0.03)
                    })
                    .hover(|s| s.bg(alpha(col(0xffffff), 0.08)))
                    .child(label)
                    .when(ix != 0, |row| {
                        row.child(
                            div()
                                .id(("tabx", ix))
                                .child("×")
                                .text_size(px(13.))
                                .text_color(alpha(col(DIM), 0.9))
                                .cursor_pointer()
                                .hover(|s| s.text_color(col(DANGER)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_menu = None;
                                    this.close_tab(ix, cx);
                                    cx.stop_propagation();
                                })),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_menu = None;
                        this.switch_tab(ix, cx);
                    }))
                })
            })
    }

    fn refresh_home_cache(&mut self) {
        let stale = self.home_cache_at.elapsed().as_secs() >= 2;
        if !stale && self.home_cache_init {
            return;
        }
        self.home_cache_init = true;
        self.home_cache_at = std::time::Instant::now();
        self.home_cache_projects = project::list_projects();
        self.home_cache_recent = project::load_session().recent;
    }

    fn render_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.refresh_home_cache();
        let projects = self.home_cache_projects.clone();
        let recent = self.home_cache_recent.clone();
        let has_project = self.project.is_some();
        let project_name = self.project.as_ref().map(|p| p.meta.name.clone()).unwrap_or_default();
        let project_empty = self
            .project
            .as_ref()
            .map(|p| !p.scan().files().any(|e| e.kind == Some(DocKind::Circuit)))
            .unwrap_or(true);

        let mut left = div().flex().flex_col().gap_2().p_3().w(px(300.)).min_w(px(260.));
        left = left
            .child(
                div()
                    .child("PROJECTS")
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(col(ACCENT)),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(self.tool_button("home-new-proj", "New", ButtonStyle::Primary, cx, |this, cx| {
                        this.prompt = Some(TextPrompt {
                            title: "New Project".into(),
                            label: "PROJECT NAME".into(),
                            value: String::new(),
                            action: PromptAction::NewProject,
                        });
                        cx.notify();
                    }))
                    .child(self.tool_button("home-open-proj", "Open…", ButtonStyle::Default, cx, |this, cx| {
                        this.pick_project_folder(cx);
                    })),
            );
        if projects.is_empty() {
            left = left.child(
                div()
                    .child("No projects yet — create one to get started.")
                    .text_size(px(11.))
                    .text_color(alpha(col(DIM), 0.8)),
            );
        }
        for (i, proj) in projects.iter().enumerate() {
            let root = proj.root.clone();
            let name = proj.meta.name.clone();
            let is_open = self.project.as_ref().map(|p| p.root == root).unwrap_or(false);
            left = left.child(
                div()
                    .id(("home-proj", i))
                    .flex()
                    .flex_col()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(if is_open { col(ACCENT) } else { col(BORDER) })
                    .bg(if is_open { alpha(col(ACCENT), 0.08) } else { alpha(col(0xffffff), 0.02) })
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(col(ACCENT), 0.1)))
                    .child(
                        div()
                            .child(if is_open { format!("{name}  ● open") } else { name })
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(col(TEXT)),
                    )
                    .child(
                        div()
                            .child(root.to_string_lossy().to_string())
                            .text_size(px(9.))
                            .text_color(alpha(col(DIM), 0.7)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_project_guarded(root.clone(), cx);
                    })),
            );
        }

        let mut mid = div().id("home-mid").flex().flex_col().flex_1().gap_2().p_3().overflow_y_scroll();
        mid = mid.child(
            div()
                .child(if has_project {
                    format!("Project: {project_name}")
                } else {
                    "LOGIX workspace".to_string()
                })
                .text_size(px(18.))
                .font_weight(FontWeight::BLACK)
                .text_color(col(TEXT)),
        );
        if has_project && project_empty {
            mid = mid.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(col(PANEL_2))
                    .border_1()
                    .border_color(col(BORDER))
                    .child(
                        div()
                            .child("This project has no circuits yet.")
                            .text_size(px(13.))
                            .text_color(col(TEXT)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.tool_button("home-empty-new", "New Circuit", ButtonStyle::Primary, cx, |this, cx| {
                                if let Some(proj) = this.project.clone() {
                                    this.prompt = Some(TextPrompt {
                                        title: "New Circuit".into(),
                                        label: "CIRCUIT NAME (.lcr)".into(),
                                        value: "untitled".into(),
                                        action: PromptAction::NewCircuitIn(proj.root),
                                    });
                                    cx.notify();
                                }
                            }))
                            .child(self.tool_button("home-empty-open", "Open File…", ButtonStyle::Default, cx, |this, cx| {
                                this.do_load(cx);
                            })),
                    ),
            );
        }
        mid = mid
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.tool_button("home-scratch", "New Scratch Circuit", ButtonStyle::Default, cx, |this, cx| {
                        this.store_active_tab();
                        this.tabs.push(DocTab::scratch("Untitled", Circuit::empty()));
                        this.active = this.tabs.len() - 1;
                        this.load_tab_state(this.active, cx);
                        this.persist_session();
                    }))
                    .child(self.tool_button("home-import", "Import .lpr…", ButtonStyle::Default, cx, |this, cx| {
                        this.pick_import_lpr(cx);
                    }))
                    .child(self.tool_button("home-samples", "Try Sample Projects", ButtonStyle::Primary, cx, |this, cx| {
                        this.samples_open = true;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .child("RECENT FILES")
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(col(ACCENT)),
            );
        if recent.is_empty() {
            mid = mid.child(
                div()
                    .child("Nothing opened yet.")
                    .text_size(px(11.))
                    .text_color(alpha(col(DIM), 0.8)),
            );
        }
        for (i, path) in recent.iter().enumerate() {
            let p = path.clone();
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("?").to_string();
            mid = mid.child(
                div()
                    .id(("home-recent", i))
                    .flex()
                    .flex_col()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(col(0xffffff), 0.07)))
                    .child(div().child(name).text_size(px(12.)).text_color(col(TEXT)))
                    .child(
                        div()
                            .child(p.to_string_lossy().to_string())
                            .text_size(px(9.))
                            .text_color(alpha(col(DIM), 0.7)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if p.exists() {
                            this.open_path(p.clone(), cx);
                        } else {
                            this.status = "File no longer exists".into();
                            cx.notify();
                        }
                    })),
            );
        }

        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(left)
            .child(mid)
            .into_any_element()
    }

    /// Tier-grouped picker for the built-in sample projects.
    fn render_sample_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let populated = samples::Tier::ALL
            .iter()
            .filter(|tier| (*tier).samples().next().is_some())
            .count();
        let mut body = div()
            .id("samples-body")
            .flex()
            .flex_col()
            .gap_4()
            .max_h(px(540.))
            .overflow_y_scroll();
        for tier in samples::Tier::ALL {
            if tier.samples().next().is_none() {
                continue;
            }
            let mut cards = div().flex().flex_wrap().gap_3();
            for sample in tier.samples() {
                cards = cards.child(
                    div()
                        .id(sample.slug)
                        .w(px(252.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded_md()
                        .bg(alpha(col(0xffffff), 0.025))
                        .border_1()
                        .border_color(col(BORDER))
                        .cursor_pointer()
                        .hover(|s| {
                            s.border_color(col(ACCENT))
                                .bg(alpha(col(ACCENT), 0.07))
                        })
                        .child(
                            div()
                                .child(sample.name)
                                .text_size(px(13.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(TEXT)),
                        )
                        .child(
                            div()
                                .child(sample.blurb)
                                .text_size(px(11.))
                                .text_color(alpha(col(DIM), 0.92)),
                        )
                        .child(
                            div()
                                .child(sample.parts)
                                .text_size(px(9.))
                                .text_color(alpha(col(DIM), 0.65)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .child("OPEN PROJECT →")
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(col(ACCENT)),
                                )
                                .child(
                                    div()
                                        .child("INCLUDES README")
                                        .text_size(px(8.))
                                        .text_color(alpha(col(ACCENT), 0.7)),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.open_sample(sample, cx))),
                );
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .child(tier.heading())
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(col(ACCENT)),
                    )
                    .child(
                        div()
                            .child(tier.hint())
                            .text_size(px(10.))
                            .text_color(alpha(col(DIM), 0.8)),
                    )
                    .child(cards),
            );
        }
        if populated < samples::Tier::ALL.len() {
            body = body.child(
                div()
                    .child("More tiers are on the way — start with the very simple circuits above.")
                    .text_size(px(10.))
                    .text_color(alpha(col(DIM), 0.65)),
            );
        }

        div()
            .id("samples-overlay")
            .absolute()
            .inset_0()
            .bg(alpha(col(0x000000), 0.65))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("samples-dialog")
                    .w(px(860.))
                    .max_h(px(680.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded_lg()
                    .bg(col(PANEL_2))
                    .border_1()
                    .border_color(col(BORDER))
                    .shadow_xl()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .child("TRY SAMPLE PROJECTS")
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::BLACK)
                                            .text_color(col(TEXT)),
                                    )
                                    .child(
                                        div()
                                            .child("Complete circuits you can open, run and take apart. Each pack includes a README tutorial.")
                                            .text_size(px(11.))
                                            .text_color(alpha(col(DIM), 0.9)),
                                    ),
                            )
                            .child(self.tool_button(
                                "samples-close",
                                "CLOSE (Esc)",
                                ButtonStyle::Primary,
                                cx,
                                |this, cx| {
                                    this.samples_open = false;
                                    cx.notify();
                                },
                            )),
                    )
                    .child(body)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                    })),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.samples_open = false;
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_confirm(&self, state: &ConfirmState, cx: &mut Context<Self>) -> Div {
        let destructive = state.destructive;
        div()
            .absolute()
            .inset_0()
            .bg(alpha(col(0x000000), 0.6))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("confirm-dialog")
                    .w(px(380.))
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
                            .child(state.title.clone())
                            .text_size(px(14.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(col(ACCENT)),
                    )
                    .child(
                        div()
                            .child(state.message.clone())
                            .text_size(px(12.))
                            .text_color(col(TEXT)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .justify_end()
                            .when(!destructive, |row| {
                                row.child(
                                    div()
                                        .id("confirm-save")
                                        .px_3()
                                        .py(px(4.))
                                        .rounded_sm()
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(col(BG))
                                        .bg(col(HIGH))
                                        .hover(|st| st.bg(alpha(col(HIGH), 0.85)))
                                        .on_click(cx.listener(|this, _, _, cx| this.apply_confirm(true, cx)))
                                        .child("SAVE & CONTINUE"),
                                )
                            })
                            .when(!destructive, |row| {
                                row.child(
                                    div()
                                        .id("confirm-discard")
                                        .px_3()
                                        .py(px(4.))
                                        .rounded_sm()
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .text_color(col(TEXT))
                                        .bg(alpha(col(0xffffff), 0.07))
                                        .hover(|st| st.bg(alpha(col(0xffffff), 0.14)))
                                        .on_click(cx.listener(|this, _, _, cx| this.apply_confirm(false, cx)))
                                        .child("DON'T SAVE"),
                                )
                            })
                            .when(destructive, |row| {
                                row.child(
                                    div()
                                        .id("confirm-delete")
                                        .px_3()
                                        .py(px(4.))
                                        .rounded_sm()
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(col(BG))
                                        .bg(col(DANGER))
                                        .hover(|st| st.bg(alpha(col(DANGER), 0.85)))
                                        .on_click(cx.listener(|this, _, _, cx| this.apply_confirm(true, cx)))
                                        .child("DELETE"),
                                )
                            })
                            .child(
                                div()
                                    .id("confirm-cancel")
                                    .px_3()
                                    .py(px(4.))
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .text_color(col(TEXT))
                                    .bg(alpha(col(DANGER), 0.18))
                                    .hover(|st| st.bg(alpha(col(DANGER), 0.3)))
                                    .on_click(cx.listener(|this, _, _, cx| this.apply_confirm(false, cx)))
                                    .child("CANCEL"),
                            )
                            .when(destructive, |row| {
                                row.child(
                                    div()
                                        .child("Deleting cannot be undone")
                                        .text_size(px(10.))
                                        .text_color(alpha(col(DIM), 0.6)),
                                )
                            }),
                    ),
            )
    }

    fn render_prompt(&self, prompt: &TextPrompt, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .inset_0()
            .bg(alpha(col(0x000000), 0.6))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("text-prompt")
                    .w(px(380.))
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
                            .child(prompt.title.clone())
                            .text_size(px(14.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(col(ACCENT)),
                    )
                    .child(
                        div()
                            .child(prompt.label.clone())
                            .text_size(px(9.))
                            .text_color(alpha(col(DIM), 0.9)),
                    )
                    .child(
                        div()
                            .id("prompt-field")
                            .px_2()
                            .py(px(4.))
                            .rounded_sm()
                            .bg(col(0x0d1117))
                            .border_1()
                            .border_color(col(ACCENT))
                            .child(
                                div()
                                    .child(format!("{}▏", prompt.value))
                                    .text_size(px(12.5))
                                    .text_color(col(TEXT)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                div()
                                    .id("prompt-cancel")
                                    .px_3()
                                    .py(px(4.))
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .text_color(col(TEXT))
                                    .bg(alpha(col(DANGER), 0.18))
                                    .hover(|st| st.bg(alpha(col(DANGER), 0.3)))
                                    .on_click(cx.listener(|this, _, _, cx| this.apply_prompt(false, cx)))
                                    .child("CANCEL"),
                            )
                            .child(
                                div()
                                    .id("prompt-ok")
                                    .px_3()
                                    .py(px(4.))
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(col(BG))
                                    .bg(col(HIGH))
                                    .hover(|st| st.bg(alpha(col(HIGH), 0.85)))
                                    .on_click(cx.listener(|this, _, _, cx| this.apply_prompt(true, cx)))
                                    .child("OK"),
                            ),
                    ),
            )
    }

    fn apply_prompt(&mut self, ok: bool, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else { return };
        if !ok {
            self.status = "Cancelled".into();
            cx.notify();
            return;
        }
        match prompt.action {
            PromptAction::NewProject => match project::validate_project_name(&prompt.value) {
                Ok(name) => {
                    let dir = project::projects_dir().join(&name);
                    self.do_new_project(name, cx);
                    let _ = dir;
                }
                Err(e) => {
                    self.prompt = Some(prompt);
                    self.status = e.into();
                    cx.notify();
                }
            },
            PromptAction::NewCircuitIn(ref dir) => match project::validate_doc_name(&prompt.value) {
                Ok(stem) => {
                    let path = project::unique_doc_path(dir, &stem, project::CIRCUIT_EXT);
                    let doc = project::CircuitDoc {
                        id: uuid::Uuid::new_v4().to_string(),
                        name: stem,
                        circuit: Circuit::empty(),
                    };
                    match project::save_circuit_doc(&path, &doc) {
                        Ok(()) => {
                            self.refresh_library();
                            self.open_path(path, cx);
                        }
                        Err(e) => {
                            self.status = format!("Couldn't create circuit: {e}").into();
                            cx.notify();
                        }
                    }
                }
                Err(e) => {
                    self.prompt = Some(prompt);
                    self.status = e.into();
                    cx.notify();
                }
            },
            PromptAction::NewIcIn(ref dir) => match project::validate_doc_name(&prompt.value) {
                Ok(stem) => {
                    let path = project::unique_doc_path(dir, &stem, project::IC_EXT);
                    let id = uuid::Uuid::new_v4().to_string();
                    let def = IcDef {
                        id: id.clone(),
                        name: stem.clone(),
                        description: String::new(),
                        input_ids: Vec::new(),
                        output_ids: Vec::new(),
                        input_labels: Vec::new(),
                        output_labels: Vec::new(),
                        inner: Box::new(Circuit::empty()),
                    };
                    let doc = project::IcDoc { id, name: stem, description: String::new(), def };
                    match project::save_ic_doc(&path, &doc) {
                        Ok(()) => {
                            self.refresh_library();
                            self.open_path(path, cx);
                        }
                        Err(e) => {
                            self.status = format!("Couldn't create IC: {e}").into();
                            cx.notify();
                        }
                    }
                }
                Err(e) => {
                    self.prompt = Some(prompt);
                    self.status = e.into();
                    cx.notify();
                }
            },
            PromptAction::NewFolderIn(ref dir) => match project::validate_doc_name(&prompt.value) {
                Ok(stem) => {
                    let path = dir.join(&stem);
                    match std::fs::create_dir_all(&path) {
                        Ok(()) => {
                            self.tree_cache = None;
                            self.explorer_selected = Some(
                                path.strip_prefix(&self.project.as_ref().map(|p| p.root.clone()).unwrap_or_default())
                                    .unwrap_or(&path)
                                    .to_path_buf(),
                            );
                            self.status = format!("Created folder {}", stem).into();
                            cx.notify();
                        }
                        Err(e) => {
                            self.prompt = Some(prompt);
                            self.status = format!("Couldn't create folder: {e}").into();
                            cx.notify();
                        }
                    }
                }
                Err(e) => {
                    self.prompt = Some(prompt);
                    self.status = e.into();
                    cx.notify();
                }
            },
            PromptAction::RenameFile { ref from } => match project::validate_doc_name(&prompt.value) {
                Ok(stem) => {
                    let ext = from.extension().and_then(|e| e.to_str()).unwrap_or("").to_string();
                    let mut to: PathBuf = from.to_path_buf();
                    to.set_file_name(format!("{stem}.{ext}"));
                    match std::fs::rename(from.as_path(), to.as_path()) {
                        Ok(()) => {
                            if let Some(bytes) = self.saved_json.remove(from.as_path()) {
                                self.saved_json.insert(to.clone(), bytes);
                            }
                            for tab in self.tabs.iter_mut() {
                                if tab.path.as_deref() == Some(from.as_path()) {
                                    tab.path = Some(to.clone());
                                    tab.title = stem.clone();
                                }
                            }
                            self.tree_cache = None;
                            self.refresh_library();
                            self.persist_session();
                            self.status = format!("Renamed to {stem}.{ext}").into();
                            cx.notify();
                        }
                        Err(e) => {
                            self.prompt = Some(prompt);
                            self.status = format!("Couldn't rename: {e}").into();
                            cx.notify();
                        }
                    }
                }
                Err(e) => {
                    self.prompt = Some(prompt);
                    self.status = e.into();
                    cx.notify();
                }
            },
            PromptAction::RenameComponent { id } => {
                if self.circuit.components.contains_key(&id) {
                    self.push_undo();
                    if let Some(comp) = self.circuit.components.get_mut(&id) {
                        comp.label = prompt.value.trim().to_string();
                    }
                    self.mark_dirty();
                    self.status = if prompt.value.trim().is_empty() {
                        "Label cleared — using the default name".into()
                    } else {
                        format!("Label set to \"{}\"", prompt.value.trim()).into()
                    };
                } else {
                    self.status = "That component no longer exists".into();
                }
                cx.notify();
            }
            PromptAction::ShapeText { at } => {
                self.add_text_shape(at, &prompt.value, cx);
            }
            PromptAction::ShapeTextReplace { id } => {
                let text = prompt.value.trim().to_string();
                if self.circuit.doc.shape(id).is_some() {
                    if text.is_empty() {
                        // Empty text deletes the shape.
                        self.push_undo();
                        self.circuit.doc.remove(id);
                        self.selected_shapes.remove(&id);
                        self.status = "Text removed".into();
                    } else {
                        self.push_undo();
                        if let Some(s) = self.circuit.doc.shape_mut(id) {
                            if let ShapeKind::Text { text: t, .. } = &mut s.kind {
                                *t = text.clone();
                            }
                        }
                        self.status = "Text updated".into();
                    }
                    self.mark_dirty();
                } else {
                    self.status = "That shape no longer exists".into();
                }
                cx.notify();
            }
        }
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
            .child(self.tool_button("btn-step", "STEP", ButtonStyle::Default, cx, |this, cx| {
                this.do_step_once(cx);
            }))
            .child(self.tool_button(
                "btn-undo",
                "UNDO",
                ButtonStyle::Default,
                cx,
                |this, cx| this.do_undo(cx),
            ))
            .child(self.tool_button(
                "btn-redo",
                "REDO",
                ButtonStyle::Default,
                cx,
                |this, cx| this.do_redo(cx),
            ))
            .child(self.tool_button("btn-palette", "⌘K", ButtonStyle::Default, cx, |this, cx| {
                this.palette = Some(PaletteState { query: String::new(), selected: 0 });
                cx.notify();
            }))
            .child(self.tool_button("btn-speed", speed_label, ButtonStyle::Default, cx, |this, cx| {
                this.do_cycle_speed(cx);
            }))
            .child(
                {
                    let turbo_label: &'static str = match self.speed_mult {
                        2 => "\u{d7}2",
                        5 => "\u{d7}5",
                        10 => "\u{d7}10",
                        100 => "\u{d7}100",
                        _ => "\u{d7}1",
                    };
                    let style = if self.speed_mult > 1 {
                        ButtonStyle::Primary
                    } else {
                        ButtonStyle::Default
                    };
                    self.tool_button(
                        "btn-turbo",
                        turbo_label,
                        style,
                        cx,
                        |this, cx| this.do_cycle_turbo(cx),
                    )
                }
            )
            .child(self.tool_button(
                "btn-wires",
                if self.show_wires { "NO WIRES" } else { "SHOW WIRES" },
                if self.show_wires {
                    ButtonStyle::Default
                } else {
                    ButtonStyle::Primary
                },
                cx,
                |this, cx| {
                    this.show_wires = !this.show_wires;
                    this.status = if this.show_wires {
                        "Connections visible again".into()
                    } else {
                        format!(
                            "Connections hidden — render lag removed ({} wires skipped)",
                            this.circuit.wires.len()
                        )
                        .into()
                    };
                    cx.notify();
                },
            ))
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
            .when(self.tool != Tool::Select && !self.is_home(), |bar| {
                bar.child(self.tool_button(
                    "btn-tool-exit",
                    self.tool.label(),
                    ButtonStyle::Primary,
                    cx,
                    |this, cx| this.set_tool(Tool::Select, cx),
                ))
            })
            .child(div().w_2())
            .when(!self.selected.is_empty() && !self.is_home(), |bar| {
                bar.child(self.tool_button("btn-convert", "CONVERT TO IC", ButtonStyle::Primary, cx, |this, cx| {
                    this.open_convert_dialog(cx);
                }))
            })
            .child(div().w_2())
            .child(self.tool_button("btn-save", "SAVE", ButtonStyle::Default, cx, |this, cx| {
                this.do_save(cx);
            }))
            .child(self.tool_button("btn-load", "LOAD", ButtonStyle::Default, cx, |this, cx| {
                this.do_load(cx);
            }))
    }

    fn render_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rail = div()
            .flex()
            .flex_row()
            .h_full()
            .flex_shrink_0()
            .bg(col(PANEL))
            .border_r_1()
            .border_color(col(BORDER));
        let mut icons = div().flex().flex_col().gap_1().p_1().items_center();
        for (id, label, tab) in [
            ("rail-explorer", "FILES", RailTab::Explorer),
            ("rail-parts", "PARTS", RailTab::Components),
            ("rail-ics", "ICS", RailTab::Ics),
            ("rail-doc", "DOC", RailTab::Doc),
        ] {
            let active = self.rail == tab;
            icons = icons.child(
                div()
                    .id(id)
                    .px_1()
                    .py(px(6.))
                    .rounded_sm()
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .text_color(col(if active { ACCENT } else { DIM }))
                    .bg(if active { alpha(col(ACCENT), 0.14) } else { alpha(col(0xffffff), 0.) })
                    .hover(|s| s.bg(alpha(col(0xffffff), 0.07)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.rail = tab;
                        this.rail_collapsed = false;
                        this.search_focus = None;
                        cx.notify();
                    })),
            );
        }
        icons = icons.child(div().flex_1()).child(
            div()
                .id("rail-collapse")
                .px_1()
                .py(px(4.))
                .rounded_sm()
                .text_size(px(12.))
                .cursor_pointer()
                .text_color(col(DIM))
                .hover(|s| s.bg(alpha(col(0xffffff), 0.07)))
                .child(if self.rail_collapsed { "»" } else { "«" })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.rail_collapsed = !this.rail_collapsed;
                    cx.notify();
                })),
        );
        rail = rail.child(icons);
        if !self.rail_collapsed {
            let panel: AnyElement = match self.rail {
                RailTab::Explorer => self.render_explorer(cx),
                RailTab::Components => self.render_parts(cx),
                RailTab::Ics => self.render_ic_browser(cx),
                RailTab::Doc => self.render_doc_tools(cx),
            };
            rail = rail.child(panel);
        }
        rail.into_any_element()
    }

    /// Directory the explorer action buttons operate on: the selected
    /// folder (or the selected file's parent), else the project root.
    fn explorer_target_dir(&self) -> Option<PathBuf> {
        let root = self.project.as_ref()?.root.clone();
        match &self.explorer_selected {
            Some(rel) => {
                let abs = root.join(rel);
                if abs.is_dir() {
                    Some(abs)
                } else {
                    abs.parent().map(|p| p.to_path_buf())
                }
            }
            None => Some(root),
        }
    }

    fn render_explorer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(proj) = self.project.clone() else {
            return div()
                .id("rail-exp-empty")
                .w(px(RAIL_W))
                .h_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_2()
                .child(
                    div()
                        .child("EXPLORER")
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(alpha(col(DIM), 0.9)),
                )
                .child(
                    div()
                        .child("No project open.")
                        .text_size(px(11.))
                        .text_color(alpha(col(DIM), 0.8)),
                )
                .child(self.tool_button("exp-open-proj", "Open Project…", ButtonStyle::Default, cx, |this, cx| {
                    this.pick_project_folder(cx);
                }))
                .into_any_element();
        };
        if self.tree_cache.is_none() || self.tree_cache_root.as_ref() != Some(&proj.root) {
            self.tree_cache = Some(proj.scan());
            self.tree_cache_root = Some(proj.root.clone());
        }
        let rows = explorer_rows(self.tree_cache.as_ref().unwrap(), &self.collapsed_dirs);
        let mut panel = div()
            .id("rail-exp")
            .w(px(RAIL_W))
            .h_full()
            .flex_shrink()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .overflow_y_scroll();
        panel = panel
            .child(
                div()
                    .child(proj.meta.name.to_uppercase())
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(alpha(col(DIM), 0.9))
                    .px_1(),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(self.tool_button("exp-new-circ", "+Cir", ButtonStyle::Default, cx, |this, cx| {
                        if let Some(dir) = this.explorer_target_dir() {
                            this.prompt = Some(TextPrompt {
                                title: "New Circuit".into(),
                                label: "CIRCUIT NAME (.lcr)".into(),
                                value: "untitled".into(),
                                action: PromptAction::NewCircuitIn(dir),
                            });
                            cx.notify();
                        }
                    }))
                    .child(self.tool_button("exp-new-ic", "+IC", ButtonStyle::Default, cx, |this, cx| {
                        if let Some(dir) = this.explorer_target_dir() {
                            this.prompt = Some(TextPrompt {
                                title: "New IC".into(),
                                label: "IC NAME (.lic)".into(),
                                value: "untitled".into(),
                                action: PromptAction::NewIcIn(dir),
                            });
                            cx.notify();
                        }
                    }))
                    .child(self.tool_button("exp-new-dir", "+Dir", ButtonStyle::Default, cx, |this, cx| {
                        if let Some(dir) = this.explorer_target_dir() {
                            this.prompt = Some(TextPrompt {
                                title: "New Folder".into(),
                                label: "FOLDER NAME".into(),
                                value: "untitled".into(),
                                action: PromptAction::NewFolderIn(dir),
                            });
                            cx.notify();
                        }
                    }))
                    .child(self.tool_button("exp-ren", "Ren", ButtonStyle::Default, cx, |this, cx| {
                        if let Some(rel) = this.explorer_selected.clone() {
                            let stem = rel
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("untitled")
                                .to_string();
                            this.prompt = Some(TextPrompt {
                                title: "Rename".into(),
                                label: "NEW NAME".into(),
                                value: stem,
                                action: PromptAction::RenameFile {
                                    from: this.project.as_ref().map(|p| p.root.join(&rel)).unwrap_or(rel),
                                },
                            });
                            cx.notify();
                        } else {
                            this.status = "Select a file or folder to rename".into();
                            cx.notify();
                        }
                    }))
                    .child(self.tool_button("exp-del", "Del", ButtonStyle::Danger, cx, |this, cx| {
                        if let Some(rel) = this.explorer_selected.clone() {
                            this.confirm = Some(ConfirmState {
                                title: "Delete".into(),
                                message: format!("Delete \"{}\"? This cannot be undone.", rel.to_string_lossy()),
                                action: ConfirmAction::DeletePaths(vec![rel]),
                                destructive: true,
                            });
                            cx.notify();
                        }
                    })),
            );
        for (i, row) in rows.into_iter().enumerate() {
            let name = row
                .rel
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("?")
                .to_string();
            let rel = row.rel.clone();
            let is_sel = self.explorer_selected.as_ref() == Some(&rel);
            let dirty_open = self.tabs.iter().any(|t| {
                t.path.as_ref().map(|p| self.project.as_ref().map(|pr| pr.root.join(&rel) == *p).unwrap_or(false)).unwrap_or(false) && t.dirty
            });
            let label = if row.is_dir {
                let open = !self.collapsed_dirs.contains(&rel);
                format!("{} {}", if open { "▾" } else { "▸" }, name)
            } else {
                format!("{name}{}", if dirty_open { " ●" } else { "" })
            };
            let dot = if row.is_dir {
                None
            } else {
                Some(match row.kind {
                    Some(DocKind::Circuit) => col(ACCENT),
                    Some(DocKind::Ic) => col(0xd29922),
                    _ => col(DIM),
                })
            };
            panel = panel.child(
                div()
                    .id(("exp-row", i))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl(px(4. + row.depth as f32 * 12.))
                    .pr(px(2.))
                    .py(px(2.))
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(if is_sel { alpha(col(ACCENT), 0.14) } else { alpha(col(0xffffff), 0.) })
                    .hover(|s| s.bg(alpha(col(0xffffff), 0.07)))
                    .when_some(dot, |row, c| {
                        row.child(
                            div().size(px(7.)).rounded_full().bg(c).flex_shrink_0(),
                        )
                    })
                    .child(
                        div()
                            .child(label)
                            .text_size(px(11.))
                            .text_color(col(if row.is_dir { DIM } else { TEXT })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.explorer_selected = Some(rel.clone());
                        this.search_focus = None;
                        if row.is_dir {
                            if this.collapsed_dirs.contains(&rel) {
                                this.collapsed_dirs.remove(&rel);
                            } else {
                                this.collapsed_dirs.insert(rel.clone());
                            }
                            cx.notify();
                            return;
                        }
                        if let Some(proj) = this.project.clone() {
                            this.open_path(proj.root.join(&rel), cx);
                            return;
                        }
                        cx.notify();
                    })),
            );
        }
        panel.into_any_element()
    }

    fn search_box(&mut self, field: SearchField, id: &'static str, placeholder: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let (value, focused) = match field {
            SearchField::Components => (self.comp_search.clone(), self.search_focus == Some(SearchField::Components)),
            SearchField::Ics => (self.ic_search.clone(), self.search_focus == Some(SearchField::Ics)),
        };
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(3.))
            .rounded_sm()
            .bg(col(0x0d1117))
            .border_1()
            .border_color(if focused { col(ACCENT) } else { col(BORDER) })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.search_focus = Some(field);
                cx.notify();
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_1()
                    .child(if value.is_empty() {
                        placeholder.to_string()
                    } else {
                        format!("{}{}", value, if focused { "▏" } else { "" })
                    })
                    .text_size(px(11.))
                    .text_color(col(if value.is_empty() { DIM } else { TEXT })),
            )
            .when(!value.is_empty(), |row| {
                let clear_ix: u32 = match field {
                    SearchField::Components => 0,
                    SearchField::Ics => 1,
                };
                row.child(
                    div()
                        .id(("search-x", clear_ix))
                        .child("×")
                        .text_size(px(13.))
                        .text_color(alpha(col(DIM), 0.9))
                        .cursor_pointer()
                        .hover(|s| s.text_color(col(TEXT)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match field {
                                SearchField::Components => this.comp_search.clear(),
                                SearchField::Ics => this.ic_search.clear(),
                            }
                            cx.notify();
                            cx.stop_propagation();
                        })),
                )
            })
    }

    fn render_parts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let kinds = filter_kinds(&self.comp_search, self.comp_filter);
        let mut panel = div()
            .id("rail-parts")
            .w(px(RAIL_W))
            .h_full()
            .flex_shrink()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .child(
                div()
                    .child("COMPONENTS")
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(alpha(col(DIM), 0.9))
                    .px_1(),
            )
            .child(self.search_box(SearchField::Components, "parts-search", "Search parts…", cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(
                        [CompFilter::All, CompFilter::Inputs, CompFilter::Outputs, CompFilter::Logic]
                            .into_iter()
                            .enumerate()
                            .map(|(i, f)| {
                                let on = self.comp_filter == f;
                                div()
                                    .id(("chip", i))
                                    .px_2()
                                    .py(px(1.))
                                    .rounded_sm()
                                    .text_size(px(10.))
                                    .cursor_pointer()
                                    .text_color(col(if on { BG } else { TEXT }))
                                    .bg(if on { col(ACCENT) } else { alpha(col(0xffffff), 0.07) })
                                    .hover(|s| s.bg(if on { col(ACCENT) } else { alpha(col(0xffffff), 0.14) }))
                                    .child(f.label())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.comp_filter = f;
                                        cx.notify();
                                    }))
                            }),
                    ),
            );
        for (i, k) in kinds.into_iter().enumerate() {
            panel = panel.child(self.component_row(k, "rail-pal", i, cx));
        }
        panel = panel.child(div().flex_1()).child(
            div()
                .child("Click to place at the canvas centre")
                .text_size(px(9.))
                .text_color(alpha(col(DIM), 0.55))
                .px_1(),
        );
        panel.into_any_element()
    }

    /// One clickable row in the DOC rail.
    fn doc_row(
        &self,
        id: &'static str,
        label: String,
        active: bool,
        cx: &mut Context<LogixApp>,
        on_click: impl Fn(&mut LogixApp, &mut Context<LogixApp>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(col(if active { ACCENT } else { TEXT }))
            .bg(if active { alpha(col(ACCENT), 0.14) } else { alpha(col(0xffffff), 0.0) })
            .hover(|s| s.bg(alpha(col(0xffffff), 0.07)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
    }

    /// DOCUMENT rail: drawing tools, image/SVG import, annotations + grid.
    fn render_doc_tools(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let visible = !self.is_home() && self.circuit.doc.visible;
        let grid = self.grid();
        let mut panel = div()
            .id("rail-doc")
            .w(px(RAIL_W))
            .h_full()
            .flex_shrink()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .child(
                div()
                    .child("DOCUMENT")
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(alpha(col(DIM), 0.9))
                    .px_1(),
            );
        panel = panel
            .child(self.doc_row("doc-pen", "✏ Pencil (P)".into(), self.tool == Tool::Pencil, cx, |this, cx| this.set_tool(Tool::Pencil, cx)))
            .child(self.doc_row("doc-text", "T Text (X)".into(), self.tool == Tool::Text, cx, |this, cx| this.set_tool(Tool::Text, cx)))
            .child(self.doc_row("doc-rect", "▭ Rectangle (R)".into(), self.tool == Tool::Rect, cx, |this, cx| this.set_tool(Tool::Rect, cx)))
            .child(self.doc_row("doc-ellipse", "◯ Ellipse (O)".into(), self.tool == Tool::Ellipse, cx, |this, cx| this.set_tool(Tool::Ellipse, cx)))
            .child(self.doc_row("doc-tri", "△ Triangle".into(), self.tool == Tool::Triangle, cx, |this, cx| this.set_tool(Tool::Triangle, cx)))
            .child(self.doc_row("doc-poly", "⬠ Polygon (G)".into(), self.tool == Tool::Polygon, cx, |this, cx| this.set_tool(Tool::Polygon, cx)))
            .child(self.doc_row("doc-image", "🖼 Add Image… (Ctrl+I)".into(), false, cx, |this, cx| this.pick_import_image(cx)))
            .child(self.doc_row("doc-svg", "⧉ Add SVG… (Ctrl+G)".into(), false, cx, |this, cx| this.pick_import_svg(cx)))
            .child(
                div()
                    .child("DRAWING — Esc returns to Select; double-click closes a polygon; right-click cancels")
                    .text_size(px(9.))
                    .text_color(alpha(col(DIM), 0.55))
                    .px_1(),
            );

        // Grid properties (per document; Home edits the default).
        let mut block = div().flex().flex_col().gap_1();
        block = block.child(
            div()
                .child("GRID")
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(alpha(col(DIM), 0.9))
                .px_1(),
        );
        block = block.child(self.doc_row("doc-grid", format!("{} Grid", if grid.show { "✓" } else { " " }), false, cx, |this, cx| this.toggle_grid(cx)));
        block = block.child(self.doc_row("doc-grid-style", format!("   Style: {}", grid_style_name(grid.style)), false, cx, |this, cx| this.cycle_grid_style(cx)));
        block = block.child(self.doc_row("doc-grid-pitch", format!("   Pitch: {}", grid.pitch), false, cx, |this, cx| this.cycle_grid_pitch(cx)));
        block = block.child(self.doc_row("doc-grid-sub", format!("   Major every: {}", grid.subdivisions), false, cx, |this, cx| this.cycle_grid_subdiv(cx)));
        block = block.child(self.doc_row("doc-grid-axes", format!("{} Origin axes", if grid.axes { "✓" } else { " " }), false, cx, |this, cx| this.toggle_axes(cx)));
        panel = panel.child(block);

        if !self.is_home() {
            let shape_n = self.circuit.doc.shapes.len();
            panel = panel
                .child(
                    div()
                        .child("ANNOTATIONS")
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(alpha(col(DIM), 0.9))
                        .px_1(),
                )
                .child(self.doc_row("doc-vis", format!("{} Show annotations ({})", if visible { "✓" } else { " " }, shape_n), false, cx, |this, cx| {
                    this.toggle_annotations(cx);
                }));
        }
        panel.into_any_element()
    }

    fn component_row(&mut self, k: Kind, prefix: &'static str, i: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let color = kind_color(k);
        div()
            .id((prefix, i))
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
    }

    fn render_ic_browser(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let q = self.ic_search.trim().to_lowercase();
        let matches = |name: &str| q.is_empty() || name.to_lowercase().contains(&q);
        let mut proj_defs: Vec<(String, String, String, usize)> = Vec::new();
        let mut global_defs: Vec<(String, String, String, usize)> = Vec::new();
        for (i, e) in self.ic_lib.entries.iter().enumerate() {
            if !matches(&e.name) && !e.description.to_lowercase().contains(&q) {
                continue;
            }
            let sub = format!("{} in → {} out", e.def.num_inputs(), e.def.num_outputs());
            match e.scope {
                IcScope::Project => proj_defs.push((e.name.clone(), sub, e.description.clone(), i)),
                _ => global_defs.push((e.name.clone(), sub, e.description.clone(), i)),
            }
        }
        let mut panel = div()
            .id("rail-ics")
            .w(px(RAIL_W))
            .h_full()
            .flex_shrink()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .child(
                div()
                    .child("ICS")
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(col(0xd29922))
                    .px_1(),
            )
            .child(self.search_box(SearchField::Ics, "ics-search", "Search ICs…", cx));
        let group = |title: &'static str, list: Vec<(String, String, String, usize)>| {
            let mut g = div().flex().flex_col().gap_1().child(
                div()
                    .child(title)
                    .text_size(px(9.))
                    .text_color(alpha(col(DIM), 0.9))
                    .px_1(),
            );
            for (j, (name, sub, desc, lib_ix)) in list.into_iter().enumerate() {
                let mut row = div()
                    .id((if title == "PROJECT" { "icp" } else { "icg" }, j))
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
                            .child(name)
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(col(0xd29922)),
                    )
                    .child(
                        div()
                            .child(sub)
                            .text_size(px(9.))
                            .text_color(alpha(col(DIM), 0.8)),
                    );
                if !desc.is_empty() {
                    row = row.child(
                        div()
                            .child(desc.chars().take(60).collect::<String>())
                            .text_size(px(9.))
                            .text_color(alpha(col(DIM), 0.6)),
                    );
                }
                g = g.child(
                    row
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(entry) = this.ic_lib.entries.get(lib_ix).cloned() {
                                this.place_ic(&entry, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev, _, cx| {
                                if let Some(entry) = this.ic_lib.entries.get(lib_ix).cloned() {
                                    match entry.path {
                                        Some(path) => this.open_path(path, cx),
                                        None => {
                                            this.status = "Built-in ICs can't be edited".into();
                                            cx.notify();
                                        }
                                    }
                                }
                                let _ = ev;
                                cx.stop_propagation();
                            }),
                        ),
                );
            }
            g
        };
        if !proj_defs.is_empty() || self.project.is_some() {
            panel = panel.child(group("PROJECT", proj_defs));
        }
        panel = panel.child(group("GLOBAL", global_defs));
        if self.ic_lib.entries.is_empty() {
            panel = panel.child(
                div()
                    .child("No ICs yet — select components and press C to convert them into one.")
                    .text_size(px(10.))
                    .text_color(alpha(col(DIM), 0.7))
                    .px_1(),
            );
        }
        panel.into_any_element()
    }

    fn place_ic(&mut self, entry: &IcEntry, cx: &mut Context<Self>) {
        if self.is_home() {
            self.status = "Open a circuit tab first".into();
            cx.notify();
            return;
        }
        let def = entry.def.clone();
        if self.would_create_loop(&def) {
            self.status = format!(
                "Can't place {} here — it already contains this document (loop)",
                def.name
            )
            .into();
            cx.notify();
            return;
        }
        let source = Some(IcSource { scope: entry.scope, id: entry.id.clone() });
        let (w, h) = ic_size(&def);
        let spot = self.center_spot(w, h);
        let id = self.circuit.add_ic_ref(def.clone(), source, spot.0, spot.1);
        self.selected.clear();
        self.selected.insert(id);
        self.mark_dirty();
        self.status = format!("IC {} placed — wire its pins like any gate", def.name).into();
        self.settle_now(cx);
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
            let is_sel = self.selected.contains(&id);
            let color = kind_color(kind);
            let is_dragging = self.dragging.as_ref().map(|d| d.ids.contains(&id)).unwrap_or(false);
            let element_pos = self.element_pos(point(px(c.x), px(c.y)));

            // Body content per kind
            let body = match kind {
                Kind::Input => {
                    let on = c.state;
                    let label = c.display_label("IN");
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
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_center()
                                .child(label)
                                .text_size(px((8. * zoom).max(6.)))
                                .text_color(alpha(col(DIM), 0.7)),
                        )
                }
                Kind::Led => {
                    let on = c.inputs.first().copied().unwrap_or(false);
                    let label = c.display_label("LED");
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
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_center()
                                .child(label)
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
                    let label = c.display_label("BTN");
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
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_center()
                                .child(label)
                                .text_size(px((8. * zoom).max(6.)))
                                .text_color(alpha(col(DIM), 0.7)),
                        )
                }
                Kind::ConstHi | Kind::ConstLo | Kind::Step => {
                    let on = match kind {
                        Kind::ConstHi => true,
                        Kind::ConstLo => false,
                        _ => c.out || c.acc_ms > 0,
                    };
                    let label = match kind {
                        Kind::ConstHi => "HI",
                        Kind::ConstLo => "LO",
                        _ => "STEP",
                    };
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
                                .child(label)
                                .text_size(px((8. * zoom).max(6.)))
                                .text_color(alpha(col(DIM), 0.7)),
                        )
                }
                Kind::SwitchBank | Kind::BtnBank => {
                    let w = c.data_w.max(1) as usize;
                    let round = kind == Kind::BtnBank;
                    let mut row = div().flex().flex_row().items_center().size_full().gap(px(3.)).px(px(8. * zoom));
                    for i in 0..w {
                        let on = c.sbits.get(i).copied().unwrap_or(false);
                        let cell = div()
                            .flex_1()
                            .h(px((30. * zoom).max(10.)))
                            .bg(col(if on { HIGH } else { LOW }))
                            .border_1()
                            .border_color(col(if on { 0x86efac } else { BORDER }));
                        row = row.child(if round { cell.rounded_full() } else { cell.rounded_sm() });
                    }
                    row
                }
                Kind::Keypad => {
                    let cols = c.data_w.max(1) as usize;
                    let rows = c.data_h.max(1) as usize;
                    let pressed = c.pressed;
                    let mut grid = div().flex().flex_col().size_full().gap(px(3.)).p(px(8. * zoom));
                    for r in 0..rows {
                        let mut row = div().flex().flex_row().gap(px(3.)).flex_1();
                        for cc in 0..cols {
                            let idx = r * cols + cc;
                            let is_down = pressed == idx + 1;
                            let label = if cols * rows <= 16 {
                                format!("{:X}", idx)
                            } else {
                                format!("{}", idx)
                            };
                            row = row.child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_sm()
                                    .bg(col(if is_down { ACCENT } else { PANEL_2 }))
                                    .border_1()
                                    .border_color(col(if is_down { ACCENT } else { BORDER }))
                                    .child(
                                        div()
                                            .child(label)
                                            .text_size(px((11. * zoom).max(6.)))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(col(if is_down { BG } else { TEXT })),
                                    ),
                            );
                        }
                        grid = grid.child(row);
                    }
                    grid
                }
                Kind::Register | Kind::Counter | Kind::Ram | Kind::Mux | Kind::Demux
                | Kind::Adder | Kind::Shift | Kind::Split | Kind::Merge => {
                    let dims = match kind {
                        Kind::Ram => format!("{}x{}", c.data_w, c.data_h),
                        Kind::Mux => format!("{}:1", c.data_w),
                        Kind::Demux => format!("1:{}", c.data_w),
                        _ => format!("{}", c.data_w),
                    };
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .gap(px(1.))
                        .child(
                            div()
                                .child(kind.name())
                                .text_size(px((12. * zoom).max(7.)))
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(TEXT)),
                        )
                        .child(
                            div()
                                .child(dims)
                                .text_size(px((9. * zoom).max(6.)))
                                .text_color(col(ACCENT)),
                        )
                }
                Kind::Rgb => {
                    let packed = rgb_live(&c.inputs, c.rgb_depth);
                    let (rr, gg, bb) = unpack_rgb(packed, c.rgb_depth);
                    let raw = ((rr as u32) << 16) | ((gg as u32) << 8) | (bb as u32);
                    let label = c.display_label("RGB");
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .gap(px(2.))
                        .child(
                            div()
                                .size(px(30. * zoom))
                                .rounded_full()
                                .bg(col(raw))
                                .border_2()
                                .border_color(col(BORDER)),
                        )
                        .child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_center()
                                .child(label)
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
                    let (def_name, _def_desc, n_in, n_out) = match &c.ic {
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
                    let cframe = c.cframe.clone();
                    let (mw, mh, cd) = (c.mx_w, c.mx_h, c.cdepth);
                    div().size_full().child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| {
                                paint_matrix(window, bounds, mw, mh, &frame, &cframe, cd, zoom)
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
                .cursor(if matches!(
                    kind,
                    Kind::Input
                        | Kind::Clock
                        | Kind::Step
                        | Kind::SwitchBank
                        | Kind::BtnBank
                        | Kind::Keypad
                ) {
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
                        this.component_mouse_down(id, ev.position, ev.modifiers.control, cx);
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
                let v = c.out_bit(ix);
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

            // Multi-bit parts: pin labels from the bus layout.
            if matches!(
                kind,
                Kind::Register
                    | Kind::Counter
                    | Kind::Ram
                    | Kind::Mux
                    | Kind::Demux
                    | Kind::Adder
                    | Kind::Shift
            ) {
                for ix in 0..c.num_inputs() {
                    let (_, y) = c.pin_at(PinSide::In, ix);
                    let label = c.bus_pin_label(PinSide::In, ix);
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
                for ix in 0..c.num_outputs() {
                    let (_, y) = c.pin_at(PinSide::Out, ix);
                    let label = c.bus_pin_label(PinSide::Out, ix);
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

    /// Positioned non-interactive divs for text and image shapes (they need
    /// the element tree — the low-level paint API can't draw text, and images
    /// need gpui's decoder/cache).
    fn render_doc_divs(&mut self, _cx: &mut Context<Self>) -> Vec<AnyElement> {
        let pan = self.pan;
        let zoom = self.zoom;
        let mut out = Vec::new();
        for s in self.shapes_sorted() {
            match &s.kind {
                ShapeKind::Text { x, y, text, size } => {
                    let color = s.style.fill.or(s.style.stroke).unwrap_or(TEXT);
                    out.push(
                        div()
                            .absolute()
                            .left(px(f32::from(pan.x) + x * zoom))
                            .top(px(f32::from(pan.y) + y * zoom))
                            .child(text.clone())
                            .text_size(px(size.max(4.) * zoom))
                            .font_weight(FontWeight::BOLD)
                            .text_color(alpha(col(color), s.style.opacity))
                            .into_any_element(),
                    );
                }
                ShapeKind::Image { x, y, w, h, asset } => {
                    let image = match self.doc_img_cache.get(&s.id) {
                        Some(img) => img.clone(),
                        None => {
                            let fmt = match asset.fmt.as_str() {
                                "jpg" | "jpeg" => ImageFormat::Jpeg,
                                "webp" => ImageFormat::Webp,
                                "gif" => ImageFormat::Gif,
                                "bmp" => ImageFormat::Bmp,
                                _ => ImageFormat::Png,
                            };
                            let img = Arc::new(Image::from_bytes(fmt, asset.data.clone()));
                            self.doc_img_cache.insert(s.id, img.clone());
                            img
                        }
                    };
                    out.push(
                        div()
                            .absolute()
                            .left(px(f32::from(pan.x) + x * zoom))
                            .top(px(f32::from(pan.y) + y * zoom))
                            .w(px((w * zoom).max(1.)))
                            .h(px((h * zoom).max(1.)))
                            .opacity(s.style.opacity)
                            .child(img(image).size_full())
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }
        out
    }

    /// Floating style panel for the current shape selection (fill/stroke
    /// swatches, opacity, dash, z-order, transforms). Passive UI: shown
    /// whenever shapes are selected.
    fn render_style_panel(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.is_home() || self.selected_shapes.is_empty() {
            return None;
        }
        // Reflect the first selected shape's current style.
        let id = *self.selected_shapes.iter().next()?;
        let s = self.circuit.doc.shape(id)?;
        let st = s.style;
        let behind = s.behind;
        let is_text = matches!(s.kind, ShapeKind::Text { .. });
        let st_snapshot = st;

        let swatch_row = |prefix: &'static str,
                          color_target: ColorTarget,
                          cx: &mut Context<LogixApp>|
         -> Stateful<Div> {
            let mut row = div().id((prefix, 0usize)).flex().flex_wrap().gap_1();
            for (i, c) in [None]
                .into_iter()
                .chain(SHAPE_COLORS.map(Some))
                .enumerate()
            {
                let highlight = c.is_some()
                    && match color_target {
                        ColorTarget::Fill => st_snapshot.fill == c,
                        ColorTarget::Stroke => st_snapshot.stroke == c,
                    };
                row = row.child(
                    div()
                        .id(("sw", i))
                        .size(px(18.))
                        .rounded_sm()
                        .border_1()
                        .border_color(col(if highlight { ACCENT } else { BORDER }))
                        .when(highlight, |el| el.border_2())
                        .cursor_pointer()
                        .when_some(c, |el, c| el.bg(col(c)))
                        .when(c.is_none(), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .justify_center()
                                    .child("∅")
                                    .text_size(px(10.))
                                    .text_color(col(DIM)),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _, cx| match color_target {
                            ColorTarget::Fill => this.apply_fill(c, cx),
                            ColorTarget::Stroke => this.apply_stroke(c, cx),
                        })),
                );
            }
            row
        };

        let panel = div()
            .id("style-panel")
            .absolute()
            .right_4()
            .bottom_4()
            .w(px(256.))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(col(PANEL_2))
            .border_1()
            .border_color(col(BORDER))
            .shadow_xl()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| {
                // Swallow clicks so they don't reach the canvas underneath.
                cx.stop_propagation();
            }))
            .child(
                div()
                    .child(format!(
                        "SHAPE STYLE — {} selected",
                        self.selected_shapes.len()
                    ))
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(alpha(col(DIM), 0.9)),
            )
            .child(
                div()
                    .child(if is_text { "TEXT COLOR" } else { "FILL" })
                    .text_size(px(9.))
                    .text_color(col(DIM)),
            )
            .child(swatch_row("fill", ColorTarget::Fill, cx))
            .child(
                div()
                    .child("STROKE")
                    .text_size(px(9.))
                    .text_color(col(DIM)),
            )
            .child(swatch_row("stroke", ColorTarget::Stroke, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(self.tool_button("sp-width", "STROKE ×2", ButtonStyle::Default, cx, |this, cx| {
                        this.cycle_stroke_w(cx);
                    }))
                    .child(self.tool_button("sp-dash", if st.dash == Dash::Dashed { "SOLID" } else { "DASH" }, ButtonStyle::Default, cx, |this, cx| {
                        this.toggle_dash(cx);
                    }))
                    .child(self.tool_button("sp-opacity", "OPACITY", ButtonStyle::Default, cx, |this, cx| {
                        this.cycle_opacity(cx);
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(self.tool_button("sp-front", "FRONT", ButtonStyle::Default, cx, |this, cx| {
                        this.z_order_selection(true, cx);
                    }))
                    .child(self.tool_button("sp-back", "BACK", ButtonStyle::Default, cx, |this, cx| {
                        this.z_order_selection(false, cx);
                    }))
                    .child(self.tool_button("sp-flip", "FLIP H", ButtonStyle::Default, cx, |this, cx| {
                        this.transform_selection(DocLayer::flip_h, cx);
                    }))
                    .child(self.tool_button("sp-rotate", "ROT 90°", ButtonStyle::Default, cx, |this, cx| {
                        this.transform_selection(DocLayer::rotate_90, cx);
                    }))
                    .child(self.tool_button("sp-behind", if behind { "OVER" } else { "UNDER" }, ButtonStyle::Default, cx, |this, cx| {
                        this.toggle_behind(cx);
                    })),
            );
        Some(panel.into_any_element())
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
                        "{}  ·  {} components  ·  {} wires  ·  {} shapes  ·  {} selected  ·  zoom {}%",
                        if self.running { "RUNNING" } else { "PAUSED" },
                        self.circuit.components.len(),
                        self.circuit.wires.len(),
                        self.circuit.doc.shapes.len(),
                        self.selected.len() + self.selected_shapes.len(),
                        (self.zoom * 100.) as i32
                    ))
                    .text_size(px(11.))
                    .text_color(alpha(col(DIM), 0.7)),
            )
            .child(
                div()
                    .child(self.tool.hint())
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
                // Drawing tools let the click through to the canvas.
                if this.tool == Tool::Select && this.place_asset.is_none() {
                    this.pin_clicked(pref, ev.position, cx);
                    cx.stop_propagation();
                }
            }),
        )
}

/// Screen-space spacing below which a grid class is hidden (LOD rule).
const GRID_MIN_SPACING: f32 = 8.;
/// Screen-space spacing below which the dot mode switches off (dots cost one
/// quad per cell — never draw a dot field finer than this).
const GRID_MIN_DOT_SPACING: f32 = 14.;
/// Hard budget on painted grid quads; widens the drawn pitch beyond it.
const GRID_MAX_QUADS: usize = 600;

/// Which grid classes to paint at the current zoom. Pure — tested.
fn grid_layers(pitch: f32, subdivisions: u32, zoom: f32) -> (bool, bool, bool) {
    // (minor, major, dots)
    let minor_screen = pitch * zoom;
    let major_screen = pitch * subdivisions.max(1) as f32 * zoom;
    let minor = minor_screen >= GRID_MIN_SPACING;
    let major = major_screen >= GRID_MIN_SPACING && subdivisions.max(1) > 1;
    let dots = minor_screen >= GRID_MIN_DOT_SPACING;
    (minor, major, dots)
}

fn paint_grid(window: &mut gpui::Window, bounds: Bounds<Pixels>, pan: Point<Pixels>, zoom: f32, grid: GridProps) {
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let px_x0 = f32::from(pan.x);
    let px_y0 = f32::from(pan.y);

    let paint_lines = |window: &mut gpui::Window, step_canvas: f32, a: f32, thick: f32| {
        let step_screen = (step_canvas * zoom).max(step_canvas.max(1.));
        let m0x = ((0. - px_x0) / step_screen).floor() as i32;
        let m1x = ((w - px_x0) / step_screen).ceil() as i32;
        let m0y = ((0. - px_y0) / step_screen).floor() as i32;
        let m1y = ((h - px_y0) / step_screen).ceil() as i32;
        for m in m0x..=m1x {
            let x = px(x0 + m as f32 * step_screen);
            window.paint_quad(fill(
                Bounds { origin: point(x, bounds.origin.y), size: size(px(thick), bounds.size.height) },
                alpha(col(0xffffff), a),
            ));
        }
        for m in m0y..=m1y {
            let y = px(y0 + m as f32 * step_screen);
            window.paint_quad(fill(
                Bounds { origin: point(bounds.origin.x, y), size: size(bounds.size.width, px(thick)) },
                alpha(col(0xffffff), a),
            ));
        }
    };
    let paint_dots = |window: &mut gpui::Window, step_canvas: f32, a: f32, dot: f32| {
        let step_screen = (step_canvas * zoom).max(step_canvas.max(1.));
        let m0x = ((0. - px_x0) / step_screen).floor() as i32;
        let m1x = ((w - px_x0) / step_screen).ceil() as i32;
        let m0y = ((0. - px_y0) / step_screen).floor() as i32;
        let m1y = ((h - px_y0) / step_screen).ceil() as i32;
        // Budget guard: widen the pitch rather than paint an unbounded field.
        let count = (m1x - m0x + 1).max(0) as usize * (m1y - m0y + 1).max(0) as usize;
        let step_screen = if count > GRID_MAX_QUADS {
            step_screen * ((count as f32 / GRID_MAX_QUADS as f32).sqrt().ceil())
        } else {
            step_screen
        };
        let step_screen = step_screen.max(GRID_MIN_DOT_SPACING);
        let m0x = ((0. - px_x0) / step_screen).floor() as i32;
        let m1x = ((w - px_x0) / step_screen).ceil() as i32;
        let m0y = ((0. - px_y0) / step_screen).floor() as i32;
        let m1y = ((h - px_y0) / step_screen).ceil() as i32;
        for mx in m0x..=m1x {
            for my in m0y..=m1y {
                let x = px(x0 + mx as f32 * step_screen);
                let y = px(y0 + my as f32 * step_screen);
                window.paint_quad(fill(
                    Bounds { origin: point(x, y), size: size(px(dot), px(dot)) },
                    alpha(col(0xffffff), a),
                ));
            }
        }
    };

    let (minor_on, major_on, dots_ok) = grid_layers(grid.pitch, grid.subdivisions, zoom);
    let major_pitch = grid.major_pitch();
    let draw_minor = match grid.style {
        GridStyle::Lines => minor_on,
        GridStyle::Dots => minor_on && dots_ok,
        GridStyle::Mixed => minor_on && dots_ok,
    };
    match grid.style {
        GridStyle::Lines => {
            if draw_minor {
                paint_lines(window, grid.pitch, 0.035, 1.);
            }
            if major_on {
                paint_lines(window, major_pitch, 0.07, 1.);
            }
        }
        GridStyle::Dots => {
            if draw_minor {
                paint_dots(window, grid.pitch, 0.13, 1.6);
            }
            if major_on && major_pitch * zoom >= GRID_MIN_DOT_SPACING {
                paint_dots(window, major_pitch, 0.25, 2.4);
            }
        }
        GridStyle::Mixed => {
            if draw_minor {
                paint_dots(window, grid.pitch, 0.10, 1.6);
            }
            if major_on {
                paint_lines(window, major_pitch, 0.07, 1.);
            }
        }
    }

    // Origin axes (EasyEDA-style red crosshair at 0,0).
    if grid.axes {
        let ox = px(x0 + px_x0);
        let oy = px(y0 + px_y0);
        window.paint_quad(fill(
            Bounds { origin: point(ox, bounds.origin.y), size: size(px(1.), bounds.size.height) },
            alpha(col(0xf85149), 0.22),
        ));
        window.paint_quad(fill(
            Bounds { origin: point(bounds.origin.x, oy), size: size(bounds.size.width, px(1.)) },
            alpha(col(0xf85149), 0.22),
        ));
        // Origin marker.
        let m = 7.;
        window.paint_quad(fill(
            Bounds {
                origin: point(ox - px(m / 2.), oy - px(m / 2.)),
                size: size(px(m), px(m)),
            },
            alpha(col(0xf85149), 0.75),
        ));
    }
}

fn paint_scene(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    pan: Point<Pixels>,
    zoom: f32,
    wires: Vec<WireGeom>,
    pending: Option<(Point<Pixels>, Point<Pixels>)>,
    grid: GridProps,
    shapes_bg: Vec<Shape>,
) {
    // Document grid (window coordinates).
    if grid.show {
        paint_grid(window, bounds, pan, zoom, grid);
    }
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);

    // canvas coords (model space) -> window coords
    let win = |p: Point<Pixels>| {
        point(
            px(f32::from(p.x) * zoom + f32::from(pan.x) + x0),
            px(f32::from(p.y) * zoom + f32::from(pan.y) + y0),
        )
    };

    // Annotation shapes that sit under the circuit (z order).
    let cull_m = 80.;
    let lo_x = x0 - cull_m;
    let hi_x = x0 + f32::from(bounds.size.width) + cull_m;
    let lo_y = y0 - cull_m;
    let hi_y = y0 + f32::from(bounds.size.height) + cull_m;
    for s in &shapes_bg {
        paint_shape(window, s, &win, zoom, (lo_x, lo_y, hi_x, hi_y));
    }

    // Wires as S-curves (culled when fully offscreen)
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
        let width = if w.bus {
            px((5. * zoom).max(2.5))
        } else {
            px((2. * zoom).max(1.2))
        };
        let mut pb = PathBuilder::stroke(width);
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

/// Paint one annotation shape with the low-level path API. Text and image
/// shapes are rendered as divs (see `render_doc_divs`) and skipped here.
fn paint_shape(
    window: &mut gpui::Window,
    s: &Shape,
    win: &dyn Fn(Point<Pixels>) -> Point<Pixels>,
    zoom: f32,
    cull: (f32, f32, f32, f32),
) {
    if matches!(s.kind, ShapeKind::Text { .. } | ShapeKind::Image { .. }) {
        return;
    }
    let (x0, y0, x1, y1) = shape_bbox(&s.kind);
    let a = win(point(px(x0), px(y0)));
    let b = win(point(px(x1), px(y1)));
    let bx0 = f32::from(a.x).min(f32::from(b.x));
    let by0 = f32::from(a.y).min(f32::from(b.y));
    let bx1 = f32::from(a.x).max(f32::from(b.x));
    let by1 = f32::from(a.y).max(f32::from(b.y));
    if bx1 < cull.0 || bx0 > cull.2 || by1 < cull.1 || by0 > cull.3 {
        return;
    }
    let st = &s.style;
    let opacity = st.opacity.clamp(0.02, 1.);
    let stroke_col = st.stroke.map(|c| alpha(col(c), opacity));
    let fill_col = st.fill.map(|c| alpha(col(c), opacity));
    let stroke_w = px((st.stroke_w * zoom).max(1.));

    let build = |window: &mut gpui::Window, body: &dyn Fn(&mut PathBuilder), fill_col: Option<gpui::Hsla>, stroke_col: Option<gpui::Hsla>| {
        for (path_col, stroked) in [(fill_col, false), (stroke_col, true)] {
            let Some(path_col) = path_col else { continue };
            let mut pb = if stroked { PathBuilder::stroke(stroke_w) } else { PathBuilder::fill() };
            if st.dash == Dash::Dashed && stroked {
                pb = pb.dash_array(&[px(6. * zoom.max(0.25)), px(4. * zoom.max(0.25))]);
            }
            body(&mut pb);
            if let Ok(path) = pb.build() {
                window.paint_path(path, path_col);
            }
        }
    };

    match &s.kind {
        ShapeKind::Rect { x, y, w, h } => {
            let p = |dx: f32, dy: f32| win(point(px(x + dx), px(y + dy)));
            build(
                window,
                &|pb| {
                    pb.move_to(p(0., 0.));
                    pb.line_to(p(*w, 0.));
                    pb.line_to(p(*w, *h));
                    pb.line_to(p(0., *h));
                    pb.close();
                },
                fill_col,
                stroke_col,
            );
        }
        ShapeKind::Ellipse { cx, cy, rx, ry } => {
            let k = 0.55228475;
            let rx = rx.max(1.) * zoom;
            let ry = ry.max(1.) * zoom;
            let c = win(point(px(*cx), px(*cy)));
            let fx = f32::from(c.x);
            let fy = f32::from(c.y);
            let p = |dx: f32, dy: f32| point(px(fx + dx * rx), px(fy + dy * ry));
            build(
                window,
                &|pb| {
                    pb.move_to(p(1., 0.));
                    pb.cubic_bezier_to(p(0., 1.), p(1., k), p(k, 1.));
                    pb.cubic_bezier_to(p(-1., 0.), p(-k, 1.), p(-1., k));
                    pb.cubic_bezier_to(p(0., -1.), p(-1., -k), p(-k, -1.));
                    pb.cubic_bezier_to(p(1., 0.), p(k, -1.), p(1., -k));
                    pb.close();
                },
                fill_col,
                stroke_col,
            );
        }
        ShapeKind::Polygon { points } => {
            build(
                window,
                &|pb| {
                    for (i, (x, y)) in points.iter().enumerate() {
                        let p = win(point(px(*x), px(*y)));
                        if i == 0 {
                            pb.move_to(p);
                        } else {
                            pb.line_to(p);
                        }
                    }
                    pb.close();
                },
                fill_col,
                stroke_col,
            );
        }
        ShapeKind::Freehand { points } => {
            let Some(stroke_col) = stroke_col else { return };
            if points.len() < 2 {
                return;
            }
            let mut pb = PathBuilder::stroke(stroke_w);
            for (i, (x, y)) in points.iter().enumerate() {
                let p = win(point(px(*x), px(*y)));
                if i == 0 {
                    pb.move_to(p);
                } else {
                    pb.line_to(p);
                }
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, stroke_col);
            }
        }
        ShapeKind::Text { .. } | ShapeKind::Image { .. } => {}
    }
}

/// Foreground document painting: above-components shapes, live draft
/// preview, image placement preview, and selection outlines/handles.
fn paint_doc_fg(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    pan: Point<Pixels>,
    zoom: f32,
    shapes_fg: Vec<Shape>,
    sel_shapes: Vec<Shape>,
    draft: Option<Shape>,
    place_preview: Option<Shape>,
) {
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let win = |p: Point<Pixels>| {
        point(
            px(f32::from(p.x) * zoom + f32::from(pan.x) + x0),
            px(f32::from(p.y) * zoom + f32::from(pan.y) + y0),
        )
    };
    let cull_m = 80.;
    let cull = (
        x0 - cull_m,
        y0 - cull_m,
        x0 + f32::from(bounds.size.width) + cull_m,
        y0 + f32::from(bounds.size.height) + cull_m,
    );
    for s in &shapes_fg {
        paint_shape(window, s, &win, zoom, cull);
    }
    if let Some(d) = &draft {
        paint_shape(window, d, &win, zoom, cull);
        // Polygon vertex dots while drawing.
        if let ShapeKind::Polygon { points } = &d.kind {
            for (x, y) in points {
                paint_handle_dot(window, win(point(px(*x), px(*y))), zoom, col(ACCENT));
            }
        }
    }
    if let Some(p) = &place_preview {
        paint_shape(window, p, &win, zoom, cull);
        if let ShapeKind::Image { x, y, w, h, .. } = &p.kind {
            let a = win(point(px(*x), px(*y)));
            let b = win(point(px(*x + *w), px(*y + *h)));
            paint_selection_box(window, a, b);
        }
    }
    // Selection outlines + editing handles.
    for s in &sel_shapes {
        let (x0, y0, x1, y1) = shape_bbox(&s.kind);
        let a = win(point(px(x0), px(y0)));
        let b = win(point(px(x1), px(y1)));
        paint_selection_box(window, a, b);
        let single = sel_shapes.len() == 1;
        if !single || s.locked {
            continue;
        }
        match &s.kind {
            ShapeKind::Rect { .. } | ShapeKind::Ellipse { .. } | ShapeKind::Image { .. } => {
                for (fx, fy) in HANDLES {
                    let hx = f32::from(a.x) + fx * (f32::from(b.x) - f32::from(a.x));
                    let hy = f32::from(a.y) + fy * (f32::from(b.y) - f32::from(a.y));
                    paint_handle_box(window, point(px(hx), px(hy)));
                }
            }
            ShapeKind::Polygon { points } | ShapeKind::Freehand { points } => {
                for (x, y) in points {
                    paint_handle_dot(window, win(point(px(*x), px(*y))), zoom, col(0xffffff));
                }
            }
            ShapeKind::Text { x, y, .. } => {
                paint_handle_dot(window, win(point(px(*x), px(*y))), zoom, col(0xffffff));
            }
        }
    }
}

/// Dashed accent rectangle around a selection bbox (window coords).
fn paint_selection_box(window: &mut gpui::Window, a: Point<Pixels>, b: Point<Pixels>) {
    let pad = 4.;
    let (lx, rx) = (f32::from(a.x).min(f32::from(b.x)) - pad, f32::from(a.x).max(f32::from(b.x)) + pad);
    let (ty, by) = (f32::from(a.y).min(f32::from(b.y)) - pad, f32::from(a.y).max(f32::from(b.y)) + pad);
    let mut pb = PathBuilder::stroke(px(1.2));
    pb = pb.dash_array(&[px(5.), px(4.)]);
    pb.move_to(point(px(lx), px(ty)));
    pb.line_to(point(px(rx), px(ty)));
    pb.line_to(point(px(rx), px(by)));
    pb.line_to(point(px(lx), px(by)));
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, alpha(col(ACCENT), 0.9));
    }
}

/// A resize handle: small white square with an accent border (window coords).
fn paint_handle_box(window: &mut gpui::Window, center: Point<Pixels>) {
    let s = 8.;
    let origin = center - point(px(s / 2.), px(s / 2.));
    window.paint_quad(fill(
        Bounds { origin, size: size(px(s), px(s)) },
        col(0xffffff),
    ));
    window.paint_quad(fill(
        Bounds { origin: origin + point(px(1.), px(1.)), size: size(px(s - 2.), px(s - 2.)) },
        col(ACCENT),
    ));
}

/// A vertex dot (window coords, radius scales with zoom).
fn paint_handle_dot(window: &mut gpui::Window, center: Point<Pixels>, zoom: f32, color: gpui::Hsla) {
    let d = (6. * zoom).max(5.);
    window.paint_quad(fill(
        Bounds {
            origin: center - point(px(d / 2.), px(d / 2.)),
            size: size(px(d), px(d)),
        },
        color,
    ));
    window.paint_quad(fill(
        Bounds {
            origin: center - point(px(d / 4.), px(d / 4.)),
            size: size(px(d / 2.), px(d / 2.)),
        },
        col(BG),
    ));
}

/// Detect a raster image format from magic bytes.
fn detect_image_format(data: &[u8]) -> Option<ImageFormat> {
    if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(ImageFormat::Png);
    }
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    if data.len() > 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if data.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    if data.starts_with(b"<?xml") || data.starts_with(b"<!--") {
        return Some(ImageFormat::Svg);
    }
    let head = String::from_utf8_lossy(&data[..data.len().min(256)]);
    if head.trim_start().starts_with("<svg") {
        return Some(ImageFormat::Svg);
    }
    None
}

/// Natural pixel dimensions of a raster image (PNG / JPEG / GIF / BMP / WebP
/// header parse — no codec dependency). Pure — tested.
fn image_dims(data: &[u8]) -> Option<(f32, f32)> {
    if let Some(_) = data.strip_prefix(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a][..]) {
        if data.len() >= 24 {
            let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
            let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
            return Some((w as f32, h as f32));
        }
        return None;
    }
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        // JPEG: scan for a SOF0..SOF3 marker.
        let mut i = 2;
        while i + 9 < data.len() {
            if data[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            match marker {
                0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                    let h = u16::from_be_bytes([data[i + 5], data[i + 6]]);
                    let w = u16::from_be_bytes([data[i + 7], data[i + 8]]);
                    return Some((w as f32, h as f32));
                }
                0xd8 | 0x01 => {
                    i += 2;
                }
                0xd0..=0xd7 => {
                    i += 2;
                }
                _ => {
                    let seg = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
                    i += 2 + seg;
                }
            }
        }
        return None;
    }
    if data.len() > 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        // VP8/VP8L/VP8X chunk headers.
        let fourcc = &data[12..16];
        match fourcc {
            b"VP8X" if data.len() >= 30 => {
                let w = u32::from_le_bytes([data[24], data[25], data[26], 0]);
                let h = u32::from_le_bytes([data[27], data[28], data[29], 0]);
                return Some((w as f32, h as f32));
            }
            b"VP8 " if data.len() >= 30 => {
                let w = u16::from_le_bytes([data[26], data[27]]) & 0x3fff;
                let h = u16::from_le_bytes([data[28], data[29]]) & 0x3fff;
                return Some((w as f32, h as f32));
            }
            b"VP8L" if data.len() >= 25 => {
                let bits = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
                let w = (bits & 0x3fff) + 1;
                let h = ((bits >> 14) & 0x3fff) + 1;
                return Some((w as f32, h as f32));
            }
            _ => {}
        }
        return None;
    }
    if data.len() > 10 && (data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([data[6], data[7]]);
        let h = u16::from_le_bytes([data[8], data[9]]);
        return Some((w as f32, h as f32));
    }
    if data.len() >= 26 && data.starts_with(b"BM") {
        let w = u16::from_le_bytes([data[18], data[19]]) as i32;
        let h = i16::from_le_bytes([data[22], data[23]]);
        return Some((w as f32, h.abs() as f32));
    }
    None
}

/// Rasterize an SVG to PNG bytes at a 4× bake (keeps shapes sharp when the
/// document is zoomed in). Returns (png_bytes, natural_w, natural_h).
fn rasterize_svg(bytes: &[u8]) -> Result<(Vec<u8>, f32, f32), String> {
    // Same font handling as gpui's own SVG renderer (system fonts).
    fn usvg_options() -> usvg::Options<'static> {
        use std::sync::LazyLock;
        static FONT_DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        });
        let default_font_resolver = usvg::FontResolver::default_font_selector();
        let font_resolver = Box::new(
            move |font: &usvg::Font, db: &mut Arc<usvg::fontdb::Database>| {
                if db.is_empty() {
                    *db = FONT_DB.clone();
                }
                default_font_resolver(font, db)
            },
        );
        usvg::Options {
            font_resolver: usvg::FontResolver {
                select_font: font_resolver,
                select_fallback: usvg::FontResolver::default_fallback_selector(),
            },
            ..Default::default()
        }
    }
    let tree = usvg::Tree::from_data(bytes, &usvg_options()).map_err(|e| format!("{e}"))?;
    let svg_size = tree.size();
    let natural_w: f32 = svg_size.width();
    let natural_h: f32 = svg_size.height();
    // Bake at 4x, capping the pixel budget.
    const MAX_PX: f32 = 4096.;
    let scale: f32 = 4f32
        .min(MAX_PX / natural_w.max(1.))
        .min(MAX_PX / natural_h.max(1.));
    let mut pixmap = resvg::tiny_skia::Pixmap::new(
        (natural_w * scale) as u32,
        (natural_h * scale) as u32,
    )
    .ok_or("invalid SVG size")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().map_err(|e| format!("{e}"))?;
    Ok((png, natural_w, natural_h))
}

/// Human name for a grid style (status line).
fn grid_style_name(style: GridStyle) -> &'static str {
    match style {
        GridStyle::Lines => "lines",
        GridStyle::Dots => "dots",
        GridStyle::Mixed => "mixed",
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
    use super::{filter_kinds, fit_transform, palette_filter, palette_match_score, parse_period_us, CompFilter, PaletteEntry, MenuAction, ALL_KINDS};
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
    fn marquee_selects_intersecting() {
        use crate::circuit::{Circuit, Kind};
        use gpui::{point, px};
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 0., 0.);
        let b = c.add(Kind::Led, 200., 0.);
        // Small box around the input only.
        let sel = super::LogixApp::marquee_select_at(&c, point(px(-10.), px(-10.)), point(px(100.), px(100.)));
        assert!(sel.contains(&a));
        assert!(!sel.contains(&b));
        // Big box grabs everything (reversed corners work too).
        let sel = super::LogixApp::marquee_select_at(&c, point(px(500.), px(500.)), point(px(-50.), px(-50.)));
        assert_eq!(sel.len(), 2);
        // Touching edges counts as overlap.
        assert!(super::rects_overlap(0., 0., 10., 10., 10., 0., 20., 10.));
        assert!(!super::rects_overlap(0., 0., 10., 10., 11., 0., 20., 10.));
    }

    #[test]
    fn filter_kinds_search_and_chips() {
        use crate::circuit::Kind;
        // Empty query returns everything in palette order.
        assert_eq!(filter_kinds("", CompFilter::All).len(), ALL_KINDS.len());
        // Search is case-insensitive substring on the display name.
        assert_eq!(filter_kinds("and", CompFilter::All), vec![Kind::And, Kind::Nand]);
        assert_eq!(filter_kinds("MATRIX", CompFilter::All), vec![Kind::Matrix]);
        assert_eq!(filter_kinds("rgb", CompFilter::All), vec![Kind::Rgb]);
        assert_eq!(filter_kinds("zzz", CompFilter::All), vec![]);
        // Chips partition the palette.
        assert_eq!(
            filter_kinds("", CompFilter::Inputs),
            vec![
                Kind::Input,
                Kind::Button,
                Kind::Clock,
                Kind::ConstHi,
                Kind::ConstLo,
                Kind::Step,
                Kind::SwitchBank,
                Kind::BtnBank,
                Kind::Keypad
            ]
        );
        assert_eq!(
            filter_kinds("", CompFilter::Outputs),
            vec![Kind::Led, Kind::Seg, Kind::Matrix, Kind::Rgb]
        );
        // 7 gates + 9 datapath parts.
        assert_eq!(filter_kinds("", CompFilter::Logic).len(), 16);
        assert!(filter_kinds("", CompFilter::Logic).contains(&Kind::Register));
        assert!(filter_kinds("", CompFilter::Logic).contains(&Kind::Ram));
        assert!(filter_kinds("", CompFilter::Logic).contains(&Kind::Split));
        // Query + chip combine.
        assert_eq!(filter_kinds("or", CompFilter::Logic), vec![Kind::Or, Kind::Nor, Kind::Xor, Kind::Xnor]);
        assert_eq!(filter_kinds("or", CompFilter::Inputs), vec![]);
        assert_eq!(filter_kinds("reg", CompFilter::Logic), vec![Kind::Register, Kind::Shift]);
    }

    #[test]
    fn explorer_rows_hide_collapsed() {
        use crate::project::{DocKind, ProjectTree, TreeEntry};
        use std::collections::HashSet;
        use std::path::PathBuf;
        let tree = ProjectTree {
            entries: vec![
                TreeEntry { rel: "b.lcr".into(), is_dir: false, kind: Some(DocKind::Circuit) },
                TreeEntry { rel: "sub".into(), is_dir: true, kind: None },
                TreeEntry { rel: "sub/c.lic".into(), is_dir: false, kind: Some(DocKind::Ic) },
                TreeEntry { rel: "a.lcr".into(), is_dir: false, kind: Some(DocKind::Circuit) },
            ],
        };
        let rows = super::explorer_rows(&tree, &HashSet::new());
        let names: Vec<_> = rows.iter().map(|r| r.rel.to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["a.lcr", "b.lcr", "sub", "sub/c.lic"]);
        assert_eq!(rows[2].depth, 0);
        assert_eq!(rows[3].depth, 1);
        let mut collapsed = HashSet::new();
        collapsed.insert(PathBuf::from("sub"));
        let rows = super::explorer_rows(&tree, &collapsed);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.rel != PathBuf::from("sub/c.lic")));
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

    #[test]
    fn palette_fuzzy_matches_commands() {
        let entries = vec![
            PaletteEntry { label: "Step Once".into(), hint: "N".into(), action: MenuAction::StepOnce },
            PaletteEntry { label: "Export Circuit as SVG".into(), hint: "".into(), action: MenuAction::ExportSvg },
            PaletteEntry { label: "Undo".into(), hint: "".into(), action: MenuAction::Undo },
        ];
        // Empty query matches everything.
        assert_eq!(palette_filter("", &entries).len(), 3);
        // Subsequence + case-insensitive.
        assert_eq!(palette_filter("step", &entries).len(), 1);
        assert_eq!(palette_filter("STEP", &entries).len(), 1);
        assert_eq!(palette_filter("svg", &entries).len(), 1);
        assert!(palette_filter("zzz", &entries).is_empty());
        // Scores prefer prefix/contiguous matches.
        let s_step = palette_match_score("step", "Step Once N").unwrap();
        let s_svg_step = palette_match_score("step", "Export Circuit as SVG step").unwrap_or(usize::MAX);
        assert!(s_step <= s_svg_step);
        assert!(palette_match_score("xyz", "Step Once").is_none());
    }

    #[test]
    fn palette_commands_cover_new_features() {
        let cmds = super::LogixApp::palette_commands();
        let has = |label: &str| cmds.iter().any(|c| c.label == label);
        assert!(has("Step Once (single tick)"));
        assert!(has("Undo"));
        assert!(has("Redo"));
        assert!(has("Export Circuit as SVG…"));
        assert!(has("Import IC (.lic)…"));
        assert!(has("Export IC (.lic)…"));
        assert!(has("Settings…"));
        assert!(has("Keyboard Shortcuts"));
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

fn render_compile_dialog(d: IcDialog, summary: String, cx: &mut Context<LogixApp>) -> Div {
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
                                .child("CONVERT SELECTION TO IC")
                                .text_size(px(15.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(ACCENT)),
                        )
                        .child(
                            div()
                                .child(summary)
                                .text_size(px(10.))
                                .text_color(alpha(col(DIM), 0.95)),
                        ),
                )
                .child(dialog_field("NAME", d.name.clone(), d.field == 0, 0, cx))
                .child(dialog_field("DESCRIPTION", d.desc.clone(), d.field == 1, 1, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .child("SAVE IN")
                                .text_size(px(9.))
                                .text_color(alpha(col(DIM), 0.9)),
                        )
                        .child({
                            let selected_ix = d
                                .dest_project
                                .as_ref()
                                .and_then(|r| d.dest_options.iter().position(|(_, rr)| rr == r));
                            let mut dests = div().flex().flex_col().gap_1();
                            dests = dests.child(dest_row(
                                "Global library",
                                selected_ix.is_none(),
                                ("icdest", usize::MAX),
                                cx,
                            ));
                            for (i, (name, _)) in d.dest_options.iter().enumerate() {
                                dests = dests.child(dest_row(
                                    &format!("Project: {name}"),
                                    selected_ix == Some(i),
                                    ("icdest", i),
                                    cx,
                                ));
                            }
                            dests
                        }),
                )
                .child(
                    div()
                        .child("type · TAB switches field · ENTER converts · ESC cancels")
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
                                    this.status = "Convert cancelled".into();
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
                                .child("CONVERT"),
                        ),
                ),
        )
}

fn dest_row(label: &str, selected: bool, id: impl Into<ElementId>, cx: &mut Context<LogixApp>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_sm()
        .cursor_pointer()
        .bg(if selected { alpha(col(ACCENT), 0.16) } else { alpha(col(0xffffff), 0.04) })
        .hover(|s| s.bg(alpha(col(ACCENT), 0.12)))
        .child(
            div()
                .size(px(10.))
                .rounded_full()
                .bg(col(if selected { ACCENT } else { DIM })),
        )
        .child(
            div()
                .child(label.to_string())
                .text_size(px(11.))
                .text_color(col(TEXT)),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.cycle_ic_dest();
            cx.notify();
        }))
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

/// Paints an LED matrix framebuffer (mono or color).
fn paint_matrix(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    w: u32,
    h: u32,
    frame: &[bool],
    cframe: &[u32],
    cdepth: u32,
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
            let idx = y * w as usize + x;
            let color = if cdepth == 0 {
                let lit = frame.get(idx).copied().unwrap_or(false);
                if lit { 0x4ade80 } else { 0x101c17 }
            } else {
                let packed = cframe.get(idx).copied().unwrap_or(0);
                let (r, g, b) = unpack_rgb(packed, cdepth);
                if r == 0 && g == 0 && b == 0 {
                    0x101c17
                } else {
                    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
                }
            };
            window.paint_quad(gpui::quad(
                Bounds {
                    origin: point(
                        px(ox + gx + x as f32 * cell + 1.),
                        px(oy + gy + y as f32 * cell + 1.),
                    ),
                    size: size(px(cell - 2.), px(cell - 2.)),
                },
                px(1.),
                col(color),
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
                            this.mark_dirty();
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

fn render_width_menu(
    id: CompId,
    pos: Point<Pixels>,
    typed: String,
    mode: WidthMode,
    cx: &mut Context<LogixApp>,
) -> Stateful<Div> {
    // (label, apply-fn-input): single-number modes carry one u32,
    // paired modes carry (w, h).
    let single_presets: &[(&str, u32)] = match mode {
        WidthMode::Bank | WidthMode::Bus => &[("2", 2), ("4", 4), ("8", 8), ("16", 16), ("32", 32)],
        WidthMode::Data => &[("1", 1), ("4", 4), ("8", 8), ("16", 16)],
        WidthMode::RgbDepth => &[("1", 1), ("2", 2), ("4", 4)],
        _ => &[],
    };
    let pair_presets: &[(&str, (u32, u32))] = match mode {
        WidthMode::Keypad => &[("2x2", (2, 2)), ("4x4", (4, 4)), ("8x8", (8, 8))],
        WidthMode::Ram => &[("16x8", (16, 8)), ("256x8", (256, 8)), ("1024x8", (1024, 8)), ("64x16", (64, 16))],
        _ => &[],
    };
    let depth_presets: &[(&str, u32)] = match mode {
        WidthMode::MatrixDepth => &[("Mono", 0), ("1", 1), ("2", 2), ("4", 4)],
        _ => &[],
    };
    let parsed_hint: String = match mode {
        WidthMode::Bank | WidthMode::Bus | WidthMode::Data | WidthMode::RgbDepth => {
            match LogixApp::parse_width_number(&typed) {
                Some(w) => format!("= {}", w),
                None => "e.g. 8".to_string(),
            }
        }
        WidthMode::Keypad | WidthMode::Ram => match parse_wxh(&typed) {
            Some((w, h)) => format!("= {}x{}", w, h),
            None => "e.g. 4x4".to_string(),
        },
        WidthMode::MatrixDepth => {
            let t = typed.trim().to_lowercase();
            if t == "mono" || t == "0" {
                "= Mono".to_string()
            } else {
                match LogixApp::parse_width_number(&t) {
                    Some(d) => format!("= {} bits/channel", if d <= 1 { 1 } else if d == 2 { 2 } else { 4 }),
                    None => "Mono or 1/2/4".to_string(),
                }
            }
        }
    };

    let mut menu = div()
        .id("width-menu")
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
                .child(mode.title())
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(col(ACCENT)),
        );
    if !single_presets.is_empty() {
        menu = menu.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(3.))
                .children(single_presets.iter().map(|(label, w)| {
                    let w = *w;
                    div()
                        .id(("wm-preset", w as usize))
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(10.5))
                        .cursor_pointer()
                        .text_color(col(TEXT))
                        .bg(alpha(col(0xffffff), 0.07))
                        .hover(|st| st.bg(alpha(col(0xffffff), 0.16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.push_undo();
                            if mode == WidthMode::RgbDepth {
                                let h = this.circuit.components.get(&id).map(|c| c.data_h).unwrap_or(8);
                                this.circuit.resize_data(id, w, h);
                                let d = this.circuit.components.get(&id).map(|c| c.rgb_depth).unwrap_or(1);
                                this.status = format!("Color depth set to {} bit{}", d, if d == 1 { "" } else { "s" }).into();
                            } else {
                                let h = this.circuit.components.get(&id).map(|c| c.data_h).unwrap_or(8);
                                this.circuit.resize_data(id, w, h);
                                let w = this.circuit.components.get(&id).map(|c| c.data_w).unwrap_or(w);
                                this.status = format!("Width set to {}", w).into();
                            }
                            this.width_menu = None;
                            this.mark_dirty();
                            cx.notify();
                        }))
                        .child(*label)
                })),
        );
    }
    if !pair_presets.is_empty() {
        menu = menu.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(3.))
                .children(pair_presets.iter().map(|(label, wh)| {
                    let (w, h) = *wh;
                    div()
                        .id(("wm-preset", w as usize * 1000 + h as usize))
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(10.5))
                        .cursor_pointer()
                        .text_color(col(TEXT))
                        .bg(alpha(col(0xffffff), 0.07))
                        .hover(|st| st.bg(alpha(col(0xffffff), 0.16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.push_undo();
                            this.circuit.resize_data(id, w, h);
                            this.width_menu = None;
                            this.status = if mode == WidthMode::Ram {
                                format!("RAM resized to {}x{}", w, h).into()
                            } else {
                                format!("Keypad resized to {}x{}", w, h).into()
                            };
                            this.mark_dirty();
                            cx.notify();
                        }))
                        .child(*label)
                })),
        );
    }
    if !depth_presets.is_empty() {
        menu = menu.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(3.))
                .children(depth_presets.iter().map(|(label, d)| {
                    let d = *d;
                    div()
                        .id(("wm-preset", 5000 + d as usize))
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(10.5))
                        .cursor_pointer()
                        .text_color(col(TEXT))
                        .bg(alpha(col(0xffffff), 0.07))
                        .hover(|st| st.bg(alpha(col(0xffffff), 0.16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.push_undo();
                            this.circuit.set_matrix_depth(id, d);
                            this.width_menu = None;
                            this.status = if d == 0 {
                                "Matrix set to mono".into()
                            } else {
                                format!("Matrix color depth set to {} bits/channel", d).into()
                            };
                            this.mark_dirty();
                            cx.notify();
                        }))
                        .child(*label)
                })),
        );
    }
    menu
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .child(mode.hint())
                        .text_size(px(9.))
                        .text_color(alpha(col(DIM), 0.9)),
                )
                .child(
                    div()
                        .id("wm-custom")
                        .px_2()
                        .py(px(4.))
                        .rounded_sm()
                        .bg(col(0x0d1117))
                        .border_1()
                        .border_color(col(ACCENT))
                        .child(
                            div()
                                .child(if typed.is_empty() {
                                    mode.hint().to_string()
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
                .child(parsed_hint)
                .text_size(px(10.))
                .text_color(col(HIGH)),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .justify_end()
                .child(
                    div()
                        .id("wm-delete")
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
                            this.width_menu = None;
                        }))
                        .child("DELETE"),
                )
                .child(
                    div()
                        .id("wm-apply")
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(11.))
                        .cursor_pointer()
                        .font_weight(FontWeight::BOLD)
                        .text_color(col(BG))
                        .bg(col(HIGH))
                        .hover(|st| st.bg(alpha(col(HIGH), 0.85)))
                        .on_click(cx.listener(move |this, _, _, cx| this.apply_width_menu(cx)))
                        .child("APPLY"),
                ),
        )
}

fn render_ram_editor(
    id: CompId,
    cells: u32,
    bits: u32,
    ram: &[bool],
    cx: &mut Context<LogixApp>,
) -> AnyElement {
    let na = addr_bits(cells).max(1);
    let addr_fmt = ((na + 3) / 4).max(2);
    let mut rows = div().flex().flex_col().gap(px(2.));
    for addr in 0..cells as usize {
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.))
            .child(
                div()
                    .w(px(44.))
                    .child(format!("{:01$X}", addr, addr_fmt))
                    .text_size(px(10.))
                    .text_color(alpha(col(DIM), 0.9)),
            );
        for bit in 0..bits as usize {
            let at = addr * bits as usize + bit;
            let on = ram.get(at).copied().unwrap_or(false);
            row = row.child(
                div()
                    .id(("ram-cell", addr * 32 + bit))
                    .size(px(16.))
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(col(if on { HIGH } else { LOW }))
                    .border_1()
                    .border_color(col(if on { 0x86efac } else { BORDER }))
                    .hover(|s| s.border_color(col(ACCENT)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_ram_cell(id, addr, bit, cx);
                    })),
            );
        }
        rows = rows.child(row);
    }
    div()
        .id("ram-overlay")
        .absolute()
        .inset_0()
        .bg(alpha(col(0x000000), 0.6))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("ram-editor")
                .w(px(420.))
                .max_h(px(520.))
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
                        .child(format!("RAM CELLS — {}x{}", cells, bits))
                        .text_size(px(14.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(col(ACCENT)),
                )
                .child(
                    div()
                        .child("Click cells to set bits. Data persists with the circuit; tie WE to CONST-LO with preloaded values for a ROM.")
                        .text_size(px(11.))
                        .text_color(alpha(col(DIM), 0.8)),
                )
                .child(
                    div()
                        .id("ram-rows")
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .overflow_y_scroll()
                        .child(rows)
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        })),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            div()
                                .id("ram-clear")
                                .px_3()
                                .py(px(4.))
                                .rounded_sm()
                                .text_size(px(12.))
                                .cursor_pointer()
                                .text_color(col(TEXT))
                                .bg(alpha(col(DANGER), 0.18))
                                .hover(|st| st.bg(alpha(col(DANGER), 0.3)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.clear_ram(id, cx);
                                }))
                                .child("CLEAR"),
                        )
                        .child(
                            div()
                                .id("ram-close")
                                .px_3()
                                .py(px(4.))
                                .rounded_sm()
                                .text_size(px(12.))
                                .cursor_pointer()
                                .font_weight(FontWeight::BOLD)
                                .text_color(col(BG))
                                .bg(col(HIGH))
                                .child("CLOSE (Esc)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ram_editor = None;
                                    cx.notify();
                                })),
                        ),
                )
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                })),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.ram_editor = None;
            cx.notify();
        }))
        .into_any_element()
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

pub fn ics_dir() -> std::path::PathBuf {
    home_dir()
        .map(|h| h.join(".logix").join("ics"))
        .unwrap_or_else(|| std::path::PathBuf::from(".logix-ics"))
}

/// All shortcuts shown in the Shortcuts dialog (label, keys).
pub const SHORTCUTS_LIST: &[(&str, &str)] = &[
    ("Run / Pause", "Space"),
    ("Step Once (single tick)", "N / Ctrl+Space"),
    ("Delete selection", "Del / Backspace"),
    ("Duplicate", "D"),
    ("Convert to IC", "C"),
    ("Copy / Cut / Paste", "Ctrl+C / Ctrl+X / Ctrl+V"),
    ("Select All", "Ctrl+A"),
    ("Undo / Redo", "Ctrl+Z / Ctrl+Y"),
    ("Command Palette", "Ctrl+K"),
    ("Export SVG", "Ctrl+E"),
    ("Save / Open", "Ctrl+S / Ctrl+O"),
    ("Tick Speed / Turbo", "T / Shift+T"),
    ("Fit circuit", "F"),
    ("Zoom In / Out / 1:1", "+ / - / 1:1 / FIT"),
    ("Pan / Zoom", "right-drag / wheel"),
    ("Select / Marquee", "left-click / drag"),
    ("Context menu", "right-click"),
    ("Cancel / Close", "Esc"),
    ("Shortcuts", "F1"),
    ("Settings", "Ctrl+,"),
    ("— Document drawing tools —", ""),
    ("Pencil / Text", "P / X"),
    ("Rectangle / Ellipse", "R / O"),
    ("Polygon (click vertices)", "G"),
    ("Add Image / Add SVG", "Ctrl+I / Ctrl+G"),
    ("Close polygon", "double-click / Enter"),
    ("Back to Select tool", "Esc"),
];

impl LogixApp {
    fn render_palette(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.palette.as_ref().map(|p| p.query.clone()).unwrap_or_default();
        let sel = self.palette.as_ref().map(|p| p.selected).unwrap_or(0);
        let visible = self.palette_visible();
        let mut list = div().id("palette-list").flex().flex_col().gap(px(2.)).max_h(px(320.)).overflow_y_scroll();
        for (ix, entry) in visible.iter().enumerate() {
            let active = ix == sel % visible.len().max(1);
            let action = entry.action;
            let label = entry.label.clone();
            let hint = entry.hint.clone();
            list = list.child(
                div()
                    .id(("palette-item", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(5.))
                    .rounded_sm()
                    .text_size(px(12.))
                    .cursor_pointer()
                    .bg(if active { alpha(col(ACCENT), 0.18) } else { alpha(col(0xffffff), 0.02) })
                    .text_color(col(TEXT))
                    .child(div().child(label).flex_1())
                    .child(div().child(hint).text_size(px(10.)).text_color(alpha(col(DIM), 0.7)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.do_menu_action(action, cx);
                        this.palette = None;
                        cx.notify();
                    })),
            );
        }
        if visible.is_empty() {
            list = list.child(
                div()
                    .child("No matches — try another search")
                    .text_size(px(12.))
                    .text_color(alpha(col(DIM), 0.8))
                    .px_3()
                    .py(px(6.)),
            );
        }
        div()
            .id("palette-overlay")
            .absolute()
            .inset_0()
            .bg(alpha(col(0x000000), 0.55))
            .flex()
            .justify_center()
            .child(
                div()
                    .id("palette-dialog")
                    .mt(px(80.))
                    .w(px(520.))
                    .h(px(400.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(col(PANEL_2))
                    .border_1()
                    .border_color(col(BORDER))
                    .shadow_xl()
                    .child(
                        div()
                            .id("palette-input")
                            .px_3()
                            .py(px(6.))
                            .rounded_md()
                            .bg(col(BG))
                            .border_1()
                            .border_color(col(BORDER))
                            .child(if query.is_empty() {
                                "Type a command… (↑↓ navigate, Enter run, Esc close)".to_string()
                            } else {
                                query.clone()
                            })
                            .text_size(px(13.))
                            .text_color(if query.is_empty() { alpha(col(DIM), 0.7) } else { col(TEXT) }),
                    )
                    .child(list)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                    })),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.palette = None;
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_shortcuts_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = div().id("shortcuts-list").flex().flex_col().gap(px(4.)).overflow_y_scroll();
        for (label, keys) in SHORTCUTS_LIST {
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(2.))
                    .child(div().child(*label).flex_1().text_size(px(12.)).text_color(col(TEXT)))
                    .child(div().child(*keys).text_size(px(11.)).text_color(col(ACCENT))),
            );
        }
        div()
            .id("shortcuts-overlay")
            .absolute()
            .inset_0()
            .bg(alpha(col(0x000000), 0.6))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("shortcuts-dialog")
                    .w(px(440.))
                    .max_h(px(520.))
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
                            .child("Keyboard Shortcuts")
                            .text_size(px(15.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(col(ACCENT)),
                    )
                    .child(rows)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .id("shortcuts-close")
                                    .px_3()
                                    .py(px(4.))
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(col(BG))
                                    .bg(col(HIGH))
                                    .child("CLOSE (Esc)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.shortcuts_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                    })),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.shortcuts_open = false;
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_settings_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let speed_label: &'static str = match self.tick_ms {
            0..=49 => "FAST (30ms)",
            50..=149 => "NORM (80ms)",
            _ => "SLOW (200ms)",
        };
        div()
            .id("settings-overlay")
            .absolute()
            .inset_0()
            .bg(alpha(col(0x000000), 0.6))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("settings-dialog")
                    .w(px(420.))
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
                            .child("Settings")
                            .text_size(px(15.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(col(ACCENT)),
                    )
                    .child(
                        div()
                            .child("Preferences save to config.json and apply immediately.")
                            .text_size(px(11.))
                            .text_color(alpha(col(DIM), 0.8)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().child(format!("Default grid: {}", if self.home_grid.show { "ON" } else { "OFF" })).flex_1().text_size(px(12.)).text_color(col(TEXT)))
                                    .child(
                                        div()
                                            .id("settings-grid")
                                            .px_2()
                                            .py(px(2.))
                                            .rounded_sm()
                                            .text_size(px(11.))
                                            .cursor_pointer()
                                            .bg(alpha(col(0xffffff), 0.08))
                                            .child("TOGGLE")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.home_grid.show = !this.home_grid.show;
                                                this.save_prefs();
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .child(format!("Snap: {} · Autosave: {} · Speed: {} · Turbo: ×{}", if self.snap_enabled { "ON" } else { "OFF" }, if self.autosave_enabled { "ON" } else { "OFF" }, speed_label, self.speed_mult))
                                    .text_size(px(12.))
                                    .text_color(col(TEXT)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("settings-snap")
                                            .px_2()
                                            .py(px(2.))
                                            .rounded_sm()
                                            .text_size(px(11.))
                                            .cursor_pointer()
                                            .bg(alpha(col(0xffffff), 0.08))
                                            .child(if self.snap_enabled { "SNAP: ON" } else { "SNAP: OFF" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.snap_enabled = !this.snap_enabled;
                                                this.save_prefs();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("settings-autosave")
                                            .px_2()
                                            .py(px(2.))
                                            .rounded_sm()
                                            .text_size(px(11.))
                                            .cursor_pointer()
                                            .bg(alpha(col(0xffffff), 0.08))
                                            .child(if self.autosave_enabled { "AUTOSAVE: ON" } else { "AUTOSAVE: OFF" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.autosave_enabled = !this.autosave_enabled;
                                                this.save_prefs();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("settings-speed")
                                            .px_2()
                                            .py(px(2.))
                                            .rounded_sm()
                                            .text_size(px(11.))
                                            .cursor_pointer()
                                            .bg(alpha(col(0xffffff), 0.08))
                                            .child("SPEED")
                                            .on_click(cx.listener(|this, _, _, cx| this.do_cycle_speed(cx))),
                                    )
                                    .child(
                                        div()
                                            .id("settings-turbo")
                                            .px_2()
                                            .py(px(2.))
                                            .rounded_sm()
                                            .text_size(px(11.))
                                            .cursor_pointer()
                                            .bg(alpha(col(0xffffff), 0.08))
                                            .child("TURBO")
                                            .on_click(cx.listener(|this, _, _, cx| this.do_cycle_turbo(cx))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .id("settings-close")
                                    .px_3()
                                    .py(px(4.))
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(col(BG))
                                    .bg(col(HIGH))
                                    .child("DONE (Esc)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                    })),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings_open = false;
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_recovery_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("recovery-overlay")
            .absolute()
            .inset_0()
            .bg(alpha(col(0x000000), 0.65))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("recovery-dialog")
                    .w(px(400.))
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
                            .child("Crash recovery")
                            .text_size(px(14.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(col(ACCENT)),
                    )
                    .child(
                        div()
                            .child("An autosave from your last session was found. Restore it or start fresh?")
                            .text_size(px(12.))
                            .text_color(col(TEXT)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                div()
                                    .id("recovery-restore")
                                    .px_3()
                                    .py(px(4.))
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(col(BG))
                                    .bg(col(HIGH))
                                    .child("RESTORE")
                                    .on_click(cx.listener(|this, _, _, cx| this.restore_autosave(cx))),
                            )
                            .child(
                                div()
                                    .id("recovery-discard")
                                    .px_3()
                                    .py(px(4.))
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .text_color(col(TEXT))
                                    .bg(alpha(col(DANGER), 0.2))
                                    .child("DISCARD")
                                    .on_click(cx.listener(|this, _, _, cx| this.discard_autosave(cx))),
                            ),
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                    })),
            )
            .into_any_element()
    }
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
            for &v in &comp.cframe {
                h ^= v as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        for &v in &comp.sbits {
            h ^= v as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        for &v in &comp.ram {
            h ^= v as u64;
            h = h.wrapping_mul(0x100000001b3);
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
        // Document grid + annotation shapes.
        let grid = self.grid();
        let doc_visible = self.circuit.doc.visible;
        // Wire geometry is in canvas coordinates; paint_scene converts to
        // window coordinates (bounds.origin + pan + canvas coords).
        // Remove-lag mode skips connections entirely — huge frame saving on
        // wire-heavy circuits (the pending preview still renders).
        let wires = if self.show_wires { self.wire_geoms() } else { Vec::new() };
        let pending = self.pending_from.and_then(|p| {
            let start = self.pin_canvas_pos(p)?;
            Some((start, self.pending_end))
        });

        let components = self.render_components(cx);

        // Style panel needs &mut self; build it before the element chain.
        let style_panel = self.render_style_panel(cx);

        // Annotation shapes: behind-layers paint under the circuit, the rest
        // (plus selection UI) over it. Text/images render as divs.
        let shapes = self.shapes_sorted();
        let shapes_bg: Vec<Shape> = doc_visible
            .then(|| shapes.iter().filter(|s| s.behind).cloned().collect())
            .unwrap_or_default();
        let shapes_fg: Vec<Shape> = doc_visible
            .then(|| shapes.iter().filter(|s| !s.behind).cloned().collect())
            .unwrap_or_default();
        let sel_shapes: Vec<Shape> = shapes
            .iter()
            .filter(|s| self.selected_shapes.contains(&s.id))
            .cloned()
            .collect();
        // Live drawing preview + image placement preview.
        let draft_preview = self.shape_draft.as_ref().and_then(|d| d.preview()).map(|kind| Shape {
            id: 0,
            kind,
            style: ShapeStyle {
                fill: None,
                stroke: Some(ACCENT),
                stroke_w: 2.,
                opacity: 1.,
                dash: Dash::Dashed,
            },
            z: 0,
            behind: false,
            locked: false,
        });
        let place_preview = self.place_asset.as_ref().and_then(|(a, w, h)| {
            self.place_pos.map(|(x, y)| Shape {
                id: 0,
                kind: ShapeKind::Image { x: x - w / 2., y: y - h / 2., w: *w, h: *h, asset: a.clone() },
                style: ShapeStyle::default(),
                z: 0,
                behind: false,
                locked: false,
            })
        });
        // gpui image elements for Image shapes, cached per shape id so the
        // (multi-MB) bytes are converted once.
        let doc_divs = if doc_visible { self.render_doc_divs(cx) } else { Vec::new() };

        let canvas_layer = canvas(
            move |bounds, _, _| {
                *bounds_rc.borrow_mut() = Some(bounds);
            },
            move |bounds, _, window, _| {
                let _ = bounds;
                paint_scene(window, bounds, pan, zoom, wires, pending, grid, shapes_bg);
            },
        )
        .absolute()
        .inset_0();
        let fg_canvas = canvas(
            move |_, _, _| {},
            move |bounds, _, window, _| {
                paint_doc_fg(window, bounds, pan, zoom, shapes_fg, sel_shapes, draft_preview, place_preview);
            },
        )
        .absolute()
        .inset_0();

        let toolbar = self.render_toolbar(cx);
        let menubar = self.render_menubar(cx);
        let tabrow = self.render_tabrow(cx);
        let rail = self.render_rail(cx);
        let status_bar = self.render_status_bar(cx);
        let dropdown = self.render_menu_dropdown(cx);
        let convert_summary = self.convert_summary();
        let is_home = self.is_home();

        let content: AnyElement = if is_home {
            self.render_home(cx)
        } else {
            let marquee = self.marquee.map(|(a, b)| {
                let (x0, y0, x1, y1) = normalize_rect(a, b);
                let p0 = self.element_pos(point(px(x0), px(y0)));
                div()
                    .absolute()
                    .left(p0.x)
                    .top(p0.y)
                    .w(px((x1 - x0) * self.zoom))
                    .h(px((y1 - y0) * self.zoom))
                    .border_1()
                    .border_color(col(ACCENT))
                    .bg(alpha(col(ACCENT), 0.08))
            });
            div()
                .relative()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .bg(col(BG))
                .child(canvas_layer)
                .children(components)
                .children(doc_divs)
                .child(fg_canvas)
                .when_some(marquee, |el, m| el.child(m))
                .when_some(style_panel, |el, p| el.child(p))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::canvas_mouse_down))
                .on_mouse_down(MouseButton::Right, cx.listener(Self::canvas_mouse_down))
                .on_mouse_move(cx.listener(Self::canvas_mouse_move))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::canvas_mouse_up))
                .on_mouse_up(MouseButton::Right, cx.listener(Self::canvas_mouse_up))
                .on_scroll_wheel(cx.listener(Self::canvas_scroll))
                .into_any_element()
        };

        let menu_open = self.dialog.is_some()
            || self.clock_menu.is_some()
            || self.matrix_menu.is_some()
            || self.width_menu.is_some()
            || self.ram_editor.is_some()
            || self.prompt.is_some()
            || self.confirm.is_some()
            || self.context_menu.is_some()
            || self.search_focus.is_some()
            || self.palette.is_some()
            || self.shortcuts_open
            || self.settings_open
            || self.samples_open
            || self.recovery_pending;
        // Pre-render overlays that need &mut self before chaining (borrow fix).
        let palette_overlay = self.palette.is_some().then(|| self.render_palette(cx));
        let shortcuts_overlay = self.shortcuts_open.then(|| self.render_shortcuts_dialog(cx));
        let settings_overlay = self.settings_open.then(|| self.render_settings_dialog(cx));
        let samples_overlay = self.samples_open.then(|| self.render_sample_dialog(cx));
        let recovery_overlay = self.recovery_pending.then(|| self.render_recovery_dialog(cx));
        let width_overlay = self
            .width_menu
            .as_ref()
            .map(|m| (m.id, m.pos, m.typed.clone(), m.mode));
        let ram_overlay = self.ram_editor.as_ref().and_then(|e| {
            self.circuit.components.get(&e.id).map(|c| {
                (e.id, c.data_w, c.data_h, c.ram.clone())
            })
        });
        div()
            .id("root")
            .key_context(if menu_open { "Dialog" } else { "Logix" })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::root_key_down))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::duplicate_selected))
            .on_action(cx.listener(Self::copy_selection))
            .on_action(cx.listener(Self::cut_selection))
            .on_action(cx.listener(Self::paste_selection))
            .on_action(cx.listener(Self::select_all_action))
            .on_action(cx.listener(Self::convert_selection))
            .on_action(cx.listener(Self::tool_pencil))
            .on_action(cx.listener(Self::tool_text))
            .on_action(cx.listener(Self::tool_rect))
            .on_action(cx.listener(Self::tool_ellipse))
            .on_action(cx.listener(Self::tool_polygon))
            .on_action(cx.listener(Self::import_image))
            .on_action(cx.listener(Self::import_svg))
            .on_action(cx.listener(Self::cancel_pending))
            .on_action(cx.listener(Self::toggle_run))
            .on_action(cx.listener(Self::step_once))
            .on_action(cx.listener(Self::undo_edit))
            .on_action(cx.listener(Self::redo_edit))
            .on_action(cx.listener(Self::toggle_palette))
            .on_action(cx.listener(Self::export_svg))
            .on_action(cx.listener(Self::import_lic))
            .on_action(cx.listener(Self::export_lic))
            .on_action(cx.listener(Self::open_shortcuts))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::cycle_speed))
            .on_action(cx.listener(Self::cycle_turbo))
            .on_action(cx.listener(Self::clear_circuit))
            .on_action(cx.listener(Self::load_demo))
            .on_action(cx.listener(Self::save_circuit))
            .on_action(cx.listener(Self::load_circuit))
            .size_full()
            .flex()
            .flex_col()
            .bg(col(BG))
            .text_color(col(TEXT))
            .child(menubar)
            .child(tabrow)
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(rail)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .bg(col(BG))
                            .child(content),
                    ),
            )
            .child(status_bar)
            .when_some(dropdown, |root, dd| root.child(dd))
            .when_some(self.render_context_menu(cx), |root, m| root.child(m))
            .when_some(self.confirm.clone(), |root, state| {
                root.child(self.render_confirm(&state, cx))
            })
            .when_some(self.prompt.clone(), |root, prompt| {
                root.child(self.render_prompt(&prompt, cx))
            })
            .when_some(self.dialog.clone(), |root, d| {
                root.child(render_compile_dialog(d, convert_summary.clone(), cx))
            })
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
            .when_some(width_overlay, |root, (id, pos, typed, mode)| {
                root.child(render_width_menu(id, pos, typed, mode, cx))
            })
            .when_some(ram_overlay, |root, (id, cells, bits, ram)| {
                root.child(render_ram_editor(id, cells, bits, &ram, cx))
            })
            .when_some(palette_overlay, |root, overlay| root.child(overlay))
            .when_some(shortcuts_overlay, |root, overlay| root.child(overlay))
            .when_some(settings_overlay, |root, overlay| root.child(overlay))
            .when_some(samples_overlay, |root, overlay| root.child(overlay))
            .when_some(recovery_overlay, |root, overlay| root.child(overlay))
    }
}

#[cfg(test)]
mod doc_tests {
    use super::*;

    #[test]
    fn grid_lod_hides_minor_first() {
        // At 1:1 with pitch 40 everything paints.
        assert_eq!(grid_layers(40., 5, 1.), (true, true, true));
        // Zoomed out: minor lines and dots drop out, majors stay longer.
        let (minor, major, dots) = grid_layers(40., 5, 0.15);
        assert!(!minor && !dots);
        assert!(major, "40 × 5 × 0.15 = 30 px still visible");
        // Extreme zoom-out: nothing but axes.
        let (minor, major, _) = grid_layers(40., 5, 0.1);
        assert!(!minor);
        assert!(major, "20 px — majors still visible");
        let (minor, major, _) = grid_layers(40., 5, 0.03);
        assert!(!minor && !major);
    }

    #[test]
    fn simplify_polyline_collapses_straight_runs() {
        let straight = vec![(0., 0.), (10., 0.), (20., 0.), (30., 0.)];
        assert_eq!(simplify_polyline(&straight, 1.5), vec![(0., 0.), (30., 0.)]);
        let bendy = vec![(0., 0.), (10., 10.), (20., 0.)];
        assert_eq!(simplify_polyline(&bendy, 1.5), bendy, "real bends survive");
        // Two-point input is returned as-is.
        assert_eq!(simplify_polyline(&[(0., 0.), (5., 5.)], 1.5), vec![(0., 0.), (5., 5.)]);
    }

    #[test]
    fn draft_finish_normalizes_and_snaps() {
        // Drag from (120, 56) to (40, 24): normalized, snapped to GRID (8).
        let mut d = ShapeDraft::new(DraftKind::Rect, (120., 56.));
        d.dragged = true;
        d.cur = (43., 26.);
        match d.finish(true) {
            Some(ShapeKind::Rect { x, y, w, h }) => {
                assert_eq!((x, y, w, h), (40., 24., 80., 32.));
            }
            other => panic!("wrong: {other:?}"),
        }
        // Degenerate (tiny) drafts are rejected.
        d.cur = (121., 57.);
        assert!(d.finish(true).is_none());
        // Triangle: apex centred on top, base on the bottom.
        let mut t = ShapeDraft::new(DraftKind::Triangle, (100., 96.));
        t.dragged = true;
        t.cur = (20., 224.);
        match t.finish(true) {
            Some(ShapeKind::Polygon { points }) => {
                assert_eq!(points.len(), 3);
                assert_eq!(points[0], (64., 96.), "apex snapped, centred");
                assert_eq!(points[1], (104., 224.), "base right");
                assert_eq!(points[2], (24., 224.), "base left");
            }
            other => panic!("wrong: {other:?}"),
        }
        // Pencil with too few points is rejected.
        let mut p = ShapeDraft::new(DraftKind::Pencil, (0., 0.));
        p.dragged = true;
        assert!(p.finish(false).is_none());
        p.pts.push((30., 0.));
        assert!(p.finish(false).is_some());
        // Polygon needs 3 vertices.
        let mut g = ShapeDraft::new(DraftKind::Polygon, (0., 0.));
        g.pts.push((50., 10.));
        assert!(g.finish(false).is_none());
        g.pts.push((25., 60.));
        assert!(g.finish(false).is_some());
    }

    #[test]
    fn marquee_selects_shapes() {
        let mut d = DocLayer::default();
        let a = d.add(ShapeKind::Rect { x: 0., y: 0., w: 50., h: 50. }, ShapeStyle::default(), true);
        let _b = d.add(ShapeKind::Rect { x: 400., y: 400., w: 50., h: 50. }, ShapeStyle::default(), true);
        let hit = LogixApp::marquee_select_shapes_at(&d, point(px(-10.), px(-10.)), point(px(100.), px(100.)));
        assert_eq!(hit, HashSet::from([a]));
        let all = LogixApp::marquee_select_shapes_at(&d, point(px(1000.), px(1000.)), point(px(-10.), px(-10.)));
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn handle_resize_moves_corners_and_refuses_collapse() {
        let orig = ShapeKind::Rect { x: 100., y: 100., w: 100., h: 60. };
        // SE handle (4) dragged to a new corner.
        match LogixApp::handle_resize(&orig, 4, 240., 220.) {
            Some(ShapeKind::Rect { x, y, w, h }) => {
                assert_eq!((x, y, w, h), (100., 100., 140., 120.));
            }
            other => panic!("wrong: {other:?}"),
        }
        // NW handle (0) dragged past the opposite corner: normalized.
        match LogixApp::handle_resize(&orig, 0, 40., 60.) {
            Some(ShapeKind::Rect { x, y, w, h }) => {
                assert_eq!((x, y, w, h), (40., 60., 160., 100.));
            }
            other => panic!("wrong: {other:?}"),
        }
        // Collapse (handle dragged past the min size) is refused.
        assert!(LogixApp::handle_resize(&orig, 4, 102., 102.).is_none());
        // Polygons don't resize via handles.
        let tri = ShapeKind::Polygon { points: vec![(0., 0.), (10., 0.), (5., 9.)] };
        assert!(LogixApp::handle_resize(&tri, 4, 50., 50.).is_none());
    }

    #[test]
    fn image_format_detection_and_dims() {
        // Minimal PNG header: signature + IHDR with 320x200.
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        png.extend_from_slice(&320u32.to_be_bytes());
        png.extend_from_slice(&200u32.to_be_bytes());
        assert_eq!(detect_image_format(&png), Some(ImageFormat::Png));
        assert_eq!(image_dims(&png), Some((320., 200.)));
        assert_eq!(detect_image_format(b"\xff\xd8\xff\xe0 rest of jpeg"), Some(ImageFormat::Jpeg));
        assert_eq!(detect_image_format(b"GIF89a...."), Some(ImageFormat::Gif));
        assert_eq!(detect_image_format(b"BM...."), Some(ImageFormat::Bmp));
        assert_eq!(detect_image_format(b"<svg xmlns=\"...\"/>"), Some(ImageFormat::Svg));
        assert_eq!(detect_image_format(b"RIFF1234WEBPVP8...."), Some(ImageFormat::Webp));
        assert_eq!(detect_image_format(b"nope"), None);
        assert_eq!(image_dims(b"nope"), None);
    }

    #[test]
    fn shape_helpers_bbox_and_z_order() {
        // Bounding boxes drive hit tests, so spot-check text/image boxes.
        let text = ShapeKind::Text { x: 10., y: 20., text: "Hello".into(), size: 20. };
        let (x0, y0, x1, y1) = shape_bbox(&text);
        assert!(x1 > x0 && y1 > y0);
        assert_eq!(y1 - y0, 25.); // 20 × 1.25 line height
        let asset = std::sync::Arc::new(ImageAsset { data: vec![0], fmt: "png".into() });
        let img = ShapeKind::Image { x: 0., y: 0., w: 32., h: 16., asset };
        let (ix0, _, ix1, _) = shape_bbox(&img);
        assert_eq!((ix0, ix1), (0., 32.));
        // z-order helpers reorder without touching ids.
        let mut d = DocLayer::default();
        let a = d.add(ShapeKind::Rect { x: 0., y: 0., w: 10., h: 10. }, ShapeStyle::default(), true);
        let b = d.add(ShapeKind::Rect { x: 0., y: 0., w: 10., h: 10. }, ShapeStyle::default(), true);
        d.send_to_back(&[a]);
        let sorted = d.sorted();
        assert_eq!(sorted[0].id, a);
        assert_eq!(sorted[1].id, b);
        d.bring_to_front(&[a]);
        let sorted = d.sorted();
        assert_eq!(sorted[1].id, a);
    }
}

