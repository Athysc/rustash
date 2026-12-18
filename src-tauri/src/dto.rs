//! Types crossing the IPC boundary.
//!
//! Convention: types owned by the GUI are camelCase. Engine events, run
//! reports, history rows and the exclusion preview keep the exact serde shape
//! of the CLI's `--output json|ndjson` (snake_case), so both front-ends read
//! the same documents (docs/cli.md). No type here ever carries a secret.

use bytesize::ByteSize;
use rustash_core::config::{self, CaseMode, Deselected, Exclude, Source, SourceMode, Target};
use rustash_core::model::TargetKind;
use rustash_core::state::{JobRow, SourceStats};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Static facts about this installation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: &'static str,
    pub platform: &'static str,
    pub config_path: Option<String>,
    pub data_dir: Option<String>,
    /// How scripts should call the CLI: `rustash` when it is on PATH,
    /// otherwise the absolute path of the bundled binary.
    pub cli_command: String,
    /// Absolute path of the CLI binary, if found.
    pub cli_path: Option<String>,
    pub cli_on_path: bool,
    /// Folder of the log files (`rustash-gui.*.log`, `rustash-cli.*.log`).
    pub log_dir: Option<String>,
    /// Why file logging is off, if it failed.
    pub log_error: Option<String>,
    /// This build can update itself (Windows / AppImage release builds with
    /// the `updater` feature and a configured signing key).
    pub updater: bool,
}

/// Cloud provider switches (D3). Local folders are always on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvidersDto {
    pub icloud: bool,
    pub gdrive: bool,
    pub onedrive: bool,
}

/// `[settings]` and `[settings.safety]`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDto {
    pub theme: config::Theme,
    pub compare: config::CompareMode,
    pub mtime_tolerance_s: u32,
    pub concurrency: u32,
    pub symlinks: config::SymlinkPolicy,
    /// `false`: the deletion limit is off (runs never ask).
    pub deletion_limit: bool,
    pub max_delete_percent: u8,
    pub max_delete_count: u64,
    pub trash_retention_days: u32,
    pub deletion_mode: config::DeletionMode,
    pub notifications: bool,
    pub tray: bool,
    pub close_to_tray: bool,
    /// Levels shown in the editor's "What to back up" tree (1–8, clamped).
    pub source_tree_depth: u8,
}

impl From<&config::Settings> for SettingsDto {
    fn from(s: &config::Settings) -> Self {
        Self {
            theme: s.theme,
            compare: s.compare,
            mtime_tolerance_s: s.mtime_tolerance_s,
            concurrency: s.concurrency,
            symlinks: s.symlinks,
            deletion_limit: s.safety.deletion_limit,
            max_delete_percent: s.safety.max_delete_percent,
            max_delete_count: s.safety.max_delete_count,
            trash_retention_days: s.safety.trash_retention_days,
            deletion_mode: s.safety.deletion_mode,
            notifications: s.notifications,
            tray: s.tray,
            close_to_tray: s.close_to_tray,
            source_tree_depth: s.tree_depth(),
        }
    }
}

/// Exclusion rules. Sizes are plain bytes so the frontend needs no parser.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExcludeDto {
    pub folders: Vec<String>,
    pub files: Vec<String>,
    pub extensions: Vec<String>,
    pub patterns: Vec<String>,
    pub max_file_size: Option<u64>,
    pub exclude_hidden: Option<bool>,
    pub exclude_junk: Option<bool>,
    pub respect_gitignore: Option<bool>,
    /// `auto`, `insensitive`, `sensitive`, or null (inherit).
    pub case_insensitive: Option<String>,
}

impl From<&Exclude> for ExcludeDto {
    fn from(e: &Exclude) -> Self {
        Self {
            folders: e.folders.clone(),
            files: e.files.clone(),
            extensions: e.extensions.clone(),
            patterns: e.patterns.clone(),
            max_file_size: e.max_file_size.map(|b| b.as_u64()),
            exclude_hidden: e.exclude_hidden,
            exclude_junk: e.exclude_junk,
            respect_gitignore: e.respect_gitignore,
            case_insensitive: e.case_insensitive.map(|c| {
                match c {
                    CaseMode::Auto => "auto",
                    CaseMode::Insensitive => "insensitive",
                    CaseMode::Sensitive => "sensitive",
                }
                .to_owned()
            }),
        }
    }
}

impl ExcludeDto {
    pub fn to_core(&self) -> Result<Exclude, String> {
        let case_insensitive = match self.case_insensitive.as_deref() {
            None => None,
            Some("auto") => Some(CaseMode::Auto),
            Some("insensitive") => Some(CaseMode::Insensitive),
            Some("sensitive") => Some(CaseMode::Sensitive),
            Some(o) => return Err(format!("invalid case setting {o:?}")),
        };
        let clean = |v: &[String]| -> Vec<String> {
            v.iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        };
        Ok(Exclude {
            folders: clean(&self.folders),
            files: clean(&self.files),
            extensions: clean(&self.extensions)
                .into_iter()
                .map(|e| e.trim_start_matches("*.").trim_start_matches('.').to_owned())
                .collect(),
            patterns: clean(&self.patterns),
            max_file_size: self.max_file_size.map(ByteSize::b),
            exclude_hidden: self.exclude_hidden,
            exclude_junk: self.exclude_junk,
            respect_gitignore: self.respect_gitignore,
            case_insensitive,
        })
    }
}

/// A destination as stored in the config.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetDto {
    /// Empty for a destination added in the editor.
    #[serde(default)]
    pub id: String,
    pub kind: TargetKind,
    pub path: String,
}

impl From<&Target> for TargetDto {
    fn from(t: &Target) -> Self {
        Self {
            id: t.id.clone(),
            kind: t.kind,
            path: t.path.clone(),
        }
    }
}

/// What the source editor saves.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInput {
    /// Empty for a new source.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// The folder or file, for a one-item source.
    #[serde(default)]
    pub path: String,
    /// Several folders and/or files backed up as one source; when it has
    /// more than one entry `path` and `kind` are ignored.
    #[serde(default)]
    pub paths: Vec<String>,
    /// `folder` (default) or `file`.
    #[serde(default)]
    pub kind: SourceMode,
    pub include_in_run_all: bool,
    #[serde(default)]
    pub exclude: ExcludeDto,
    /// Items unchecked in the "What to back up" tree (`{folders, files}`,
    /// source-relative). Their copies at a destination are trashed.
    #[serde(default)]
    pub deselected: Deselected,
    #[serde(default)]
    pub targets: Vec<TargetDto>,
}

impl SourceInput {
    /// The chosen items, trimmed, without empties: `paths`, or else `path`.
    pub fn items(&self) -> Vec<String> {
        let all = if self.paths.is_empty() {
            std::slice::from_ref(&self.path)
        } else {
            &self.paths[..]
        };
        all.iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect()
    }

    /// Convert to the config schema (ids may still be empty).
    pub fn to_source(&self, existing: Option<&Source>) -> Result<Source, String> {
        let items = self.items();
        let multi = items.len() > 1;
        Ok(Source {
            id: self.id.trim().to_owned(),
            name: self.name.trim().to_owned(),
            path: if multi {
                PathBuf::new()
            } else {
                items.first().map(PathBuf::from).unwrap_or_default()
            },
            paths: if multi {
                items.iter().map(PathBuf::from).collect()
            } else {
                Vec::new()
            },
            kind: if multi { SourceMode::Folder } else { self.kind },
            include_in_run_all: self.include_in_run_all,
            // A file source has no exclusion rules (they could only drop the file).
            exclude: if self.kind == SourceMode::File {
                Exclude::default()
            } else {
                self.exclude.to_core()?
            },
            deselected: if self.kind == SourceMode::File {
                Deselected::default()
            } else {
                clean_deselected(&self.deselected)
            },
            targets: self
                .targets
                .iter()
                .map(|t| Target {
                    id: t.id.clone(),
                    kind: t.kind,
                    path: t.path.trim().to_owned(),
                })
                .collect(),
            safety: existing.and_then(|s| s.safety.clone()),
        })
    }
}

/// Trim, normalise to `a/b` (no leading or trailing `/`), drop empties and
/// duplicates.
fn clean_deselected(d: &Deselected) -> Deselected {
    let clean = |v: &[String]| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in v {
            let p = p.trim().replace('\\', "/").trim_matches('/').to_owned();
            if !p.is_empty() && !out.contains(&p) {
                out.push(p);
            }
        }
        out
    };
    Deselected {
        folders: clean(&d.folders),
        files: clean(&d.files),
    }
}

/// A source as the dashboard shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceView {
    pub id: String,
    pub name: String,
    /// The first (or only) item.
    pub path: String,
    /// Every item: one folder or file, or several of either.
    pub paths: Vec<String>,
    pub kind: SourceMode,
    pub include_in_run_all: bool,
    pub exclude: ExcludeDto,
    /// Items unchecked in the "What to back up" tree.
    pub deselected: Deselected,
    /// What part of a folder source is backed up (dashboard summary).
    pub selection: SelectionDto,
    pub targets: Vec<TargetDto>,
    /// Size at the last scan (any run or dry run).
    pub stats: Option<SourceStats>,
    /// Latest real result per target (CLI JSON shape).
    pub last_jobs: Vec<JobRow>,
}

/// Everything the UI renders from config + state.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub config_path: String,
    /// `false` before onboarding.
    pub exists: bool,
    /// Set when the file exists but cannot be loaded (hand-edit error).
    pub error: Option<String>,
    pub settings: SettingsDto,
    pub providers: ProvidersDto,
    pub defaults_exclude: ExcludeDto,
    pub sources: Vec<SourceView>,
    /// Detects edits made outside the app (CLI, editor).
    pub config_stamp: Option<String>,
}

/// Cheap periodic status.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollDto {
    pub config_stamp: Option<String>,
    /// Source id → holder, for sources locked by another process (CLI).
    pub locks: BTreeMap<String, String>,
    /// Runs in progress in other processes.
    pub external_runs: Vec<rustash_core::state::RunRow>,
    /// A run started by this window is in progress.
    pub gui_run_active: bool,
}

/// How much of a folder source is selected, from its unchecked items
/// (anchored `/rel` entries in `exclude.folders` / `exclude.files`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionDto {
    /// Items unchecked in the tree (at any level).
    pub unchecked: u32,
    /// Items directly in the source folder; `None` when nothing is unchecked
    /// (no need to look) or the folder cannot be read.
    pub top_total: Option<u32>,
    /// Of those, the ones still (fully or partly) backed up.
    pub top_selected: Option<u32>,
    /// Some unchecked items lie below the top level.
    pub nested: bool,
}

/// One item of the "What to back up" tree: a folder or a file.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeEntryDto {
    pub name: String,
    pub is_dir: bool,
    pub hidden: bool,
    /// File size in bytes (0 for folders).
    pub size: u64,
    /// A folder above the depth limit that is not empty: it can be expanded.
    pub expandable: bool,
    /// A non-empty folder at the depth limit: shown as one item meaning
    /// "this folder and everything in it".
    pub depth_limited: bool,
}

/// Facts about a folder chosen as source or destination.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathInfo {
    pub exists: bool,
    pub is_dir: bool,
    pub absolute: bool,
    /// A `.rustash-job` marker is present (folder already used by Rustash).
    pub has_marker: bool,
    /// The marker is the shared-files marker (folder used by file sources).
    pub marker_shared: bool,
    /// Source id named by a job marker (`job = "<source>/<target>"`).
    pub marker_source: Option<String>,
    /// Entries directly inside (capped at 1000).
    pub entries: u64,
}

/// One source from a config file about to be imported.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSource {
    pub name: String,
    pub path: String,
    pub path_exists: bool,
    pub targets: Vec<ImportTarget>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTarget {
    pub kind: TargetKind,
    pub path: String,
    /// Local: the parent folder exists here. Cloud: always true.
    pub reachable: bool,
}

/// Result of checking a config file before import.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub file: String,
    pub sources: Vec<ImportSource>,
    pub replaces_existing: bool,
}

/// Which sources a run processes (D9).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RunSelection {
    /// Sources switched on for "Run all".
    RunAll,
    /// Every source.
    AllSources,
    /// These source ids, regardless of the switch.
    Sources { ids: Vec<String> },
}
