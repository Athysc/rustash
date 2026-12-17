//! Planner (plan §5.1–§5.3, §5.7): compares the filtered source with what is
//! at the target and produces a plan of pure data. A dry run prints it and
//! stops; a real run hands it to [`crate::exec`].
//!
//! Matching uses [`names::match_key`] per target capability (NFC, plus a
//! case fold on case-insensitive targets). Source entries that collide under
//! that key (e.g. `Report.txt` and `report.txt` from Linux to NTFS) are
//! reported: the first in sorted order is copied, the others skipped.
//!
//! What lies at the target but not in the filtered source is trashed, except:
//! paths excluded by the source's rules are left alone (§5.1), and paths the
//! scanner could not read are protected. Items unchecked in the GUI's "What
//! to back up" tree (`[sources.deselected]`) are not "left alone": the user
//! asked for them to go, so they are trashed like deleted source files. A folder whose whole content goes
//! is trashed as one move.

use crate::backend::{EntryKind, RemoteEntry};
use crate::config::CompareMode;
use crate::exclude::ExcludeMatcher;
use crate::names::{self, NameRules};
use crate::scan::{SourceEntry, SourceKind};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// One planned operation. Paths are target-relative.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Rename an entry whose name differs only in case / Unicode form.
    CaseRename {
        from: String,
        to: String,
    },
    /// Move an entry of the wrong type out of the way (to trash) before
    /// creating the source's entry there. Counts as a deletion.
    Displace {
        path: String,
        files: u64,
        bytes: u64,
    },
    MkDir {
        path: String,
    },
    /// New file.
    Copy {
        path: String,
        size: u64,
    },
    /// Existing file with different content.
    Update {
        path: String,
        size: u64,
    },
    /// Content equal, metadata differs (checksum mode).
    SetMeta {
        path: String,
    },
    /// Recreate a symbolic link (`copy-link`).
    Symlink {
        path: String,
    },
    /// Move to the target's trash folder (or delete in permanent mode).
    Trash {
        path: String,
        is_dir: bool,
        files: u64,
        bytes: u64,
        /// Unchecked in the "What to back up" tree: it still exists in the
        /// source on purpose (so the executor does not treat that as "it
        /// appeared in the source during the run").
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unchecked: bool,
    },
}

impl Op {
    /// The path the operation acts on (destination for renames).
    pub fn path(&self) -> &str {
        match self {
            Op::CaseRename { to, .. } => to,
            Op::Displace { path, .. }
            | Op::MkDir { path }
            | Op::Copy { path, .. }
            | Op::Update { path, .. }
            | Op::SetMeta { path }
            | Op::Symlink { path }
            | Op::Trash { path, .. } => path,
        }
    }
}

/// Why a source entry is not planned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanSkip {
    /// Collides with another source entry on this target (case / Unicode form).
    CaseConflict { with: String },
    /// Name not allowed at this target.
    NameNotAllowed { problem: String },
    /// Inside a folder that was skipped.
    ParentSkipped,
    /// Larger than the destination accepts.
    TooLargeForTarget { size: u64, limit: u64 },
    /// Symbolic links cannot be stored at this target.
    SymlinkUnsupported,
}

/// Counts for summaries and guards.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PlanStats {
    pub mkdir: u64,
    pub copy: u64,
    pub update: u64,
    pub set_meta: u64,
    pub symlink: u64,
    pub case_rename: u64,
    /// Bytes to transfer (copies + updates).
    pub bytes: u64,
    /// Files that will be moved to trash (including displaced ones).
    pub trash_files: u64,
    pub trash_bytes: u64,
    /// Files currently at the target (for the percentage limit).
    pub target_files: u64,
    /// Files at the target matched by an exclusion and left alone.
    pub excluded_at_target: u64,
    pub skipped: u64,
}

/// The plan for one (source, target) job.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    pub ops: Vec<Op>,
    pub skipped: Vec<(String, PlanSkip)>,
    pub stats: PlanStats,
    /// Target paths left alone because they are excluded now (opt-in purge, §5.1).
    #[serde(skip)]
    pub excluded_at_target: Vec<String>,
}

impl Plan {
    /// Nothing to do.
    pub fn is_noop(&self) -> bool {
        self.ops.is_empty()
    }
}

/// Planner inputs that depend on the target and settings.
#[derive(Debug, Clone, Copy)]
pub struct PlanOptions {
    pub case_insensitive: bool,
    pub name_rules: NameRules,
    pub mtime_tolerance_ns: u64,
    pub compare: CompareMode,
    pub max_file_size: Option<u64>,
    pub symlinks_supported: bool,
}

/// Content comparison for checksum mode: `Some(true)` if equal, `None` if
/// it cannot be decided (falls back to size + mtime).
pub type ContentEq<'a> = dyn FnMut(&SourceEntry, &RemoteEntry) -> Option<bool> + 'a;

/// Build the plan for one job.
pub fn plan(
    source: &[SourceEntry],
    protected: &[String],
    target: &[RemoteEntry],
    matcher: &ExcludeMatcher,
    opts: &PlanOptions,
    content_eq: &mut ContentEq<'_>,
) -> Plan {
    let ci = opts.case_insensitive;
    let key = |rel: &str| names::match_key(rel, ci);
    let mut out = Plan::default();
    out.stats.target_files = target.iter().filter(|e| e.kind != EntryKind::Dir).count() as u64;

    // Target index by key; several entries can share a key on a
    // case-sensitive target (e.g. NFC and NFD spellings).
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, e) in target.iter().enumerate() {
        by_key.entry(key(&e.rel)).or_default().push(i);
    }
    let mut matched = vec![false; target.len()];
    // Target paths moved away by Displace (their subtree is handled).
    let mut displaced: Vec<String> = Vec::new();
    // Target actual dir path -> its path after this run (source spelling).
    let mut dir_map: HashMap<String, String> = HashMap::new();

    let mut renames = Vec::new();
    let mut displace_ops = Vec::new();
    let mut mkdirs = Vec::new();
    let mut transfers = Vec::new();

    let mut source_keys: HashMap<String, String> = HashMap::new();
    let mut skipped_dirs: Vec<String> = Vec::new();

    for s in source {
        if skipped_dirs.iter().any(|d| names::is_within(&s.rel, d)) {
            out.skipped.push((s.rel.clone(), PlanSkip::ParentSkipped));
            continue;
        }
        let k = key(&s.rel);
        if let Some(first) = source_keys.get(&k) {
            out.skipped
                .push((s.rel.clone(), PlanSkip::CaseConflict { with: first.clone() }));
            if s.kind == SourceKind::Dir {
                skipped_dirs.push(s.rel.clone());
            }
            continue;
        }
        if let Err(p) = opts.name_rules.check_segment(names::file_name(&s.rel)) {
            out.skipped
                .push((s.rel.clone(), PlanSkip::NameNotAllowed { problem: p.to_string() }));
            if s.kind == SourceKind::Dir {
                skipped_dirs.push(s.rel.clone());
            }
            continue;
        }
        if s.kind == SourceKind::File
            && let Some(limit) = opts.max_file_size
            && s.size > limit
        {
            out.skipped
                .push((s.rel.clone(), PlanSkip::TooLargeForTarget { size: s.size, limit }));
            continue;
        }
        if s.kind == SourceKind::Symlink && !opts.symlinks_supported {
            out.skipped.push((s.rel.clone(), PlanSkip::SymlinkUnsupported));
            continue;
        }
        source_keys.insert(k.clone(), s.rel.clone());

        // Find the target counterpart, preferring an exact spelling.
        let t_idx = by_key.get(&k).and_then(|v| {
            v.iter()
                .copied()
                .find(|&i| target[i].rel == s.rel)
                .or_else(|| v.first().copied())
        });
        let Some(ti) = t_idx else {
            match s.kind {
                SourceKind::Dir => mkdirs.push(Op::MkDir { path: s.rel.clone() }),
                SourceKind::File => transfers.push(Op::Copy {
                    path: s.rel.clone(),
                    size: s.size,
                }),
                SourceKind::Symlink => transfers.push(Op::Symlink { path: s.rel.clone() }),
            }
            continue;
        };
        matched[ti] = true;
        let t = &target[ti];
        // Where the target entry will be when this op runs: its parent has
        // already been renamed to the source spelling.
        let current = names::join(names::parent(&s.rel), names::file_name(&t.rel));

        let same_type = matches!(
            (s.kind, t.kind),
            (SourceKind::Dir, EntryKind::Dir)
                | (SourceKind::File, EntryKind::File)
                | (SourceKind::Symlink, EntryKind::Symlink)
        );
        if !same_type {
            let (files, bytes) = subtree_counts(target, &t.rel, t);
            displace_ops.push(Op::Displace {
                path: current.clone(),
                files,
                bytes,
            });
            out.stats.trash_files += files;
            out.stats.trash_bytes += bytes;
            displaced.push(t.rel.clone());
            match s.kind {
                SourceKind::Dir => mkdirs.push(Op::MkDir { path: s.rel.clone() }),
                SourceKind::File => transfers.push(Op::Copy {
                    path: s.rel.clone(),
                    size: s.size,
                }),
                SourceKind::Symlink => transfers.push(Op::Symlink { path: s.rel.clone() }),
            }
            continue;
        }
        if current != s.rel {
            renames.push(Op::CaseRename {
                from: current,
                to: s.rel.clone(),
            });
        }
        match s.kind {
            SourceKind::Dir => {
                dir_map.insert(t.rel.clone(), s.rel.clone());
            }
            SourceKind::Symlink => {
                if t.size != s.size || mtime_differs(s.mtime_ns, t.mtime_ns, opts.mtime_tolerance_ns) {
                    displace_ops.push(Op::Displace {
                        path: s.rel.clone(),
                        files: 1,
                        bytes: t.size,
                    });
                    out.stats.trash_files += 1;
                    out.stats.trash_bytes += t.size;
                    transfers.push(Op::Symlink { path: s.rel.clone() });
                }
            }
            SourceKind::File => {
                let size_eq = s.size == t.size;
                let mtime_eq = !mtime_differs(s.mtime_ns, t.mtime_ns, opts.mtime_tolerance_ns);
                let op = match (opts.compare, size_eq, mtime_eq) {
                    (_, false, _) => Some(Op::Update {
                        path: s.rel.clone(),
                        size: s.size,
                    }),
                    (CompareMode::SizeMtime, true, true) => None,
                    (CompareMode::SizeMtime, true, false) => Some(Op::Update {
                        path: s.rel.clone(),
                        size: s.size,
                    }),
                    (CompareMode::Checksum, true, _) => match content_eq(s, t) {
                        Some(true) if mtime_eq => None,
                        Some(true) => Some(Op::SetMeta { path: s.rel.clone() }),
                        Some(false) => Some(Op::Update {
                            path: s.rel.clone(),
                            size: s.size,
                        }),
                        None if mtime_eq => None,
                        None => Some(Op::Update {
                            path: s.rel.clone(),
                            size: s.size,
                        }),
                    },
                };
                transfers.extend(op);
            }
        }
    }

    // Where a target entry will be after this run's case renames.
    let current_path = |rel: &str| -> String {
        let mut cur = String::new();
        let mut actual = String::new();
        for seg in rel.split('/') {
            actual = names::join(&actual, seg);
            cur = match dir_map.get(&actual) {
                Some(mapped) => mapped.clone(),
                None => names::join(&cur, seg),
            };
        }
        cur
    };

    // What remains at the target: keep (excluded / protected) or trash.
    let protected_keys: Vec<String> = protected.iter().map(|p| key(p)).collect();
    let mut kept: Vec<&str> = Vec::new();
    let mut candidates: Vec<usize> = Vec::new();
    let mut unchecked: HashSet<usize> = HashSet::new();
    for (i, t) in target.iter().enumerate() {
        if matched[i] {
            kept.push(&t.rel);
            continue;
        }
        if displaced.iter().any(|d| names::is_within(&t.rel, d)) {
            continue;
        }
        let tk = key(&t.rel);
        if protected_keys.iter().any(|p| names::is_within(&tk, p)) {
            kept.push(&t.rel);
            continue;
        }
        // Judge exclusion by the path after renames: on a case-insensitive
        // target a renamed parent can stop (or start) matching a
        // case-sensitive pattern, and the next run would see that spelling.
        // Items unchecked in the "What to back up" tree are the exception:
        // the user asked for them to go, so they are trash candidates like a
        // file deleted from the source (and count toward the deletion limit).
        match matcher.check_with_parents(&current_path(&t.rel), t.kind == EntryKind::Dir) {
            Some(reason) if matcher.is_deselection(&reason) => {
                unchecked.insert(i);
            }
            Some(_) => {
                if t.kind != EntryKind::Dir {
                    out.stats.excluded_at_target += 1;
                    out.excluded_at_target.push(t.rel.clone());
                }
                kept.push(&t.rel);
                continue;
            }
            None => {}
        }
        candidates.push(i);
    }
    // Folders containing something kept cannot be trashed as a whole.
    let mut has_kept_descendant: HashSet<&str> = HashSet::new();
    for k in &kept {
        let mut p = names::parent(k);
        while !p.is_empty() && has_kept_descendant.insert(p) {
            p = names::parent(p);
        }
    }
    let collapsible: HashSet<&str> = candidates
        .iter()
        .map(|&i| &target[i])
        .filter(|t| t.kind == EntryKind::Dir && !has_kept_descendant.contains(t.rel.as_str()))
        .map(|t| t.rel.as_str())
        .collect();
    let mut trashes = Vec::new();
    for &i in &candidates {
        let t = &target[i];
        // Covered by a trashed ancestor folder?
        let mut p = names::parent(&t.rel);
        let mut covered = false;
        while !p.is_empty() {
            if collapsible.contains(p) {
                covered = true;
                break;
            }
            p = names::parent(p);
        }
        if covered {
            continue;
        }
        if t.kind == EntryKind::Dir && !collapsible.contains(t.rel.as_str()) {
            // Keeps excluded content: only its other children go.
            continue;
        }
        let (files, bytes) = subtree_counts(target, &t.rel, t);
        out.stats.trash_files += files;
        out.stats.trash_bytes += bytes;
        trashes.push(Op::Trash {
            path: current_path(&t.rel),
            is_dir: t.kind == EntryKind::Dir,
            files,
            bytes,
            unchecked: unchecked.contains(&i),
        });
    }

    renames.sort_by_key(|o| names::depth(o.path()));
    for op in &transfers {
        match op {
            Op::Copy { size, .. } => {
                out.stats.copy += 1;
                out.stats.bytes += size;
            }
            Op::Update { size, .. } => {
                out.stats.update += 1;
                out.stats.bytes += size;
            }
            Op::SetMeta { .. } => out.stats.set_meta += 1,
            Op::Symlink { .. } => out.stats.symlink += 1,
            _ => {}
        }
    }
    out.stats.mkdir = mkdirs.len() as u64;
    out.stats.case_rename = renames.len() as u64;
    out.stats.skipped = out.skipped.len() as u64;
    out.ops.extend(renames);
    out.ops.extend(displace_ops);
    out.ops.extend(mkdirs);
    out.ops.extend(transfers);
    out.ops.extend(trashes);
    out
}

fn mtime_differs(a: i64, b: i64, tolerance_ns: u64) -> bool {
    a.abs_diff(b) > tolerance_ns
}

/// Files and bytes in a target subtree (the entry itself if it is a file).
fn subtree_counts(target: &[RemoteEntry], rel: &str, entry: &RemoteEntry) -> (u64, u64) {
    if entry.kind != EntryKind::Dir {
        return (1, entry.size);
    }
    target
        .iter()
        .filter(|e| e.kind != EntryKind::Dir && names::is_within(&e.rel, rel) && e.rel != rel)
        .fold((0, 0), |(f, b), e| (f + 1, b + e.size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CaseMode, Exclude};

    fn src(rel: &str, kind: SourceKind, size: u64, mtime: i64) -> SourceEntry {
        SourceEntry {
            rel: rel.into(),
            kind,
            size,
            mtime_ns: mtime,
            mode: None,
            readonly: false,
            link_target: None,
        }
    }
    fn f(rel: &str, size: u64, mtime: i64) -> SourceEntry {
        src(rel, SourceKind::File, size, mtime)
    }
    fn d(rel: &str) -> SourceEntry {
        src(rel, SourceKind::Dir, 0, 0)
    }
    fn tf(rel: &str, size: u64, mtime: i64) -> RemoteEntry {
        RemoteEntry {
            rel: rel.into(),
            kind: EntryKind::File,
            size,
            mtime_ns: mtime,
        }
    }
    fn td(rel: &str) -> RemoteEntry {
        RemoteEntry {
            rel: rel.into(),
            kind: EntryKind::Dir,
            size: 0,
            mtime_ns: 0,
        }
    }
    fn matcher(ex: Exclude) -> ExcludeMatcher {
        ExcludeMatcher::new(
            &Exclude {
                case_insensitive: Some(CaseMode::Sensitive),
                exclude_junk: Some(false),
                ..Exclude::default()
            },
            &ex,
        )
        .unwrap()
    }
    fn opts(ci: bool) -> PlanOptions {
        PlanOptions {
            case_insensitive: ci,
            name_rules: NameRules::Posix,
            mtime_tolerance_ns: 2_000_000_000,
            compare: CompareMode::SizeMtime,
            max_file_size: None,
            symlinks_supported: true,
        }
    }
    fn p(source: &[SourceEntry], target: &[RemoteEntry], ci: bool) -> Plan {
        plan(
            source,
            &[],
            target,
            &matcher(Exclude::default()),
            &opts(ci),
            &mut |_, _| None,
        )
    }

    const S: i64 = 1_000_000_000;

    #[test]
    fn first_mirror_and_noop() {
        let source = [d("a"), f("a/x", 3, 10 * S), f("b", 1, 10 * S)];
        let pl = p(&source, &[], false);
        assert_eq!(
            pl.ops,
            [
                Op::MkDir { path: "a".into() },
                Op::Copy {
                    path: "a/x".into(),
                    size: 3
                },
                Op::Copy {
                    path: "b".into(),
                    size: 1
                }
            ]
        );
        assert_eq!(pl.stats.bytes, 4);
        let target = [td("a"), tf("a/x", 3, 11 * S), tf("b", 1, 10 * S)];
        assert!(
            p(&source, &target, false).is_noop(),
            "1 s difference is within tolerance"
        );
    }

    #[test]
    fn update_on_size_or_mtime() {
        let source = [f("x", 3, 10 * S), f("y", 3, 10 * S)];
        let target = [tf("x", 4, 10 * S), tf("y", 3, 13 * S)];
        let pl = p(&source, &target, false);
        assert_eq!(pl.stats.update, 2);
    }

    #[test]
    fn checksum_mode_uses_content() {
        let source = [f("same", 3, 10 * S), f("diff", 3, 10 * S), f("touched", 3, 10 * S)];
        let target = [tf("same", 3, 10 * S), tf("diff", 3, 10 * S), tf("touched", 3, 99 * S)];
        let mut o = opts(false);
        o.compare = CompareMode::Checksum;
        let pl = plan(&source, &[], &target, &matcher(Exclude::default()), &o, &mut |s, _| {
            Some(s.rel != "diff")
        });
        assert_eq!(
            pl.ops,
            [
                Op::Update {
                    path: "diff".into(),
                    size: 3
                },
                Op::SetMeta { path: "touched".into() }
            ]
        );
    }

    #[test]
    fn deletions_collapse_to_folders_and_respect_exclusions() {
        let source = [f("keep", 1, 0)];
        let target = [
            tf("keep", 1, 0),
            td("gone"),
            tf("gone/a", 5, 0),
            td("gone/sub"),
            tf("gone/sub/b", 7, 0),
            td("mixed"),
            tf("mixed/old.txt", 2, 0),
            tf("mixed/app.log", 3, 0),
        ];
        let m = matcher(Exclude {
            patterns: vec!["*.log".into()],
            ..Exclude::default()
        });
        let pl = plan(&source, &[], &target, &m, &opts(false), &mut |_, _| None);
        assert_eq!(
            pl.ops,
            [
                Op::Trash {
                    path: "gone".into(),
                    is_dir: true,
                    files: 2,
                    bytes: 12,
                    unchecked: false
                },
                Op::Trash {
                    path: "mixed/old.txt".into(),
                    is_dir: false,
                    files: 1,
                    bytes: 2,
                    unchecked: false
                },
            ]
        );
        assert_eq!(pl.stats.trash_files, 3);
        assert_eq!(pl.stats.target_files, 5);
        assert_eq!(pl.stats.excluded_at_target, 1);
        assert_eq!(pl.excluded_at_target, ["mixed/app.log"]);
    }

    #[test]
    fn tree_unchecks_are_trashed_but_rule_matches_are_kept() {
        // Source: keep/ stays; old/ and keep/draft.txt were unchecked in the
        // tree; *.log is an Exclusions-tab rule; /legacy is an anchored rule
        // written by the old "Choose subfolders" tree (kept, as before).
        let source = [d("keep"), f("keep/a.txt", 1, 0)];
        let target = [
            td("keep"),
            tf("keep/a.txt", 1, 0),
            tf("keep/draft.txt", 4, 0),
            tf("keep/app.log", 3, 0),
            td("old"),
            tf("old/x", 5, 0),
            tf("old/y.log", 6, 0),
            td("legacy"),
            tf("legacy/z", 7, 0),
        ];
        let base = Exclude {
            case_insensitive: Some(CaseMode::Sensitive),
            exclude_junk: Some(false),
            ..Exclude::default()
        };
        let m = ExcludeMatcher::with_deselected(
            &base,
            &Exclude {
                patterns: vec!["*.log".into()],
                folders: vec!["/legacy".into()],
                ..Exclude::default()
            },
            &crate::config::Deselected {
                folders: vec!["old".into()],
                files: vec!["/keep/draft.txt".into()],
            },
        )
        .unwrap();
        let pl = plan(&source, &[], &target, &m, &opts(false), &mut |_, _| None);
        assert_eq!(
            pl.ops,
            [
                Op::Trash {
                    path: "keep/draft.txt".into(),
                    is_dir: false,
                    files: 1,
                    bytes: 4,
                    unchecked: true
                },
                // The whole unchecked folder goes, including a file that an
                // exclusion rule also matches.
                Op::Trash {
                    path: "old".into(),
                    is_dir: true,
                    files: 2,
                    bytes: 11,
                    unchecked: true
                },
            ]
        );
        assert_eq!(pl.stats.trash_files, 3);
        assert_eq!(pl.stats.excluded_at_target, 2);
        assert_eq!(pl.excluded_at_target, ["keep/app.log", "legacy/z"]);
    }

    #[test]
    fn protected_paths_are_never_trashed() {
        let pl = plan(
            &[],
            &["locked".into()],
            &[td("locked"), tf("locked/x", 1, 0), tf("other", 1, 0)],
            &matcher(Exclude::default()),
            &opts(false),
            &mut |_, _| None,
        );
        assert_eq!(pl.stats.trash_files, 1);
        assert!(matches!(&pl.ops[..], [Op::Trash { path, .. }] if path == "other"));
    }

    #[test]
    fn case_collisions_on_case_insensitive_target() {
        let source = [
            f("Report.txt", 1, 0),
            f("report.txt", 2, 0),
            d("Dir"),
            f("Dir/x", 1, 0),
            d("dir"),
            f("dir/y", 1, 0),
        ];
        let pl = p(&source, &[], true);
        assert_eq!(pl.stats.copy, 2);
        assert_eq!(pl.stats.mkdir, 1);
        let skipped: Vec<_> = pl.skipped.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(skipped, ["report.txt", "dir", "dir/y"]);
        assert!(matches!(&pl.skipped[0].1, PlanSkip::CaseConflict { with } if with == "Report.txt"));
        // Case-sensitive target: no conflicts.
        assert!(p(&source, &[], false).skipped.is_empty());
    }

    #[test]
    fn case_only_rename_on_case_insensitive_target() {
        let source = [d("docs"), f("docs/Readme.md", 1, 0)];
        let target = [td("Docs"), tf("Docs/README.md", 1, 0), tf("Docs/old", 1, 0)];
        let pl = p(&source, &target, true);
        assert_eq!(
            pl.ops,
            [
                Op::CaseRename {
                    from: "Docs".into(),
                    to: "docs".into()
                },
                Op::CaseRename {
                    from: "docs/README.md".into(),
                    to: "docs/Readme.md".into()
                },
                Op::Trash {
                    path: "docs/old".into(),
                    is_dir: false,
                    files: 1,
                    bytes: 1,
                    unchecked: false
                },
            ]
        );
    }

    #[test]
    fn unicode_forms_match_and_rename() {
        let nfc = "Caf\u{e9}";
        let nfd = "Cafe\u{301}";
        let pl = p(&[f(nfc, 1, 0)], &[tf(nfd, 1, 0)], false);
        assert_eq!(
            pl.ops,
            [Op::CaseRename {
                from: nfd.into(),
                to: nfc.into()
            }]
        );
    }

    #[test]
    fn type_changes_displace_first() {
        let source = [d("x"), f("x/a", 1, 0), f("y", 1, 0)];
        let target = [tf("x", 9, 0), td("y"), tf("y/old", 4, 0)];
        let pl = p(&source, &target, false);
        assert_eq!(
            pl.ops,
            [
                Op::Displace {
                    path: "x".into(),
                    files: 1,
                    bytes: 9
                },
                Op::Displace {
                    path: "y".into(),
                    files: 1,
                    bytes: 4
                },
                Op::MkDir { path: "x".into() },
                Op::Copy {
                    path: "x/a".into(),
                    size: 1
                },
                Op::Copy {
                    path: "y".into(),
                    size: 1
                },
            ]
        );
        assert_eq!(pl.stats.trash_files, 2);
    }

    #[test]
    fn invalid_names_skipped_with_children() {
        let mut o = opts(true);
        o.name_rules = NameRules::Windows;
        let source = [d("a:b"), f("a:b/c", 1, 0), f("ok", 1, 0)];
        let pl = plan(&source, &[], &[], &matcher(Exclude::default()), &o, &mut |_, _| None);
        assert_eq!(pl.stats.copy, 1);
        assert_eq!(pl.skipped.len(), 2);
        assert!(matches!(pl.skipped[1].1, PlanSkip::ParentSkipped));
    }
}

#[cfg(test)]
mod proptests {
    //! Planner property: applying the plan to an in-memory target yields
    //! exactly the filtered source (plus kept excluded files), and planning
    //! again yields nothing.

    use super::*;
    use crate::config::{CaseMode, Exclude};
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    #[derive(Debug, Clone, PartialEq)]
    enum Node {
        Dir,
        File(u64, i64),
    }

    type Fs = BTreeMap<String, Node>;

    fn tree() -> impl Strategy<Value = Fs> {
        prop::collection::btree_map("[abAB]{1,2}(/[abAB.]{1,2}){0,2}", (0u64..4, 0i64..3), 0..14).prop_map(|m| {
            let mut fs = Fs::new();
            for (path, (size, mtime)) in m {
                if path.split('/').any(|s| s == "." || s == "..") {
                    continue;
                }
                // Parents become dirs; skip paths whose parent is already a file.
                let segs: Vec<&str> = path.split('/').collect();
                let mut ok = true;
                for i in 1..segs.len() {
                    let parent = segs[..i].join("/");
                    match fs.get(&parent) {
                        Some(Node::File(..)) => {
                            ok = false;
                            break;
                        }
                        _ => {
                            fs.insert(parent, Node::Dir);
                        }
                    }
                }
                if ok && !fs.contains_key(&path) {
                    fs.insert(path, Node::File(size, mtime * 10_000_000_000));
                }
            }
            fs
        })
    }

    fn as_source(fs: &Fs) -> Vec<SourceEntry> {
        fs.iter()
            .map(|(rel, n)| SourceEntry {
                rel: rel.clone(),
                kind: if *n == Node::Dir {
                    SourceKind::Dir
                } else {
                    SourceKind::File
                },
                size: if let Node::File(s, _) = n { *s } else { 0 },
                mtime_ns: if let Node::File(_, m) = n { *m } else { 0 },
                mode: None,
                readonly: false,
                link_target: None,
            })
            .collect()
    }

    fn as_target(fs: &Fs) -> Vec<RemoteEntry> {
        fs.iter()
            .map(|(rel, n)| RemoteEntry {
                rel: rel.clone(),
                kind: if *n == Node::Dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
                size: if let Node::File(s, _) = n { *s } else { 0 },
                mtime_ns: if let Node::File(_, m) = n { *m } else { 0 },
            })
            .collect()
    }

    /// Apply a plan to an in-memory case-sensitive target.
    fn apply(target: &mut Fs, source: &Fs, pl: &Plan) {
        for op in &pl.ops {
            match op {
                Op::CaseRename { from, to } => {
                    let moved: Vec<_> = target.keys().filter(|k| names::is_within(k, from)).cloned().collect();
                    for k in moved {
                        let v = target.remove(&k).unwrap();
                        target.insert(format!("{to}{}", &k[from.len()..]), v);
                    }
                }
                Op::Displace { path, .. } | Op::Trash { path, .. } => {
                    target.retain(|k, _| !names::is_within(k, path));
                }
                Op::MkDir { path } => {
                    target.insert(path.clone(), Node::Dir);
                }
                Op::Copy { path, .. } | Op::Update { path, .. } | Op::SetMeta { path } => {
                    target.insert(path.clone(), source[path].clone());
                }
                Op::Symlink { .. } => unreachable!(),
            }
        }
    }

    fn matcher() -> ExcludeMatcher {
        ExcludeMatcher::new(
            &Exclude::default(),
            &Exclude {
                patterns: vec!["*.B".into()],
                case_insensitive: Some(CaseMode::Sensitive),
                exclude_junk: Some(false),
                ..Exclude::default()
            },
        )
        .unwrap()
    }

    fn filtered(fs: &Fs, m: &ExcludeMatcher) -> Fs {
        fs.iter()
            .filter(|(k, n)| m.check_with_parents(k, **n == Node::Dir).is_none())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Apply a plan to an in-memory case-insensitive target (keys compared folded).
    fn apply_ci(target: &mut Fs, source: &Fs, pl: &Plan) {
        let k = |p: &str| names::match_key(p, true);
        let within = |p: &str, a: &str| names::is_within(&k(p), &k(a));
        for op in &pl.ops {
            match op {
                Op::CaseRename { from, to } => {
                    let moved: Vec<_> = target.keys().filter(|p| within(p, from)).cloned().collect();
                    for p in moved {
                        let v = target.remove(&p).unwrap();
                        target.insert(format!("{to}{}", &p[from.len()..]), v);
                    }
                }
                Op::Displace { path, .. } | Op::Trash { path, .. } => {
                    target.retain(|p, _| !within(p, path));
                }
                Op::MkDir { path } => {
                    if !target.keys().any(|p| k(p) == k(path)) {
                        target.insert(path.clone(), Node::Dir);
                    }
                }
                Op::Copy { path, .. } | Op::Update { path, .. } | Op::SetMeta { path } => {
                    target.retain(|p, _| k(p) != k(path));
                    target.insert(path.clone(), source[path].clone());
                }
                Op::Symlink { .. } => unreachable!(),
            }
        }
    }

    proptest! {
        #[test]
        fn plan_converges_and_is_idempotent(source in tree(), target in tree()) {
            let m = matcher();
            let src = filtered(&source, &m);
            let opts = PlanOptions {
                case_insensitive: false,
                name_rules: NameRules::Posix,
                mtime_tolerance_ns: 0,
                compare: CompareMode::SizeMtime,
                max_file_size: None,
                symlinks_supported: false,
            };
            let pl = plan(&as_source(&src), &[], &as_target(&target), &m, &opts, &mut |_, _| None);
            let mut after = target.clone();
            apply(&mut after, &src, &pl);

            // Every source entry is at the target with the same type/size/mtime.
            for (k, v) in &src {
                prop_assert_eq!(after.get(k), Some(v), "missing or different: {}", k);
            }
            // Everything else at the target is excluded (kept on purpose).
            for (k, v) in &after {
                if !src.contains_key(k) {
                    prop_assert!(m.check_with_parents(k, *v == Node::Dir).is_some() || *v == Node::Dir,
                        "unexpected leftover {}", k);
                }
            }
            // Excluded files that were at the target are still there, unless
            // a type change displaced their folder (moved to trash as a whole).
            let displaced: Vec<&str> = pl.ops.iter().filter_map(|o| match o {
                Op::Displace { path, .. } => Some(path.as_str()),
                _ => None,
            }).collect();
            for (k, v) in &target {
                if *v != Node::Dir && m.check_with_parents(k, false).is_some()
                    && !displaced.iter().any(|d| names::is_within(k, d)) {
                    prop_assert_eq!(after.get(k), Some(v));
                }
            }
            // Second plan is empty.
            let again = plan(&as_source(&src), &[], &as_target(&after), &m, &opts, &mut |_, _| None);
            prop_assert!(again.is_noop(), "second plan not empty: {:?}", again.ops);
            // Trash accounting matches what disappeared.
            let gone = target.iter().filter(|(k, v)| **v != Node::Dir && !after.contains_key(*k)).count() as u64;
            let replaced = target.iter().filter(|(k, v)| **v != Node::Dir && matches!(after.get(*k), Some(Node::Dir))).count() as u64;
            prop_assert!(pl.stats.trash_files >= gone.saturating_sub(replaced));
        }
    }

    /// Turn a generated tree into one a case-insensitive file system could
    /// actually hold: no two names that fold equal, every entry's parent is an
    /// existing folder, and children are spelled under their parent's stored
    /// spelling (as the file system would report them). Entries whose parent
    /// folds to a file, or is missing, are dropped.
    fn ci_target(generated: &Fs) -> Fs {
        let k = |p: &str| names::match_key(p, true);
        let mut by_key: BTreeMap<String, (String, Node)> = BTreeMap::new();
        // Shallow entries first, so every parent is placed before its children
        // whatever the spelling (BTreeMap order alone sorts "B/a" before "b").
        let mut entries: Vec<(&String, &Node)> = generated.iter().collect();
        entries.sort_by_key(|(p, _)| p.matches('/').count());
        for (p, v) in entries {
            let segs: Vec<&str> = p.split('/').collect();
            let mut canon = String::new();
            let mut ok = true;
            for seg in &segs[..segs.len() - 1] {
                let probe = if canon.is_empty() {
                    (*seg).to_string()
                } else {
                    format!("{canon}/{seg}")
                };
                match by_key.get(&k(&probe)) {
                    Some((spelled, Node::Dir)) => canon = spelled.clone(),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let leaf = segs[segs.len() - 1];
            let full = if canon.is_empty() {
                leaf.to_string()
            } else {
                format!("{canon}/{leaf}")
            };
            by_key.entry(k(&full)).or_insert((full, v.clone()));
        }
        by_key.into_values().collect()
    }

    #[test]
    fn ci_target_drops_children_of_a_file_and_folds_parents() {
        let g: Fs = [
            ("AB".to_string(), Node::File(0, 0)),
            ("aB".to_string(), Node::Dir),
            ("aB/b".to_string(), Node::Dir),
            ("aB/b/bB".to_string(), Node::File(3, 0)),
            ("b".to_string(), Node::Dir),
            ("B/a".to_string(), Node::File(1, 0)),
        ]
        .into_iter()
        .collect();
        let t = ci_target(&g);
        let want: Fs = [
            ("AB".to_string(), Node::File(0, 0)),
            ("b".to_string(), Node::Dir),
            ("b/a".to_string(), Node::File(1, 0)),
        ]
        .into_iter()
        .collect();
        assert_eq!(t, want);
    }

    /// Shrunk proptest case (valid form): source folder `aB/B/bB`, target holds
    /// a file `AB` where the source has a folder. The planner must displace the
    /// file and create the tree, and a second plan must be empty.
    #[test]
    fn ci_file_replaced_by_folder_regression() {
        let m = matcher();
        let src: Fs = [
            ("aB".to_string(), Node::Dir),
            ("aB/B".to_string(), Node::Dir),
            ("aB/B/bB".to_string(), Node::File(3, 0)),
        ]
        .into_iter()
        .collect();
        let tgt: Fs = [("AB".to_string(), Node::File(0, 0))].into_iter().collect();
        let opts = PlanOptions {
            case_insensitive: true,
            name_rules: NameRules::Posix,
            mtime_tolerance_ns: 0,
            compare: CompareMode::SizeMtime,
            max_file_size: None,
            symlinks_supported: false,
        };
        let pl = plan(&as_source(&src), &[], &as_target(&tgt), &m, &opts, &mut |_, _| None);
        assert!(pl.skipped.is_empty(), "{:?}", pl.skipped);
        let mut after = tgt.clone();
        apply_ci(&mut after, &src, &pl);
        assert_eq!(after, src);
        let again = plan(&as_source(&src), &[], &as_target(&after), &m, &opts, &mut |_, _| None);
        assert!(again.ops.is_empty(), "second plan not empty: {:?}", again.ops);
    }

    /// Shrunk proptest case: target folder `B/.B` matches the case-sensitive
    /// exclude `*.B`, but the source spells it `B/.b`, so it is case-renamed.
    /// Its unrelated child must be trashed in the same run (judged by the new
    /// spelling), not one run later.
    #[test]
    fn ci_exclusion_judged_after_case_rename_regression() {
        let m = matcher();
        let src: Fs = [
            ("B".to_string(), Node::Dir),
            ("B/.b".to_string(), Node::Dir),
            ("B/.b/a".to_string(), Node::File(0, 0)),
        ]
        .into_iter()
        .collect();
        let tgt: Fs = [
            ("B".to_string(), Node::Dir),
            ("B/.B".to_string(), Node::Dir),
            ("B/.B/B".to_string(), Node::File(0, 0)),
        ]
        .into_iter()
        .collect();
        let opts = PlanOptions {
            case_insensitive: true,
            name_rules: NameRules::Posix,
            mtime_tolerance_ns: 0,
            compare: CompareMode::SizeMtime,
            max_file_size: None,
            symlinks_supported: false,
        };
        let pl = plan(&as_source(&src), &[], &as_target(&tgt), &m, &opts, &mut |_, _| None);
        let mut after = tgt.clone();
        apply_ci(&mut after, &src, &pl);
        assert_eq!(after, src);
        let again = plan(&as_source(&src), &[], &as_target(&after), &m, &opts, &mut |_, _| None);
        assert!(again.ops.is_empty(), "second plan not empty: {:?}", again.ops);
    }

    proptest! {
        /// Case-insensitive target: every non-colliding source entry ends up
        /// at the target under the source's spelling, colliding ones are
        /// reported, and a second plan is empty.
        #[test]
        fn plan_converges_on_case_insensitive_target(source in tree(), target in tree()) {
            let m = matcher();
            let src = filtered(&source, &m);
            let opts = PlanOptions {
                case_insensitive: true,
                name_rules: NameRules::Posix,
                mtime_tolerance_ns: 0,
                compare: CompareMode::SizeMtime,
                max_file_size: None,
                symlinks_supported: false,
            };
            let tgt = ci_target(&target);
            let pl = plan(&as_source(&src), &[], &as_target(&tgt), &m, &opts, &mut |_, _| None);
            let skipped: Vec<&str> = pl.skipped.iter().map(|(p, _)| p.as_str()).collect();
            let mut after = tgt.clone();
            apply_ci(&mut after, &src, &pl);
            for (p, v) in &src {
                if skipped.contains(&p.as_str()) {
                    continue;
                }
                prop_assert_eq!(after.get(p), Some(v), "missing or different: {}", p);
            }
            let again = plan(&as_source(&src), &[], &as_target(&after), &m, &opts, &mut |_, _| None);
            prop_assert!(again.ops.is_empty(), "second plan not empty: {:?}", again.ops);
        }
    }
}
