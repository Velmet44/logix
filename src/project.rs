// logix — project model: folders, documents, libraries, import/export.
//
// A project is any folder containing `project.json` at its root. There is no
// fixed internal layout: `*.lcr` circuits and `*.lic` ICs may live in any
// subfolder and are discovered by recursive scan.
//
// File formats (all JSON):
//   .lcr  versioned circuit document envelope
//   .lic  versioned IC document envelope (directly editable)
//   .lpr  zip of a whole project folder (export / import)

use crate::circuit::{Circuit, IcDef, IcScope, IcSource};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const PROJECT_MANIFEST: &str = "project.json";
pub const CIRCUIT_EXT: &str = "lcr";
pub const IC_EXT: &str = "lic";
pub const PROJECT_EXPORT_EXT: &str = "lpr";

pub const CIRCUIT_FORMAT_VERSION: u32 = 1;
pub const IC_FORMAT_VERSION: u32 = 1;
pub const PROJECT_SCHEMA_VERSION: u32 = 1;

/// Cap for IC-nesting traversal. Live evaluation is single-step per tick, so
/// deep chains only cost passes; this guards the *model* walks.
pub const MAX_IC_DEPTH: u32 = 32;

// ---------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub name: String,
    pub id: String,
    pub schema: u32,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
    pub meta: ProjectMeta,
}

/// Folder holding all projects: `%USERPROFILE%\.logix\Projects`
/// (`$HOME/.logix/Projects` on unix).
pub fn projects_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from));
    match home {
        Some(h) => h.join(".logix").join("Projects"),
        None => PathBuf::from(".logix-Projects"),
    }
}

pub fn validate_project_name(name: &str) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("Give the project a name".into());
    }
    if clean.len() > 80 {
        return Err("Project name is too long (max 80 characters)".into());
    }
    if clean
        .chars()
        .any(|c| c == '/' || c == '\\' || c == ':' || c == '*' || c == '?' || c == '"' || c == '<' || c == '>' || c == '|' || c.is_control())
    {
        return Err("Project name cannot contain / \\ : * ? \" < > |".into());
    }
    if clean == "." || clean == ".." {
        return Err("That name is reserved".into());
    }
    Ok(clean.to_string())
}

fn unique_dir_under(parent: &Path, stem: &str) -> PathBuf {
    let mut candidate = parent.join(stem);
    let mut n = 2u32;
    while candidate.exists() {
        candidate = parent.join(format!("{stem} ({n})"));
        n += 1;
    }
    candidate
}

impl Project {
    /// Create a new project folder with a manifest. The folder may be
    /// anywhere; `projects_dir()` is only the default home for them.
    pub fn create(dir: PathBuf, name: &str) -> Result<Self, String> {
        let name = validate_project_name(name)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create project folder: {e}"))?;
        let meta = ProjectMeta {
            name,
            id: uuid::Uuid::new_v4().to_string(),
            schema: PROJECT_SCHEMA_VERSION,
        };
        let json = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(PROJECT_MANIFEST), json).map_err(|e| e.to_string())?;
        Ok(Project { root: dir, meta })
    }

    /// Open a project folder (must contain `project.json` at its root).
    pub fn open(dir: PathBuf) -> Result<Self, String> {
        let manifest = dir.join(PROJECT_MANIFEST);
        let json = std::fs::read_to_string(&manifest)
            .map_err(|_| format!("Not a Logix project (no {}): {}", PROJECT_MANIFEST, dir.display()))?;
        let meta: ProjectMeta = serde_json::from_str(&json)
            .map_err(|e| format!("Couldn't read project manifest: {e}"))?;
        if meta.schema > PROJECT_SCHEMA_VERSION {
            return Err(format!(
                "Project was created by a newer Logix (schema {}); update the app to open it",
                meta.schema
            ));
        }
        Ok(Project { root: dir, meta })
    }

    /// Full recursive scan of the project folder. Any layout works; every
    /// file is listed (unknown types as `Other`), directories first.
    pub fn scan(&self) -> ProjectTree {
        scan_dir(&self.root, &self.root)
    }

    /// Every `*.lic` in the project, recursively.
    pub fn ic_index(&self) -> Vec<IcEntry> {
        let mut out = Vec::new();
        for entry in self.scan().files() {
            if entry.kind != Some(DocKind::Ic) {
                continue;
            }
            let path = self.root.join(&entry.rel);
            match load_ic_doc(&path) {
                Ok(doc) => out.push(IcEntry {
                    id: doc.id.clone(),
                    name: doc.name.clone(),
                    description: doc.description.clone(),
                    scope: IcScope::Project,
                    path: Some(path),
                    def: doc.def,
                }),
                Err(_) => continue, // corrupt files are skipped, not fatal
            }
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }
}

/// List every project under the default projects folder.
pub fn list_projects() -> Vec<Project> {
    let dir = projects_dir();
    let entries = std::fs::read_dir(&dir).map(|rd| rd.filter_map(|e| e.ok()).collect::<Vec<_>>()).unwrap_or_default();
    let mut out = Vec::new();
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            if let Ok(proj) = Project::open(p) {
                out.push(proj);
            }
        }
    }
    out.sort_by(|a, b| a.meta.name.to_lowercase().cmp(&b.meta.name.to_lowercase()));
    out
}

// ---------------------------------------------------------------------------
// Tree scan (any folder layout)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocKind {
    Circuit,
    Ic,
    Other,
}

pub fn doc_kind_for(path: &Path) -> Option<DocKind> {
    // The project manifest is metadata, not a document — never offer it as
    // an openable circuit (it has no `components`, so the loader rejects it
    // with a confusing error).
    if path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case(PROJECT_MANIFEST))
        .unwrap_or(false)
    {
        return Some(DocKind::Other);
    }
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
        Some(CIRCUIT_EXT) | Some("json") => Some(DocKind::Circuit),
        Some(IC_EXT) => Some(DocKind::Ic),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct TreeEntry {
    /// Path relative to the project root.
    pub rel: PathBuf,
    pub is_dir: bool,
    pub kind: Option<DocKind>, // `None` for directories
}

#[derive(Clone, Debug, Default)]
pub struct ProjectTree {
    pub entries: Vec<TreeEntry>,
}

impl ProjectTree {
    pub fn files(&self) -> impl Iterator<Item = &TreeEntry> {
        self.entries.iter().filter(|e| !e.is_dir)
    }
}

fn scan_dir(root: &Path, dir: &Path) -> ProjectTree {
    let mut tree = ProjectTree::default();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    scan_dir_into(root, dir, &mut visited, &mut tree, 0);
    // Directories first, then files, each alphabetical (case-insensitive).
    tree.entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.rel.to_string_lossy().to_lowercase().cmp(&b.rel.to_string_lossy().to_lowercase()))
    });
    tree
}

fn scan_dir_into(root: &Path, dir: &Path, visited: &mut HashSet<PathBuf>, tree: &mut ProjectTree, depth: u32) {
    if depth > 64 {
        return; // absurd depth: stop instead of recursing forever
    }
    // Symlink-loop guard.
    if let Ok(canon) = std::fs::canonicalize(dir) {
        if !visited.insert(canon) {
            return;
        }
    }
    let entries = std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).collect::<Vec<_>>()).unwrap_or_default();
    for e in entries {
        let path = e.path();
        let Ok(rel) = path.strip_prefix(root).map(|p| p.to_path_buf()) else { continue };
        let is_dir = path.is_dir();
        if is_dir {
            tree.entries.push(TreeEntry { rel: rel.clone(), is_dir: true, kind: None });
            scan_dir_into(root, &path, visited, tree, depth + 1);
        } else {
            tree.entries.push(TreeEntry { rel, is_dir: false, kind: doc_kind_for(&path).or(Some(DocKind::Other)) });
        }
    }
}

// ---------------------------------------------------------------------------
// Document envelopes
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
struct CircuitFile {
    kind: String,
    version: u32,
    id: String,
    name: String,
    circuit: Circuit,
}

#[derive(Debug, Serialize, Deserialize)]
struct IcFile {
    kind: String,
    version: u32,
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    def: IcDef,
}

#[derive(Clone, Debug)]
pub struct CircuitDoc {
    pub id: String,
    pub name: String,
    pub circuit: Circuit,
}

#[derive(Clone, Debug)]
pub struct IcDoc {
    pub id: String,
    pub name: String,
    pub description: String,
    pub def: IcDef,
}

fn stem_name(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled").to_string()
}

/// Load a `.lcr` file. Legacy raw-circuit JSON (old autosaves / demos)
/// loads as well, gaining a fresh id.
pub fn load_circuit_doc(path: &Path) -> Result<CircuitDoc, String> {
    let json = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    if let Ok(env) = serde_json::from_str::<CircuitFile>(&json) {
        if env.kind != "logix-circuit" {
            return Err(format!("{} is not a Logix circuit (kind {:?})", path.display(), env.kind));
        }
        if env.version > CIRCUIT_FORMAT_VERSION {
            return Err(format!("{} needs a newer Logix (circuit v{})", path.display(), env.version));
        }
        let mut circuit = env.circuit;
        circuit.rebuild_sim_state_capped(MAX_IC_DEPTH);
        return Ok(CircuitDoc { id: env.id, name: env.name, circuit });
    }
    // Legacy: a bare Circuit object.
    let mut circuit: Circuit = serde_json::from_str(&json)
        .map_err(|e| format!("Couldn't parse {}: {e}", path.display()))?;
    circuit.rebuild_sim_state_capped(MAX_IC_DEPTH);
    Ok(CircuitDoc { id: uuid::Uuid::new_v4().to_string(), name: stem_name(path), circuit })
}

/// Does this file look like a circuit document rather than an unrelated JSON
/// file (`package.json`, `tsconfig.json`, …)?
///
/// Used only after `load_circuit_doc` failed: a malformed circuit keeps its
/// parse error, while a plain JSON file can be handed to the OS.
pub fn looks_like_circuit_json(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let Some(obj) = value.as_object() else { return false };
    if obj.contains_key("components") {
        return true;
    }
    obj.get("kind").and_then(|k| k.as_str()) == Some("logix-circuit")
        && obj.get("circuit").map(|c| c.is_object()).unwrap_or(false)
}

pub fn save_circuit_doc(path: &Path, doc: &CircuitDoc) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't create folder: {e}"))?;
        }
    }
    let mut circuit = doc.circuit.clone();
    circuit.sync_frame_data();
    let env = CircuitFile {
        kind: "logix-circuit".into(),
        version: CIRCUIT_FORMAT_VERSION,
        id: doc.id.clone(),
        name: doc.name.clone(),
        circuit,
    };
    let json = serde_json::to_string_pretty(&env).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
}

/// Load a `.lic` file.
pub fn load_ic_doc(path: &Path) -> Result<IcDoc, String> {
    let json = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    let env: IcFile = serde_json::from_str(&json).map_err(|e| format!("Couldn't parse {}: {e}", path.display()))?;
    if env.kind != "logix-ic" {
        return Err(format!("{} is not a Logix IC (kind {:?})", path.display(), env.kind));
    }
    if env.version > IC_FORMAT_VERSION {
        return Err(format!("{} needs a newer Logix (IC v{})", path.display(), env.version));
    }
    let mut def = env.def;
    def.inner.sync_frame_data();
    def.inner.rebuild_sim_state_capped(MAX_IC_DEPTH);
    Ok(IcDoc { id: env.id, name: env.name, description: env.description, def })
}

pub fn save_ic_doc(path: &Path, doc: &IcDoc) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't create folder: {e}"))?;
        }
    }
    let mut def = doc.def.clone();
    def.inner.sync_frame_data();
    let env = IcFile {
        kind: "logix-ic".into(),
        version: IC_FORMAT_VERSION,
        id: doc.id.clone(),
        name: doc.name.clone(),
        description: doc.description.clone(),
        def,
    };
    let json = serde_json::to_string_pretty(&env).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// Library: builtin + global + project
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct IcEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub scope: IcScope,
    /// Library file this came from (`None` for built-ins).
    pub path: Option<PathBuf>,
    pub def: IcDef,
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub entries: Vec<IcEntry>,
}

impl Library {
    /// Global dir first, then the open project (recursive). Built-ins were
    /// retired; old `Builtin`-scoped references resolve via resolve_legacy
    /// or fall back to their embedded snapshot.
    /// `global_dir` is a parameter (production: the `~/.logix/ics` dir) so
    /// tests can point it at a temp folder.
    pub fn load(project: Option<&Project>, global_dir: &Path) -> Self {
        let mut entries = Vec::new();
        entries.extend(load_ic_dir(global_dir, IcScope::Global));
        if let Some(proj) = project {
            for entry in proj.ic_index() {
                entries.push(entry);
            }
        }
        Library { entries }
    }

    /// Resolve an instance reference. Project/global match by UUID; the
    /// retired `Builtin` scope matches by id (= the old MUX name).
    /// Legacy files predate stable ids, so use `resolve_legacy` (by embedded
    /// display name) for those.
    pub fn resolve(&self, source: &IcSource) -> Option<&IcEntry> {
        if source.id.is_empty() {
            return None;
        }
        self.entries.iter().find(|e| e.scope == source.scope && e.id == source.id)
    }

    pub fn by_id(&self, scope: IcScope, id: &str) -> Option<&IcEntry> {
        self.entries.iter().find(|e| e.scope == scope && e.id == id)
    }

    /// Legacy-name resolution for instances saved before stable ids.
    pub fn resolve_legacy(&self, scope: IcScope, name: &str) -> Option<&IcEntry> {
        self.entries.iter().find(|e| e.scope == scope && e.def.name == name)
    }
}

/// Parse every loadable IC in a plain folder (non-recursive; project scan
/// handles recursion). Accepts `.lic` envelopes and legacy raw `IcDef` JSON.
pub fn load_ic_dir(dir: &Path, scope: IcScope) -> Vec<IcEntry> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).collect::<Vec<_>>()).unwrap_or_default();
    let mut paths: Vec<PathBuf> = entries.into_iter().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    for path in paths {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if scope == IcScope::Project && ext != IC_EXT {
            continue;
        }
        if scope == IcScope::Global && ext != "json" && ext != IC_EXT {
            continue;
        }
        let parsed: Option<(String, String, String, IcDef)> = (|| {
            let json = std::fs::read_to_string(&path).ok()?;
            if let Ok(env) = serde_json::from_str::<IcFile>(&json) {
                if env.kind == "logix-ic" {
                    return Some((env.id, env.name, env.description, env.def));
                }
            }
            let def: IcDef = serde_json::from_str(&json).ok()?;
            let name = def.name.clone();
            Some((def.id.clone(), name, def.description.clone(), def))
        })();
        if let Some((_env_id, name, description, mut def)) = parsed {
            if def.id.is_empty() {
                // Prefer the envelope id, then the embedded one, then the name.
                def.id = if _env_id.is_empty() { name.clone() } else { _env_id };
            }
            out.push(IcEntry { id: def.id.clone(), name, description, scope, path: Some(path), def });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// Refresh every instance that references a library entry (e.g. right after
/// that `.lic` was saved). Returns the number of refreshed instances.
/// Instances whose reference no longer resolves keep their embedded snapshot.
pub fn refresh_instances(circuit: &mut Circuit, lib: &Library) -> usize {
    let mut n = 0;
    // Collect first: `replace_ic_def` touches the same map we iterate.
    let targets: Vec<(crate::circuit::CompId, Option<IcSource>, String)> = circuit
        .components
        .values()
        .filter(|c| c.kind == crate::circuit::Kind::Ic)
        .map(|c| (c.id, c.ic_source.clone(), c.ic.as_ref().map(|d| d.name.clone()).unwrap_or_default()))
        .collect();
    for (id, source, embedded_name) in targets {
        let resolved: Option<IcDef> = source
            .as_ref()
            .and_then(|s| lib.resolve(s))
            .map(|e| e.def.clone())
            .or_else(|| {
                // Legacy instances without a source: match by embedded name
                // inside the same scopes the library was built from.
                source.as_ref().and_then(|s| lib.resolve_legacy(s.scope, &embedded_name).map(|e| e.def.clone()))
            });
        if let (Some(def), Some(comp)) = (resolved, circuit.components.get_mut(&id)) {
            comp.replace_ic_def(def);
            n += 1;
        }
    }
    circuit.rebuild_sim_state_capped(MAX_IC_DEPTH);
    n
}

// ---------------------------------------------------------------------------
// .lpr export / import (plain zip of the project folder)
// ---------------------------------------------------------------------------

fn walk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).collect::<Vec<_>>()).unwrap_or_default();
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

/// Export a project to a `.lpr` file (a zip containing the folder verbatim).
pub fn export_project(project: &Project, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't create folder: {e}"))?;
        }
    }
    let file = std::fs::File::create(dest).map_err(|e| format!("Couldn't write {}: {e}", dest.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    let mut files = Vec::new();
    walk_files(&project.root, &mut files);
    files.sort();
    for path in files {
        let rel = path.strip_prefix(&project.root).map_err(|e| e.to_string())?;
        let name = rel.to_string_lossy().replace('\\', "/");
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        use std::io::Write;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Import a `.lpr` file: unzip into a fresh folder under `projects_dir`
/// (renaming on collision) and open it. Zip-slip entries are rejected.
pub fn import_project(lpr: &Path, projects_dir: &Path) -> Result<Project, String> {
    let file = std::fs::File::open(lpr).map_err(|e| format!("Couldn't read {}: {e}", lpr.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("Not a valid .lpr file: {e}"))?;
    // Peek the manifest first to name the folder.
    let mut manifest: Option<ProjectMeta> = None;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let enclosed = entry.enclosed_name().ok_or_else(|| format!("Unsafe path in archive: {}", entry.name()))?.to_path_buf();
        if enclosed == Path::new(PROJECT_MANIFEST) {
            let mut s = String::new();
            use std::io::Read;
            entry.read_to_string(&mut s).map_err(|e| e.to_string())?;
            manifest = serde_json::from_str(&s).ok();
            break;
        }
    }
    let meta = manifest.ok_or_else(|| format!("{} has no {} — not a Logix project", lpr.display(), PROJECT_MANIFEST))?;
    let stem = lpr.file_stem().and_then(|s| s.to_str()).unwrap_or(&meta.name);
    let dir = unique_dir_under(projects_dir, stem);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create project folder: {e}"))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let enclosed = entry.enclosed_name().ok_or_else(|| format!("Unsafe path in archive: {}", entry.name()))?;
        let out_path = dir.join(&enclosed);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
            use std::io::Read;
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            use std::io::Write;
            out.write_all(&buf).map_err(|e| e.to_string())?;
        }
    }
    Project::open(dir)
}

// ---------------------------------------------------------------------------
// Live file watching (explorer auto-refresh)
// ---------------------------------------------------------------------------

/// Watches a project root recursively. The UI drains `drain_changed()` on
/// its tick loop and rescans when anything changed on disk (including edits
/// made outside the app).
pub struct FsWatcher {
    _watcher: notify::RecommendedWatcher,
    rx: std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
}

impl FsWatcher {
    pub fn watch_project(root: &Path) -> Result<Self, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher =
            notify::RecommendedWatcher::new(tx, notify::Config::default()).map_err(|e| e.to_string())?;
        use notify::Watcher;
        watcher.watch(root, notify::RecursiveMode::Recursive).map_err(|e| e.to_string())?;
        Ok(Self { _watcher: watcher, rx })
    }

    /// Non-blocking drain; returns the deduplicated list of changed paths.
    pub fn drain_changed(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        while let Ok(res) = self.rx.try_recv() {
            let Ok(ev) = res else { continue };
            let interesting = ev.kind.is_create() || ev.kind.is_modify() || ev.kind.is_remove();
            if interesting {
                out.extend(ev.paths);
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

// ---------------------------------------------------------------------------
// Session (restore open project + tabs across launches)
// ---------------------------------------------------------------------------

/// Persisted UI session. Only file-backed tabs are restored; scratch docs
/// are covered by the quit-time unsaved-changes prompt.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    pub project: Option<PathBuf>,
    pub tabs: Vec<PathBuf>,
    pub active: usize,
    pub recent: Vec<PathBuf>,
}

pub fn session_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from));
    match home {
        Some(h) => h.join(".logix").join("session.json"),
        None => PathBuf::from(".logix-session.json"),
    }
}

pub fn load_session() -> Session {
    load_session_from(&session_path())
}

pub fn save_session(session: &Session) {
    save_session_to(&session_path(), session);
}

pub fn load_session_from(path: &Path) -> Session {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_session_to(path: &Path, session: &Session) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    if let Ok(json) = serde_json::to_string_pretty(session) {
        let _ = std::fs::write(path, json);
    }
}

// ---------------------------------------------------------------------------
// App config (defaults, grid snap, autosave) backed by config.json
// ---------------------------------------------------------------------------

/// Persistent user preferences. All fields have `#[serde(default)]`-style
/// fallbacks via `Default` so old/hand-edited files keep loading.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_tick_ms")]
    pub tick_ms: u64,
    #[serde(default = "default_speed_mult")]
    pub speed_mult: u32,
    #[serde(default = "default_true")]
    pub show_grid: bool,
    #[serde(default = "default_true")]
    pub snap_enabled: bool,
    #[serde(default = "default_true")]
    pub autosave_enabled: bool,
}

fn default_tick_ms() -> u64 {
    80
}
fn default_speed_mult() -> u32 {
    1
}
fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            tick_ms: default_tick_ms(),
            speed_mult: default_speed_mult(),
            show_grid: true,
            snap_enabled: true,
            autosave_enabled: true,
        }
    }
}

pub fn config_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from));
    match home {
        Some(h) => h.join(".logix").join("config.json"),
        None => PathBuf::from(".logix-config.json"),
    }
}

pub fn load_config() -> AppConfig {
    load_config_from(&config_path())
}

pub fn load_config_from(path: &Path) -> AppConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(config: &AppConfig) {
    save_config_to(&config_path(), config);
}

pub fn save_config_to(path: &Path, config: &AppConfig) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    if let Ok(json) = serde_json::to_string_pretty(config) {
        let _ = std::fs::write(path, json);
    }
}

// ---------------------------------------------------------------------------
// Name helpers
// ---------------------------------------------------------------------------

/// File stem must be a safe file name for `.lcr` / `.lic` documents.
pub fn validate_doc_name(name: &str) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("Give it a name".into());
    }
    if clean.len() > 80 {
        return Err("Name is too long (max 80 characters)".into());
    }
    if clean.chars().any(|c| {
        c == '/' || c == '\\' || c == ':' || c == '*' || c == '?' || c == '"' || c == '<' || c == '>' || c == '|' || c.is_control()
    }) {
        return Err("Name cannot contain / \\ : * ? \" < > |".into());
    }
    if clean == "." || clean == ".." {
        return Err("That name is reserved".into());
    }
    Ok(clean.to_string())
}

/// Unique sibling file path: `dir/stem.lcr`, `dir/stem (2).lcr`, …
pub fn unique_doc_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut candidate = dir.join(format!("{stem}.{ext}"));
    let mut n = 2u32;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn tmp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "logix-proj-test-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
            tag
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_circuit() -> Circuit {
        use crate::circuit::{in_pin, out_pin, Kind};
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 0., 0.);
        let g = c.add(Kind::Not, 100., 0.);
        let led = c.add(Kind::Led, 200., 0.);
        c.connect(out_pin(a), in_pin(g, 0)).unwrap();
        c.connect(out_pin(g), in_pin(led, 0)).unwrap();
        c
    }

    #[test]
    fn circuit_envelope_roundtrip() {
        let dir = tmp_root("env");
        let path = dir.join("half.lcr");
        let doc = CircuitDoc { id: "id-1".into(), name: "half".into(), circuit: sample_circuit() };
        save_circuit_doc(&path, &doc).unwrap();
        let back = load_circuit_doc(&path).unwrap();
        assert_eq!(back.id, "id-1");
        assert_eq!(back.name, "half");
        assert_eq!(back.circuit.components.len(), 3);
        assert_eq!(back.circuit.wires.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_raw_circuit_loads() {
        let dir = tmp_root("legacy");
        let path = dir.join("old.json");
        std::fs::write(&path, serde_json::to_string(&sample_circuit()).unwrap()).unwrap();
        let back = load_circuit_doc(&path).unwrap();
        assert_eq!(back.circuit.components.len(), 3);
        assert!(!back.id.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_wrong_kind_and_future_version() {
        let dir = tmp_root("reject");
        let path = dir.join("x.lcr");
        std::fs::write(&path, r#"{"kind":"logix-ic","version":1,"id":"a","name":"b","def":null}"#).unwrap();
        assert!(load_circuit_doc(&path).is_err());
        std::fs::write(
            &path,
            format!(r#"{{"kind":"logix-circuit","version":{},"id":"a","name":"b","circuit":{}}}"#, CIRCUIT_FORMAT_VERSION + 1, serde_json::to_string(&sample_circuit()).unwrap()),
        )
        .unwrap();
        assert!(load_circuit_doc(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ic_envelope_roundtrip() {
        use crate::circuit::compile_ic;
        let dir = tmp_root("lic");
        let inner = sample_circuit_with_boundary();
        let def = compile_ic(inner, "CHIP".into(), "desc".into()).unwrap();
        let id = def.id.clone();
        let doc = IcDoc { id: id.clone(), name: "CHIP".into(), description: "desc".into(), def };
        let path = dir.join("sub").join("chip.lic");
        save_ic_doc(&path, &doc).unwrap();
        assert!(path.exists()); // parents created
        let back = load_ic_doc(&path).unwrap();
        assert_eq!(back.id, id);
        assert_eq!(back.def.num_inputs(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sample_circuit_with_boundary() -> Circuit {
        use crate::circuit::{in_pin, out_pin, Kind};
        let mut c = Circuit::empty();
        let a = c.add(Kind::Input, 0., 0.);
        let g = c.add(Kind::Not, 100., 0.);
        let led = c.add(Kind::Led, 200., 0.);
        c.connect(out_pin(a), in_pin(g, 0)).unwrap();
        c.connect(out_pin(g), in_pin(led, 0)).unwrap();
        c
    }

    #[test]
    fn project_scan_finds_any_layout() {
        let dir = tmp_root("scan");
        Project::create(dir.clone(), "Demo").unwrap();
        std::fs::create_dir_all(dir.join("circuits")).unwrap();
        std::fs::create_dir_all(dir.join("ics").join("deep")).unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        save_circuit_doc(&dir.join("circuits").join("a.lcr"), &CircuitDoc { id: "a".into(), name: "a".into(), circuit: sample_circuit() }).unwrap();
        save_circuit_doc(&dir.join("top.lcr"), &CircuitDoc { id: "t".into(), name: "t".into(), circuit: sample_circuit() }).unwrap();
        std::fs::write(dir.join("notes").join("todo.txt"), "hi").unwrap();
        let proj = Project::open(dir.clone()).unwrap();
        assert_eq!(proj.meta.name, "Demo");
        let tree = proj.scan();
        // project.json + 4 dirs (circuits, ics, ics/deep, notes) + 4 files
        assert_eq!(tree.entries.len(), 8, "{:?}", tree.entries.iter().map(|e| &e.rel).collect::<Vec<_>>());
        assert!(tree.entries.iter().any(|e| e.rel == Path::new("ics/deep") && e.is_dir));
        assert!(tree.entries.iter().any(|e| e.kind == Some(DocKind::Other)));
        // dirs sort before files
        assert!(tree.entries[0].is_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn doc_kind_and_legacy_json_detection() {
        assert_eq!(doc_kind_for(Path::new("a.lcr")), Some(DocKind::Circuit));
        assert_eq!(doc_kind_for(Path::new("a.LCR")), Some(DocKind::Circuit));
        assert_eq!(doc_kind_for(Path::new("a.lic")), Some(DocKind::Ic));
        assert_eq!(doc_kind_for(Path::new("project.json")), Some(DocKind::Other));
        assert_eq!(doc_kind_for(Path::new("README.md")), None);
        assert_eq!(doc_kind_for(Path::new("notes.txt")), None);

        let dir = tmp_root("legacy-json");
        let pkg = dir.join("package.json");
        std::fs::write(&pkg, r#"{"name":"demo","version":"1.0.0"}"#).unwrap();
        assert!(!looks_like_circuit_json(&pkg));

        let bare = dir.join("old.json");
        std::fs::write(&bare, r#"{"components":{},"wires":[]}"#).unwrap();
        assert!(looks_like_circuit_json(&bare));

        let envelope = dir.join("env.json");
        std::fs::write(
            &envelope,
            r#"{"kind":"logix-circuit","version":1,"id":"x","name":"x","circuit":{"components":{},"wires":[]}}"#,
        )
        .unwrap();
        assert!(looks_like_circuit_json(&envelope));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_open_requires_manifest() {
        let dir = tmp_root("nomanifest");
        assert!(Project::open(dir.clone()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ic_index_and_resolve() {
        use crate::circuit::compile_ic;
        let dir = tmp_root("index");
        Project::create(dir.clone(), "P").unwrap();
        let def = compile_ic(sample_circuit_with_boundary(), "CHIP".into(), String::new()).unwrap();
        let id = def.id.clone();
        save_ic_doc(
            &dir.join("ics").join("deep").join("chip.lic"),
            &IcDoc { id: id.clone(), name: "CHIP".into(), description: String::new(), def },
        )
        .unwrap();
        let proj = Project::open(dir.clone()).unwrap();
        let global = tmp_root("global");
        let lib = Library::load(Some(&proj), &global);
        assert!(lib.entries.iter().any(|e| e.scope == IcScope::Project && e.name == "CHIP"));
        let found = lib.by_id(IcScope::Project, &id).expect("project IC indexed");
        assert_eq!(found.def.num_inputs(), 1);
        assert!(lib.resolve(&IcSource { scope: IcScope::Project, id: id.clone() }).is_some());
        assert!(lib.resolve(&IcSource { scope: IcScope::Project, id: "nope".into() }).is_none());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&global);
    }

    #[test]
    fn refresh_instances_picks_up_saved_ic() {
        use crate::circuit::{compile_ic, in_pin, out_pin, Kind};
        let dir = tmp_root("refresh");
        Project::create(dir.clone(), "P").unwrap();
        // v1: NOT gate chip
        let def_v1 = compile_ic(sample_circuit_with_boundary(), "CHIP".into(), String::new()).unwrap();
        let id = def_v1.id.clone();
        save_ic_doc(&dir.join("chip.lic"), &IcDoc { id: id.clone(), name: "CHIP".into(), description: String::new(), def: def_v1 }).unwrap();
        let proj = Project::open(dir.clone()).unwrap();
        let global = tmp_root("global2");
        let lib = Library::load(Some(&proj), &global);
        // outer circuit uses v1
        let mut outer = Circuit::empty();
        let a = outer.add(Kind::Input, 0., 0.);
        let chip = outer.add_ic_ref(
            lib.by_id(IcScope::Project, &id).unwrap().def.clone(),
            Some(IcSource { scope: IcScope::Project, id: id.clone() }),
            200.,
            0.,
        );
        outer.connect(out_pin(a), in_pin(chip, 0)).unwrap();
        // v2: same IC, new revision (extra LED output), same stable id
        let mut inner3 = Circuit::empty();
        let i1 = inner3.add(Kind::Input, 0., 0.);
        let l1 = inner3.add(Kind::Led, 100., 0.);
        let l2 = inner3.add(Kind::Led, 100., 80.);
        inner3.connect(out_pin(i1), in_pin(l1, 0)).unwrap();
        inner3.connect(out_pin(i1), in_pin(l2, 0)).unwrap();
        let mut def_v2 = compile_ic(inner3, "CHIP".into(), "v2".into()).unwrap();
        def_v2.id.clone_from(&id); // same IC, new revision
        save_ic_doc(&dir.join("chip.lic"), &IcDoc { id: id.clone(), name: "CHIP".into(), description: "v2".into(), def: def_v2 }).unwrap();
        let lib2 = Library::load(Some(&proj), &global);
        let n = refresh_instances(&mut outer, &lib2);
        assert_eq!(n, 1);
        assert_eq!(outer.components.get(&chip).unwrap().num_outputs(), 2);
        assert_eq!(outer.components.get(&chip).unwrap().inputs.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&global);
    }

    #[test]
    fn copy_paste_remaps_ids() {
        use std::collections::HashSet;
        let mut c = sample_circuit();
        let ids: HashSet<_> = c.components.keys().copied().collect();
        let payload = c.copy_selection(&ids);
        assert_eq!(payload.components.len(), 3);
        assert_eq!(payload.wires.len(), 2);
        let before = c.next_id;
        let new_ids = c.paste_payload(&payload, 40., 40.);
        assert_eq!(new_ids.len(), 3);
        assert!(new_ids.iter().all(|id| *id >= before));
        assert_eq!(c.components.len(), 6);
        assert_eq!(c.wires.len(), 4);
        // pasted input sits offset from the original
        let pasted_in = c.components.get(&new_ids[0]).unwrap();
        assert_eq!((pasted_in.x, pasted_in.y), (40., 40.));
    }

    #[test]
    fn copy_partial_selection_drops_crossing_wires() {
        use std::collections::HashSet;
        let c = sample_circuit();
        let input_id = *c.components.values().find(|c| c.kind == crate::circuit::Kind::Input).map(|c| &c.id).unwrap();
        let payload = c.copy_selection(&HashSet::from([input_id]));
        assert_eq!(payload.components.len(), 1);
        assert!(payload.wires.is_empty());
    }

    #[test]
    fn lpr_export_import_roundtrip() {
        let dir = tmp_root("export");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        Project::create(dir.clone(), "Ship").unwrap();
        save_circuit_doc(&dir.join("sub").join("a.lcr"), &CircuitDoc { id: "a".into(), name: "a".into(), circuit: sample_circuit() }).unwrap();
        let proj = Project::open(dir.clone()).unwrap();
        let dest = dir.join("..").join("ship-test.lpr");
        export_project(&proj, &dest).unwrap();
        let home = tmp_root("import-home");
        let back = import_project(&dest, &home).unwrap();
        assert_eq!(back.meta.name, "Ship");
        assert!(back.root.join("sub").join("a.lcr").exists());
        // collision-safe second import
        let back2 = import_project(&dest, &home).unwrap();
        assert_ne!(back.root, back2.root);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn lpr_rejects_zip_slip_and_manifestless() {
        let dir = tmp_root("slip");
        // malicious archive
        let evil = dir.join("evil.lpr");
        {
            let f = std::fs::File::create(&evil).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            zip.start_file("../../evil.txt", zip::write::SimpleFileOptions::default()).unwrap();
            use std::io::Write;
            zip.write_all(b"x").unwrap();
            zip.finish().unwrap();
        }
        let home = tmp_root("slip-home");
        assert!(import_project(&evil, &home).is_err());
        // no manifest
        let nome = dir.join("nome.lpr");
        {
            let f = std::fs::File::create(&nome).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            zip.start_file("a.lcr", zip::write::SimpleFileOptions::default()).unwrap();
            use std::io::Write;
            zip.write_all(b"{}").unwrap();
            zip.finish().unwrap();
        }
        assert!(import_project(&nome, &home).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn session_roundtrip() {
        let dir = tmp_root("session");
        let path = dir.join("session.json");
        let session = Session {
            project: Some(dir.join("P")),
            tabs: vec![dir.join("a.lcr"), dir.join("b.lic")],
            active: 1,
            recent: vec![dir.join("a.lcr")],
        };
        save_session_to(&path, &session);
        let back = load_session_from(&path);
        assert_eq!(back.active, 1);
        assert_eq!(back.tabs.len(), 2);
        assert_eq!(back.recent.len(), 1);
        assert!(load_session_from(&dir.join("missing.json")).tabs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_reports_changes() {
        let dir = tmp_root("watch");
        Project::create(dir.clone(), "W").unwrap();
        let watcher = FsWatcher::watch_project(&dir).unwrap();
        std::fs::write(dir.join("a.lcr"), "{}").unwrap();
        let mut seen = Vec::new();
        for _ in 0..40 {
            seen.extend(watcher.drain_changed());
            if seen.iter().any(|p| p.ends_with("a.lcr")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(seen.iter().any(|p| p.ends_with("a.lcr")), "watcher saw the new file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transitive_ids_cover_nesting() {
        use crate::circuit::compile_ic;
        // inner chip
        let inner_def = compile_ic(sample_circuit_with_boundary(), "INNER".into(), String::new()).unwrap();
        // outer circuit containing an instance of INNER + boundary of its own
        let mut outer = Circuit::empty();
        use crate::circuit::{in_pin, out_pin, Kind};
        let i = outer.add(Kind::Input, 0., 0.);
        let chip = outer.add_ic(inner_def.clone(), 200., 0.);
        let led = outer.add(Kind::Led, 400., 0.);
        outer.connect(out_pin(i), in_pin(chip, 0)).unwrap();
        outer.connect(crate::circuit::out_pin(chip), in_pin(led, 0)).unwrap();
        let outer_def = compile_ic(outer, "OUTER".into(), String::new()).unwrap();
        let mut top = Circuit::empty();
        top.add_ic(outer_def.clone(), 0., 0.);
        let ids = top.transitive_ic_ids();
        assert!(ids.contains(&outer_def.id));
        assert!(ids.contains(&inner_def.id));
    }

    #[test]
    fn config_roundtrip_with_defaults() {
        let dir = tmp_root("config");
        let path = dir.join("config.json");
        let cfg = AppConfig {
            tick_ms: 30,
            speed_mult: 10,
            show_grid: false,
            snap_enabled: false,
            autosave_enabled: false,
        };
        save_config_to(&path, &cfg);
        let back = load_config_from(&path);
        assert_eq!(back.tick_ms, 30);
        assert_eq!(back.speed_mult, 10);
        assert!(!back.show_grid);
        assert!(!back.snap_enabled);
        assert!(!back.autosave_enabled);
        // Missing file -> defaults; partial JSON -> defaults for the rest.
        let missing = load_config_from(&dir.join("nope.json"));
        assert_eq!(missing.tick_ms, 80);
        std::fs::write(&path, r#"{"tick_ms":200}"#).unwrap();
        let partial = load_config_from(&path);
        assert_eq!(partial.tick_ms, 200);
        assert!(partial.show_grid);
        assert!(partial.autosave_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
