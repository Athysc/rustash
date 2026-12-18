//! The GUI's command layer without Tauri: every IPC command is a thin
//! wrapper over a function here, so the behaviour is unit-tested with
//! temporary directories. All engine behaviour stays in `rustash-core`
//! (plan §4.1); this module only maps between the config/state files and
//! the UI's types. The CLI reads the same files, so both see the same
//! sources, history and locks.

use crate::dto::*;
use rustash_core::cancel::Cancel;
use rustash_core::config::{self, Config, ConfigError};
use rustash_core::config_edit::{ConfigDocument, EditError, write_atomic};
use rustash_core::lock::LockDir;
use rustash_core::model::TargetKind;
use rustash_core::preview::{self, PreviewReport};
use rustash_core::state::{EventRow, RunRow, StateDb};
use rustash_core::{exclude, paths};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Error shown to the user as-is.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct GuiError(pub String);

impl From<EditError> for GuiError {
    fn from(e: EditError) -> Self {
        Self(e.to_string())
    }
}
impl From<ConfigError> for GuiError {
    fn from(e: ConfigError) -> Self {
        Self(e.to_string())
    }
}
impl From<rustash_core::state::StateError> for GuiError {
    fn from(e: rustash_core::state::StateError) -> Self {
        Self(e.to_string())
    }
}
impl From<std::io::Error> for GuiError {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}
impl From<String> for GuiError {
    fn from(e: String) -> Self {
        Self(e)
    }
}

impl serde::Serialize for GuiError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

pub type GResult<T> = Result<T, GuiError>;

/// Where the shared files live.
#[derive(Debug, Clone)]
pub struct Ctx {
    pub config_path: PathBuf,
    pub state_db: PathBuf,
    pub lock_dir: PathBuf,
}

impl Ctx {
    /// The same locations the CLI uses (`RUSTASH_CONFIG`, `RUSTASH_DATA_DIR`).
    pub fn from_env() -> Option<Self> {
        Some(Self {
            config_path: paths::resolve_config_path(None)?,
            state_db: paths::state_db_path()?,
            lock_dir: paths::lock_dir()?,
        })
    }

    /// `vault.bin`, next to the state DB.
    /// The data directory (state DB, vault, private rclone folder).
    pub fn data_dir(&self) -> PathBuf {
        self.state_db.parent().map(PathBuf::from).unwrap_or_default()
    }

    pub fn vault_path(&self) -> PathBuf {
        self.state_db.with_file_name("vault.bin")
    }

    pub fn locks(&self) -> LockDir {
        LockDir::new(&self.lock_dir)
    }

    pub fn state(&self) -> GResult<StateDb> {
        Ok(StateDb::open(&self.state_db)?)
    }

    /// Load and validate the config.
    pub fn config(&self) -> GResult<Config> {
        Ok(config::load(&self.config_path)?)
    }

    fn doc(&self) -> GResult<ConfigDocument> {
        Ok(ConfigDocument::load(&self.config_path)?)
    }

    fn save(&self, doc: &ConfigDocument) -> GResult<()> {
        Ok(doc.save(&self.config_path)?)
    }

    /// Change identity of the config file (mtime + size).
    pub fn config_stamp(&self) -> Option<String> {
        let m = std::fs::metadata(&self.config_path).ok()?;
        let t = m
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(format!("{t}-{}", m.len()))
    }
}

/// An empty, valid config (before onboarding).
pub fn empty_config() -> Config {
    Config {
        version: config::CURRENT_VERSION,
        settings: Default::default(),
        providers: Default::default(),
        defaults: Default::default(),
        sources: Vec::new(),
    }
}

fn providers_dto(c: &Config) -> ProvidersDto {
    ProvidersDto {
        icloud: c.providers.icloud.enabled,
        gdrive: c.providers.gdrive.enabled,
        onedrive: c.providers.onedrive.enabled,
    }
}

/// Everything the UI renders.
pub fn snapshot(ctx: &Ctx) -> Snapshot {
    let exists = ctx.config_path.exists();
    let (cfg, error) = if !exists {
        (empty_config(), None)
    } else {
        match ctx.config() {
            Ok(c) => (c, None),
            Err(e) => (empty_config(), Some(e.to_string())),
        }
    };
    let (stats, last) = match ctx.state() {
        Ok(db) => (
            db.source_stats().unwrap_or_default(),
            db.last_jobs().unwrap_or_default(),
        ),
        Err(_) => (Vec::new(), Vec::new()),
    };
    let sources = cfg
        .sources
        .iter()
        .map(|s| SourceView {
            id: s.id.clone(),
            name: s.name.clone(),
            path: s.items()[0].display().to_string(),
            paths: s.items().iter().map(|p| p.display().to_string()).collect(),
            kind: s.kind,
            include_in_run_all: s.include_in_run_all,
            exclude: ExcludeDto::from(&s.exclude),
            deselected: s.deselected.clone(),
            selection: selection_summary(s),
            targets: s.targets.iter().map(TargetDto::from).collect(),
            stats: stats.iter().find(|x| x.source_id == s.id).cloned(),
            last_jobs: last.iter().filter(|j| j.source_id == s.id).cloned().collect(),
        })
        .collect();
    Snapshot {
        config_path: ctx.config_path.display().to_string(),
        exists,
        error,
        settings: SettingsDto::from(&cfg.settings),
        providers: providers_dto(&cfg),
        defaults_exclude: ExcludeDto::from(&cfg.defaults.exclude),
        sources,
        config_stamp: ctx.config_stamp(),
    }
}

/// First-run onboarding: write the starter config with the chosen providers.
pub fn init_config(ctx: &Ctx, p: ProvidersDto) -> GResult<()> {
    if ctx.config_path.exists() {
        return Err(GuiError(format!(
            "{} already exists; Rustash will not overwrite it",
            ctx.config_path.display()
        )));
    }
    let mut doc = ConfigDocument::starter();
    doc.set_provider_enabled(TargetKind::Icloud, p.icloud)?;
    doc.set_provider_enabled(TargetKind::Gdrive, p.gdrive)?;
    doc.set_provider_enabled(TargetKind::Onedrive, p.onedrive)?;
    ctx.save(&doc)
}

/// Settings → Cloud providers (D3). Targets of a disabled provider are kept.
pub fn set_provider_enabled(ctx: &Ctx, kind: TargetKind, enabled: bool) -> GResult<()> {
    let mut doc = ctx.doc()?;
    doc.set_provider_enabled(kind, enabled)?;
    ctx.save(&doc)
}

/// The per-source "Run all" switch (D9).
pub fn set_include(ctx: &Ctx, source_id: &str, on: bool) -> GResult<()> {
    let mut doc = ctx.doc()?;
    doc.set_include_in_run_all(source_id, on)?;
    ctx.save(&doc)
}

/// The dashboard's manual source order (also the order of `rustash list`
/// and of "Run all").
pub fn reorder_sources(ctx: &Ctx, ids: &[String]) -> GResult<()> {
    let mut doc = ctx.doc()?;
    doc.reorder_sources(ids)?;
    ctx.save(&doc)
}

/// Settings the GUI may change, with their TOML keys.
const SETTING_KEYS: &[(&str, &str)] = &[
    ("theme", "settings.theme"),
    ("compare", "settings.compare"),
    ("concurrency", "settings.concurrency"),
    ("symlinks", "settings.symlinks"),
    ("mtimeToleranceS", "settings.mtime_tolerance_s"),
    ("deletionLimit", "settings.safety.deletion_limit"),
    ("maxDeleteCount", "settings.safety.max_delete_count"),
    ("maxDeletePercent", "settings.safety.max_delete_percent"),
    ("trashRetentionDays", "settings.safety.trash_retention_days"),
    ("deletionMode", "settings.safety.deletion_mode"),
    ("notifications", "settings.notifications"),
    ("tray", "settings.tray"),
    ("closeToTray", "settings.close_to_tray"),
    ("sourceTreeDepth", "settings.source_tree_depth"),
];

/// Change one setting. `value` is a JSON string, number or bool.
pub fn set_setting(ctx: &Ctx, key: &str, value: &serde_json::Value) -> GResult<()> {
    let toml_key = SETTING_KEYS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, t)| *t)
        .ok_or_else(|| GuiError(format!("unknown setting {key:?}")))?;
    let raw = match value {
        serde_json::Value::String(s) => {
            if !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(GuiError(format!("invalid value {s:?}")));
            }
            format!("\"{s}\"")
        }
        // Clamped here too, so a stale or hand-crafted request cannot store 0 or 99.
        serde_json::Value::Number(n) if key == "sourceTreeDepth" && (n.is_u64() || n.is_i64()) => {
            config::clamp_tree_depth(n.as_i64().unwrap_or(i64::MAX)).to_string()
        }
        serde_json::Value::Number(n) if n.is_u64() => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        other => return Err(GuiError(format!("invalid value {other}"))),
    };
    let mut doc = ctx.doc()?;
    doc.set_key(toml_key, &raw)?;
    ctx.save(&doc)
}

/// Create or update a source from the editor. Returns its id.
///
/// Cloud destinations of this build (iCloud Drive, Google Drive, OneDrive) are accepted;
/// whether the account is signed in is checked at run time (exit 3 /
/// "Sign in needed"), so a config can be prepared before signing in.
/// Kinds a build does not ship are kept when already in the file, but
/// new ones are refused.
pub fn save_source(ctx: &Ctx, input: &SourceInput) -> GResult<String> {
    let cfg = ctx.config()?;
    let existing = cfg.sources.iter().find(|s| !input.id.is_empty() && s.id == input.id);
    if !input.id.is_empty() && existing.is_none() {
        return Err(GuiError(
            "this source no longer exists (was it deleted from the command line?)".into(),
        ));
    }
    for t in input
        .targets
        .iter()
        .filter(|t| t.kind.is_cloud() && !rustash_core::providers::build_supports(t.kind))
    {
        let kept = existing.is_some_and(|s| {
            s.targets
                .iter()
                .any(|o| o.id == t.id && o.kind == t.kind && o.path == t.path)
        });
        if !kept {
            return Err(GuiError(format!(
                "{} destinations arrive in Phase {}",
                t.kind.display_name(),
                rustash_core::providers::delivered_in_phase(t.kind)
            )));
        }
    }
    if input.name.trim().is_empty() {
        return Err(GuiError("Give this source a name".into()));
    }
    if !input.targets.iter().any(|t| cfg.providers.is_enabled(t.kind)) {
        return Err(GuiError("Select at least one destination".into()));
    }
    let src = input.to_source(existing)?;
    if src.items().iter().any(|p| p.as_os_str().is_empty()) {
        return Err(GuiError("Choose a folder or file to back up".into()));
    }
    if src.is_file() && src.path.is_dir() {
        return Err(GuiError(format!(
            "{} is a folder; choose it with Folder… instead",
            src.path.display()
        )));
    }
    if !src.is_file() && !src.is_multi() && src.path.is_file() {
        return Err(GuiError(format!(
            "{} is a file; choose it with File… instead",
            src.path.display()
        )));
    }
    // Compile the rules now, so a typo is reported in the editor, not at run time.
    exclude::ExcludeMatcher::for_source(&cfg.defaults.exclude, &src).map_err(|e| GuiError(e.to_string()))?;
    let mut doc = ctx.doc()?;
    let id = doc.put_source(&src)?;
    ctx.save(&doc)?;
    Ok(id)
}

/// Remove a source from the config. Nothing at its destinations is touched;
/// its history stays in the state DB.
pub fn delete_source(ctx: &Ctx, id: &str) -> GResult<()> {
    let mut doc = ctx.doc()?;
    doc.remove_source(id)?;
    ctx.save(&doc)
}

/// Sources locked by another process right now (the CLI, usually).
pub fn foreign_locks(ctx: &Ctx, own: &[String]) -> BTreeMap<String, String> {
    let locks = ctx.locks();
    let mut out = BTreeMap::new();
    let Ok(cfg) = ctx.config() else { return out };
    for s in &cfg.sources {
        if own.contains(&s.id) {
            continue;
        }
        if let Ok(Some(h)) = locks.source_holder(&s.id) {
            out.insert(s.id.clone(), h);
        }
    }
    out
}

/// Periodic status: config changes, CLI locks, runs in other processes.
pub fn poll(ctx: &Ctx, gui_run: Option<i64>, gui_sources: &[String]) -> PollDto {
    let external_runs = ctx
        .state()
        .and_then(|db| {
            let locks = ctx.locks();
            let _ = db.mark_stale_runs(|id| locks.run_is_alive(id));
            Ok(db.running_runs()?)
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|r| Some(r.id) != gui_run)
        .collect();
    PollDto {
        config_stamp: ctx.config_stamp(),
        locks: foreign_locks(ctx, gui_sources),
        external_runs,
        gui_run_active: gui_run.is_some() || !gui_sources.is_empty(),
    }
}

/// Run history, newest first (all runs, GUI and CLI).
pub fn history(ctx: &Ctx, limit: u32, source_id: Option<&str>) -> GResult<Vec<RunRow>> {
    Ok(ctx.state()?.history(limit, source_id)?)
}

/// Stored warnings and errors of one run.
pub fn run_events(ctx: &Ctx, run_id: i64) -> GResult<Vec<EventRow>> {
    Ok(ctx.state()?.events(run_id)?)
}

/// Entries listed per status in the live preview.
pub const PREVIEW_LIST: usize = 400;

/// Live exclusion preview for an unsaved draft (plan §6.3). Destinations are
/// not listed here, so typing stays fast even with a slow drive attached.
pub fn preview_draft(ctx: &Ctx, input: &SourceInput, cancel: &Cancel) -> GResult<PreviewReport> {
    let cfg = if ctx.config_path.exists() {
        ctx.config()?
    } else {
        empty_config()
    };
    let items = input.items();
    if items.is_empty() || items.iter().any(|p| !Path::new(p).is_absolute()) {
        return Err(GuiError("Choose a source folder or file first".into()));
    }
    let mut src = input.to_source(None)?;
    src.targets.clear();
    let no_targets = |_: &config::Target| -> Result<Box<dyn rustash_core::backend::Backend>, String> {
        Err("not listed in the live preview".into())
    };
    let mut report = preview::preview(&cfg, &src, &no_targets, cancel).map_err(|e| match e {
        preview::PreviewError::Rules(r) => GuiError(r.to_string()),
        preview::PreviewError::Cancelled(_) => GuiError("cancelled".into()),
    })?;
    // Keep the IPC payload small: the first files of each status.
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    report.entries.retain(|e| {
        if e.is_dir && e.status == "included" {
            return false;
        }
        let n = counts.entry(e.status).or_default();
        *n += 1;
        *n <= PREVIEW_LIST
    });
    Ok(report)
}

/// Items listed per folder in the "What to back up" tree.
pub const TREE_LIST_CAP: usize = 5000;

/// Folders and files directly inside `root/rel`, for the editor's "What to
/// back up" tree. One level per call, so the tree loads lazily and a huge
/// source stays responsive. `depth` (clamped to 1–8, see
/// [`config::clamp_tree_depth`]) is how many levels below `root` the tree
/// shows: folders above it are `expandable`, folders at it are
/// `depth_limited` (one item for the folder and all it holds), and listing
/// below it is refused. Symlinks are not followed (listed as items). Rustash's
/// own `.rustash` folder and `.rustash-job` marker are left out, as the
/// scanner leaves them out.
pub fn list_entries(root: &str, rel: &str, depth: i64) -> GResult<Vec<TreeEntryDto>> {
    let depth = usize::from(config::clamp_tree_depth(depth));
    let (dir, level) = descend(PathBuf::from(root), 0, rel)?;
    list_dir(&dir, level, depth)
}

/// [`list_entries`] over a source's items. With one folder this is that
/// folder's tree. With several items the top level lists the items (each
/// named as at the destinations) and `rel` starts with an item's name.
pub fn list_source_entries(roots: &[String], rel: &str, depth: i64) -> GResult<Vec<TreeEntryDto>> {
    let [first, rest @ ..] = roots else {
        return Err(GuiError("Choose a source folder first".into()));
    };
    if rest.is_empty() {
        return list_entries(first, rel, depth);
    }
    let depth = usize::from(config::clamp_tree_depth(depth));
    let rel = rel.trim_matches('/');
    if rel.is_empty() {
        let out: Vec<TreeEntryDto> = roots
            .iter()
            .filter_map(|r| {
                let p = Path::new(r);
                let meta = std::fs::metadata(p).ok()?;
                let name = config::Source::item_name(p);
                let is_dir = meta.is_dir();
                let non_empty = is_dir && std::fs::read_dir(p).is_ok_and(|mut rd| rd.next().is_some());
                Some(TreeEntryDto {
                    hidden: exclude::is_hidden(&name, &meta),
                    name,
                    is_dir,
                    size: if is_dir { 0 } else { meta.len() },
                    expandable: non_empty && 1 < depth,
                    depth_limited: non_empty && 1 >= depth,
                })
            })
            .collect();
        // In the source's own order (the user arranges the items).
        return Ok(out);
    }
    let (head, tail) = rel.split_once('/').unwrap_or((rel, ""));
    let item = roots
        .iter()
        .find(|r| config::Source::item_name(Path::new(r)) == head)
        .ok_or_else(|| GuiError("invalid folder".into()))?;
    let (dir, level) = descend(PathBuf::from(item), 1, tail)?;
    list_dir(&dir, level, depth)
}

/// `dir` joined with the `/`-separated `rel`, and the level reached.
fn descend(mut dir: PathBuf, mut level: usize, rel: &str) -> GResult<(PathBuf, usize)> {
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        if part == ".." || part == "." {
            return Err(GuiError("invalid folder".into()));
        }
        dir.push(part);
        level += 1;
    }
    Ok((dir, level))
}

/// The tree items directly inside `dir`, which is `level` levels below the
/// source's tree root.
fn list_dir(dir: &Path, level: usize, depth: usize) -> GResult<Vec<TreeEntryDto>> {
    if level >= depth {
        return Err(GuiError(format!(
            "this folder is deeper than the tree depth ({depth}); raise it in Settings"
        )));
    }
    let child_level = level + 1;
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten().take(TREE_LIST_CAP) {
        let name = e.file_name().to_string_lossy().into_owned();
        if level == 0 && (name == rustash_core::backend::INTERNAL_DIR || name == rustash_core::backend::MARKER_FILE) {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        let meta = e.metadata().ok();
        let hidden = meta.as_ref().is_some_and(|m| exclude::is_hidden(&name, m));
        let is_dir = ft.is_dir();
        let non_empty = is_dir && std::fs::read_dir(e.path()).is_ok_and(|mut rd| rd.next().is_some());
        out.push(TreeEntryDto {
            name,
            is_dir,
            hidden,
            size: if ft.is_file() { meta.map_or(0, |m| m.len()) } else { 0 },
            expandable: non_empty && child_level < depth,
            depth_limited: non_empty && child_level >= depth,
        });
    }
    sort_entries(&mut out);
    Ok(out)
}

/// Folders first, then by name (case-insensitively).
fn sort_entries(out: &mut [TreeEntryDto]) {
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// The items unchecked in a folder source's tree, as relative paths:
/// `[sources.deselected]` (trashed at the destination), plus anchored,
/// literal `exclude.folders` / `exclude.files` entries (`/Archive/Old`) that
/// the tree stored before `deselected` existed (kept at the destination).
/// Same rule as `fromSource` in `ui/src/app/exclusions.ts`.
pub fn unchecked_items(s: &config::Source) -> Vec<String> {
    let e = &s.exclude;
    let legacy = e
        .folders
        .iter()
        .chain(&e.files)
        .map(|s| s.trim().replace('\\', "/"))
        .filter(|s| s.starts_with('/') && !s.contains(['*', '?', '[', ']', '!']));
    let tree = s
        .deselected
        .folders
        .iter()
        .chain(&s.deselected.files)
        .map(|s| s.trim().replace('\\', "/"));
    let mut out: Vec<String> = Vec::new();
    for p in tree.chain(legacy) {
        let p = p.trim_matches('/').to_owned();
        if !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Dashboard summary of what a source backs up.
pub fn selection_summary(s: &config::Source) -> SelectionDto {
    if s.is_file() {
        return SelectionDto::default();
    }
    let unchecked = unchecked_items(s);
    if unchecked.is_empty() {
        return SelectionDto::default();
    }
    let fold = |n: &str| if cfg!(windows) { n.to_lowercase() } else { n.to_owned() };
    let top: std::collections::HashSet<String> =
        unchecked.iter().filter(|u| !u.contains('/')).map(|u| fold(u)).collect();
    let mut out = SelectionDto {
        unchecked: unchecked.len() as u32,
        nested: unchecked.iter().any(|u| u.contains('/')),
        ..Default::default()
    };
    if s.is_multi() {
        let names: Vec<String> = s.paths.iter().map(|p| config::Source::item_name(p)).collect();
        let off = names.iter().filter(|n| top.contains(&fold(n))).count();
        out.top_total = Some(names.len() as u32);
        out.top_selected = Some((names.len() - off) as u32);
    } else if let Ok(rd) = std::fs::read_dir(s.scan_root()) {
        let names: Vec<String> = rd
            .flatten()
            .take(TREE_LIST_CAP)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != rustash_core::backend::INTERNAL_DIR && n != rustash_core::backend::MARKER_FILE)
            .collect();
        let off = names.iter().filter(|n| top.contains(&fold(n))).count();
        out.top_total = Some(names.len() as u32);
        out.top_selected = Some((names.len() - off) as u32);
    }
    out
}

/// What is at a path the user typed or picked.
pub fn path_info(path: &str) -> PathInfo {
    let p = Path::new(path.trim());
    let meta = std::fs::metadata(p).ok();
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let marker_path = p.join(rustash_core::backend::MARKER_FILE);
    let has_marker = is_dir && marker_path.is_file();
    let marker = has_marker
        .then(|| std::fs::read_to_string(&marker_path).ok())
        .flatten()
        .map(|m| rustash_core::marker::parse(&m));
    PathInfo {
        exists: meta.is_some(),
        is_dir,
        absolute: p.is_absolute(),
        has_marker,
        marker_shared: marker == Some(rustash_core::marker::Marker::SharedFiles),
        marker_source: match marker {
            Some(rustash_core::marker::Marker::Job(j)) => {
                Some(j.split_once('/').map_or(j.as_str(), |(s, _)| s).to_owned())
            }
            _ => None,
        },
        entries: if is_dir {
            std::fs::read_dir(p).map(|r| r.take(1000).count() as u64).unwrap_or(0)
        } else {
            0
        },
    }
}

/// The config file's text (Settings → View).
pub fn config_text(ctx: &Ctx) -> GResult<String> {
    Ok(std::fs::read_to_string(&ctx.config_path)?)
}

/// Copy the config file (it never holds secrets).
pub fn export_config(ctx: &Ctx, dest: &Path) -> GResult<()> {
    ctx.config()?;
    let text = config_text(ctx)?;
    write_atomic(dest, text.as_bytes())?;
    Ok(())
}

/// Validate a config file and list what it would bring in.
pub fn inspect_import(ctx: &Ctx, file: &Path) -> GResult<ImportSummary> {
    let new = config::load(file)?;
    Ok(ImportSummary {
        file: file.display().to_string(),
        replaces_existing: ctx.config_path.exists(),
        sources: new
            .sources
            .iter()
            .map(|s| ImportSource {
                name: s.name.clone(),
                path: s.location(),
                path_exists: s.present(),
                targets: s
                    .targets
                    .iter()
                    .map(|t| ImportTarget {
                        kind: t.kind,
                        path: t.path.clone(),
                        reachable: !matches!(t.kind, TargetKind::Local)
                            || Path::new(&t.path).parent().is_some_and(Path::is_dir),
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// Install an imported config; the current one is kept as `config.toml.bak`
/// (same behaviour as `rustash config import`).
pub fn install_import(ctx: &Ctx, file: &Path) -> GResult<()> {
    config::load(file)?;
    if ctx.config_path.exists() {
        std::fs::copy(&ctx.config_path, ctx.config_path.with_extension("toml.bak"))?;
    }
    let bytes = std::fs::read(file)?;
    write_atomic(&ctx.config_path, &bytes)?;
    Ok(())
}

/// Find the `rustash` CLI: next to this executable (installed layout, dev
/// builds), then on PATH.
pub fn find_cli() -> (Option<PathBuf>, bool) {
    let exe = format!("rustash{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&exe)))
        .filter(|p| p.is_file());
    let on_path = std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).map(|d| d.join(&exe)).find(|p| p.is_file()))
        .unwrap_or(None);
    let in_path = on_path.is_some();
    (beside.or(on_path), in_path)
}

pub fn app_info(ctx: Option<&Ctx>) -> AppInfo {
    let (cli, on_path) = find_cli();
    AppInfo {
        version: rustash_core::VERSION,
        platform: std::env::consts::OS,
        config_path: ctx.map(|c| c.config_path.display().to_string()),
        data_dir: paths::data_dir().map(|d| d.display().to_string()),
        cli_command: match (&cli, on_path) {
            (_, true) | (None, _) => "rustash".into(),
            (Some(p), false) => p.display().to_string(),
        },
        cli_path: cli.map(|p| p.display().to_string()),
        cli_on_path: on_path,
        log_dir: rustash_core::logging::log_dir().map(|d| d.display().to_string()),
        log_error: None,
        // The updater can only replace a Windows install or an AppImage;
        // deb / AUR installs are updated by the package manager.
        updater: cfg!(feature = "updater") && (cfg!(windows) || std::env::var_os("APPIMAGE").is_some()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn ctx(dir: &Path) -> Ctx {
        Ctx {
            config_path: dir.join("config").join("config.toml"),
            state_db: dir.join("data").join("state.db"),
            lock_dir: dir.join("data").join("locks"),
        }
    }

    pub fn local_source(name: &str, src: &Path, dst: &Path) -> SourceInput {
        SourceInput {
            id: String::new(),
            name: name.into(),
            path: src.display().to_string(),
            paths: Vec::new(),
            kind: Default::default(),
            include_in_run_all: true,
            exclude: ExcludeDto::default(),
            deselected: Default::default(),
            targets: vec![TargetDto {
                id: String::new(),
                kind: TargetKind::Local,
                path: dst.display().to_string(),
            }],
        }
    }

    #[test]
    fn onboarding_then_source_crud() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let s = snapshot(&c);
        assert!(!s.exists && s.error.is_none() && s.sources.is_empty());

        init_config(
            &c,
            ProvidersDto {
                icloud: true,
                gdrive: false,
                onedrive: false,
            },
        )
        .unwrap();
        assert!(init_config(&c, s.providers).is_err(), "never overwrites");
        let s = snapshot(&c);
        assert!(s.exists);
        assert_eq!(
            s.providers,
            ProvidersDto {
                icloud: true,
                gdrive: false,
                onedrive: false
            }
        );

        let src = d.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mut input = local_source("Docs", &src, &d.path().join("dst"));
        input.exclude.extensions = vec![".iso".into(), "*.log".into()];
        input.exclude.max_file_size = Some(2_000_000);
        let id = save_source(&c, &input).unwrap();

        let s = snapshot(&c);
        assert_eq!(s.sources.len(), 1);
        let v = &s.sources[0];
        assert_eq!(v.id, id);
        assert_eq!(v.exclude.extensions, ["iso", "log"]);
        assert_eq!(v.exclude.max_file_size, Some(2_000_000));
        assert!(!v.targets[0].id.is_empty());

        // The CLI reads the same file.
        let cfg = config::load(&c.config_path).unwrap();
        assert_eq!(cfg.find_source("docs").unwrap().id, id);

        set_include(&c, &id, false).unwrap();
        assert!(!snapshot(&c).sources[0].include_in_run_all);

        // Manual order: a second source moved to the top, seen by the CLI too.
        let id2 = save_source(&c, &local_source("B", &d.path().join("src2"), &d.path().join("dst2"))).unwrap();
        reorder_sources(&c, &[id2.clone(), id.clone()]).unwrap();
        let order: Vec<_> = snapshot(&c).sources.into_iter().map(|s| s.id).collect();
        assert_eq!(order, [id2.clone(), id.clone()]);
        assert_eq!(config::load(&c.config_path).unwrap().sources[0].id, id2);
        reorder_sources(&c, &[id.clone(), id2.clone()]).unwrap();
        assert!(reorder_sources(&c, &["src-missing".into()]).is_err());
        delete_source(&c, &id2).unwrap();

        // Update keeps the id and target ids.
        let mut upd = input.clone();
        upd.id = id.clone();
        upd.name = "Documents".into();
        upd.targets = v.targets.clone();
        assert_eq!(save_source(&c, &upd).unwrap(), id);
        let s = snapshot(&c);
        assert_eq!(s.sources[0].name, "Documents");
        assert_eq!(s.sources[0].targets, v.targets);

        delete_source(&c, &id).unwrap();
        assert!(snapshot(&c).sources.is_empty());
    }

    #[test]
    fn save_source_validation() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        init_config(
            &c,
            ProvidersDto {
                icloud: true,
                gdrive: true,
                onedrive: true,
            },
        )
        .unwrap();
        let src = d.path().join("src");
        let mut input = local_source("A", &src, &d.path().join("dst"));
        input.targets.clear();
        assert!(
            save_source(&c, &input)
                .unwrap_err()
                .0
                .contains("at least one destination")
        );

        // Google Drive, OneDrive and iCloud destinations are accepted.
        input.targets.push(TargetDto {
            id: String::new(),
            kind: TargetKind::Gdrive,
            path: "Rustash/A".into(),
        });
        input.targets.push(TargetDto {
            id: String::new(),
            kind: TargetKind::Onedrive,
            path: "A".into(),
        });
        input.targets.push(TargetDto {
            id: String::new(),
            kind: TargetKind::Icloud,
            path: "Backups/A".into(),
        });
        let id = save_source(&c, &input).unwrap();
        let cfg = c.config().unwrap();
        let kinds: Vec<_> = cfg.find_source(&id).unwrap().targets.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, [TargetKind::Gdrive, TargetKind::Onedrive, TargetKind::Icloud]);

        // Target inside the source: the core validation message comes through.
        let mut inside = local_source("B", &src, &src.join("backup"));
        assert!(save_source(&c, &inside).unwrap_err().0.contains("inside"));
        inside.targets[0].path = "relative/path".into();
        assert!(save_source(&c, &inside).is_err());

        // Bad glob is reported in the editor.
        let mut bad = local_source("C", &src, &d.path().join("dst"));
        bad.exclude.patterns = vec!["a[".into()];
        assert!(save_source(&c, &bad).is_err());
    }

    #[test]
    fn hand_written_cloud_target_is_kept_on_save() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let src = d.path().join("src");
        let dst = d.path().join("dst");
        std::fs::create_dir_all(c.config_path.parent().unwrap()).unwrap();
        std::fs::write(
            &c.config_path,
            format!(
                "version = 1\n[providers.onedrive]\nenabled = false\n\n[[sources]]\nid = \"src_1\"\nname = \"A\"\npath = {:?}\n\n[[sources.targets]]\nid = \"tgt_l\"\nkind = \"local\"\npath = {:?}\n\n[[sources.targets]]\nid = \"tgt_o\"\nkind = \"onedrive\"\npath = \"Docs\"\n",
                src.display().to_string(),
                dst.display().to_string()
            ),
        )
        .unwrap();
        let s = snapshot(&c);
        assert!(s.error.is_none(), "{:?}", s.error);
        let v = &s.sources[0];
        let input = SourceInput {
            id: v.id.clone(),
            name: "Renamed".into(),
            path: v.path.clone(),
            paths: Vec::new(),
            kind: v.kind,
            include_in_run_all: true,
            exclude: v.exclude.clone(),
            deselected: v.deselected.clone(),
            targets: v.targets.clone(),
        };
        save_source(&c, &input).unwrap();
        let cfg = c.config().unwrap();
        assert_eq!(cfg.sources[0].targets.len(), 2);
        assert_eq!(cfg.sources[0].targets[1].kind, TargetKind::Onedrive);
    }

    #[test]
    fn settings_and_providers() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        init_config(
            &c,
            ProvidersDto {
                icloud: true,
                gdrive: true,
                onedrive: true,
            },
        )
        .unwrap();
        set_setting(&c, "theme", &serde_json::json!("dark")).unwrap();
        set_setting(&c, "maxDeleteCount", &serde_json::json!(50)).unwrap();
        set_setting(&c, "trashRetentionDays", &serde_json::json!(7)).unwrap();
        set_setting(&c, "deletionMode", &serde_json::json!("permanent")).unwrap();
        assert!(set_setting(&c, "maxDeletePercent", &serde_json::json!(400)).is_err());
        assert!(set_setting(&c, "theme", &serde_json::json!("neon")).is_err());
        assert!(set_setting(&c, "nope", &serde_json::json!(1)).is_err());
        assert!(set_setting(&c, "theme", &serde_json::json!("x\"y")).is_err());
        set_provider_enabled(&c, TargetKind::Onedrive, false).unwrap();
        assert!(set_provider_enabled(&c, TargetKind::Local, false).is_err());
        let s = snapshot(&c);
        assert_eq!(s.settings.theme, config::Theme::Dark);
        assert_eq!(s.settings.max_delete_count, 50);
        assert_eq!(s.settings.trash_retention_days, 7);
        assert_eq!(s.settings.deletion_mode, config::DeletionMode::Permanent);
        assert!(!s.providers.onedrive && s.providers.gdrive);
        // Comments from the starter survive GUI edits.
        assert!(config_text(&c).unwrap().contains("# Rustash configuration"));
    }

    #[test]
    fn invalid_hand_edit_is_reported_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        std::fs::create_dir_all(c.config_path.parent().unwrap()).unwrap();
        std::fs::write(&c.config_path, "version = 1\nexclud = 3\n").unwrap();
        let s = snapshot(&c);
        assert!(s.exists);
        assert!(s.error.as_deref().unwrap().contains("exclud"));
        assert!(init_config(&c, s.providers).is_err());
    }

    #[test]
    fn preview_list_dirs_and_path_info() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let src = d.path().join("src");
        std::fs::create_dir_all(src.join("keep/inner")).unwrap();
        std::fs::create_dir_all(src.join("node_modules/x")).unwrap();
        std::fs::create_dir_all(src.join(".hidden")).unwrap();
        // Windows goes by the hidden attribute, not a leading dot.
        #[cfg(windows)]
        assert!(
            std::process::Command::new("attrib")
                .arg("+h")
                .arg(src.join(".hidden"))
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(src.join("keep/a.txt"), "a").unwrap();
        std::fs::write(src.join("b.iso"), "bb").unwrap();
        std::fs::write(src.join("node_modules/x/c.js"), "c").unwrap();
        let mut input = local_source("P", &src, &d.path().join("dst"));
        input.exclude.folders = vec!["node_modules".into()];
        input.exclude.extensions = vec!["iso".into()];
        let r = preview_draft(&c, &input, &Cancel::new()).unwrap();
        assert_eq!(r.included_files, 1);
        let excluded: Vec<_> = r.entries.iter().filter(|e| e.status == "excluded").collect();
        assert!(
            excluded
                .iter()
                .any(|e| e.path == "b.iso" && e.reason.as_deref().unwrap().contains("iso"))
        );
        assert!(excluded.iter().any(|e| e.path == "node_modules"));
        assert!(r.rules.iter().all(|r| r.hits > 0));

        let root = src.display().to_string();
        let items = list_entries(&root, "", 2).unwrap();
        let names: Vec<_> = items.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [".hidden", "keep", "node_modules", "b.iso"],
            "folders first, then files"
        );
        assert!(
            items[0].hidden && items[0].is_dir && !items[0].expandable,
            "empty folder"
        );
        assert!(items[1].expandable && !items[1].depth_limited);
        assert!(!items[3].is_dir && items[3].size == 2 && !items[3].expandable);
        // Level 2 is the limit at depth 2: `keep/inner` is shown, not expandable.
        let keep = list_entries(&root, "keep", 2).unwrap();
        let names: Vec<_> = keep.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["inner", "a.txt"]);
        assert!(!keep[0].expandable, "inner is empty");
        assert!(list_entries(&root, "keep/inner", 2).is_err(), "below the depth limit");
        assert!(list_entries(&root, "../..", 8).is_err());
        assert!(list_entries(&root, "missing", 8).is_err());

        let i = path_info(&src.display().to_string());
        assert!(i.exists && i.is_dir && i.absolute && !i.has_marker && i.entries == 4);
        assert!(!path_info("relative").absolute);
        assert!(i.marker_source.is_none() && !i.marker_shared);
        // Markers: an old/folder job marker names its source; the shared one says so.
        let m = d.path().join("marked");
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join(".rustash-job"), "job = \"src_7/tgt_1\"\n").unwrap();
        let i = path_info(&m.display().to_string());
        assert!(i.has_marker && !i.marker_shared && i.marker_source.as_deref() == Some("src_7"));
        std::fs::write(m.join(".rustash-job"), "shared = \"files\"\n").unwrap();
        let i = path_info(&m.display().to_string());
        assert!(i.has_marker && i.marker_shared && i.marker_source.is_none());
        let mut no_path = input.clone();
        no_path.path = String::new();
        assert!(preview_draft(&c, &no_path, &Cancel::new()).is_err());
    }

    #[test]
    fn tree_depth_limits_and_clamps() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::create_dir_all(src.join("a/b/c")).unwrap();
        std::fs::write(src.join("a/b/c/deep.txt"), "x").unwrap();
        std::fs::create_dir_all(src.join(".rustash")).unwrap();
        std::fs::write(src.join(".rustash-job"), "m").unwrap();
        let root = src.display().to_string();
        // Depth 1: only the top level; `a` is one item for everything in it.
        let top = list_entries(&root, "", 1).unwrap();
        assert_eq!(top.len(), 1, "Rustash's own folder and marker are hidden: {top:?}");
        assert!(top[0].depth_limited && !top[0].expandable);
        assert!(list_entries(&root, "a", 1).is_err());
        // 0 and negative clamp to 1; 99 clamps to 8.
        assert!(list_entries(&root, "", 0).unwrap()[0].depth_limited);
        assert!(list_entries(&root, "", -3).unwrap()[0].depth_limited);
        assert!(list_entries(&root, "a/b", 99).unwrap()[0].expandable);
        // Depth 3: `a/b/c` is at the limit.
        assert!(list_entries(&root, "a/b", 3).unwrap()[0].depth_limited);
        assert!(list_entries(&root, "a/b/c", 3).is_err());
        assert!(list_entries(&root, "a/b/c", 4).unwrap()[0].name == "deep.txt");
    }

    #[test]
    fn file_sources_selection_summary_and_depth_setting() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        init_config(
            &c,
            ProvidersDto {
                icloud: false,
                gdrive: false,
                onedrive: false,
            },
        )
        .unwrap();
        let src = d.path().join("docs");
        std::fs::create_dir_all(src.join("Archive/Old")).unwrap();
        std::fs::create_dir_all(src.join("Work")).unwrap();
        std::fs::write(src.join("notes.txt"), "n").unwrap();
        std::fs::write(src.join("todo.md"), "t").unwrap();
        let file = src.join("notes.txt");

        // A file source: kind is stored, its exclusion rules are dropped.
        let mut input = local_source("Notes", &file, &d.path().join("dst-notes"));
        input.kind = config::SourceMode::File;
        input.exclude.patterns = vec!["*.txt".into()];
        let id = save_source(&c, &input).unwrap();
        let snap = snapshot(&c);
        let v = snap.sources.iter().find(|s| s.id == id).unwrap();
        assert_eq!(v.kind, config::SourceMode::File);
        assert!(v.exclude.patterns.is_empty());
        assert_eq!(v.selection, SelectionDto::default());
        // A preview of a file source shows just the file, despite `*.txt` in defaults or rules.
        let r = preview_draft(&c, &input, &Cancel::new()).unwrap();
        assert_eq!(r.included_files, 1);
        assert_eq!(r.entries[0].path, "notes.txt");
        // The kind must match what is on disk.
        let mut wrong = local_source("Wrong", &src, &d.path().join("dst-w"));
        wrong.kind = config::SourceMode::File;
        assert!(save_source(&c, &wrong).unwrap_err().0.contains("is a folder"));
        let mut wrong = local_source("Wrong", &file, &d.path().join("dst-w"));
        wrong.kind = config::SourceMode::Folder;
        assert!(save_source(&c, &wrong).unwrap_err().0.contains("is a file"));

        // A folder source with items unchecked in the tree.
        let mut input = local_source("Docs", &src, &d.path().join("dst-docs"));
        let whole = save_source(&c, &input).unwrap();
        input.id = whole.clone();
        assert_eq!(
            snapshot(&c).sources.iter().find(|s| s.id == whole).unwrap().selection,
            SelectionDto::default(),
            "whole folder: nothing unchecked, no folder listing"
        );
        input.exclude.folders = vec!["/Work".into(), "/Archive/Old".into(), "node_modules".into()];
        input.exclude.files = vec!["/todo.md".into()];
        save_source(&c, &input).unwrap();
        let sel = snapshot(&c)
            .sources
            .iter()
            .find(|s| s.id == whole)
            .unwrap()
            .selection
            .clone();
        assert_eq!(
            sel,
            SelectionDto {
                unchecked: 3,
                top_total: Some(4),
                top_selected: Some(2),
                nested: true
            }
        );

        // Tree unchecks saved in `deselected` (trashed at destinations) count
        // the same way, merged with the old anchored entries (kept).
        input.exclude.folders = vec!["/Work".into(), "node_modules".into()];
        input.exclude.files = vec![];
        input.deselected = config::Deselected {
            folders: vec!["/Archive/Old/".into(), "Archive/Old".into(), "  ".into()],
            files: vec!["todo.md".into()],
        };
        save_source(&c, &input).unwrap();
        let v = snapshot(&c).sources.into_iter().find(|s| s.id == whole).unwrap();
        assert_eq!(
            v.deselected,
            config::Deselected {
                folders: vec!["Archive/Old".into()],
                files: vec!["todo.md".into()],
            },
            "normalised and de-duplicated"
        );
        assert_eq!(v.exclude.folders, ["/Work", "node_modules"]);
        assert_eq!(v.selection.unchecked, 3);
        assert_eq!(v.selection.top_selected, Some(2));
        let text = std::fs::read_to_string(&c.config_path).unwrap();
        assert!(text.contains("[sources.deselected]"), "{text}");
        // Cleared again: the table disappears from the file.
        input.deselected = Default::default();
        save_source(&c, &input).unwrap();
        assert!(!std::fs::read_to_string(&c.config_path).unwrap().contains("deselected"));
        // A file source never stores tree unchecks.
        let mut f = local_source("Notes2", &file, &d.path().join("dst-n2"));
        f.kind = config::SourceMode::File;
        f.deselected.files = vec!["x".into()];
        let fid = save_source(&c, &f).unwrap();
        assert!(
            snapshot(&c)
                .sources
                .iter()
                .find(|s| s.id == fid)
                .unwrap()
                .deselected
                .is_empty()
        );

        // Settings → Source tree depth: clamped into 1–8.
        for (v, want) in [(5, 5), (0, 1), (42, 8)] {
            set_setting(&c, "sourceTreeDepth", &serde_json::json!(v)).unwrap();
            assert_eq!(snapshot(&c).settings.source_tree_depth, want);
        }
    }

    #[test]
    fn export_and_import() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        init_config(
            &c,
            ProvidersDto {
                icloud: false,
                gdrive: true,
                onedrive: false,
            },
        )
        .unwrap();
        let src = d.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        save_source(&c, &local_source("Docs", &src, &d.path().join("dst"))).unwrap();
        let out = d.path().join("export.toml");
        export_config(&c, &out).unwrap();

        let c2 = ctx(&d.path().join("other"));
        let sum = inspect_import(&c2, &out).unwrap();
        assert!(!sum.replaces_existing);
        assert_eq!(sum.sources.len(), 1);
        assert!(sum.sources[0].path_exists && sum.sources[0].targets[0].reachable);
        install_import(&c2, &out).unwrap();
        assert_eq!(snapshot(&c2).sources[0].name, "Docs");
        // A second import keeps a backup.
        install_import(&c2, &out).unwrap();
        assert!(c2.config_path.with_extension("toml.bak").exists());

        let bad = d.path().join("bad.toml");
        std::fs::write(&bad, "version = 9\n").unwrap();
        assert!(inspect_import(&c2, &bad).is_err());
        assert!(install_import(&c2, &bad).is_err());
    }

    #[test]
    fn multi_item_tree_keeps_the_items_order() {
        let dir = tempfile::tempdir().unwrap();
        let (z, a, f) = (
            dir.path().join("Zeta"),
            dir.path().join("Alpha"),
            dir.path().join("b.txt"),
        );
        std::fs::create_dir_all(z.join("in")).unwrap();
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(&f, "b").unwrap();
        let roots: Vec<String> = [&z, &f, &a].iter().map(|p| p.display().to_string()).collect();
        let top = list_source_entries(&roots, "", 2).unwrap();
        let names: Vec<&str> = top.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Zeta", "b.txt", "Alpha"]);
        assert!(top[0].expandable && !top[2].expandable);
        let inside = list_source_entries(&roots, "Zeta", 2).unwrap();
        assert_eq!(inside[0].name, "in");
        assert!(list_source_entries(&roots, "Nope", 2).is_err());
    }
}
