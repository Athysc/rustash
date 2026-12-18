//! Comment-preserving edits to `config.toml` through `toml_edit` (plan §7.1).
//!
//! The GUI and `rustash config ...` commands change the file through
//! [`ConfigDocument`], so hand-written comments and formatting survive. Every
//! edit is validated by re-parsing the edited text with the serde schema
//! before it is written, and the write is atomic (temp file + rename).

use crate::config::{self, Config, ConfigError};
use crate::model::TargetKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

/// Starter file written by `rustash config init`.
pub const STARTER: &str = r#"# Rustash configuration — safe to edit by hand; the app preserves comments.
# Reference: implementation_plan.md §7.3 (https://github.com/Athysc/rustash)
version = 1

[settings]
compare            = "size-mtime"   # or "checksum" (BLAKE3 for local targets)
mtime_tolerance_s  = 2              # 2 s covers FAT/exFAT external drives
concurrency        = 4              # parallel file operations per target
symlinks           = "skip"         # skip | copy-link | follow

[settings.safety]
deletion_limit       = true         # false: never ask, however many files a run deletes
max_delete_percent   = 25           # deletion limit: ask once per run when exceeded
max_delete_count     = 1000
trash_retention_days = 30           # deleted files wait in <target>/.rustash/trash
deletion_mode        = "trash"      # trash | permanent (advanced)

# Global provider switches. Disabled providers' targets are kept but skipped.
[providers.icloud]
enabled = true

[providers.gdrive]
enabled = true
# concurrency       = 8             # parallel uploads, 1-12 (advanced; unset: 8, or a lower settings.concurrency)
# writes_per_second = 3             # 0.5-10; Google throttles sustained writes above about 3/s (advanced)

[providers.onedrive]
enabled = true

[defaults.exclude]
exclude_junk = true                 # Thumbs.db, desktop.ini, .DS_Store, ._*, ~$*
patterns     = ["*.tmp"]

# Add sources with `rustash config add-source <NAME> <PATH>` and targets with
# `rustash config add-target <SOURCE> <PATH>`, or write them by hand:
#
# [[sources]]
# id                 = "src_01JE8R2K"
# name               = "Documents"
# path               = "/home/me/Documents"
# include_in_run_all = true
#
#   [sources.exclude]
#   folders    = ["node_modules", ".venv"]
#   extensions = ["iso"]
#   patterns   = ["*.log", "!keep.log"]
#
#   [[sources.targets]]
#   id   = "tgt_01JE8R7A"
#   kind = "local"
#   path = "/run/media/me/Backup/Documents"
"#;

/// Errors from editing.
#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("cannot read {path}: {source}")]
    Read { path: PathBuf, source: std::io::Error },
    #[error("cannot write {path}: {source}")]
    Write { path: PathBuf, source: std::io::Error },
    #[error("{0}")]
    Syntax(String),
    #[error("no source named or with id {0:?}")]
    NoSuchSource(String),
    #[error("unknown or unsupported key {0:?} (see `rustash config set --help`)")]
    BadKey(String),
    #[error("the edit would make the config invalid:\n{0}")]
    Invalid(String),
    #[error("{0}")]
    Other(String),
}

/// A `config.toml` loaded for editing.
#[derive(Debug, Clone)]
pub struct ConfigDocument {
    doc: DocumentMut,
}

/// Generate a short, sortable id such as `src_01JE8R2KQ7XZ`.
pub fn new_id(prefix: &str) -> String {
    let u = ulid::Ulid::from_datetime(SystemTime::now()).to_string();
    format!("{prefix}_{}{}", &u[..8], &u[u.len() - 4..])
}

impl ConfigDocument {
    /// Parse text (syntax only; call [`Self::to_config`] to validate).
    pub fn parse(text: &str) -> Result<Self, EditError> {
        text.parse::<DocumentMut>()
            .map(|doc| Self { doc })
            .map_err(|e| EditError::Syntax(e.to_string()))
    }

    /// Read a file.
    pub fn load(path: &Path) -> Result<Self, EditError> {
        let text = std::fs::read_to_string(path).map_err(|source| EditError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Self::parse(&text)
    }

    /// The starter document.
    pub fn starter() -> Self {
        Self::parse(STARTER).expect("starter config parses")
    }

    /// Current text.
    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    /// Parse and validate the current text with the serde schema.
    pub fn to_config(&self) -> Result<Config, EditError> {
        let cfg = config::parse_str(&self.text()).map_err(|e| EditError::Invalid(e.to_string()))?;
        let issues = cfg.validate();
        if issues.is_empty() {
            Ok(cfg)
        } else {
            Err(EditError::Invalid(
                issues.iter().map(|i| format!("  - {i}")).collect::<Vec<_>>().join("\n"),
            ))
        }
    }

    /// Validate, then write atomically (temp file in the same directory + rename).
    pub fn save(&self, path: &Path) -> Result<(), EditError> {
        self.to_config()?;
        write_atomic(path, self.text().as_bytes()).map_err(|source| EditError::Write {
            path: path.to_path_buf(),
            source,
        })
    }

    fn sources_mut(&mut self) -> &mut ArrayOfTables {
        if !self.doc.contains_key("sources") {
            self.doc.insert("sources", Item::ArrayOfTables(ArrayOfTables::new()));
        }
        self.doc["sources"]
            .as_array_of_tables_mut()
            .expect("`sources` is an array of tables")
    }

    fn find_source_mut(&mut self, sel: &str) -> Result<&mut Table, EditError> {
        let sources = self.sources_mut();
        let idx = sources
            .iter()
            .position(|t| t.get("id").and_then(Item::as_str) == Some(sel))
            .or_else(|| {
                sources.iter().position(|t| {
                    t.get("name")
                        .and_then(Item::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(sel))
                })
            })
            .ok_or_else(|| EditError::NoSuchSource(sel.to_owned()))?;
        Ok(sources.get_mut(idx).expect("index from position"))
    }

    /// Turn a cloud provider on or off (D3). Targets are never removed.
    pub fn set_provider_enabled(&mut self, kind: TargetKind, enabled: bool) -> Result<(), EditError> {
        if !kind.is_cloud() {
            return Err(EditError::Other("local folders cannot be disabled".into()));
        }
        set_keep_decor(&mut self.doc["providers"][kind.as_str()]["enabled"], enabled.into());
        if let Some(t) = self.doc["providers"].as_table_mut() {
            t.set_implicit(true);
        }
        Ok(())
    }

    /// Set a source's "Include in Run all" toggle (D9).
    pub fn set_include_in_run_all(&mut self, source: &str, on: bool) -> Result<(), EditError> {
        set_keep_decor(&mut self.find_source_mut(source)?["include_in_run_all"], on.into());
        Ok(())
    }

    /// Put the sources in the order of `ids` (the dashboard's manual order,
    /// also the order of `rustash list` and of "Run all"). Each source keeps
    /// its comments. Sources not named keep their relative order at the end;
    /// unknown ids are an error, so a stale list cannot drop a source.
    pub fn reorder_sources(&mut self, ids: &[String]) -> Result<(), EditError> {
        let sources = self.sources_mut();
        let id_of = |t: &Table| t.get("id").and_then(Item::as_str).unwrap_or_default().to_owned();
        let known: Vec<String> = sources.iter().map(id_of).collect();
        if let Some(bad) = ids.iter().find(|i| !known.contains(i)) {
            return Err(EditError::Other(format!("no source with id `{bad}`")));
        }
        // toml_edit writes tables in the order of their position in the parsed
        // file, not in array order. Note the positions the sources' tables are
        // written at now, then hand the same positions out in the new order.
        let mut slots = source_table_positions(&self.doc);
        slots.sort_unstable();
        let sources = self.sources_mut();
        let mut tables: Vec<Table> = sources.iter().cloned().collect();
        let mut ordered = ArrayOfTables::new();
        for id in ids {
            if let Some(i) = tables.iter().position(|t| id_of(t) == *id) {
                ordered.push(tables.remove(i));
            }
        }
        for t in tables {
            ordered.push(t);
        }
        let mut slots = slots.into_iter();
        for t in ordered.iter_mut() {
            renumber_tables(t, &mut slots);
        }
        *sources = ordered;
        Ok(())
    }

    /// Append a source; returns its new id.
    pub fn add_source(&mut self, name: &str, path: &Path) -> Result<String, EditError> {
        self.add_source_of_kind(name, path, config::SourceMode::Folder)
    }

    /// Append a folder or single-file source; returns its new id.
    pub fn add_source_of_kind(
        &mut self,
        name: &str,
        path: &Path,
        kind: config::SourceMode,
    ) -> Result<String, EditError> {
        let path = path
            .to_str()
            .ok_or_else(|| EditError::Other("path is not valid UTF-8".into()))?;
        let id = new_id("src");
        let mut t = Table::new();
        t["id"] = value(id.as_str());
        t["name"] = value(name);
        t["path"] = value(path);
        if kind == config::SourceMode::File {
            t["kind"] = value("file");
        }
        t["include_in_run_all"] = value(true);
        self.sources_mut().push(t);
        Ok(id)
    }

    /// Append a source of several folders and/or files (`paths`); with one
    /// path this is [`ConfigDocument::add_source`]. Returns its new id.
    pub fn add_source_items(&mut self, name: &str, paths: &[PathBuf]) -> Result<String, EditError> {
        if let [one] = paths {
            return self.add_source(name, one);
        }
        let mut arr = toml_edit::Array::new();
        for p in paths {
            arr.push(utf8(p)?);
        }
        let id = new_id("src");
        let mut t = Table::new();
        t["id"] = value(id.as_str());
        t["name"] = value(name);
        t["paths"] = value(arr);
        t["include_in_run_all"] = value(true);
        self.sources_mut().push(t);
        Ok(id)
    }

    /// Append a target to a source; returns its new id.
    pub fn add_target(&mut self, source: &str, kind: TargetKind, path: &str) -> Result<String, EditError> {
        let id = new_id("tgt");
        let src = self.find_source_mut(source)?;
        if !src.contains_key("targets") {
            src.insert("targets", Item::ArrayOfTables(ArrayOfTables::new()));
        }
        let targets = src["targets"]
            .as_array_of_tables_mut()
            .ok_or_else(|| EditError::Other("`targets` must be an array of tables".into()))?;
        let mut t = Table::new();
        t["id"] = value(id.as_str());
        t["kind"] = value(kind.as_str());
        t["path"] = value(path);
        targets.push(t);
        Ok(id)
    }

    /// Insert or update a whole source (the GUI's source editor). The source
    /// is matched by id; a new id (or an empty one) appends it. Scalar keys
    /// keep their comments; `exclude` and `targets` are rewritten. A
    /// reserved `safety` table is left alone. Returns the source id.
    pub fn put_source(&mut self, src: &config::Source) -> Result<String, EditError> {
        let mut src = src.clone();
        if src.id.trim().is_empty() {
            src.id = new_id("src");
        }
        for t in &mut src.targets {
            if t.id.trim().is_empty() {
                t.id = new_id("tgt");
            }
        }
        // One item is written as `path` (the shape every config had before
        // multi-item sources), several as `paths`.
        let items: Vec<String> = src
            .items()
            .iter()
            .map(|p| utf8(p).map(str::to_owned))
            .collect::<Result<_, _>>()?;
        let mut exclude = serialize_table(&src.exclude)?;
        if let Some(b) = src.exclude.max_file_size {
            // ByteSize's own serialisation rounds ("1.9 MiB"); write it exactly.
            exclude["max_file_size"] = value(exact_size(b.as_u64()));
        }
        let mut targets = ArrayOfTables::new();
        for t in &src.targets {
            targets.push(serialize_table(t)?);
        }
        let sources = self.sources_mut();
        let idx = sources
            .iter()
            .position(|t| t.get("id").and_then(Item::as_str) == Some(src.id.as_str()));
        let table = match idx {
            Some(i) => sources.get_mut(i).expect("index from position"),
            None => {
                let mut t = Table::new();
                t["id"] = value(src.id.as_str());
                sources.push(t);
                let n = sources.len() - 1;
                sources.get_mut(n).expect("just pushed")
            }
        };
        set_keep_decor(&mut table["name"], src.name.as_str().into());
        if let [one] = &items[..] {
            set_keep_decor(&mut table["path"], one.as_str().into());
            table.remove("paths");
        } else {
            let mut arr = toml_edit::Array::new();
            for p in &items {
                arr.push(p.as_str());
            }
            set_keep_decor(&mut table["paths"], arr.into());
            table.remove("path");
        }
        // `kind` is written only for file sources: a folder source keeps the
        // exact shape configs had before file sources existed.
        if src.is_file() {
            set_keep_decor(&mut table["kind"], "file".into());
        } else {
            table.remove("kind");
        }
        set_keep_decor(&mut table["include_in_run_all"], src.include_in_run_all.into());
        if exclude.is_empty() {
            table.remove("exclude");
        } else {
            table.insert("exclude", Item::Table(exclude));
        }
        // Tree unchecks: only written when there are some, so configs without
        // them keep their exact shape. A file source has none.
        if src.is_file() || src.deselected.is_empty() {
            table.remove("deselected");
        } else {
            table.insert("deselected", Item::Table(serialize_table(&src.deselected)?));
        }
        table.insert("targets", Item::ArrayOfTables(targets));
        Ok(src.id)
    }

    /// Remove a source (and its targets) from the config. Nothing at the
    /// targets is touched.
    pub fn remove_source(&mut self, source: &str) -> Result<(), EditError> {
        self.find_source_mut(source)?;
        let sources = self.sources_mut();
        let idx = sources
            .iter()
            .position(|t| {
                t.get("id").and_then(Item::as_str) == Some(source)
                    || t.get("name")
                        .and_then(Item::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(source))
            })
            .expect("found above");
        sources.remove(idx);
        Ok(())
    }

    /// Remove one target by id.
    pub fn remove_target(&mut self, target_id: &str) -> Result<(), EditError> {
        for src in self.sources_mut().iter_mut() {
            let Some(targets) = src.get_mut("targets").and_then(Item::as_array_of_tables_mut) else {
                continue;
            };
            let pos = targets
                .iter()
                .position(|t| t.get("id").and_then(Item::as_str) == Some(target_id));
            if let Some(i) = pos {
                targets.remove(i);
                return Ok(());
            }
        }
        Err(EditError::Other(format!("no target with id {target_id:?}")))
    }

    /// `rustash config set KEY VALUE` for the keys users commonly change:
    /// `settings.*`, `settings.safety.*`, `providers.<kind>.enabled`, and
    /// `sources.<name|id>.include_in_run_all`. `raw` is a TOML value
    /// (`true`, `25`, `"trash"`); bare words are taken as strings.
    pub fn set_key(&mut self, key: &str, raw: &str) -> Result<(), EditError> {
        let before = self.doc.clone();
        let res = self.set_key_inner(key, raw);
        if res.is_err() {
            self.doc = before;
        }
        res
    }

    fn set_key_inner(&mut self, key: &str, raw: &str) -> Result<(), EditError> {
        let v: toml_edit::Value = raw.parse().unwrap_or_else(|_| toml_edit::Value::from(raw.to_owned()));
        let parts: Vec<&str> = key.split('.').collect();
        match parts.as_slice() {
            ["settings", k]
                if matches!(
                    *k,
                    "compare"
                        | "mtime_tolerance_s"
                        | "concurrency"
                        | "symlinks"
                        | "theme"
                        | "notifications"
                        | "tray"
                        | "close_to_tray"
                ) =>
            {
                set_keep_decor(&mut self.doc["settings"][*k], v);
            }
            ["settings", "source_tree_depth"] => {
                let n = v
                    .as_integer()
                    .filter(|n| (config::TREE_DEPTH_MIN.into()..=config::TREE_DEPTH_MAX.into()).contains(n))
                    .ok_or_else(|| {
                        EditError::Other(format!(
                            "source_tree_depth must be a whole number from {} to {}",
                            config::TREE_DEPTH_MIN,
                            config::TREE_DEPTH_MAX
                        ))
                    })?;
                set_keep_decor(&mut self.doc["settings"]["source_tree_depth"], n.into());
            }
            ["settings", "safety", k]
                if matches!(
                    *k,
                    "deletion_limit"
                        | "max_delete_percent"
                        | "max_delete_count"
                        | "trash_retention_days"
                        | "deletion_mode"
                ) =>
            {
                set_keep_decor(&mut self.doc["settings"]["safety"][*k], v);
            }
            ["providers", p, "enabled"] => {
                let kind = match *p {
                    "icloud" => TargetKind::Icloud,
                    "gdrive" => TargetKind::Gdrive,
                    "onedrive" => TargetKind::Onedrive,
                    _ => return Err(EditError::BadKey(key.into())),
                };
                let on = v
                    .as_bool()
                    .ok_or_else(|| EditError::Other("expected true or false".into()))?;
                self.set_provider_enabled(kind, on)?;
            }
            ["sources", sel @ .., "include_in_run_all"] if !sel.is_empty() => {
                let on = v
                    .as_bool()
                    .ok_or_else(|| EditError::Other("expected true or false".into()))?;
                self.set_include_in_run_all(&sel.join("."), on)?;
            }
            _ => return Err(EditError::BadKey(key.into())),
        }
        self.to_config().map(|_| ())
    }
}

/// A size as the largest binary unit that represents it exactly, e.g. `2 GiB`.
fn utf8(p: &Path) -> Result<&str, EditError> {
    p.to_str()
        .ok_or_else(|| EditError::Other(format!("path {} is not valid UTF-8", p.display())))
}

fn exact_size(b: u64) -> String {
    for (unit, n) in [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if b >= n && b.is_multiple_of(n) {
            return format!("{} {unit}", b / n);
        }
    }
    format!("{b} B")
}

/// Serialise a value with the config's serde schema into a `toml_edit` table.
fn serialize_table<T: serde::Serialize>(v: &T) -> Result<Table, EditError> {
    let text = toml::to_string(v).map_err(|e| EditError::Other(e.to_string()))?;
    let doc = text
        .parse::<DocumentMut>()
        .map_err(|e| EditError::Other(e.to_string()))?;
    Ok(doc.as_table().clone())
}

/// Replace a value but keep its surrounding whitespace and trailing comment.
fn set_keep_decor(item: &mut Item, mut v: toml_edit::Value) {
    if let Some(old) = item.as_value() {
        *v.decor_mut() = old.decor().clone();
    }
    *item = Item::Value(v);
}

/// Write a file atomically: temp file in the same directory, fsync, rename.
/// Positions of every table under the top-level `sources`, as toml_edit's
/// writer resolves them (a table without one inherits the previous table's),
/// in the writer's visiting order. Mirrors toml_edit's `visit_nested_tables`.
fn source_table_positions(doc: &DocumentMut) -> Vec<isize> {
    fn walk(t: &Table, top: bool, in_sources: bool, last: &mut isize, out: &mut Vec<isize>) {
        if !t.is_dotted() {
            if let Some(p) = t.position() {
                *last = p;
            }
            if in_sources {
                out.push(*last);
            }
        }
        for (k, v) in t.iter() {
            let inside = in_sources || (top && k == "sources");
            match v {
                Item::Table(c) => walk(c, false, inside, last, out),
                Item::ArrayOfTables(a) => a.iter().for_each(|c| walk(c, false, inside, last, out)),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(doc.as_table(), true, false, &mut 0, &mut out);
    out
}

/// Give `t` and its nested tables the next positions from `slots`, in the
/// writer's visiting order.
fn renumber_tables(t: &mut Table, slots: &mut impl Iterator<Item = isize>) {
    if !t.is_dotted()
        && let Some(p) = slots.next()
    {
        t.set_position(Some(p));
    }
    for (_, v) in t.iter_mut() {
        match v {
            Item::Table(c) => renumber_tables(c, slots),
            Item::ArrayOfTables(a) => a.iter_mut().for_each(|c| renumber_tables(c, slots)),
            _ => {}
        }
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("config.toml");
    let tmp = dir.join(format!(".{name}.rustash-part-{}", std::process::id()));
    let res = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Load and validate for commands that only read (convenience re-export).
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    config::load(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    const PLAN_SAMPLE: &str = include_str!("../fixtures/plan_sample_config.toml");

    #[test]
    fn reorder_sources_keeps_comments_and_unnamed_sources() {
        // Absolute on every OS (a Unix "/src/a" is not absolute on Windows);
        // TOML literal strings keep Windows backslashes as they are.
        let base = std::env::temp_dir().join("rustash-reorder");
        let src = |id: &str, name: &str| {
            let (s, t) = (base.join("src").join(id), base.join("dst").join(id));
            format!(
                "[[sources]]\nid = \"{id}\"\nname = \"{name}\"\npath = '{}'\n\
                 [[sources.targets]]\nid = \"t{id}\"\nkind = \"local\"\npath = '{}'\n\n",
                s.display(),
                t.display()
            )
        };
        let text = format!(
            "version = 1\n\n# about A\n{}{}# about C\n{}# after the sources\n[defaults.exclude]\nfolders = [\"x\"]\n",
            src("a", "A"),
            src("b", "B"),
            src("c", "C")
        );
        let mut d = ConfigDocument::parse(&text).unwrap();
        d.reorder_sources(&["c".into(), "a".into()]).unwrap();
        let names: Vec<_> = d.to_config().unwrap().sources.into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["C", "A", "B"]);
        // Each source keeps its own targets.
        for s in d.to_config().unwrap().sources {
            assert_eq!(s.targets[0].id, format!("t{}", s.id));
        }
        assert_eq!(d.to_config().unwrap().defaults.exclude.folders, ["x"]);
        let t = d.text();
        assert!(t.find("# about C").unwrap() < t.find("id = \"c\"").unwrap());
        assert!(t.find("# about A").unwrap() < t.find("id = \"a\"").unwrap());
        assert!(t.find("id = \"c\"").unwrap() < t.find("id = \"a\"").unwrap());
        assert!(t.find("id = \"tb\"").unwrap() < t.find("# after the sources").unwrap());
        // Reordering again, and parsing the result again, still works.
        let mut again = ConfigDocument::parse(&t).unwrap();
        again.reorder_sources(&["b".into(), "c".into(), "a".into()]).unwrap();
        let names: Vec<_> = again.to_config().unwrap().sources.into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["B", "C", "A"]);
        // A stale list from the GUI must not drop or invent sources.
        assert!(d.reorder_sources(&["nope".into()]).is_err());
        assert_eq!(d.to_config().unwrap().sources.len(), 3);
    }

    #[test]
    fn put_source_inserts_updates_and_keeps_comments() {
        let mut d = ConfigDocument::starter();
        let mut src = config::Source {
            id: String::new(),
            name: "Docs".into(),
            path: std::env::temp_dir().join("rustash-put-src"),
            paths: Vec::new(),
            kind: config::SourceMode::Folder,
            include_in_run_all: true,
            exclude: config::Exclude {
                folders: vec!["node_modules".into()],
                extensions: vec!["iso".into()],
                max_file_size: Some(bytesize::ByteSize::gib(2)),
                exclude_hidden: Some(true),
                ..Default::default()
            },
            deselected: Default::default(),
            targets: vec![config::Target {
                id: String::new(),
                kind: TargetKind::Local,
                path: std::env::temp_dir().join("rustash-put-dst").display().to_string(),
            }],
            safety: None,
        };
        let id = d.put_source(&src).unwrap();
        let c = d.to_config().unwrap();
        assert_eq!(c.sources.len(), 1);
        let got = &c.sources[0];
        assert_eq!(got.id, id);
        assert_eq!(got.exclude, src.exclude);
        assert!(d.text().contains("max_file_size = \"2 GiB\""));
        for b in [2_000_000u64, 1, 1536, 5 << 20] {
            let mut s2 = src.clone();
            s2.exclude.max_file_size = Some(bytesize::ByteSize::b(b));
            let mut d2 = ConfigDocument::starter();
            d2.put_source(&s2).unwrap();
            assert_eq!(
                d2.to_config().unwrap().sources[0]
                    .exclude
                    .max_file_size
                    .unwrap()
                    .as_u64(),
                b
            );
        }
        assert!(got.targets[0].id.starts_with("tgt_"));

        // Hand comment on name survives an update.
        let text = d.text().replace("name = \"Docs\"", "name = \"Docs\" # mine");
        let mut d = ConfigDocument::parse(&text).unwrap();
        src.id = id.clone();
        src.name = "Documents".into();
        src.include_in_run_all = false;
        src.exclude = config::Exclude::default();
        src.targets = got.targets.clone();
        d.put_source(&src).unwrap();
        assert!(d.text().contains("name = \"Documents\" # mine"), "{}", d.text());
        let c = d.to_config().unwrap();
        assert_eq!(c.sources.len(), 1);
        assert!(!c.sources[0].include_in_run_all);
        assert_eq!(c.sources[0].exclude, config::Exclude::default());
        assert_eq!(c.sources[0].targets, got.targets);
    }

    #[test]
    fn starter_is_valid() {
        let c = ConfigDocument::starter().to_config().unwrap();
        assert!(c.sources.is_empty());
        assert_eq!(c.defaults.exclude.patterns, ["*.tmp"]);
    }

    #[cfg(unix)]
    #[test]
    fn edits_preserve_comments() {
        let mut d = ConfigDocument::parse(PLAN_SAMPLE).unwrap();
        d.set_provider_enabled(TargetKind::Onedrive, true).unwrap();
        d.set_include_in_run_all("documents", false).unwrap();
        d.set_key("settings.safety.max_delete_count", "500").unwrap();
        let text = d.text();
        assert!(text.contains("# Rustash configuration — safe to edit by hand"));
        assert!(text.contains("# D9 — the only per-source on/off concept"));
        assert!(text.contains("# provider disabled → kept, skipped, flagged"));
        let c = d.to_config().unwrap();
        assert!(c.providers.onedrive.enabled);
        assert!(!c.sources[0].include_in_run_all);
        assert_eq!(c.settings.safety.max_delete_count, 500);
    }

    #[test]
    fn add_and_remove_sources_and_targets() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        let mut d = ConfigDocument::starter();
        let sid = d.add_source("Docs", &src).unwrap();
        // A source without targets is invalid, so validation fails until one is added.
        assert!(d.to_config().is_err());
        let tid = d.add_target("Docs", TargetKind::Local, dst.to_str().unwrap()).unwrap();
        let c = d.to_config().unwrap();
        assert_eq!(c.sources[0].id, sid);
        assert_eq!(c.sources[0].targets[0].id, tid);
        assert!(d.text().contains("# Rustash configuration"));

        let path = dir.path().join("cfg/config.toml");
        d.save(&path).unwrap();
        assert_eq!(config::load(&path).unwrap(), c);

        d.remove_target(&tid).unwrap();
        d.remove_source(&sid).unwrap();
        assert!(d.to_config().unwrap().sources.is_empty());
        assert!(matches!(d.remove_source("Docs"), Err(EditError::NoSuchSource(_))));
    }

    #[test]
    fn file_sources_and_tree_depth_are_written() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.pdf");
        let mut d = ConfigDocument::starter();
        d.add_source_of_kind("Report", &file, config::SourceMode::File).unwrap();
        d.add_target("Report", TargetKind::Local, dir.path().join("dst").to_str().unwrap())
            .unwrap();
        let c = d.to_config().unwrap();
        assert!(c.sources[0].is_file());
        assert!(d.text().contains("kind = \"file\""));

        // put_source switches kind both ways; a folder source has no `kind` key.
        let mut s = c.sources[0].clone();
        s.kind = config::SourceMode::Folder;
        s.path = dir.path().join("docs");
        d.put_source(&s).unwrap();
        assert!(!d.text().contains("kind = \"file\""), "{}", d.text());
        assert!(!d.to_config().unwrap().sources[0].is_file());
        s.kind = config::SourceMode::File;
        s.path = file;
        d.put_source(&s).unwrap();
        assert!(d.to_config().unwrap().sources[0].is_file());

        d.set_key("settings.source_tree_depth", "5").unwrap();
        assert_eq!(d.to_config().unwrap().settings.source_tree_depth, 5);
        for bad in ["0", "9", "\"deep\"", "2.5"] {
            assert!(d.set_key("settings.source_tree_depth", bad).is_err(), "{bad}");
        }
        assert_eq!(d.to_config().unwrap().settings.source_tree_depth, 5);
    }

    #[test]
    fn set_key_rejects_unknown_and_invalid() {
        let mut d = ConfigDocument::starter();
        assert!(matches!(d.set_key("settings.nope", "1"), Err(EditError::BadKey(_))));
        assert!(matches!(
            d.set_key("settings.safety.max_delete_percent", "101"),
            Err(EditError::Invalid(_))
        ));
        d.set_key("settings.compare", "checksum").unwrap();
        d.set_key("providers.gdrive.enabled", "false").unwrap();
        assert!(d.set_key("settings.safety.deletion_limit", "\"off\"").is_err());
        d.set_key("settings.safety.deletion_limit", "false").unwrap();
        assert!(!d.to_config().unwrap().settings.safety.deletion_limit);
        let c = d.to_config().unwrap();
        assert!(!c.providers.gdrive.enabled);
        assert_eq!(c.settings.compare, config::CompareMode::Checksum);
    }

    #[test]
    fn ids_have_prefix_and_differ() {
        let a = new_id("src");
        assert!(a.starts_with("src_") && a.len() == 16, "{a}");
        assert_ne!(new_id("tgt"), new_id("tgt"));
    }

    #[test]
    fn multi_item_sources_are_written_as_paths() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("A"), dir.path().join("B"));
        let mut d = ConfigDocument::starter();
        d.add_source_items("Both", &[a.clone(), b.clone()]).unwrap();
        d.add_target("Both", TargetKind::Local, dir.path().join("dst").to_str().unwrap())
            .unwrap();
        let c = d.to_config().unwrap();
        assert!(c.sources[0].is_multi());
        assert!(d.text().contains("paths = ["), "{}", d.text());

        // Back to one item: written as `path` again.
        let mut s = c.sources[0].clone();
        s.paths = vec![a.clone()];
        d.put_source(&s).unwrap();
        let text = d.text();
        assert!(!text.contains("paths = ["), "{text}");
        let c = d.to_config().unwrap();
        assert_eq!(c.sources[0].path, a);
        assert!(!c.sources[0].is_multi());

        // And to two again.
        let mut s = c.sources[0].clone();
        s.path = PathBuf::new();
        s.paths = vec![a, b];
        d.put_source(&s).unwrap();
        let c = d.to_config().unwrap();
        assert!(c.sources[0].is_multi());
        assert!(c.sources[0].path.as_os_str().is_empty(), "{}", d.text());
    }
}
