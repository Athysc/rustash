//! "What is excluded" preview (plan §6.3): a scan-only pass that lists
//! included and excluded entries with the rule responsible, per-rule hit
//! counts (zero-hit rules are likely typos), files at each reachable target
//! that the rules now exclude (left in place), and files there that were
//! unchecked in the "What to back up" tree (trashed on the next run).

use crate::cancel::Cancel;
use crate::config::{Config, Source};
use crate::engine::{OpenBackend, excluded_at_target};
use crate::exclude::{ExcludeMatcher, Reason, RuleError, RuleField};
use crate::providers::{Availability, Registry};
use crate::scan::{self, Cancelled, RootState, ScanOptions, SourceKind};
use serde::Serialize;

/// One listed entry.
#[derive(Debug, Clone, Serialize)]
pub struct PreviewEntry {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// `included`, `excluded` or `skipped`.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A rule with its hit count.
#[derive(Debug, Clone, Serialize)]
pub struct RuleHits {
    pub field: RuleField,
    pub from_defaults: bool,
    pub index: usize,
    pub text: String,
    pub negation: bool,
    pub hits: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Target-side view.
#[derive(Debug, Clone, Serialize)]
pub struct TargetPreview {
    pub target: String,
    pub kind: crate::model::TargetKind,
    pub location: String,
    /// Files at the target that the exclusion rules now exclude (kept there).
    pub now_excluded: Vec<String>,
    /// Files at the target unchecked in the "What to back up" tree: the next
    /// run moves them to the trash (subject to the deletion limit).
    pub to_trash: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Result of `rustash preview`.
#[derive(Debug, Clone, Serialize)]
pub struct PreviewReport {
    pub source: String,
    pub path: String,
    pub root_state: RootState,
    pub included_files: u64,
    pub included_dirs: u64,
    pub included_bytes: u64,
    pub excluded: u64,
    pub skipped: u64,
    pub entries: Vec<PreviewEntry>,
    pub rules: Vec<RuleHits>,
    pub targets: Vec<TargetPreview>,
}

/// Errors from preview.
#[derive(Debug, thiserror::Error)]
pub enum PreviewError {
    #[error(transparent)]
    Rules(#[from] RuleError),
    #[error("cancelled")]
    Cancelled(#[from] Cancelled),
}

/// Build the preview for one source.
pub fn preview(
    config: &Config,
    source: &Source,
    open: &OpenBackend,
    cancel: &Cancel,
) -> Result<PreviewReport, PreviewError> {
    let m = ExcludeMatcher::for_source(&config.defaults.exclude, source)?;
    let s = scan::scan_source(
        source,
        &m,
        ScanOptions {
            symlinks: config.settings.symlinks,
            collect_excluded: true,
        },
        cancel,
        &mut |_, _| {},
    )?;
    let mut hits = vec![0u64; m.rules().len()];
    let mut entries = Vec::new();
    for e in &s.entries {
        let is_dir = e.kind == SourceKind::Dir;
        if let Some(id) = m.whitelisted_by(&e.rel, is_dir) {
            hits[id] += 1;
        }
        entries.push(PreviewEntry {
            path: e.rel.clone(),
            is_dir,
            size: e.size,
            status: "included",
            reason: None,
        });
    }
    for x in &s.excluded {
        if let Reason::Rule(id) = x.reason {
            hits[id] += 1;
        }
        entries.push(PreviewEntry {
            path: x.rel.clone(),
            is_dir: x.is_dir,
            size: x.size,
            status: "excluded",
            reason: Some(m.describe(&x.reason)),
        });
    }
    for k in &s.skipped {
        entries.push(PreviewEntry {
            path: k.rel.clone(),
            is_dir: false,
            size: 0,
            status: "skipped",
            reason: Some(k.message.clone()),
        });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));

    let rules = m
        .rules()
        .iter()
        .zip(hits)
        // Built-in junk and tree unchecks are not rules the user typed.
        .filter(|(r, _)| r.field != RuleField::Junk && !r.field.is_deselection())
        .map(|(r, hits)| RuleHits {
            field: r.field,
            from_defaults: r.from_defaults,
            index: r.index,
            text: r.text.clone(),
            negation: r.negation,
            hits,
            warning: (hits == 0).then(|| {
                if r.negation {
                    "never re-included anything: a file inside an excluded folder cannot be re-included".into()
                } else {
                    "matched nothing: check for a typo".into()
                }
            }),
        })
        .collect();

    let registry = Registry::new(config);
    let mut targets = Vec::new();
    for t in &source.targets {
        let mut tp = TargetPreview {
            target: t.id.clone(),
            kind: t.kind,
            location: t.path.clone(),
            now_excluded: Vec::new(),
            to_trash: Vec::new(),
            note: None,
        };
        let avail = registry.availability(t);
        if avail != Availability::Runnable {
            tp.note = Some(avail.message(t.kind));
        } else {
            match open(t) {
                Ok(b) => {
                    tp.location = b.location();
                    match b.list(cancel) {
                        Ok(l) => (tp.now_excluded, tp.to_trash) = excluded_at_target(&l, &m),
                        Err(e) => tp.note = Some(e.to_string()),
                    }
                }
                Err(e) => tp.note = Some(e),
            }
        }
        targets.push(tp);
    }

    Ok(PreviewReport {
        source: source.name.clone(),
        path: source.path.display().to_string(),
        root_state: s.root_state,
        included_files: s.files,
        included_dirs: s.entries.iter().filter(|e| e.kind == SourceKind::Dir).count() as u64,
        included_bytes: s.bytes,
        excluded: s.excluded_count,
        skipped: s.skipped.len() as u64,
        entries,
        rules,
        targets,
    })
}
