//! Run orchestration (plan §5.2): select sources, lock, scan each source
//! once, plan every job, evaluate the guards across **all** jobs, ask once,
//! then execute and record.
//!
//! Guards (plan §5.4):
//! - **Missing or empty source** (hard stop, exit 5): only
//!   `allow_empty_source` overrides it; the run-level confirmation does not.
//! - **Deletion limit** (global `max_delete_count` / `max_delete_percent`)
//!   and **unmarked / foreign target folders**: collected over all jobs and
//!   confirmed once. Confirm ⇒ every delete in the run proceeds. Decline (or
//!   no terminal and no `--yes`) ⇒ tripped jobs copy but do not delete (exit
//!   5); folders that are not Rustash's are not touched at all.

use crate::backend::{Backend, EntryKind, Health, Listing};
use crate::cancel::Cancel;
use crate::config::{CompareMode, Config, DeletionMode, Source, SymlinkPolicy, Target};
use crate::exclude::{ExcludeMatcher, RuleError};
use crate::exec::{self, ExecCtx};
use crate::exit::ExitCode;
use crate::lock::{LockDir, LockGuard, TryLock};
use crate::marker::{self, Verdict};
use crate::model::TargetKind;
use crate::names;
use crate::plan::{self, Op, Plan, PlanOptions, PlanSkip};
use crate::providers::{Availability, Registry};
use crate::report::{
    Event, Issue, JobPhase, JobReport, JobStatus, RunReport, RunUi, SourceReport, Summary, TripReason, TrippedJob,
};
use crate::scan::{self, RootState, ScanOptions, ScanResult, SkipKind};
use crate::state::{EventRow, IndexEntry, JobRow, StateDb, now_rfc3339};
use crate::trash;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

/// The percentage rule only applies once more than this many files would be
/// trashed, so removing 1 of 3 files in a tiny folder does not prompt.
/// The count rule (`max_delete_count`) always applies.
pub const PERCENT_RULE_MIN_FILES: u64 = 10;

/// Issues kept in a report per job (all are stored in history, capped).
const REPORT_ISSUES: usize = 50;

/// Which sources a run processes (D9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// Sources with `include_in_run_all = true` (`rustash run`).
    RunAll,
    /// Named sources (name or id), regardless of the toggle.
    Named(Vec<String>),
    /// Every source (`--all-sources`).
    AllSources,
}

impl Selection {
    fn scope(&self) -> &'static str {
        match self {
            Self::RunAll => "run_all",
            Self::Named(_) => "selected",
            Self::AllSources => "all_sources",
        }
    }
}

/// Who started the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Cli,
    Gui,
}

/// A run request.
#[derive(Debug, Clone)]
pub struct RunRequest {
    pub selection: Selection,
    /// Restrict to target kinds (`local`, `icloud`, ...) or target ids.
    pub targets: Vec<String>,
    pub dry_run: bool,
    /// `--yes` / `--force-deletes`.
    pub yes: bool,
    pub allow_empty_source: bool,
    pub trigger: Trigger,
}

/// Errors that stop a run before it starts (exit 2).
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("no source named or with id {}", .0.join(", "))]
    UnknownSource(Vec<String>),
    #[error("unknown target {0:?}: use local, icloud, gdrive, onedrive or a target id")]
    UnknownTarget(String),
    #[error("no sources to run: switch on \"Include in Run all\" for at least one source, or pass --source")]
    NothingSelected,
    #[error("none of the selected sources has a target matching --target {}", .0.join(", "))]
    NoMatchingTargets(Vec<String>),
    #[error("source {name}: {err}")]
    Rules { name: String, err: RuleError },
    #[error(transparent)]
    State(#[from] crate::state::StateError),
}

impl RunError {
    pub fn exit_code(&self) -> ExitCode {
        ExitCode::UsageOrConfig
    }
}

/// Opens the backend for a target; `Err` carries a user-facing message.
pub type OpenBackend = dyn Fn(&Target) -> Result<Box<dyn Backend>, String>;

/// What a run needs from its environment.
pub struct RunEnv<'a> {
    pub config: &'a Config,
    pub state: &'a mut StateDb,
    pub locks: &'a LockDir,
    /// Opens the backend for a target (see `rustash_backends::open`).
    pub open: &'a OpenBackend,
    pub ui: &'a dyn RunUi,
    pub cancel: &'a Cancel,
    /// Clock for trash batch names and pruning (tests use a fixed time).
    pub now: SystemTime,
}

/// Resolve the selection to sources, in config order.
pub fn select_sources<'c>(config: &'c Config, sel: &Selection) -> Result<Vec<&'c Source>, RunError> {
    let out: Vec<&Source> = match sel {
        Selection::RunAll => config.run_all_sources().collect(),
        Selection::AllSources => config.sources.iter().collect(),
        Selection::Named(names) => {
            let mut missing = Vec::new();
            let mut ids = HashSet::new();
            for n in names {
                match config.find_source(n) {
                    Some(s) => {
                        ids.insert(s.id.as_str());
                    }
                    None => missing.push(n.clone()),
                }
            }
            if !missing.is_empty() {
                return Err(RunError::UnknownSource(missing));
            }
            config.sources.iter().filter(|s| ids.contains(s.id.as_str())).collect()
        }
    };
    if out.is_empty() {
        return Err(RunError::NothingSelected);
    }
    Ok(out)
}

fn target_selected(t: &Target, filter: &[String]) -> bool {
    filter.is_empty()
        || filter
            .iter()
            .any(|f| f == &t.id || f.eq_ignore_ascii_case(t.kind.as_str()))
}

/// Contents of the `.rustash-job` marker for a job (see [`marker`]).
pub fn marker_contents(source: &Source, target: &Target) -> String {
    marker::contents(source, target)
}

/// The `job = "..."` value of a marker.
pub use crate::marker::marker_job;

/// Deletion-limit check for one job (plan §5.4 item 3).
pub fn deletion_limit_trip(trash_files: u64, target_files: u64, max_count: u64, max_percent: u8) -> bool {
    trash_files > max_count
        || (trash_files > PERCENT_RULE_MIN_FILES
            && target_files > 0
            && trash_files * 100 > u64::from(max_percent) * target_files)
}

/// A finished job's index rows for its target (written by the run's thread).
type IndexUpdate = (String, Vec<IndexEntry>);

struct Prepared<'a> {
    job: usize,
    source_idx: usize,
    target: &'a Target,
    backend: Option<Box<dyn Backend>>,
    location: String,
    /// Final status if the job will not execute.
    blocked: Option<(JobStatus, String)>,
    plan: Plan,
    root_exists: bool,
    /// The marker is this job's (nothing to write).
    marker_ok: bool,
    /// A Rustash marker this job may use is there (no "unmarked" guard).
    claimed: bool,
    partials: Vec<String>,
    trip: Option<TripReason>,
    index_count: u64,
    issues: Vec<Issue>,
}

struct PreparedSource<'a> {
    source: &'a Source,
    _lock: Option<LockGuard>,
    locked_by: Option<String>,
    scan: Option<ScanResult>,
    guard: Option<String>,
}

fn skip_issues(plan: &Plan) -> Vec<Issue> {
    // Links the target cannot store: one line for all of them.
    let links = plan
        .skipped
        .iter()
        .filter(|(_, why)| matches!(why, PlanSkip::SymlinkUnsupported))
        .count();
    let summary = (links > 0).then(|| Issue {
        kind: "symlink_unsupported".into(),
        path: None,
        message: format!(
            "{links} symbolic link{} skipped: this target cannot store symbolic links",
            if links == 1 { "" } else { "s" }
        ),
        level: "warn",
    });
    plan.skipped
        .iter()
        .filter(|(_, why)| !matches!(why, PlanSkip::SymlinkUnsupported))
        .map(|(rel, why)| {
            let (kind, message) = match why {
                PlanSkip::CaseConflict { with } => (
                    "case_conflict",
                    format!("not copied: same name as {with:?} on this case-insensitive target"),
                ),
                PlanSkip::NameNotAllowed { problem } => {
                    ("name_invalid", format!("skipped: name not allowed ({problem})"))
                }
                PlanSkip::ParentSkipped => ("parent_skipped", "skipped: its folder was skipped".to_owned()),
                PlanSkip::TooLargeForTarget { size, limit } => (
                    "too_large",
                    format!("skipped: {size} bytes exceeds the target's limit of {limit}"),
                ),
                PlanSkip::SymlinkUnsupported => (
                    "symlink_unsupported",
                    "skipped: this target cannot store symbolic links".to_owned(),
                ),
            };
            Issue {
                kind: kind.into(),
                path: Some(rel.clone()),
                message,
                level: "warn",
            }
        })
        .chain(summary)
        .collect()
}

/// Run a backup. Returns the report; its `exit_code` follows plan §4.4.
pub fn run(env: RunEnv<'_>, req: &RunRequest) -> Result<RunReport, RunError> {
    let RunEnv {
        config,
        state,
        locks,
        open,
        ui,
        cancel,
        now,
    } = env;
    let started = Instant::now();
    let mut sources = select_sources(config, &req.selection)?;
    tracing::info!(
        scope = req.selection.scope(),
        dry_run = req.dry_run,
        sources = sources.len(),
        "run starting"
    );
    for f in &req.targets {
        let known = TargetKind::ALL.iter().any(|k| f.eq_ignore_ascii_case(k.as_str()))
            || config.sources.iter().flat_map(|s| &s.targets).any(|t| &t.id == f);
        if !known {
            return Err(RunError::UnknownTarget(f.clone()));
        }
    }
    if !sources
        .iter()
        .any(|s| s.targets.iter().any(|t| target_selected(t, &req.targets)))
    {
        return Err(RunError::NoMatchingTargets(req.targets.clone()));
    }
    // With a destination filter (`--target icloud`, the app's "Run all to
    // iCloud Drive"), a source with none of those destinations is not part
    // of the run: it is neither locked nor scanned.
    sources.retain(|s| s.targets.iter().any(|t| target_selected(t, &req.targets)));
    // Compile all exclusion rules first: a typo is a config error (exit 2).
    let mut matchers = Vec::new();
    for s in &sources {
        matchers.push(
            ExcludeMatcher::for_source(&config.defaults.exclude, s).map_err(|err| RunError::Rules {
                name: s.name.clone(),
                err,
            })?,
        );
    }

    let _ = state.mark_stale_runs(|id| locks.run_is_alive(id));
    let trigger = match req.trigger {
        Trigger::Cli => "cli",
        Trigger::Gui => "gui",
    };
    let run_id = state.begin_run(trigger, req.selection.scope(), req.dry_run)?;
    let _run_lock = locks.lock_run(run_id).ok();
    let holder = format!("pid {} ({trigger}, run {run_id})", std::process::id());
    let registry = Registry::new(config);
    let settings = &config.settings;
    let safety = &settings.safety;

    ui.event(&Event::RunStarted {
        run_id: Some(run_id),
        dry_run: req.dry_run,
        scope: req.selection.scope().into(),
        sources: sources.len(),
        configured: config.sources.len(),
    });

    // ---- Prepare: lock, scan once per source, plan every job ----
    let mut psources: Vec<PreparedSource<'_>> = Vec::new();
    let mut jobs: Vec<Prepared<'_>> = Vec::new();
    let mut cancelled = false;

    for (si, src) in sources.iter().enumerate() {
        let mut ps = PreparedSource {
            source: src,
            _lock: None,
            locked_by: None,
            scan: None,
            guard: None,
        };
        let targets: Vec<&Target> = src
            .targets
            .iter()
            .filter(|t| target_selected(t, &req.targets))
            .collect();
        if !req.dry_run {
            match locks.lock_source(&src.id, &holder) {
                Ok(TryLock::Acquired(g)) => ps._lock = Some(g),
                Ok(TryLock::Held(h)) => {
                    let h = h.unwrap_or_else(|| "another Rustash process".into());
                    ui.event(&Event::SourceLocked {
                        source: src.name.clone(),
                        holder: h.clone(),
                    });
                    ps.locked_by = Some(h.clone());
                    for t in targets {
                        jobs.push(blocked_job(
                            jobs.len(),
                            si,
                            t,
                            (JobStatus::Locked, format!("source is being backed up by {h}")),
                        ));
                    }
                    psources.push(ps);
                    continue;
                }
                Err(e) => {
                    tracing::warn!("cannot create lock for {}: {e}; continuing without lock", src.name);
                }
            }
        }
        if cancelled || cancel.is_cancelled() {
            cancelled = true;
            for t in targets {
                jobs.push(blocked_job(
                    jobs.len(),
                    si,
                    t,
                    (JobStatus::Cancelled, "interrupted".into()),
                ));
            }
            psources.push(ps);
            continue;
        }

        ui.event(&Event::ScanStarted {
            source: src.name.clone(),
            path: src.location(),
        });
        let name = src.name.clone();
        let mut last_emit = Instant::now();
        let scanned = scan::scan_source(
            src,
            &matchers[si],
            ScanOptions {
                symlinks: settings.symlinks,
                collect_excluded: false,
            },
            cancel,
            &mut |files, bytes| {
                if last_emit.elapsed().as_millis() >= 100 {
                    last_emit = Instant::now();
                    ui.event(&Event::ScanProgress {
                        source: name.clone(),
                        files,
                        bytes,
                    });
                }
            },
        );
        let Ok(scan) = scanned else {
            cancelled = true;
            for t in targets {
                jobs.push(blocked_job(
                    jobs.len(),
                    si,
                    t,
                    (JobStatus::Cancelled, "interrupted".into()),
                ));
            }
            psources.push(ps);
            continue;
        };
        if let Err(e) = state.record_source_stats(&src.id, scan.files, scan.bytes, scan.excluded_count) {
            tracing::warn!("cannot record source size: {e}");
        }
        ui.event(&Event::SourceScanned {
            source: src.name.clone(),
            path: src.location(),
            files: scan.files,
            bytes: scan.bytes,
            excluded: scan.excluded_count,
            skipped: scan.skipped.len() as u64,
        });
        // Skipped symbolic links (the default `symlinks = "skip"`) are one
        // line per source, not one per link: they are skipped on purpose.
        let links = scan.skipped.iter().filter(|s| s.kind == SkipKind::Symlink).count();
        if links > 0 {
            ui.event(&Event::Warning {
                job: None,
                source: src.name.clone(),
                issue: Issue {
                    kind: "symlink".into(),
                    path: None,
                    message: format!(
                        "{links} symbolic link{} skipped (symlinks = \"skip\"; `rustash preview` lists them)",
                        if links == 1 { "" } else { "s" }
                    ),
                    level: "warn",
                },
            });
        }
        for sk in scan.skipped.iter().filter(|s| s.kind != SkipKind::Symlink) {
            ui.event(&Event::Warning {
                job: None,
                source: src.name.clone(),
                issue: Issue {
                    kind: format!("{:?}", sk.kind).to_lowercase(),
                    path: Some(sk.rel.clone()),
                    message: sk.message.clone(),
                    level: "warn",
                },
            });
        }

        let first_job = jobs.len();
        for t in targets {
            let job = jobs.len();
            let avail = registry.availability(t);
            if avail != Availability::Runnable {
                let status = match avail {
                    Availability::ProviderDisabled => JobStatus::SkippedDisabled,
                    _ => JobStatus::NotSupported,
                };
                jobs.push(blocked_job(job, si, t, (status, avail.message(t.kind))));
                continue;
            }
            // Cancelled while an earlier destination was being prepared.
            if cancel.is_cancelled() {
                cancelled = true;
                jobs.push(blocked_job(job, si, t, (JobStatus::Cancelled, "interrupted".into())));
                continue;
            }
            let backend = match open(t) {
                Ok(b) => b,
                Err(e) => {
                    jobs.push(blocked_job(job, si, t, (JobStatus::NotSupported, e)));
                    continue;
                }
            };
            backend.set_cancel(cancel);
            let location = backend.location();
            let phase_loc = location.clone();
            let mut p = Prepared {
                job,
                source_idx: si,
                target: t,
                backend: None,
                location,
                blocked: None,
                plan: Plan::default(),
                root_exists: false,
                marker_ok: false,
                claimed: false,
                partials: Vec::new(),
                trip: None,
                index_count: state.index_count(&t.id).unwrap_or(0),
                issues: Vec::new(),
            };
            let phase = |phase: JobPhase, count: Option<u64>| {
                ui.event(&Event::JobPhase {
                    job,
                    source: src.name.clone(),
                    kind: t.kind,
                    location: phase_loc.clone(),
                    phase,
                    count,
                })
            };
            phase(JobPhase::Connecting, None);
            match backend.probe() {
                Health::Ready => {}
                Health::Unavailable(m) => {
                    p.blocked = Some((JobStatus::Unavailable, m));
                    jobs.push(p);
                    continue;
                }
                Health::SignInNeeded(m) => {
                    p.blocked = Some((JobStatus::SignInNeeded, m));
                    jobs.push(p);
                    continue;
                }
            }
            let caps = backend.capabilities();
            phase(JobPhase::Listing, None);
            let listing = match backend.root_exists() {
                Ok(true) => {
                    p.root_exists = true;
                    match backend.read_marker() {
                        Ok(Some(m)) => match marker::check(&m, src, t, config) {
                            Verdict::Ours => {
                                p.marker_ok = true;
                                p.claimed = true;
                            }
                            Verdict::Join => p.claimed = true,
                            Verdict::Foreign(j) => p.trip = Some(TripReason::ForeignMarker { marker: j }),
                            Verdict::Refuse(msg) => {
                                p.blocked = Some((JobStatus::Failed, msg));
                                jobs.push(p);
                                continue;
                            }
                        },
                        Ok(None) => {}
                        Err(e) => {
                            p.blocked = Some((JobStatus::Failed, e.to_string()));
                            jobs.push(p);
                            continue;
                        }
                    }
                    match backend.list(cancel) {
                        Ok(l) => l,
                        Err(crate::backend::BackendError::Cancelled) => {
                            cancelled = true;
                            p.blocked = Some((JobStatus::Cancelled, "interrupted".into()));
                            jobs.push(p);
                            continue;
                        }
                        Err(e) => {
                            p.blocked = Some((JobStatus::Failed, e.to_string()));
                            jobs.push(p);
                            continue;
                        }
                    }
                }
                Ok(false) => Listing::default(),
                Err(e) => {
                    p.blocked = Some((JobStatus::Unavailable, e.to_string()));
                    jobs.push(p);
                    continue;
                }
            };
            // A file source manages only its own file at the target: every
            // other entry there is out of its scope (never trashed, never
            // counted). If the source file is missing, nothing is in scope, so
            // even `--allow-empty-source` never deletes the copy.
            let listing = if src.is_file() {
                match file_source_scope(listing, src, scan.files > 0, caps.case_insensitive) {
                    Ok(l) => l,
                    Err(msg) => {
                        p.blocked = Some((JobStatus::Failed, msg));
                        jobs.push(p);
                        continue;
                    }
                }
            } else {
                listing
            };
            for (rel, msg) in &listing.errors {
                p.issues.push(Issue {
                    kind: "target_unreadable".into(),
                    path: Some(rel.clone()),
                    message: msg.clone(),
                    level: "warn",
                });
            }
            // Unreadable target folders: never trash what we could not list.
            let mut protected = scan.protected.clone();
            protected.extend(listing.errors.iter().map(|(r, _)| r.clone()));
            if p.root_exists && !p.claimed && p.trip.is_none() && !listing.entries.is_empty() {
                p.trip = Some(TripReason::UnmarkedTarget {
                    entries: listing.entries.len() as u64,
                });
            }
            let opts = PlanOptions {
                case_insensitive: caps.case_insensitive,
                name_rules: caps.name_rules,
                mtime_tolerance_ns: caps.mtime_tolerance_ns(settings.mtime_tolerance_s),
                compare: if caps.hash.is_some() {
                    settings.compare
                } else {
                    CompareMode::SizeMtime
                },
                max_file_size: caps.max_file_size,
                symlinks_supported: caps.symlinks && settings.symlinks == SymlinkPolicy::CopyLink,
            };
            let b = &*backend;
            p.plan = plan::plan(
                &scan.entries,
                &protected,
                &listing.entries,
                &matchers[si],
                &opts,
                &mut |s, t| {
                    let kind = caps.hash?;
                    let a = exec::hash_file_kind(&src.native_path(&s.rel)?, kind, cancel).ok()?;
                    let c = b.hash(&t.rel, cancel).ok().flatten()?;
                    Some(a == c)
                },
            );
            p.issues.extend(skip_issues(&p.plan));
            p.partials = listing.partials;
            if p.trip.is_none()
                && safety.deletion_limit
                && deletion_limit_trip(
                    p.plan.stats.trash_files,
                    p.plan.stats.target_files,
                    safety.max_delete_count,
                    safety.max_delete_percent,
                )
            {
                p.trip = Some(TripReason::DeletionLimit {
                    files: p.plan.stats.trash_files,
                    target_files: p.plan.stats.target_files,
                    max_count: safety.max_delete_count,
                    max_percent: safety.max_delete_percent,
                });
            }
            p.backend = Some(backend);
            jobs.push(p);
        }
        // A step that failed because Cancel aborted its request is reported
        // as cancelled, not as an unavailable or failed destination.
        if cancel.is_cancelled() {
            for j in &mut jobs[first_job..] {
                if matches!(j.blocked, Some((JobStatus::Unavailable | JobStatus::Failed, _))) {
                    cancelled = true;
                    j.blocked = Some((JobStatus::Cancelled, "interrupted".into()));
                }
            }
        }

        // Missing / empty source guard (not overridable by the confirmation).
        let runnable = |j: &Prepared<'_>| j.blocked.is_none() && j.backend.is_some();
        let target_has_files = jobs[first_job..]
            .iter()
            .filter(|j| runnable(j))
            .any(|j| j.plan.stats.target_files > 0 || j.index_count > 0);
        // A multi-item source: the item the problem is about, and each item
        // that is empty while its copy at a target still holds files.
        let (noun, at) = if src.is_multi() {
            ("item", scan.root.display().to_string())
        } else {
            (src.noun(), src.path.display().to_string())
        };
        let empty_item = scan.empty_roots.iter().find(|name| {
            jobs[first_job..].iter().filter(|j| runnable(j)).any(|j| {
                j.plan.ops.iter().any(
                    |op| matches!(op, Op::Trash { path, unchecked: false, files, .. } if *files > 0 && names::is_within(path, name)),
                )
            })
        });
        let reason = match scan.root_state {
            RootState::Missing => Some(format!("source {noun} {at} is missing")),
            RootState::NotADirectory => Some(format!("source {at} is not a {noun}")),
            RootState::Unreadable => Some(format!("source {noun} {at} cannot be read")),
            RootState::Ok if scan.files == 0 && target_has_files => Some(format!(
                "source {} {} is empty (or everything is excluded) but its targets hold files; \
                 is a drive unmounted?",
                if src.is_multi() { "items" } else { "folder" },
                src.location()
            )),
            RootState::Ok => empty_item.map(|name| {
                let item = src.items().into_iter().find(|p| Source::item_name(p) == *name);
                format!(
                    "source item {} is empty (or everything in it is excluded) but its copy at a target \
                     holds files; is a drive unmounted?",
                    item.map(|p| p.display().to_string()).unwrap_or_else(|| name.clone())
                )
            }),
        };
        let overridable = scan.root_state == RootState::Ok || scan.root_state == RootState::Missing;
        if let Some(reason) = reason
            && !(req.allow_empty_source && overridable)
        {
            let reason = if overridable {
                format!("{reason}. Nothing was changed; pass --allow-empty-source to mirror it anyway")
            } else {
                reason
            };
            ui.event(&Event::SourceGuarded {
                source: src.name.clone(),
                reason: reason.clone(),
            });
            for j in jobs[first_job..].iter_mut().filter(|j| runnable(j)) {
                j.blocked = Some((JobStatus::Guarded, reason.clone()));
            }
            ps.guard = Some(reason);
        }
        ps.scan = Some(scan);
        psources.push(ps);
    }

    for j in &jobs {
        let src = psources[j.source_idx].source;
        match &j.blocked {
            Some((status, reason)) => ui.event(&Event::JobSkipped {
                job: j.job,
                source: src.name.clone(),
                target: j.target.id.clone(),
                kind: j.target.kind,
                location: j.location.clone(),
                status: *status,
                reason: reason.clone(),
            }),
            None => {
                ui.event(&Event::JobPlanned {
                    job: j.job,
                    source: src.name.clone(),
                    target: j.target.id.clone(),
                    kind: j.target.kind,
                    location: j.location.clone(),
                    stats: j.plan.stats,
                    tripped: j.trip.clone(),
                });
                ui.job_plan(j.job, &j.plan);
            }
        }
    }

    // ---- Ask once ----
    let tripped: Vec<TrippedJob> = jobs
        .iter()
        .filter(|j| j.blocked.is_none() && j.trip.is_some())
        .map(|j| TrippedJob {
            job: j.job,
            source: psources[j.source_idx].source.name.clone(),
            target: j.target.id.clone(),
            kind: j.target.kind,
            location: j.location.clone(),
            reason: j.trip.clone().expect("filtered"),
        })
        .collect();
    let mut confirmed: Option<bool> = None;
    if !tripped.is_empty() && !req.dry_run && !cancelled {
        ui.event(&Event::ConfirmationRequired { jobs: tripped.clone() });
        let (answer, how) = if req.yes {
            (true, "flag")
        } else {
            match ui.confirm_deletions(&tripped) {
                Some(a) => (a, "prompt"),
                None => (false, "non_interactive"),
            }
        };
        // Cancel while the question was open: nothing is deleted, and the
        // record says why.
        let (answer, how) = if cancel.is_cancelled() {
            (false, "cancelled")
        } else {
            (answer, how)
        };
        confirmed = Some(answer);
        ui.event(&Event::ConfirmationAnswered { confirmed: answer, how });
        state.set_deletes_confirmed(run_id, confirmed)?;
    }
    if cancel.is_cancelled() {
        cancelled = true;
    }

    // ---- Execute ----
    let batch = trash::batch_name(now, run_id);
    // One lane per destination type, side by side: local folders, iCloud,
    // Google Drive and OneDrive mostly wait on different things (disk, each
    // service), so a run takes about as long as its slowest destination
    // instead of all of them added up. Within a lane jobs still run one after
    // another: one service never gets two jobs' worth of requests at once,
    // and local copies do not compete for the same disk.
    let run_cancelled = AtomicBool::new(cancelled);
    let exec_job = |j: &mut Prepared<'_>| -> (JobReport, Option<IndexUpdate>) {
        let ps = &psources[j.source_idx];
        let src = ps.source;
        let t0 = Instant::now();
        let mut rep = JobReport {
            job: j.job,
            source: src.name.clone(),
            source_id: src.id.clone(),
            target_id: j.target.id.clone(),
            kind: j.target.kind,
            location: j.location.clone(),
            status: JobStatus::Ok,
            copied: 0,
            updated: 0,
            trashed: 0,
            bytes: 0,
            skipped: j.plan.stats.skipped,
            failed: 0,
            excluded: ps.scan.as_ref().map_or(0, |s| s.excluded_count),
            duration_ms: 0,
            planned: (j.blocked.is_none() || matches!(j.blocked, Some((JobStatus::Guarded, _))))
                .then_some(j.plan.stats),
            deletions: None,
            message: None,
            issues: std::mem::take(&mut j.issues),
            issues_total: 0,
        };
        if let Some((status, msg)) = &j.blocked {
            rep.status = *status;
            rep.message = Some(msg.clone());
            finish_job(&mut rep, t0);
            ui.event(&Event::TargetDone(Box::new(rep.clone())));
            return (rep, None);
        }
        if run_cancelled.load(Ordering::SeqCst) || cancel.is_cancelled() {
            run_cancelled.store(true, Ordering::SeqCst);
            rep.status = JobStatus::Cancelled;
            rep.message = Some("interrupted".into());
            finish_job(&mut rep, t0);
            ui.event(&Event::TargetDone(Box::new(rep.clone())));
            return (rep, None);
        }
        let tripped_job = j.trip.is_some();
        let allow_deletes = !tripped_job || confirmed == Some(true);
        let foreign = matches!(
            j.trip,
            Some(TripReason::UnmarkedTarget { .. } | TripReason::ForeignMarker { .. })
        );

        if req.dry_run {
            rep.copied = j.plan.stats.copy;
            rep.updated = j.plan.stats.update;
            rep.trashed = j.plan.stats.trash_files;
            rep.bytes = j.plan.stats.bytes;
            if let Some(t) = &j.trip {
                rep.message = Some(format!("a real run would ask first: {}", t.describe()));
            }
            finish_job(&mut rep, t0);
            ui.event(&Event::TargetDone(Box::new(rep.clone())));
            return (rep, None);
        }
        if foreign && !allow_deletes {
            rep.status = JobStatus::Guarded;
            rep.message = Some(format!(
                "not touched: {}. Confirm the prompt or pass --yes to adopt this folder",
                j.trip.as_ref().map(TripReason::describe).unwrap_or_default()
            ));
            finish_job(&mut rep, t0);
            ui.event(&Event::TargetDone(Box::new(rep.clone())));
            return (rep, None);
        }

        let backend = j.backend.as_deref().expect("runnable job has a backend");
        ui.event(&Event::JobPhase {
            job: j.job,
            source: src.name.clone(),
            kind: j.target.kind,
            location: j.location.clone(),
            phase: JobPhase::Preparing,
            count: None,
        });
        // First run: create the job root and its marker.
        let setup = if j.root_exists && j.marker_ok {
            Ok(())
        } else {
            let adopt = matches!(j.trip, Some(TripReason::ForeignMarker { .. })) && allow_deletes;
            claim_folder(backend, locks, &holder, src, j.target, config, adopt)
        };
        // Cancelled during the setup (its requests may have been aborted):
        // stop before cleaning up or pruning anything.
        if cancel.is_cancelled() {
            run_cancelled.store(true, Ordering::SeqCst);
            rep.status = JobStatus::Cancelled;
            rep.message = Some("interrupted".into());
            finish_job(&mut rep, t0);
            ui.event(&Event::TargetDone(Box::new(rep.clone())));
            return (rep, None);
        }
        if let Err(e) = setup {
            rep.status = JobStatus::Failed;
            rep.message = Some(e);
            finish_job(&mut rep, t0);
            ui.event(&Event::TargetDone(Box::new(rep.clone())));
            return (rep, None);
        }
        for part in &j.partials {
            if let Err(e) = backend.remove_all(part) {
                rep.issues.push(Issue {
                    kind: "cleanup_failed".into(),
                    path: Some(part.clone()),
                    message: e.to_string(),
                    level: "warn",
                });
            }
        }
        if safety.deletion_mode == DeletionMode::Trash && !cancel.is_cancelled() {
            match trash::prune(backend, now, safety.trash_retention_days) {
                Ok(p) => {
                    for (rel, e) in p.errors {
                        rep.issues.push(Issue {
                            kind: "trash_prune_failed".into(),
                            path: Some(rel),
                            message: e,
                            level: "warn",
                        });
                    }
                }
                Err(e) => rep.issues.push(Issue {
                    kind: "trash_prune_failed".into(),
                    path: None,
                    message: e.to_string(),
                    level: "warn",
                }),
            }
        }

        let concurrency = caps_concurrency(backend, config.concurrency_for(j.target.kind));
        let res = exec::execute(
            &j.plan,
            &ExecCtx {
                job: j.job,
                source_name: &src.name,
                backend,
                source: src,
                allow_deletes,
                deletion_mode: safety.deletion_mode,
                trash_batch: &batch,
                concurrency,
                cancel,
                ui,
            },
        );
        rep.copied = res.copied;
        rep.updated = res.updated + res.set_meta;
        rep.trashed = res.trashed_files;
        rep.bytes = res.bytes;
        rep.failed = res.failed;
        rep.skipped += res.skipped;
        rep.issues.extend(res.issues.iter().cloned());
        rep.status = if res.cancelled {
            run_cancelled.store(true, Ordering::SeqCst);
            JobStatus::Cancelled
        } else if let Some(f) = &res.fatal {
            rep.message = Some(f.clone());
            if res.fatal_sign_in {
                JobStatus::SignInNeeded
            } else {
                JobStatus::Failed
            }
        } else if res.failed > 0 {
            JobStatus::Partial
        } else if tripped_job && !allow_deletes {
            rep.deletions = Some("skipped_over_limit");
            rep.message = Some(format!(
                "{} deletions exceed the limit and were not confirmed: copies done, deletions skipped",
                j.plan.stats.trash_files
            ));
            JobStatus::DeletesSkipped
        } else {
            JobStatus::Ok
        };

        // Index: every planned source file that is now known to be in sync
        // (written by the caller: the state database stays on its thread).
        let mut index = None;
        if let Some(scan) = &ps.scan {
            let skipped: HashSet<&str> = j.plan.skipped.iter().map(|(r, _)| r.as_str()).collect();
            let entries: Vec<IndexEntry> = scan
                .entries
                .iter()
                .filter(|e| e.kind != scan::SourceKind::Dir)
                .filter(|e| !skipped.contains(e.rel.as_str()))
                .filter(|e| !res.not_synced.iter().any(|n| names::is_within(&e.rel, n)))
                .map(|e| IndexEntry {
                    rel: e.rel.clone(),
                    size: e.size,
                    mtime_ns: e.mtime_ns,
                })
                .collect();
            if !res.cancelled {
                index = Some((j.target.id.clone(), entries));
            }
        }
        finish_job(&mut rep, t0);
        ui.event(&Event::TargetDone(Box::new(rep.clone())));
        (rep, index)
    };
    let mut lanes: Vec<(TargetKind, Vec<&mut Prepared<'_>>)> = Vec::new();
    for j in &mut jobs {
        match lanes.iter_mut().find(|(k, _)| *k == j.target.kind) {
            Some((_, lane)) => lane.push(j),
            None => lanes.push((j.target.kind, vec![j])),
        }
    }
    let mut done: Vec<(JobReport, Option<IndexUpdate>)> = if lanes.len() <= 1 {
        lanes.into_iter().flat_map(|(_, lane)| lane).map(exec_job).collect()
    } else {
        std::thread::scope(|s| {
            let handles: Vec<_> = lanes
                .into_iter()
                .map(|(_, lane)| s.spawn(|| lane.into_iter().map(exec_job).collect::<Vec<_>>()))
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .collect()
        })
    };
    done.sort_by_key(|(r, _)| r.job);
    let mut reports: Vec<JobReport> = Vec::with_capacity(done.len());
    for (rep, index) in done {
        if let Some((target, entries)) = index
            && let Err(e) = state.index_replace(&target, &entries)
        {
            tracing::warn!("index update failed: {e}");
        }
        reports.push(rep);
    }
    if run_cancelled.load(Ordering::SeqCst) {
        cancelled = true;
    }

    // ---- Record ----
    let exit = RunReport::compute_exit(&reports, cancelled || cancel.is_cancelled());
    let mut summary = Summary::default();
    for r in &reports {
        match r.status {
            JobStatus::Ok => summary.ok += 1,
            JobStatus::DeletesSkipped => summary.deletions_skipped += 1,
            s if s.is_skip() => summary.skipped += 1,
            JobStatus::Cancelled => {}
            _ => summary.failed += 1,
        }
        summary.files += r.copied + r.updated;
        summary.bytes += r.bytes;
        summary.trashed += r.trashed;
    }
    summary.duration_ms = started.elapsed().as_millis() as u64;
    for r in &reports {
        let row = JobRow {
            run_id,
            source_id: r.source_id.clone(),
            target_id: r.target_id.clone(),
            source_name: r.source.clone(),
            target_kind: r.kind.as_str().into(),
            status: r.status.as_str().into(),
            files_copied: r.copied,
            bytes_copied: r.bytes,
            files_updated: r.updated,
            files_trashed: r.trashed,
            files_skipped: r.skipped,
            files_failed: r.failed,
            excluded: r.excluded,
            duration_ms: r.duration_ms,
            error: r.message.clone(),
            ..JobRow::default()
        };
        state.record_job(run_id, &row)?;
        let ts = now_rfc3339();
        let events: Vec<EventRow> = r
            .issues
            .iter()
            .map(|i| EventRow {
                ts: ts.clone(),
                level: i.level.into(),
                source_id: Some(r.source_id.clone()),
                target_id: Some(r.target_id.clone()),
                kind: i.kind.clone(),
                rel_path: i.path.clone(),
                message: Some(i.message.clone()),
            })
            .collect();
        state.record_events(run_id, &events)?;
    }
    let status = if cancelled {
        "cancelled"
    } else {
        match exit {
            ExitCode::Ok => "ok",
            ExitCode::SafetyGuard => "guarded",
            ExitCode::Partial => "partial",
            _ => "failed",
        }
    };
    state.finish_run(run_id, status, exit.code())?;

    for r in &mut reports {
        r.issues_total = r.issues.len() as u64;
        r.issues.truncate(REPORT_ISSUES);
    }
    let report = RunReport {
        version: crate::VERSION,
        run_id: Some(run_id),
        dry_run: req.dry_run,
        scope: req.selection.scope().into(),
        exit_code: exit.code(),
        deletes_confirmed: confirmed,
        summary,
        sources: psources
            .iter()
            .map(|p| SourceReport {
                source: p.source.name.clone(),
                source_id: p.source.id.clone(),
                path: p.source.path.display().to_string(),
                files: p.scan.as_ref().map_or(0, |s| s.files),
                bytes: p.scan.as_ref().map_or(0, |s| s.bytes),
                excluded: p.scan.as_ref().map_or(0, |s| s.excluded_count),
                skipped: p.scan.as_ref().map_or(0, |s| s.skipped.len() as u64),
                guard: p.guard.clone(),
                locked_by: p.locked_by.clone(),
            })
            .collect(),
        targets: reports,
        cancelled: cancelled || cancel.is_cancelled(),
    };
    for j in &report.targets {
        tracing::info!(
            run = run_id,
            source = %j.source,
            target = %j.target_id,
            kind = j.kind.as_str(),
            status = j.status.as_str(),
            copied = j.copied,
            updated = j.updated,
            trashed = j.trashed,
            failed = j.failed,
            bytes = j.bytes,
            ms = j.duration_ms,
            "job finished"
        );
    }
    tracing::info!(
        run = run_id,
        exit = exit.code(),
        dry_run = req.dry_run,
        files = summary.files,
        bytes = summary.bytes,
        failed = summary.failed,
        ms = summary.duration_ms,
        cancelled = report.cancelled,
        "run finished"
    );
    ui.event(&Event::RunFinished {
        exit_code: exit.code(),
        summary: report.summary,
    });
    Ok(report)
}

fn caps_concurrency(b: &dyn Backend, setting: u32) -> usize {
    let c = b.capabilities().max_concurrency.map_or(setting, |m| setting.min(m));
    c.max(1) as usize
}

fn finish_job(rep: &mut JobReport, t0: Instant) {
    rep.duration_ms = t0.elapsed().as_millis() as u64;
}

fn blocked_job<'a>(job: usize, source_idx: usize, t: &'a Target, why: (JobStatus, String)) -> Prepared<'a> {
    Prepared {
        job,
        source_idx,
        target: t,
        backend: None,
        location: t.path.clone(),
        blocked: Some(why),
        plan: Plan::default(),
        root_exists: false,
        marker_ok: false,
        claimed: false,
        partials: Vec::new(),
        trip: None,
        index_count: 0,
        issues: Vec::new(),
    }
}

/// How long a run waits for another run on this machine that is setting up
/// the same destination folder.
const MARKER_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Create the destination folder if needed and make sure it carries a marker
/// this job may use, writing one when needed.
///
/// Safe against other runs: under a per-folder lock (same machine), the
/// marker is read again just before writing (another run may have claimed the
/// folder since planning) and read back afterwards (a run on another machine
/// may have written at the same moment). File sources all write the same
/// shared marker, so concurrent writes of it cannot lose anything.
fn claim_folder(
    backend: &dyn Backend,
    locks: &LockDir,
    holder: &str,
    src: &Source,
    target: &Target,
    config: &Config,
    adopt: bool,
) -> Result<(), String> {
    let _guard = match locks.lock_marker(&backend.location(), holder, MARKER_LOCK_WAIT) {
        Ok(TryLock::Acquired(g)) => Some(g),
        Ok(TryLock::Held(h)) => {
            return Err(format!(
                "another Rustash run is setting up this destination folder ({}); try again",
                h.unwrap_or_else(|| "another Rustash process".into())
            ));
        }
        Err(e) => {
            tracing::warn!("cannot lock the destination marker: {e}; continuing without lock");
            None
        }
    };
    let err = |e: crate::backend::BackendError| e.to_string();
    if !backend.root_exists().map_err(err)? {
        backend.create_root().map_err(err)?;
    }
    let write = match backend.read_marker().map_err(err)? {
        None => true,
        Some(m) => match marker::check(&m, src, target, config) {
            Verdict::Ours => false,
            Verdict::Join => true,
            Verdict::Foreign(_) if adopt => true,
            Verdict::Foreign(j) => {
                return Err(format!(
                    "another Rustash job ({j}) claimed this destination folder while this run was planning; \
                     nothing was changed"
                ));
            }
            Verdict::Refuse(msg) => return Err(msg),
        },
    };
    if write {
        backend.write_marker(&marker::contents(src, target)).map_err(err)?;
        let back = backend.read_marker().map_err(err)?.unwrap_or_default();
        match marker::check(&back, src, target, config) {
            Verdict::Ours => {}
            Verdict::Refuse(msg) => return Err(msg),
            _ => {
                return Err(
                    "another Rustash run wrote this destination folder's marker at the same time; nothing was \
                     changed. Run again"
                        .into(),
                );
            }
        }
    }
    Ok(())
}

/// The part of a target listing a file source manages: the entry with the
/// file's own name (by the target's matching rules), and nothing else. Errors
/// if a folder by that name is in the way (it is not replaced).
fn file_source_scope(listing: Listing, src: &Source, present: bool, ci: bool) -> Result<Listing, String> {
    let name = src.path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    // Leftover temp files of interrupted copies of this file only.
    let part_prefix = format!(".{name}{}", crate::backend::PART_INFIX);
    let partials: Vec<String> = listing
        .partials
        .into_iter()
        .filter(|p| !name.is_empty() && p.starts_with(&part_prefix))
        .collect();
    if !present || name.is_empty() {
        return Ok(Listing {
            partials,
            ..Listing::default()
        });
    }
    let key = names::match_key(name, ci);
    let mut entries = Vec::new();
    for e in listing.entries {
        if names::match_key(&e.rel, ci) != key {
            continue;
        }
        if e.kind == EntryKind::Dir {
            return Err(format!(
                "a folder named {:?} is at the destination; Rustash does not replace it with the file. \
                 Move or rename it, then run again",
                e.rel
            ));
        }
        entries.push(e);
    }
    let errors = listing
        .errors
        .into_iter()
        .filter(|(rel, _)| names::match_key(rel, ci) == key)
        .collect();
    Ok(Listing {
        entries,
        errors,
        partials,
    })
}

/// Files of a target listing that are excluded by a source's rules now
/// (for the preview's "N files at the target are now excluded"), split into
/// (kept: matched by an exclusion rule, left in place; trashed: unchecked in
/// the "What to back up" tree, moved to the trash on the next run).
pub fn excluded_at_target(listing: &Listing, matcher: &ExcludeMatcher) -> (Vec<String>, Vec<String>) {
    let mut kept = Vec::new();
    let mut trashed = Vec::new();
    for e in listing.entries.iter().filter(|e| e.kind != EntryKind::Dir) {
        if let Some(r) = matcher.check_with_parents(&e.rel, false) {
            if matcher.is_deselection(&r) {
                trashed.push(e.rel.clone());
            } else {
                kept.push(e.rel.clone());
            }
        }
    }
    (kept, trashed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_roundtrip() {
        let s = Source {
            id: "src_1".into(),
            name: "Docs \"x\"".into(),
            path: "/x".into(),
            paths: Vec::new(),
            kind: Default::default(),
            include_in_run_all: true,
            exclude: Default::default(),
            deselected: Default::default(),
            targets: vec![],
            safety: None,
        };
        let t = Target {
            id: "tgt_1".into(),
            kind: TargetKind::Local,
            path: "/y".into(),
        };
        assert_eq!(marker_job(&marker_contents(&s, &t)), Some("src_1/tgt_1"));
        assert_eq!(marker_job("nothing"), None);
    }

    #[test]
    fn deletion_limit_rules() {
        // count rule always applies
        assert!(deletion_limit_trip(1001, 100_000, 1000, 25));
        assert!(!deletion_limit_trip(1000, 100_000, 1000, 25));
        // percent rule above the small-folder floor
        assert!(deletion_limit_trip(26, 100, 1000, 25));
        assert!(!deletion_limit_trip(25, 100, 1000, 25));
        assert!(!deletion_limit_trip(2, 3, 1000, 25), "tiny folders do not prompt");
        assert!(deletion_limit_trip(11, 11, 1000, 25));
        assert!(!deletion_limit_trip(11, 0, 1000, 25));
    }
}
