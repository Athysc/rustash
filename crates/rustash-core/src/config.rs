//! `config.toml` schema, loading and validation (plan §7.1, §7.3, §7.4).
//!
//! Reading uses `toml` + serde; comment-preserving writes go through
//! [`crate::config_edit`]. `[defaults.exclude]` is merged into each source's
//! rules by [`crate::exclude::ExcludeMatcher`].
//! TODO(later): config migrations keyed on `version` (only version 1 exists).

use crate::model::TargetKind;
use bytesize::ByteSize;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

/// Config schema version this build reads and writes.
pub const CURRENT_VERSION: u32 = 1;

/// Root of `config.toml`.
///
/// Unknown keys are rejected so typos (e.g. `exclud`) fail loudly instead of
/// silently changing what gets backed up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Schema version; must equal [`CURRENT_VERSION`].
    pub version: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub providers: Providers,
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub sources: Vec<Source>,
}

/// `[settings]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub theme: Theme,
    pub compare: CompareMode,
    /// Allowed mtime difference in seconds (2 s covers FAT/exFAT).
    pub mtime_tolerance_s: u32,
    /// Parallel file operations per target.
    pub concurrency: u32,
    pub symlinks: SymlinkPolicy,
    /// Desktop app: system notifications (run finished/failed, confirmation
    /// needed, sign-in expired, iCloud re-verify).
    pub notifications: bool,
    /// Desktop app: icon in the system tray / status area.
    pub tray: bool,
    /// Desktop app: closing the window keeps Rustash running in the tray.
    pub close_to_tray: bool,
    /// Desktop app: how many levels below a source folder its "What to back
    /// up" tree shows (1–8). Read it through [`Settings::tree_depth`], which
    /// clamps hand-edited values into range.
    pub source_tree_depth: u8,
    pub safety: Safety,
}

/// Smallest and largest [`Settings::source_tree_depth`].
pub const TREE_DEPTH_MIN: u8 = 1;
pub const TREE_DEPTH_MAX: u8 = 8;
/// Default [`Settings::source_tree_depth`].
pub const TREE_DEPTH_DEFAULT: u8 = 2;

/// Google Drive parallel uploads (`[providers.gdrive] concurrency`):
/// default, smallest and largest. See [`Config::concurrency_for`]. Each
/// large upload in flight holds one resumable chunk (32 MiB) in memory, so
/// 8 means up to 256 MiB, 12 up to 384 MiB.
pub const GDRIVE_CONCURRENCY_DEFAULT: u32 = 8;
pub const GDRIVE_CONCURRENCY_MIN: u32 = 1;
pub const GDRIVE_CONCURRENCY_MAX: u32 = 12;
/// Google Drive write requests per second (`[providers.gdrive]
/// writes_per_second`): default, smallest and largest. Google throttles
/// sustained writes beyond about 3/s per user.
pub const GDRIVE_WRITES_PER_S_DEFAULT: f64 = 3.0;
pub const GDRIVE_WRITES_PER_S_MIN: f64 = 0.5;
pub const GDRIVE_WRITES_PER_S_MAX: f64 = 10.0;

/// Clamp a requested tree depth into `TREE_DEPTH_MIN..=TREE_DEPTH_MAX`.
pub fn clamp_tree_depth(depth: i64) -> u8 {
    depth.clamp(TREE_DEPTH_MIN.into(), TREE_DEPTH_MAX.into()) as u8
}

impl Settings {
    /// The source tree depth, clamped into range (a hand-edited `0` or `99`
    /// does not make the config unloadable; it is treated as 1 or 8).
    pub fn tree_depth(&self) -> u8 {
        clamp_tree_depth(self.source_tree_depth.into())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            compare: CompareMode::SizeMtime,
            mtime_tolerance_s: 2,
            concurrency: 4,
            symlinks: SymlinkPolicy::Skip,
            notifications: true,
            tray: true,
            close_to_tray: false,
            source_tree_depth: TREE_DEPTH_DEFAULT,
            safety: Safety::default(),
        }
    }
}

/// `[settings.safety]`: deletion limit (D5) and trash retention (D1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Safety {
    /// `false` turns the deletion limit off: runs never stop to ask, however
    /// many files they would delete (the missing/empty-source guard stays).
    pub deletion_limit: bool,
    /// A job is tripped when it would trash more than this percent of the target's files.
    pub max_delete_percent: u8,
    /// ... or more than this many files.
    pub max_delete_count: u64,
    pub trash_retention_days: u32,
    pub deletion_mode: DeletionMode,
}

impl Default for Safety {
    fn default() -> Self {
        Self {
            deletion_limit: true,
            max_delete_percent: 25,
            max_delete_count: 1000,
            trash_retention_days: 30,
            deletion_mode: DeletionMode::Trash,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompareMode {
    SizeMtime,
    Checksum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SymlinkPolicy {
    Skip,
    CopyLink,
    Follow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeletionMode {
    Trash,
    Permanent,
}

/// `[providers.*]`: global cloud provider switches (D3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Providers {
    pub icloud: ProviderSettings,
    pub gdrive: ProviderSettings,
    pub onedrive: ProviderSettings,
}

impl Providers {
    /// Settings for a cloud kind; `None` for `local`, which cannot be disabled.
    pub fn get(&self, kind: TargetKind) -> Option<&ProviderSettings> {
        match kind {
            TargetKind::Local => None,
            TargetKind::Icloud => Some(&self.icloud),
            TargetKind::Gdrive => Some(&self.gdrive),
            TargetKind::Onedrive => Some(&self.onedrive),
        }
    }

    /// Whether targets of this kind are runnable/visible. Local is always enabled.
    pub fn is_enabled(&self, kind: TargetKind) -> bool {
        self.get(kind).is_none_or(|p| p.enabled)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderSettings {
    /// When false the provider is hidden everywhere except its Settings toggle,
    /// and its targets are skipped (not deleted) during runs (§7.4).
    pub enabled: bool,
    /// Advanced: override the shipped OAuth client ID (Google Drive / OneDrive only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Advanced, Google Drive only: parallel uploads, 1–12 (out-of-range
    /// values are clamped). Unset: see [`Config::concurrency_for`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<u32>,
    /// Advanced, Google Drive only: write requests per second for all
    /// Drive destinations together, 0.5–10 (clamped; default 3). Read it
    /// through [`ProviderSettings::gdrive_writes_per_second`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writes_per_second: Option<f64>,
}

impl ProviderSettings {
    /// `writes_per_second`, clamped into range (default if unset or not a number).
    pub fn gdrive_writes_per_second(&self) -> f64 {
        match self.writes_per_second {
            Some(v) if !v.is_nan() => v.clamp(GDRIVE_WRITES_PER_S_MIN, GDRIVE_WRITES_PER_S_MAX),
            _ => GDRIVE_WRITES_PER_S_DEFAULT,
        }
    }
}

impl Default for ProviderSettings {
    fn default() -> Self {
        // A provider section that is absent counts as enabled, so a hand-written
        // config with a cloud target does not silently skip it.
        Self {
            enabled: true,
            client_id: None,
            concurrency: None,
            writes_per_second: None,
        }
    }
}

/// `[defaults]`: rules applied to every source.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Defaults {
    pub exclude: Exclude,
}

/// Exclusion rules (plan §6.1). `None` options inherit from `[defaults.exclude]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Exclude {
    pub folders: Vec<String>,
    pub files: Vec<String>,
    /// Without a leading dot.
    pub extensions: Vec<String>,
    /// Gitignore syntax, including `**` and `!` negation.
    pub patterns: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_file_size: Option<ByteSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_junk: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub respect_gitignore: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case_insensitive: Option<CaseMode>,
}

/// `case_insensitive = "auto" | true | false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    /// Insensitive on Windows, sensitive on Linux.
    Auto,
    Insensitive,
    Sensitive,
}

impl CaseMode {
    /// Resolve `Auto` for the platform this build runs on.
    pub fn is_insensitive(self) -> bool {
        match self {
            Self::Auto => cfg!(windows),
            Self::Insensitive => true,
            Self::Sensitive => false,
        }
    }
}

impl Serialize for CaseMode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => s.serialize_str("auto"),
            Self::Insensitive => s.serialize_bool(true),
            Self::Sensitive => s.serialize_bool(false),
        }
    }
}

impl<'de> Deserialize<'de> for CaseMode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Str(String),
        }
        match Raw::deserialize(d)? {
            Raw::Bool(true) => Ok(Self::Insensitive),
            Raw::Bool(false) => Ok(Self::Sensitive),
            Raw::Str(s) if s == "auto" => Ok(Self::Auto),
            Raw::Str(s) => Err(serde::de::Error::custom(format!(
                "invalid case_insensitive value {s:?}: expected \"auto\", true or false"
            ))),
        }
    }
}

/// `[sources.deselected]`: items unchecked in the "What to back up" tree.
///
/// Paths are relative to the source folder, `/`-separated, always anchored
/// at the source root (a leading `/` is accepted and ignored) and literal (no
/// glob syntax). `folders` covers the folder and everything in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Deselected {
    pub folders: Vec<String>,
    pub files: Vec<String>,
}

impl Deselected {
    pub fn is_empty(&self) -> bool {
        self.folders
            .iter()
            .chain(&self.files)
            .all(|p| p.trim().trim_matches('/').is_empty())
    }
}

/// What a source's `path` points at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceMode {
    /// A folder: its contents are mirrored, minus the exclusion rules
    /// (and minus the items unchecked in the GUI's tree, `deselected`).
    #[default]
    Folder,
    /// A single file: each target keeps a copy of just that file; nothing
    /// else in the target folder is touched (see `engine::file_source_scope`).
    File,
}

impl SourceMode {
    fn is_folder(&self) -> bool {
        *self == Self::Folder
    }
}

/// `[[sources]]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Stable generated id (short ULID), so renames keep history.
    pub id: String,
    pub name: String,
    /// Absolute path of the folder (or, with `kind = "file"`, the file) to
    /// back up. Empty when the source lists several folders in `paths`.
    #[serde(default, skip_serializing_if = "path_is_empty")]
    pub path: PathBuf,
    /// Several folders and/or files backed up as one source, used instead of
    /// `path`. At each target every item keeps its own name: a folder becomes
    /// a subfolder, a file a file (see [`Source::roots`]). Omitted for a
    /// one-item source. `kind` does not apply: each item is whatever is on disk.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathBuf>,
    /// `"folder"` (the default, and what every config written before file
    /// sources existed means) or `"file"`. Omitted from the file for folders.
    #[serde(default, skip_serializing_if = "SourceMode::is_folder")]
    pub kind: SourceMode,
    /// D9: the only per-source on/off concept. Single-source runs ignore it.
    #[serde(default = "default_true")]
    pub include_in_run_all: bool,
    #[serde(default)]
    pub exclude: Exclude,
    /// Items unchecked in the GUI's "What to back up" tree. Unlike the
    /// exclusion rules in `exclude` (whose matches are kept at a target),
    /// copies of these already at a target are moved to its trash on the
    /// next run, through the deletion-limit confirmation. Omitted when empty.
    #[serde(default, skip_serializing_if = "Deselected::is_empty")]
    pub deselected: Deselected,
    #[serde(default)]
    pub targets: Vec<Target>,
    /// Reserved for a per-source deletion-limit override (§5.4). Accepted so
    /// configs written by later versions still load, but not honoured in v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety: Option<toml::Table>,
}

fn default_true() -> bool {
    true
}

fn path_is_empty(p: &Path) -> bool {
    p.as_os_str().is_empty()
}

impl Source {
    /// A single-file source.
    pub fn is_file(&self) -> bool {
        self.kind == SourceMode::File
    }

    /// The configured items (folders and/or files): `paths` when it is
    /// set, otherwise `path`.
    pub fn items(&self) -> Vec<&Path> {
        if self.paths.is_empty() {
            vec![self.path.as_path()]
        } else {
            self.paths.iter().map(PathBuf::as_path).collect()
        }
    }

    /// More than one item: each is mirrored under its own name at the
    /// targets. A one-folder source mirrors the folder's contents directly.
    pub fn is_multi(&self) -> bool {
        !self.is_file() && self.paths.len() > 1
    }

    /// The name an item of a multi-item source gets at the targets.
    pub fn item_name(folder: &Path) -> String {
        folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// What is scanned, each with its place in the source's relative path
    /// space: `("", folder)` for a one-folder source, `("", parent)` for a
    /// file source (see [`Source::scan_root`]), and `(name, item)` for each
    /// item of a multi-item source.
    pub fn roots(&self) -> Vec<(String, &Path)> {
        if self.is_multi() {
            self.paths.iter().map(|p| (Self::item_name(p), p.as_path())).collect()
        } else {
            vec![(String::new(), self.scan_root())]
        }
    }

    /// The folder that is scanned and copied from for a one-folder or file
    /// source: the source folder itself, or the folder holding a file
    /// source (entries are relative to it). For a multi-folder source use
    /// [`Source::roots`] / [`Source::native_path`].
    pub fn scan_root(&self) -> &Path {
        match self.kind {
            SourceMode::Folder => self.items()[0],
            SourceMode::File => self.path.parent().unwrap_or(&self.path),
        }
    }

    /// The local path of a source-relative path (`/`-separated, as in scans
    /// and plans). For a multi-item source the first segment names the item.
    /// `None` for a path outside every item of a multi-item source.
    pub fn native_path(&self, rel: &str) -> Option<PathBuf> {
        if !self.is_multi() {
            return Some(crate::names::to_native(self.scan_root(), rel));
        }
        let (head, rest) = rel.split_once('/').unwrap_or((rel, ""));
        let item = self.paths.iter().find(|p| Self::item_name(p) == head)?;
        Some(crate::names::to_native(item, rest))
    }

    /// The source's item(s) for messages, comma-separated.
    pub fn location(&self) -> String {
        self.items()
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The source exists here with the expected type (the folder or the
    /// file; every item, of either type, of a multi-item source).
    pub fn present(&self) -> bool {
        if self.is_multi() {
            return self.paths.iter().all(|p| p.exists());
        }
        match self.kind {
            SourceMode::Folder => self.items().iter().all(|p| p.is_dir()),
            SourceMode::File => self.path.is_file(),
        }
    }

    /// "folder", "file" or (several of either) "items", for messages.
    pub fn noun(&self) -> &'static str {
        if self.is_multi() {
            return "items";
        }
        match self.kind {
            SourceMode::Folder => "folder",
            SourceMode::File => "file",
        }
    }
}

/// `[[sources.targets]]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: String,
    pub kind: TargetKind,
    /// Local: absolute folder path. Cloud: path relative to the provider root
    /// (iCloud Drive root, Google Drive root folder, OneDrive `Apps/Rustash/`).
    pub path: String,
}

/// A validation problem (plan §7.3). All issues are collected, not just the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigIssue {
    UnsupportedVersion {
        found: u32,
    },
    InvalidSetting {
        key: &'static str,
        message: String,
    },
    EmptyField {
        what: String,
    },
    DuplicateId {
        id: String,
    },
    DuplicateName {
        name: String,
    },
    NoTargets {
        source: String,
    },
    DuplicateCloudKind {
        source: String,
        kind: TargetKind,
    },
    PathNotAbsolute {
        source: String,
        path: String,
    },
    CloudPathInvalid {
        source: String,
        target: String,
        path: String,
    },
    TargetInsideSource {
        source: String,
        target: String,
    },
    SourceInsideTarget {
        source: String,
        target: String,
    },
    /// `kind = "file"` with a path that names no file (e.g. `/`).
    NotAFilePath {
        source: String,
        path: String,
    },
    /// A problem with a source's `path` / `paths` (both set, `kind = "file"`
    /// with several paths, items that share a name or overlap).
    InvalidFolders {
        source: String,
        message: String,
    },
}

impl fmt::Display for ConfigIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion { found } => write!(
                f,
                "config version {found} is not supported by this Rustash (expected {CURRENT_VERSION})"
            ),
            Self::InvalidSetting { key, message } => write!(f, "{key}: {message}"),
            Self::EmptyField { what } => write!(f, "{what} must not be empty"),
            Self::DuplicateId { id } => write!(f, "id {id:?} is used more than once"),
            Self::DuplicateName { name } => write!(
                f,
                "source name {name:?} is used more than once (names select sources on the command line)"
            ),
            Self::NoTargets { source } => write!(f, "source {source:?} has no targets (at least one is required)"),
            Self::DuplicateCloudKind { source, kind } => write!(
                f,
                "source {source:?} has more than one {} target (at most one per cloud provider)",
                kind.display_name()
            ),
            Self::PathNotAbsolute { source, path } => {
                write!(f, "source {source:?}: path {path:?} must be absolute")
            }
            Self::CloudPathInvalid { source, target, path } => write!(
                f,
                "source {source:?}, target {target:?}: cloud path {path:?} must be relative to the provider root and must not contain '..'"
            ),
            Self::TargetInsideSource { source, target } => {
                write!(f, "source {source:?}: target {target:?} lies inside the source folder")
            }
            Self::SourceInsideTarget { source, target } => {
                write!(f, "source {source:?}: the source folder lies inside target {target:?}")
            }
            Self::NotAFilePath { source, path } => {
                write!(f, "source {source:?}: {path:?} does not name a file (kind = \"file\")")
            }
            Self::InvalidFolders { source, message } => write!(f, "source {source:?}: {message}"),
        }
    }
}

/// Errors from [`load`].
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    /// The message includes the line and column of the problem.
    #[error("{path}: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("{path} has {} problem(s):\n{}", issues.len(), format_issues(issues))]
    Invalid { path: PathBuf, issues: Vec<ConfigIssue> },
}

fn format_issues(issues: &[ConfigIssue]) -> String {
    issues.iter().map(|i| format!("  - {i}")).collect::<Vec<_>>().join("\n")
}

/// Parse TOML text without validating it.
pub fn parse_str(text: &str) -> Result<Config, toml::de::Error> {
    toml::from_str(text)
}

/// Read, parse and validate a config file.
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let config = parse_str(&text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source: Box::new(source),
    })?;
    let issues = config.validate();
    if issues.is_empty() {
        Ok(config)
    } else {
        Err(ConfigError::Invalid {
            path: path.to_path_buf(),
            issues,
        })
    }
}

impl Config {
    /// Parallel transfers per target of this kind.
    ///
    /// Google Drive has its own value: its uploads are paced by the write
    /// limiter and wait on latency more than on bandwidth, so a few more of
    /// them in flight pay off. `[providers.gdrive] concurrency` if set
    /// (clamped to 1–12); otherwise at least [`GDRIVE_CONCURRENCY_DEFAULT`],
    /// or `settings.concurrency` where that is higher (up to 12) or was
    /// turned down below its default (a lower setting is respected).
    /// Every other kind: `settings.concurrency`.
    pub fn concurrency_for(&self, kind: TargetKind) -> u32 {
        let global = self.settings.concurrency.max(1);
        if kind != TargetKind::Gdrive {
            return global;
        }
        if let Some(c) = self.providers.gdrive.concurrency {
            return c.clamp(GDRIVE_CONCURRENCY_MIN, GDRIVE_CONCURRENCY_MAX);
        }
        if global < Settings::default().concurrency {
            global
        } else {
            global.clamp(GDRIVE_CONCURRENCY_DEFAULT, GDRIVE_CONCURRENCY_MAX)
        }
    }

    /// Check the rules from plan §7.3. Returns every problem found.
    ///
    /// Path containment is checked lexically (paths may not exist yet, e.g.
    /// an unplugged drive), case-insensitively on Windows. `rustash doctor`
    /// additionally compares canonical paths to catch symlinked overlaps.
    pub fn validate(&self) -> Vec<ConfigIssue> {
        let mut issues = Vec::new();
        if self.version != CURRENT_VERSION {
            issues.push(ConfigIssue::UnsupportedVersion { found: self.version });
        }
        let s = &self.settings;
        if s.concurrency == 0 {
            issues.push(ConfigIssue::InvalidSetting {
                key: "settings.concurrency",
                message: "must be at least 1".into(),
            });
        }
        if s.safety.max_delete_percent > 100 {
            issues.push(ConfigIssue::InvalidSetting {
                key: "settings.safety.max_delete_percent",
                message: format!("must be between 0 and 100, got {}", s.safety.max_delete_percent),
            });
        }

        let mut ids = HashSet::new();
        let mut check_id = |id: &str, what: String, issues: &mut Vec<ConfigIssue>| {
            if id.trim().is_empty() {
                issues.push(ConfigIssue::EmptyField { what });
            } else if !ids.insert(id.to_owned()) {
                issues.push(ConfigIssue::DuplicateId { id: id.to_owned() });
            }
        };

        let mut names = HashSet::new();
        for src in &self.sources {
            if !src.name.trim().is_empty() && !names.insert(src.name.to_lowercase()) {
                issues.push(ConfigIssue::DuplicateName { name: src.name.clone() });
            }
            let label = if src.name.is_empty() {
                src.id.clone()
            } else {
                src.name.clone()
            };
            check_id(&src.id, format!("id of source {label:?}"), &mut issues);
            if src.name.trim().is_empty() {
                issues.push(ConfigIssue::EmptyField {
                    what: format!("name of source {:?}", src.id),
                });
            }
            let items = src.items();
            let mut source_abs = true;
            for p in &items {
                if !p.is_absolute() {
                    source_abs = false;
                    issues.push(ConfigIssue::PathNotAbsolute {
                        source: label.clone(),
                        path: p.display().to_string(),
                    });
                }
            }
            check_folders(src, &label, &mut issues);
            if src.targets.is_empty() {
                issues.push(ConfigIssue::NoTargets { source: label.clone() });
            }
            if src.is_file() && src.path.file_name().is_none() {
                issues.push(ConfigIssue::NotAFilePath {
                    source: label.clone(),
                    path: src.path.display().to_string(),
                });
            }

            let mut cloud_seen = HashSet::new();
            for t in &src.targets {
                check_id(&t.id, format!("id of a target in source {label:?}"), &mut issues);
                if t.kind.is_cloud() {
                    if !cloud_seen.insert(t.kind) {
                        issues.push(ConfigIssue::DuplicateCloudKind {
                            source: label.clone(),
                            kind: t.kind,
                        });
                    }
                    if !is_valid_cloud_path(&t.path) {
                        issues.push(ConfigIssue::CloudPathInvalid {
                            source: label.clone(),
                            target: t.id.clone(),
                            path: t.path.clone(),
                        });
                    }
                    continue;
                }
                let tpath = Path::new(&t.path);
                if t.path.trim().is_empty() || !tpath.is_absolute() {
                    issues.push(ConfigIssue::PathNotAbsolute {
                        source: label.clone(),
                        path: t.path.clone(),
                    });
                    continue;
                }
                if source_abs {
                    if items.iter().any(|f| path_within(tpath, f)) {
                        issues.push(ConfigIssue::TargetInsideSource {
                            source: label.clone(),
                            target: t.id.clone(),
                        });
                    } else if items.iter().any(|f| path_within(f, tpath)) {
                        issues.push(ConfigIssue::SourceInsideTarget {
                            source: label.clone(),
                            target: t.id.clone(),
                        });
                    }
                }
            }
        }
        issues
    }

    /// Find a source by id, or by name (case-insensitive).
    pub fn find_source(&self, sel: &str) -> Option<&Source> {
        self.sources
            .iter()
            .find(|s| s.id == sel)
            .or_else(|| self.sources.iter().find(|s| s.name.eq_ignore_ascii_case(sel)))
    }

    /// Sources processed by a plain `rustash run` / GUI *Run all* (D9).
    pub fn run_all_sources(&self) -> impl Iterator<Item = &Source> {
        self.sources.iter().filter(|s| s.include_in_run_all)
    }
}

/// The `path` / `paths` rules: not both; `kind = "file"` has one path; the
/// items of a multi-item source have distinct, non-empty names
/// (case-insensitively: they become siblings at the targets) and do not
/// overlap.
fn check_folders(src: &Source, label: &str, issues: &mut Vec<ConfigIssue>) {
    let mut bad = |message: String| {
        issues.push(ConfigIssue::InvalidFolders {
            source: label.to_owned(),
            message,
        })
    };
    if !path_is_empty(&src.path) && !src.paths.is_empty() {
        bad("set either `path` or `paths`, not both".into());
    }
    if src.is_file() && src.paths.len() > 1 {
        bad(
            "`kind = \"file\"` is for one `path`; with `paths`, leave `kind` out (each item may be a file or a folder)"
                .into(),
        );
    }
    if !src.is_multi() {
        return;
    }
    let mut seen: Vec<(String, &Path)> = Vec::new();
    for (i, p) in src.paths.iter().enumerate() {
        let name = Source::item_name(p);
        if name.is_empty() {
            bad(format!(
                "{:?} has no name to use at the targets",
                p.display().to_string()
            ));
            continue;
        }
        if let Some((_, q)) = seen.iter().find(|(n, _)| n.to_lowercase() == name.to_lowercase()) {
            bad(format!(
                "{:?} and {:?} have the same name; at the targets each item keeps its own name. \
                 Back them up in separate sources",
                q.display().to_string(),
                p.display().to_string()
            ));
        }
        for q in &src.paths[..i] {
            if path_within(p, q) || path_within(q, p) {
                bad(format!(
                    "{:?} and {:?} overlap (one is inside the other)",
                    q.display().to_string(),
                    p.display().to_string()
                ));
            }
        }
        seen.push((name, p));
    }
}

/// `true` if `inner` equals `outer` or lies below it, compared per path
/// component; case-insensitively on Windows (NTFS).
pub fn path_within(inner: &Path, outer: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .map(|c| {
                let s = c.as_os_str().to_string_lossy();
                if cfg!(windows) {
                    s.to_lowercase()
                } else {
                    s.into_owned()
                }
            })
            .collect()
    };
    let (i, o) = (norm(inner), norm(outer));
    i.len() >= o.len() && i[..o.len()] == o[..]
}

/// Cloud paths are `/`-separated and relative to the provider root.
fn is_valid_cloud_path(p: &str) -> bool {
    !p.trim().is_empty()
        && !p.starts_with('/')
        && !p.starts_with('\\')
        && !p.contains(':')
        && p.split(['/', '\\']).all(|seg| seg != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN_SAMPLE: &str = include_str!("../fixtures/plan_sample_config.toml");

    #[test]
    fn parses_plan_sample_config() {
        let c = parse_str(PLAN_SAMPLE).expect("plan §7.3 sample must parse");
        assert_eq!(c.version, 1);
        assert_eq!(c.settings.theme, Theme::System);
        assert_eq!(c.settings.compare, CompareMode::SizeMtime);
        assert_eq!(c.settings.mtime_tolerance_s, 2);
        assert_eq!(c.settings.concurrency, 4);
        assert_eq!(c.settings.symlinks, SymlinkPolicy::Skip);
        assert_eq!(c.settings.safety, Safety::default());
        assert!(c.providers.icloud.enabled);
        assert!(c.providers.gdrive.enabled);
        assert!(!c.providers.onedrive.enabled);
        assert!(c.providers.is_enabled(TargetKind::Local));
        assert!(!c.providers.is_enabled(TargetKind::Onedrive));
        assert_eq!(c.defaults.exclude.exclude_junk, Some(true));
        assert_eq!(c.defaults.exclude.patterns, ["*.tmp", "~$*"]);

        assert_eq!(c.sources.len(), 1);
        let s = &c.sources[0];
        assert_eq!(s.id, "src_01JE8R2K");
        assert_eq!(s.name, "Documents");
        assert_eq!(s.path, PathBuf::from("/home/athy/Documents"));
        assert!(s.include_in_run_all);
        assert_eq!(s.exclude.folders, ["node_modules", ".venv", "Archive/Old"]);
        assert_eq!(s.exclude.extensions, ["iso"]);
        assert_eq!(s.exclude.patterns, ["*.log", "!keep.log"]);
        let kinds: Vec<_> = s.targets.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, [TargetKind::Local, TargetKind::Icloud, TargetKind::Onedrive]);
        assert_eq!(s.targets[1].path, "Rustash/Documents");
        assert_eq!(c.run_all_sources().count(), 1);
    }

    // The sample uses Linux paths, which are not absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn plan_sample_config_is_valid() {
        let c = parse_str(PLAN_SAMPLE).unwrap();
        assert_eq!(c.validate(), vec![]);
    }

    #[test]
    fn roundtrips_through_toml() {
        let c = parse_str(PLAN_SAMPLE).unwrap();
        let text = toml::to_string(&c).unwrap();
        assert_eq!(parse_str(&text).unwrap(), c);
    }

    #[test]
    fn minimal_config_gets_defaults() {
        let c = parse_str("version = 1").unwrap();
        assert_eq!(c.settings, Settings::default());
        assert!(c.providers.icloud.enabled);
        assert!(c.sources.is_empty());
        assert!(c.validate().is_empty());
    }

    /// Configs written before file sources and the tree-depth setting existed
    /// load unchanged: folder sources, depth 2, and saving adds no new keys.
    #[test]
    fn configs_without_selection_data_load_as_before() {
        let old = "version = 1\n[settings]\ntheme = \"dark\"\n\n[[sources]]\nid = \"s1\"\nname = \"Docs\"\npath = \"/home/a/Docs\"\n\n[sources.exclude]\nfolders = [\"/Archive/Old\"]\n\n[[sources.targets]]\nid = \"t1\"\nkind = \"local\"\npath = \"/mnt/b/Docs\"\n";
        let c = parse_str(old).unwrap();
        assert_eq!(c.settings.source_tree_depth, TREE_DEPTH_DEFAULT);
        assert_eq!(c.settings.tree_depth(), 2);
        let s = &c.sources[0];
        assert_eq!(s.kind, SourceMode::Folder);
        assert!(!s.is_file());
        assert_eq!(s.scan_root(), Path::new("/home/a/Docs"));
        let text = toml::to_string(&c).unwrap();
        assert!(
            !text.contains("kind = \"folder\""),
            "folder is the implicit default:\n{text}"
        );
        assert_eq!(parse_str(&text).unwrap(), c);
        // The old tree's anchored entry stays an exclusion rule (kept at the
        // target); nothing is moved into `deselected`, and no table appears.
        assert_eq!(s.exclude.folders, ["/Archive/Old"]);
        assert!(s.deselected.is_empty());
        assert!(!text.contains("deselected"), "{text}");
        // Same for the sample from the plan.
        let c = parse_str(PLAN_SAMPLE).unwrap();
        assert!(c.sources.iter().all(|s| s.kind == SourceMode::Folder));
        assert!(c.sources.iter().all(|s| s.deselected.is_empty()));
    }

    #[test]
    fn deselected_items_parse_and_roundtrip() {
        let c = parse_str(
            "version = 1\n[[sources]]\nid = \"s1\"\nname = \"Docs\"\npath = \"/home/a/Docs\"\n[sources.deselected]\nfolders = [\"Archive/Old\"]\nfiles = [\"/Work/draft.txt\"]\n[[sources.targets]]\nid = \"t1\"\nkind = \"local\"\npath = \"/mnt/b/Docs\"\n",
        )
        .unwrap();
        let d = &c.sources[0].deselected;
        assert_eq!(d.folders, ["Archive/Old"]);
        assert_eq!(d.files, ["/Work/draft.txt"]);
        let text = toml::to_string(&c).unwrap();
        assert_eq!(parse_str(&text).unwrap(), c);
        // Unknown keys are refused, as everywhere else.
        assert!(
            parse_str(
                "version = 1\n[[sources]]\nid = \"a\"\nname = \"a\"\npath = \"/a\"\n[sources.deselected]\nglobs = []\n"
            )
            .is_err()
        );
    }

    #[test]
    fn file_sources_parse_and_scan_from_their_folder() {
        let c = parse_str(
            "version = 1\n[[sources]]\nid = \"s1\"\nname = \"Report\"\npath = \"/home/a/report.pdf\"\nkind = \"file\"\n[[sources.targets]]\nid = \"t1\"\nkind = \"local\"\npath = \"/mnt/b/Report\"\n",
        )
        .unwrap();
        let s = &c.sources[0];
        assert!(s.is_file());
        assert_eq!(s.scan_root(), Path::new("/home/a"));
        assert_eq!(s.noun(), "file");
        #[cfg(unix)]
        assert_eq!(c.validate(), vec![]);
        let text = toml::to_string(&c).unwrap();
        assert!(text.contains("kind = \"file\""), "{text}");
        assert!(
            parse_str("version = 1\n[[sources]]\nid = \"a\"\nname = \"a\"\npath = \"/a\"\nkind = \"disk\"\n").is_err()
        );

        let mut c = c;
        c.sources[0].path = PathBuf::from("/");
        assert!(
            c.validate()
                .iter()
                .any(|i| matches!(i, ConfigIssue::NotAFilePath { .. }))
        );
    }

    #[test]
    fn drive_concurrency_and_write_rate_are_clamped() {
        let mut c = parse_str("version = 1\n").unwrap();
        // Default: Drive gets its own default, every other kind the setting.
        assert_eq!(c.settings.concurrency, 4);
        assert_eq!(c.concurrency_for(TargetKind::Gdrive), GDRIVE_CONCURRENCY_DEFAULT);
        assert_eq!(c.concurrency_for(TargetKind::Onedrive), 4);
        assert_eq!(c.concurrency_for(TargetKind::Local), 4);
        assert_eq!(c.concurrency_for(TargetKind::Icloud), 4);
        // A global setting turned down is respected; turned up, followed up to 12.
        for (global, drive) in [(1, 1), (3, 3), (4, 8), (8, 8), (10, 10), (16, 12)] {
            c.settings.concurrency = global;
            assert_eq!(c.concurrency_for(TargetKind::Gdrive), drive, "global {global}");
            assert_eq!(c.concurrency_for(TargetKind::Onedrive), global);
        }
        // The provider setting wins, clamped to 1–12.
        c.settings.concurrency = 2;
        for (set, drive) in [(0, 1), (1, 1), (6, 6), (12, 12), (50, 12)] {
            c.providers.gdrive.concurrency = Some(set);
            assert_eq!(c.concurrency_for(TargetKind::Gdrive), drive, "set {set}");
        }
        c.providers.onedrive.concurrency = Some(9);
        assert_eq!(c.concurrency_for(TargetKind::Onedrive), 2, "Google Drive only");

        let mut p = ProviderSettings::default();
        assert_eq!(p.gdrive_writes_per_second(), 3.0);
        for (set, got) in [(0.0, 0.5), (-1.0, 0.5), (2.5, 2.5), (99.0, 10.0), (f64::NAN, 3.0)] {
            p.writes_per_second = Some(set);
            assert_eq!(p.gdrive_writes_per_second(), got, "set {set}");
        }

        // From TOML; unset keys are not written back.
        let c = parse_str("version = 1\n[providers.gdrive]\nconcurrency = 99\nwrites_per_second = 2.5\n").unwrap();
        assert!(c.validate().is_empty(), "{:?}", c.validate());
        assert_eq!(c.concurrency_for(TargetKind::Gdrive), 12);
        assert_eq!(c.providers.gdrive.gdrive_writes_per_second(), 2.5);
        let text = toml::to_string(&parse_str("version = 1\n").unwrap()).unwrap();
        assert!(
            !text.contains("writes_per_second") && !text.contains("concurrency = 8"),
            "{text}"
        );
    }

    #[test]
    fn tree_depth_is_clamped() {
        assert_eq!(clamp_tree_depth(0), 1);
        assert_eq!(clamp_tree_depth(-5), 1);
        assert_eq!(clamp_tree_depth(1), 1);
        assert_eq!(clamp_tree_depth(5), 5);
        assert_eq!(clamp_tree_depth(8), 8);
        assert_eq!(clamp_tree_depth(9), 8);
        assert_eq!(clamp_tree_depth(i64::MAX), 8);
        for (raw, want) in [(0, 1), (3, 3), (200, 8)] {
            let c = parse_str(&format!("version = 1\n[settings]\nsource_tree_depth = {raw}\n")).unwrap();
            assert_eq!(c.settings.tree_depth(), want);
            assert!(c.validate().is_empty(), "out-of-range depth is clamped, not an error");
        }
    }

    #[test]
    fn unknown_keys_are_rejected_with_location() {
        let err = parse_str("version = 1\n[settings]\nthme = \"dark\"\n").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("thme"), "{msg}");
        assert!(msg.contains("line 3"), "{msg}");
    }

    #[test]
    fn case_insensitive_accepts_auto_and_bools() {
        for (v, want) in [
            ("\"auto\"", CaseMode::Auto),
            ("true", CaseMode::Insensitive),
            ("false", CaseMode::Sensitive),
        ] {
            let c = parse_str(&format!("version = 1\n[defaults.exclude]\ncase_insensitive = {v}\n")).unwrap();
            assert_eq!(c.defaults.exclude.case_insensitive, Some(want));
        }
        assert!(parse_str("version = 1\n[defaults.exclude]\ncase_insensitive = \"yes\"\n").is_err());
    }

    #[test]
    fn max_file_size_parses_human_units() {
        let c = parse_str("version = 1\n[defaults.exclude]\nmax_file_size = \"4 GiB\"\n").unwrap();
        assert_eq!(c.defaults.exclude.max_file_size, Some(ByteSize::gib(4)));
    }

    fn abs(rel: &str) -> PathBuf {
        std::env::temp_dir().join("rustash-config-test").join(rel)
    }

    fn source(id: &str, path: PathBuf, targets: Vec<Target>) -> Source {
        Source {
            id: id.into(),
            name: id.into(),
            path,
            paths: Vec::new(),
            kind: SourceMode::Folder,
            include_in_run_all: true,
            exclude: Exclude::default(),
            deselected: Deselected::default(),
            targets,
            safety: None,
        }
    }

    fn target(id: &str, kind: TargetKind, path: impl Into<String>) -> Target {
        Target {
            id: id.into(),
            kind,
            path: path.into(),
        }
    }

    fn with_sources(sources: Vec<Source>) -> Config {
        Config {
            version: 1,
            settings: Settings::default(),
            providers: Providers::default(),
            defaults: Defaults::default(),
            sources,
        }
    }

    #[test]
    fn validation_catches_each_rule() {
        let docs = abs("docs");
        let c = with_sources(vec![
            source("a", docs.clone(), vec![]),
            source(
                "b",
                abs("pics"),
                vec![
                    target("t1", TargetKind::Icloud, "Rustash/Pics"),
                    target("t2", TargetKind::Icloud, "Rustash/Pics2"),
                    target("t3", TargetKind::Gdrive, "/abs"),
                    target("t4", TargetKind::Onedrive, "a/../b"),
                    target("t5", TargetKind::Local, "relative/dir"),
                    target("t6", TargetKind::Local, abs("pics/inner").display().to_string()),
                    target("t7", TargetKind::Local, abs("").display().to_string()),
                    target("a", TargetKind::Local, abs("elsewhere").display().to_string()),
                ],
            ),
            source(
                "c",
                PathBuf::from("relative"),
                vec![target("t8", TargetKind::Local, abs("x").display().to_string())],
            ),
        ]);
        let issues = c.validate();
        let has = |pred: &dyn Fn(&ConfigIssue) -> bool| issues.iter().any(pred);
        assert!(has(
            &|i| matches!(i, ConfigIssue::NoTargets { source } if source == "a")
        ));
        assert!(has(&|i| matches!(
            i,
            ConfigIssue::DuplicateCloudKind {
                kind: TargetKind::Icloud,
                ..
            }
        )));
        assert!(has(
            &|i| matches!(i, ConfigIssue::CloudPathInvalid { target, .. } if target == "t3")
        ));
        assert!(has(
            &|i| matches!(i, ConfigIssue::CloudPathInvalid { target, .. } if target == "t4")
        ));
        assert!(has(
            &|i| matches!(i, ConfigIssue::PathNotAbsolute { path, .. } if path == "relative/dir")
        ));
        assert!(has(
            &|i| matches!(i, ConfigIssue::TargetInsideSource { target, .. } if target == "t6")
        ));
        assert!(has(
            &|i| matches!(i, ConfigIssue::SourceInsideTarget { target, .. } if target == "t7")
        ));
        assert!(has(&|i| matches!(i, ConfigIssue::DuplicateId { id } if id == "a")));
        assert!(has(
            &|i| matches!(i, ConfigIssue::PathNotAbsolute { source, .. } if source == "c")
        ));
        assert_eq!(issues.len(), 9, "{issues:#?}");
    }

    #[test]
    fn validation_checks_settings_and_version() {
        let mut c = with_sources(vec![
            source("a", abs("a"), vec![target("t1", TargetKind::Icloud, "A")]),
            source("A", abs("b"), vec![target("t2", TargetKind::Icloud, "B")]),
        ]);
        c.sources[1].id = "b".into();
        let issues = c.validate();
        assert!(matches!(&issues[..], [ConfigIssue::DuplicateName { .. }]), "{issues:?}");
        assert_eq!(c.find_source("b").unwrap().name, "A");
        assert_eq!(c.find_source("a").unwrap().id, "a");
        let mut c = with_sources(vec![]);
        c.version = 2;
        c.settings.concurrency = 0;
        c.settings.safety.max_delete_percent = 101;
        assert_eq!(c.validate().len(), 3);
    }

    #[test]
    fn run_all_respects_toggle() {
        let t = || vec![target("x", TargetKind::Icloud, "R")];
        let mut off = source("off", abs("o"), t());
        off.include_in_run_all = false;
        let mut on = source("on", abs("n"), t());
        on.targets[0].id = "y".into();
        let c = with_sources(vec![off, on]);
        let names: Vec<_> = c.run_all_sources().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["on"]);
    }

    #[test]
    fn load_reports_parse_and_validation_errors() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.toml");
        std::fs::write(&bad, "version = ").unwrap();
        assert!(matches!(load(&bad), Err(ConfigError::Parse { .. })));

        let invalid = dir.path().join("invalid.toml");
        std::fs::write(&invalid, "version = 9").unwrap();
        let err = load(&invalid).unwrap_err();
        assert!(matches!(err, ConfigError::Invalid { .. }));
        assert!(err.to_string().contains("version 9"));

        assert!(matches!(
            load(&dir.path().join("missing.toml")),
            Err(ConfigError::Io { .. })
        ));
    }

    #[test]
    fn multi_item_sources_are_validated() {
        let t = || vec![target("t", TargetKind::Local, abs("dst").display().to_string())];
        let ok = |paths: Vec<PathBuf>| {
            let mut s = source("s", PathBuf::new(), t());
            s.paths = paths;
            with_sources(vec![s]).validate()
        };
        assert!(ok(vec![abs("a/Docs"), abs("b/Pics"), abs("notes.txt")]).is_empty());
        let has = |v: Vec<ConfigIssue>, needle: &str| {
            v.iter()
                .any(|i| matches!(i, ConfigIssue::InvalidFolders { .. }) && i.to_string().contains(needle))
        };
        assert!(has(ok(vec![abs("a/Docs"), abs("b/docs")]), "same name"));
        assert!(has(ok(vec![abs("a"), abs("a/b")]), "overlap"));
        let mut both = source("s", abs("x"), t());
        both.paths = vec![abs("y"), abs("z")];
        let c = with_sources(vec![both]);
        assert!(has(c.validate(), "not both"));
        // A target inside any item is refused.
        let mut s = source(
            "s",
            PathBuf::new(),
            vec![target("t", TargetKind::Local, abs("b/Pics/bk").display().to_string())],
        );
        s.paths = vec![abs("a/Docs"), abs("b/Pics")];
        let c = with_sources(vec![s.clone()]);
        assert!(
            c.validate()
                .iter()
                .any(|i| matches!(i, ConfigIssue::TargetInsideSource { .. }))
        );
        // Paths of the items.
        assert!(s.is_multi());
        assert_eq!(s.native_path("Pics/x/y"), Some(abs("b/Pics/x/y")));
        assert_eq!(s.native_path("Other/x"), None);
        assert_eq!(s.noun(), "items");
    }
}
