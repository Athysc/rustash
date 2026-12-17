//! Exclusion rules compiled into one ordered gitignore-style matcher (plan §6).
//!
//! Every rule (built-in junk, `[defaults.exclude]`, the source's own lists)
//! becomes one gitignore line, added in the plan's evaluation order so that
//! later rules win (a source pattern `!keep.log` re-includes what an earlier
//! `*.log` excluded):
//!
//! built-in junk → defaults (extensions, folders, files, patterns) →
//! source (extensions, folders, files, patterns) → items unchecked in the
//! GUI's "What to back up" tree (`[sources.deselected]`) → non-path filters
//! (size, hidden).
//!
//! Tree unchecks come last, so no `!` pattern can bring them back. They
//! differ from every other rule in one way only: what they match at a target
//! is trashed on the next run (see [`ExcludeMatcher::is_deselection`] and
//! `plan.rs`), while matches of the other rules are kept there.
//!
//! Two matchers are built from the same ordered list: one for directories
//! (without the `files` rules, which apply to files only) and one for files.
//! Paths are source-relative and `/`-separated on every OS.
//!
//! A path inside an excluded directory is excluded too, and cannot be
//! re-included (same as git): the scanner never descends into it, and
//! [`ExcludeMatcher::check_with_parents`] mirrors that for target paths.

use crate::config::{CaseMode, Deselected, Exclude, Source};
use bytesize::ByteSize;
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::path::{Path, PathBuf};

/// Built-in junk files, excluded when `exclude_junk` is on (the default).
pub const JUNK_FILES: &[&str] = &["Thumbs.db", "desktop.ini", ".DS_Store", "._*", "~$*"];
/// Built-in junk folders: OS bookkeeping at the root of drives.
pub const JUNK_FOLDERS: &[&str] = &["$RECYCLE.BIN", "System Volume Information", ".Trash-*"];

/// Which list a rule came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleField {
    Junk,
    Extensions,
    Folders,
    Files,
    Patterns,
    /// A folder unchecked in the "What to back up" tree.
    DeselectedFolders,
    /// A file unchecked in the "What to back up" tree.
    DeselectedFiles,
}

impl RuleField {
    fn label(self) -> &'static str {
        match self {
            Self::Junk => "Built-in junk",
            Self::Extensions => "Extensions",
            Self::Folders => "Folders",
            Self::Files => "Files",
            Self::Patterns => "Patterns",
            Self::DeselectedFolders => "Unchecked folders",
            Self::DeselectedFiles => "Unchecked files",
        }
    }

    /// Applies to files only (left out of the directory matcher).
    fn files_only(self) -> bool {
        matches!(self, Self::Files | Self::DeselectedFiles)
    }

    /// An item unchecked in the "What to back up" tree.
    pub fn is_deselection(self) -> bool {
        matches!(self, Self::DeselectedFolders | Self::DeselectedFiles)
    }
}

/// One user-visible rule.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Rule {
    pub field: RuleField,
    /// `true` for `[defaults.exclude]`, `false` for the source's own rules.
    pub from_defaults: bool,
    /// Position within its list (0-based).
    pub index: usize,
    /// The text as written in the config.
    pub text: String,
    /// The gitignore line it compiled to.
    pub compiled: String,
    /// `!pattern` (re-includes).
    pub negation: bool,
}

impl Rule {
    /// Human label, e.g. ``rule `*.log` (Patterns #1)``.
    pub fn describe(&self) -> String {
        let scope = if self.from_defaults { "Defaults · " } else { "" };
        if self.field == RuleField::Junk {
            format!("built-in junk `{}`", self.text)
        } else if self.field.is_deselection() {
            format!("unchecked in What to back up (`{}`)", self.text)
        } else {
            format!(
                "rule `{}` ({scope}{} #{})",
                self.text,
                self.field.label(),
                self.index + 1
            )
        }
    }
}

/// Why a path is excluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Matched rule (index into [`ExcludeMatcher::rules`]).
    Rule(usize),
    /// An ancestor directory is excluded by this rule.
    InExcludedDir { dir: String, rule: usize },
    /// Larger than `max_file_size`.
    TooLarge { size: u64, limit: u64 },
    /// Hidden (dotfile on Linux, Hidden attribute on Windows).
    Hidden,
    /// Excluded by a `.gitignore` inside the source (`respect_gitignore`).
    Gitignore,
}

/// Errors compiling rules.
#[derive(Debug, thiserror::Error)]
#[error("invalid exclusion {field} #{index} `{text}`: {message}")]
pub struct RuleError {
    pub field: &'static str,
    pub index: usize,
    pub text: String,
    pub message: String,
}

/// Effective scalar options after merging `[defaults.exclude]` with the source's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub max_file_size: Option<u64>,
    pub exclude_hidden: bool,
    pub exclude_junk: bool,
    pub respect_gitignore: bool,
    pub case_insensitive: bool,
}

impl Options {
    /// Source values override defaults; unset in both means the built-in default.
    pub fn merge(defaults: &Exclude, source: &Exclude) -> Self {
        Self {
            max_file_size: source.max_file_size.or(defaults.max_file_size).map(|b| b.as_u64()),
            exclude_hidden: source.exclude_hidden.or(defaults.exclude_hidden).unwrap_or(false),
            exclude_junk: source.exclude_junk.or(defaults.exclude_junk).unwrap_or(true),
            respect_gitignore: source.respect_gitignore.or(defaults.respect_gitignore).unwrap_or(false),
            case_insensitive: source
                .case_insensitive
                .or(defaults.case_insensitive)
                .unwrap_or(CaseMode::Auto)
                .is_insensitive(),
        }
    }
}

/// The compiled matcher for one source.
#[derive(Debug, Clone)]
pub struct ExcludeMatcher {
    dirs: Gitignore,
    files: Gitignore,
    rules: Vec<Rule>,
    options: Options,
}

/// Escape a literal name for a gitignore line (folders/files lists are literal).
fn escape_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        match c {
            '*' | '?' | '[' | ']' | '{' | '}' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '!' | '#' if i == 0 => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    if out.ends_with(' ') {
        out.pop();
        out.push_str("\\ ");
    }
    out
}

/// Normalise a folder/file entry: backslashes to `/`, trim slashes.
/// Returns (path, anchored).
fn literal_path(entry: &str) -> (String, bool) {
    let e = entry.trim().replace('\\', "/");
    let anchored = e.starts_with('/') || e.trim_matches('/').contains('/');
    let p = e.trim_matches('/').to_owned();
    let escaped = p.split('/').map(escape_literal).collect::<Vec<_>>().join("/");
    (escaped, anchored)
}

fn compile_extension(ext: &str) -> String {
    let ext = ext.trim().trim_start_matches('.');
    // Extensions match case-insensitively even on case-sensitive sources.
    let mut out = String::from("*.");
    for c in ext.chars() {
        if c.is_alphabetic() && c.to_lowercase().ne(c.to_uppercase()) {
            out.push('[');
            out.extend(c.to_lowercase());
            out.extend(c.to_uppercase());
            out.push(']');
        } else {
            out.push_str(&escape_literal(&c.to_string()));
        }
    }
    out
}

impl ExcludeMatcher {
    /// Compile the rules for a source. `defaults` is `[defaults.exclude]`.
    pub fn new(defaults: &Exclude, source: &Exclude) -> Result<Self, RuleError> {
        Self::with_deselected(defaults, source, &Deselected::default())
    }

    /// Like [`Self::new`], plus the items unchecked in the tree.
    pub fn with_deselected(defaults: &Exclude, source: &Exclude, deselected: &Deselected) -> Result<Self, RuleError> {
        let options = Options::merge(defaults, source);
        let mut rules = Vec::new();
        if options.exclude_junk {
            for (i, j) in JUNK_FOLDERS.iter().enumerate() {
                rules.push(Rule {
                    field: RuleField::Junk,
                    from_defaults: true,
                    index: i,
                    text: format!("{j}/"),
                    compiled: format!("{j}/"),
                    negation: false,
                });
            }
            for (i, j) in JUNK_FILES.iter().enumerate() {
                rules.push(Rule {
                    field: RuleField::Junk,
                    from_defaults: true,
                    index: JUNK_FOLDERS.len() + i,
                    text: (*j).to_owned(),
                    compiled: (*j).to_owned(),
                    negation: false,
                });
            }
        }
        for (ex, from_defaults) in [(defaults, true), (source, false)] {
            let mut push = |field, index, text: &str, compiled: String| {
                if text.trim().is_empty() {
                    return;
                }
                rules.push(Rule {
                    field,
                    from_defaults,
                    index,
                    text: text.to_owned(),
                    negation: compiled.starts_with('!'),
                    compiled,
                });
            };
            for (i, e) in ex.extensions.iter().enumerate() {
                push(RuleField::Extensions, i, e, compile_extension(e));
            }
            for (i, f) in ex.folders.iter().enumerate() {
                let (p, anchored) = literal_path(f);
                push(
                    RuleField::Folders,
                    i,
                    f,
                    if anchored { format!("/{p}/") } else { format!("{p}/") },
                );
            }
            for (i, f) in ex.files.iter().enumerate() {
                let (p, anchored) = literal_path(f);
                push(RuleField::Files, i, f, if anchored { format!("/{p}") } else { p });
            }
            for (i, p) in ex.patterns.iter().enumerate() {
                push(RuleField::Patterns, i, p, p.trim().to_owned());
            }
        }
        // Tree unchecks: always anchored at the source root, always literal.
        for (field, list) in [
            (RuleField::DeselectedFolders, &deselected.folders),
            (RuleField::DeselectedFiles, &deselected.files),
        ] {
            for (i, d) in list.iter().enumerate() {
                let (p, _) = literal_path(d);
                if p.is_empty() {
                    continue;
                }
                let compiled = if field == RuleField::DeselectedFolders {
                    format!("/{p}/")
                } else {
                    format!("/{p}")
                };
                rules.push(Rule {
                    field,
                    from_defaults: false,
                    index: i,
                    text: d.trim().trim_matches('/').to_owned(),
                    compiled,
                    negation: false,
                });
            }
        }

        let build = |include_files: bool| -> Result<Gitignore, RuleError> {
            let mut b = GitignoreBuilder::new(".");
            b.allow_unclosed_class(false);
            b.case_insensitive(options.case_insensitive).map_err(|e| RuleError {
                field: "case_insensitive",
                index: 0,
                text: String::new(),
                message: e.to_string(),
            })?;
            for (id, r) in rules.iter().enumerate() {
                if r.field.files_only() && !include_files {
                    continue;
                }
                // The rule id travels in the glob's "from" path so matches can be attributed.
                b.add_line(Some(PathBuf::from(id.to_string())), &r.compiled)
                    .map_err(|e| RuleError {
                        field: r.field.label(),
                        index: r.index + 1,
                        text: r.text.clone(),
                        message: e.to_string(),
                    })?;
            }
            b.build().map_err(|e| RuleError {
                field: "rules",
                index: 0,
                text: String::new(),
                message: e.to_string(),
            })
        };
        Ok(Self {
            dirs: build(false)?,
            files: build(true)?,
            rules,
            options,
        })
    }

    /// The matcher a run uses for a configured source.
    ///
    /// Folder sources: `[defaults.exclude]`, the source's own rules, and the
    /// items unchecked in the GUI's "What to back up" tree (`deselected`).
    /// Anchored `/rel` entries in `exclude.folders` / `files` are ordinary
    /// rules (the tree stored its unchecks there before `deselected`
    /// existed; those keep their copies at the target, see
    /// `ui/src/app/exclusions.ts`).
    ///
    /// File sources: no rules at all (not even built-in junk). The user picked
    /// that one file, so no pattern may drop it. (Other entries in the
    /// target folder are out of the file source's scope altogether: the
    /// engine never lists, counts or trashes them.)
    pub fn for_source(defaults: &Exclude, source: &Source) -> Result<Self, RuleError> {
        if source.is_file() {
            let none = Exclude {
                exclude_junk: Some(false),
                ..Exclude::default()
            };
            return Self::new(&none, &none);
        }
        Self::with_deselected(defaults, &source.exclude, &source.deselected)
    }

    /// `true` if `reason` (from [`Self::check_with_parents`] or
    /// [`Self::check_path`]) is an item unchecked in the tree, or something
    /// inside one: its copies at a target go to the trash, not kept.
    pub fn is_deselection(&self, reason: &Reason) -> bool {
        match reason {
            Reason::Rule(id) | Reason::InExcludedDir { rule: id, .. } => self.rules[*id].field.is_deselection(),
            _ => false,
        }
    }

    /// The compiled rules, in evaluation order.
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Effective options.
    pub fn options(&self) -> Options {
        self.options
    }

    fn rule_match(&self, rel: &str, is_dir: bool) -> Option<usize> {
        if rel.is_empty() {
            return None;
        }
        let m = if is_dir { &self.dirs } else { &self.files };
        match m.matched(Path::new(rel), is_dir) {
            Match::Ignore(g) => g.from().and_then(|p| p.to_str()).and_then(|s| s.parse().ok()),
            Match::Whitelist(_) | Match::None => None,
        }
    }

    /// Like [`Self::check_path`] but also returns the rule that re-included
    /// the path (for preview hit counts of `!` rules).
    pub fn whitelisted_by(&self, rel: &str, is_dir: bool) -> Option<usize> {
        let m = if is_dir { &self.dirs } else { &self.files };
        match m.matched(Path::new(rel), is_dir) {
            Match::Whitelist(g) => g.from().and_then(|p| p.to_str()).and_then(|s| s.parse().ok()),
            _ => None,
        }
    }

    /// Path rules only, for one entry whose parent directories are already
    /// known to be included (the scanner's top-down walk).
    pub fn check_path(&self, rel: &str, is_dir: bool) -> Option<Reason> {
        self.rule_match(rel, is_dir).map(Reason::Rule)
    }

    /// Path rules for an arbitrary path: excluded if any ancestor directory
    /// is excluded, or the path itself is. Used for paths found at a target.
    pub fn check_with_parents(&self, rel: &str, is_dir: bool) -> Option<Reason> {
        let mut end = 0;
        while let Some(i) = rel[end..].find('/') {
            let dir = &rel[..end + i];
            if let Some(rule) = self.rule_match(dir, true) {
                return Some(Reason::InExcludedDir {
                    dir: dir.to_owned(),
                    rule,
                });
            }
            end += i + 1;
        }
        self.check_path(rel, is_dir)
    }

    /// Non-path filters for a file: size limit.
    pub fn check_size(&self, size: u64) -> Option<Reason> {
        match self.options.max_file_size {
            Some(limit) if size > limit => Some(Reason::TooLarge { size, limit }),
            _ => None,
        }
    }

    /// Human description of a reason.
    pub fn describe(&self, reason: &Reason) -> String {
        match reason {
            Reason::Rule(id) => self.rules[*id].describe(),
            Reason::InExcludedDir { dir, rule } => {
                format!("inside excluded folder `{dir}` ({})", self.rules[*rule].describe())
            }
            Reason::TooLarge { size, limit } => format!(
                "larger than max_file_size ({} > {})",
                ByteSize::b(*size).display().iec(),
                ByteSize::b(*limit).display().iec()
            ),
            Reason::Hidden => "hidden (exclude_hidden)".to_owned(),
            Reason::Gitignore => "matched a .gitignore in the source (respect_gitignore)".to_owned(),
        }
    }
}

/// `true` if a directory entry counts as hidden on this platform.
pub fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        let _ = name;
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        name.starts_with('.')
    }
}

/// Nested `.gitignore` files inside a source (`respect_gitignore = true`).
/// The deepest matching file wins, as in git.
#[derive(Debug, Default)]
pub struct GitignoreStack {
    /// (directory rel path, matcher rooted at that directory)
    layers: Vec<(String, Gitignore)>,
}

impl GitignoreStack {
    /// Load `<dir>/.gitignore` if present. `rel_dir` is the directory's rel path.
    pub fn push_dir(&mut self, abs_dir: &Path, rel_dir: &str) -> bool {
        let file = abs_dir.join(".gitignore");
        if !file.is_file() {
            return false;
        }
        let (gi, _err) = Gitignore::new(&file);
        self.layers.push((rel_dir.to_owned(), gi));
        true
    }

    /// Drop the layer pushed for `rel_dir` (call when leaving the directory).
    pub fn pop_dir(&mut self, rel_dir: &str) {
        if self.layers.last().is_some_and(|(d, _)| d == rel_dir) {
            self.layers.pop();
        }
    }

    /// `true` if the deepest layer with an opinion ignores `rel`.
    pub fn is_ignored(&self, rel: &str, is_dir: bool) -> bool {
        for (dir, gi) in self.layers.iter().rev() {
            if !crate::names::is_within(rel, dir) {
                continue;
            }
            let sub = if dir.is_empty() { rel } else { &rel[dir.len() + 1..] };
            // A relative path is matched as-is against the layer rooted at `dir`.
            match gi.matched(Path::new(sub), is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(f: impl FnOnce(&mut Exclude)) -> Exclude {
        let mut e = Exclude::default();
        f(&mut e);
        e
    }

    fn sensitive() -> Exclude {
        ex(|e| e.case_insensitive = Some(CaseMode::Sensitive))
    }

    fn m(source: Exclude) -> ExcludeMatcher {
        ExcludeMatcher::new(&sensitive(), &source).unwrap()
    }

    #[test]
    fn plan_table_semantics() {
        let mx = m(ex(|e| {
            e.folders = vec!["node_modules".into(), "Archive/Old".into(), "/build".into()];
            e.files = vec!["secrets.txt".into(), "/notes/scratch.md".into()];
            e.extensions = vec!["iso".into(), ".TMP".into()];
            e.patterns = vec!["*.log".into(), "**/.cache/".into(), "!important.log".into()];
        }));
        let ex = |p: &str, d: bool| mx.check_path(p, d).is_some();
        // unanchored folder anywhere
        assert!(ex("node_modules", true));
        assert!(ex("a/b/node_modules", true));
        assert!(!ex("node_modules", false), "folder rules do not match files");
        // anchored folders
        assert!(ex("Archive/Old", true));
        assert!(!ex("x/Archive/Old", true));
        assert!(ex("build", true));
        assert!(!ex("src/build", true));
        // files: anywhere / anchored, files only
        assert!(ex("secrets.txt", false));
        assert!(ex("deep/secrets.txt", false));
        assert!(!ex("secrets.txt", true), "file rules do not match folders");
        assert!(ex("notes/scratch.md", false));
        assert!(!ex("other/notes/scratch.md", false));
        // extensions are case-insensitive even on a case-sensitive source
        assert!(ex("disk.iso", false));
        assert!(ex("DISK.ISO", false));
        assert!(ex("a.tmp", false));
        // patterns, with negation
        assert!(ex("x/y.log", false));
        assert!(!ex("important.log", false));
        assert!(ex("a/.cache", true));
        // case-sensitive paths
        assert!(!ex("Node_Modules", true));
    }

    #[test]
    fn junk_on_by_default_and_switchable() {
        let mx = m(Exclude::default());
        assert!(mx.check_path("Thumbs.db", false).is_some());
        assert!(mx.check_path("a/~$report.docx", false).is_some());
        assert!(mx.check_path("._foo", false).is_some());
        assert!(mx.check_path("$RECYCLE.BIN", true).is_some());
        let off = m(ex(|e| e.exclude_junk = Some(false)));
        assert!(off.check_path("Thumbs.db", false).is_none());
    }

    #[test]
    fn source_overrides_defaults_and_later_rules_win() {
        let defaults = ex(|e| {
            e.patterns = vec!["*.bak".into()];
            e.exclude_hidden = Some(true);
            e.case_insensitive = Some(CaseMode::Sensitive);
        });
        let source = ex(|e| {
            e.patterns = vec!["!keep.bak".into()];
            e.exclude_hidden = Some(false);
        });
        let mx = ExcludeMatcher::new(&defaults, &source).unwrap();
        assert!(mx.check_path("x.bak", false).is_some());
        assert!(mx.check_path("keep.bak", false).is_none());
        assert!(!mx.options().exclude_hidden);
        let id = mx.whitelisted_by("keep.bak", false).unwrap();
        assert_eq!(mx.rules()[id].text, "!keep.bak");
        assert!(mx.rules()[id].negation);
    }

    #[test]
    fn reasons_name_the_rule() {
        let mx = m(ex(|e| e.patterns = vec!["*.log".into()]));
        let r = mx.check_path("a.log", false).unwrap();
        assert_eq!(mx.describe(&r), "rule `*.log` (Patterns #1)");
        let r = mx.check_path("Thumbs.db", false).unwrap();
        assert_eq!(mx.describe(&r), "built-in junk `Thumbs.db`");
    }

    #[test]
    fn excluded_dir_covers_descendants_for_target_paths() {
        let mx = m(ex(|e| {
            e.folders = vec!["cache".into()];
            e.patterns = vec!["!cache/keep.txt".into()];
        }));
        match mx.check_with_parents("a/cache/keep.txt", false) {
            Some(Reason::InExcludedDir { dir, .. }) => assert_eq!(dir, "a/cache"),
            other => panic!("{other:?}"),
        }
        assert!(mx.check_with_parents("a/b/c.txt", false).is_none());
    }

    #[test]
    fn literal_names_are_escaped() {
        let mx = m(ex(|e| {
            e.files = vec!["[draft]*.txt".into(), "!bang".into()];
            e.folders = vec!["#hash".into()];
        }));
        assert!(mx.check_path("[draft]*.txt", false).is_some());
        assert!(mx.check_path("d.txt", false).is_none());
        assert!(mx.check_path("!bang", false).is_some());
        assert!(mx.check_path("#hash", true).is_some());
    }

    #[test]
    fn case_insensitive_mode() {
        let mx = ExcludeMatcher::new(
            &Exclude::default(),
            &ex(|e| {
                e.case_insensitive = Some(CaseMode::Insensitive);
                e.folders = vec!["Node_Modules".into()];
            }),
        )
        .unwrap();
        assert!(mx.check_path("node_modules", true).is_some());
    }

    #[test]
    fn size_filter() {
        let mx = m(ex(|e| e.max_file_size = Some(ByteSize::kib(1))));
        assert!(mx.check_size(1024).is_none());
        assert!(matches!(mx.check_size(1025), Some(Reason::TooLarge { .. })));
    }

    #[test]
    fn invalid_pattern_is_reported() {
        let err = ExcludeMatcher::new(&sensitive(), &ex(|e| e.patterns = vec!["a[".into()])).unwrap_err();
        assert!(err.to_string().contains("Patterns #1"), "{err}");
    }

    #[test]
    fn gitignore_stack_deepest_wins() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".gitignore"), "*.o\n").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/.gitignore"), "!keep.o\n").unwrap();
        let mut s = GitignoreStack::default();
        assert!(s.push_dir(dir.path(), ""));
        assert!(s.is_ignored("a.o", false));
        assert!(s.push_dir(&dir.path().join("sub"), "sub"));
        assert!(!s.is_ignored("sub/keep.o", false));
        assert!(s.is_ignored("sub/x.o", false));
        s.pop_dir("sub");
        assert!(s.is_ignored("sub/keep.o", false));
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    fn seg() -> impl Strategy<Value = String> {
        "[a-cA-C._]{1,4}".prop_filter("no dot segments", |s| s != "." && s != "..")
    }

    fn rel(max: usize) -> impl Strategy<Value = String> {
        prop::collection::vec(seg(), 1..max).prop_map(|v| v.join("/"))
    }

    fn rules() -> impl Strategy<Value = Exclude> {
        (
            prop::collection::vec(seg(), 0..3),
            prop::collection::vec(seg(), 0..3),
            prop::collection::vec("[a-c]{1,2}", 0..2),
            prop::collection::vec(
                prop_oneof![
                    Just("*.a".to_owned()),
                    Just("!b*".to_owned()),
                    Just("**/c/".to_owned()),
                    seg().prop_map(|s| format!("!{s}"))
                ],
                0..3,
            ),
        )
            .prop_map(|(folders, files, extensions, patterns)| Exclude {
                folders,
                files,
                extensions,
                patterns,
                case_insensitive: Some(CaseMode::Sensitive),
                exclude_junk: Some(false),
                ..Exclude::default()
            })
    }

    proptest! {
        /// Excluded directory ⇒ every descendant is excluded for target-side
        /// checks, whatever negations exist (git semantics).
        #[test]
        fn excluded_dir_excludes_descendants(ex in rules(), dir in rel(3), tail in rel(3), is_dir: bool) {
            let mx = ExcludeMatcher::new(&Exclude::default(), &ex).unwrap();
            if mx.check_with_parents(&dir, true).is_some() {
                let child = format!("{dir}/{tail}");
                prop_assert!(mx.check_with_parents(&child, is_dir).is_some());
            }
        }

        /// Windows-style separators in folder/file entries compile to the same rules.
        #[test]
        fn separator_independence(folders in prop::collection::vec(rel(3), 0..3), files in prop::collection::vec(rel(3), 0..3), probe in rel(4), is_dir: bool) {
            let a = Exclude { folders: folders.clone(), files: files.clone(), exclude_junk: Some(false), case_insensitive: Some(CaseMode::Sensitive), ..Exclude::default() };
            let b = Exclude {
                folders: folders.iter().map(|f| f.replace('/', "\\")).collect(),
                files: files.iter().map(|f| f.replace('/', "\\")).collect(),
                ..a.clone()
            };
            let ma = ExcludeMatcher::new(&Exclude::default(), &a).unwrap();
            let mb = ExcludeMatcher::new(&Exclude::default(), &b).unwrap();
            prop_assert_eq!(ma.check_with_parents(&probe, is_dir).is_some(), mb.check_with_parents(&probe, is_dir).is_some());
        }

        /// A literal `files` entry always excludes exactly that file name, anywhere.
        #[test]
        fn literal_file_rule_matches_itself(name in "[ -~]{1,8}", parent in rel(3)) {
            let name = name.trim().replace(['/', '\\'], "_");
            prop_assume!(!name.is_empty() && name != "." && name != "..");
            let e = Exclude { files: vec![name.clone()], exclude_junk: Some(false), case_insensitive: Some(CaseMode::Sensitive), ..Exclude::default() };
            let mx = ExcludeMatcher::new(&Exclude::default(), &e).unwrap();
            let p = format!("{parent}/{name}");
            prop_assert!(mx.check_path(&p, false).is_some(), "{} not excluded", p);
        }
    }
}
