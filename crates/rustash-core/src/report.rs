//! Events and reports shared by every front-end (plan §4.3).
//!
//! The engine emits [`Event`]s while it works; the CLI renders them as
//! progress bars or ndjson, the GUI forwards them over a Tauri channel. The
//! final [`RunReport`] is what `--output json` prints and what history stores.

use crate::exit::ExitCode;
use crate::model::TargetKind;
use crate::plan::PlanStats;
use serde::Serialize;

/// Outcome of one (source, target) job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Done (or, in a dry run, planned) without failures.
    Ok,
    /// Some files failed.
    Partial,
    /// The job could not complete (target error).
    Failed,
    /// Provider disabled in Settings (not a failure).
    SkippedDisabled,
    /// This build has no backend for the kind yet.
    NotSupported,
    /// Target not reachable (drive not mounted).
    Unavailable,
    /// Sign-in needed.
    SignInNeeded,
    /// Safety guard: source missing/empty, or target folder not Rustash's.
    Guarded,
    /// Deletion limit hit and not confirmed: copies done, deletes skipped.
    DeletesSkipped,
    /// Another run holds the source lock.
    Locked,
    Cancelled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::SkippedDisabled => "skipped_disabled",
            Self::NotSupported => "not_supported",
            Self::Unavailable => "unavailable",
            Self::SignInNeeded => "sign_in_needed",
            Self::Guarded => "guarded",
            Self::DeletesSkipped => "deletes_skipped",
            Self::Locked => "locked",
            Self::Cancelled => "cancelled",
        }
    }

    /// Did the job do (or plan) its work?
    pub fn ran(self) -> bool {
        matches!(self, Self::Ok | Self::Partial | Self::Failed | Self::DeletesSkipped)
    }

    /// Skipped on purpose (counted as "skipped" in summaries).
    pub fn is_skip(self) -> bool {
        matches!(self, Self::SkippedDisabled | Self::NotSupported)
    }

    /// Exit-code contribution (combined with [`ExitCode::combine`]).
    /// `Unavailable` contributes 6 only when nothing ran; see [`RunReport::exit_code`].
    pub fn exit_code(self, anything_ran: bool) -> ExitCode {
        match self {
            Self::Ok | Self::SkippedDisabled | Self::NotSupported => ExitCode::Ok,
            Self::Partial | Self::Failed => ExitCode::Partial,
            Self::SignInNeeded => ExitCode::SignInNeeded,
            Self::Guarded | Self::DeletesSkipped => ExitCode::SafetyGuard,
            Self::Locked => ExitCode::Locked,
            Self::Cancelled => ExitCode::Interrupted,
            Self::Unavailable if anything_ran => ExitCode::Partial,
            Self::Unavailable => ExitCode::NothingRan,
        }
    }
}

/// Why a job needs the run-level confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TripReason {
    /// More files to trash than the deletion limit allows.
    DeletionLimit {
        files: u64,
        target_files: u64,
        max_count: u64,
        max_percent: u8,
    },
    /// The target folder is not empty and has no `.rustash-job` marker.
    UnmarkedTarget { entries: u64 },
    /// The target folder's marker belongs to another job.
    ForeignMarker { marker: String },
}

impl TripReason {
    /// One-line description.
    pub fn describe(&self) -> String {
        match self {
            Self::DeletionLimit {
                files, target_files, ..
            } => {
                let pct = if *target_files > 0 {
                    format!(" ({}% of target)", files * 100 / target_files)
                } else {
                    String::new()
                };
                format!("{files} files to trash{pct}")
            }
            Self::UnmarkedTarget { entries } => {
                format!("target folder holds {entries} entries not created by Rustash (they would be mirrored over)")
            }
            Self::ForeignMarker { marker } => format!("target folder belongs to another Rustash job ({marker})"),
        }
    }
}

/// A job awaiting the single confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrippedJob {
    pub job: usize,
    pub source: String,
    pub target: String,
    pub kind: TargetKind,
    pub location: String,
    pub reason: TripReason,
}

/// A per-file problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    /// `copy_failed`, `changed_during_backup`, `case_conflict`, `name_invalid`, ...
    pub kind: String,
    pub path: Option<String>,
    pub message: String,
    /// `warn` or `error`.
    pub level: &'static str,
}

/// Result of one job.
#[derive(Debug, Clone, Serialize)]
pub struct JobReport {
    pub job: usize,
    pub source: String,
    pub source_id: String,
    pub target_id: String,
    pub kind: TargetKind,
    pub location: String,
    pub status: JobStatus,
    pub copied: u64,
    pub updated: u64,
    pub trashed: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub failed: u64,
    pub excluded: u64,
    pub duration_ms: u64,
    /// The plan (dry runs and real runs alike).
    pub planned: Option<PlanStats>,
    /// Set when the deletion limit tripped and was not confirmed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deletions: Option<&'static str>,
    /// Why the job did not run or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// First problems (capped); all are stored in history.
    pub issues: Vec<Issue>,
    #[serde(skip)]
    pub issues_total: u64,
}

/// Per-source scan summary.
#[derive(Debug, Clone, Serialize)]
pub struct SourceReport {
    pub source: String,
    pub source_id: String,
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    pub excluded: u64,
    pub skipped: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guard: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked_by: Option<String>,
}

/// Totals.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Summary {
    pub ok: u64,
    pub skipped: u64,
    pub deletions_skipped: u64,
    pub failed: u64,
    pub files: u64,
    pub bytes: u64,
    pub trashed: u64,
    pub duration_ms: u64,
}

/// Result of `rustash run`.
#[derive(Debug, Clone, Serialize)]
pub struct RunReport {
    pub version: &'static str,
    pub run_id: Option<i64>,
    pub dry_run: bool,
    pub scope: String,
    pub exit_code: u8,
    /// `None` = not asked; `Some(true)` confirmed (prompt or `--yes`).
    pub deletes_confirmed: Option<bool>,
    pub summary: Summary,
    pub sources: Vec<SourceReport>,
    pub targets: Vec<JobReport>,
    pub cancelled: bool,
}

impl RunReport {
    /// Exit code per plan §4.4 from the job statuses.
    pub fn compute_exit(jobs: &[JobReport], cancelled: bool) -> ExitCode {
        let anything_ran = jobs.iter().any(|j| j.status.ran());
        let mut code = ExitCode::combine_all(jobs.iter().map(|j| j.status.exit_code(anything_ran)));
        if !anything_ran
            && !jobs.is_empty()
            && jobs.iter().all(|j| {
                matches!(
                    j.status,
                    JobStatus::Unavailable | JobStatus::SkippedDisabled | JobStatus::NotSupported
                )
            })
        {
            code = code.combine(ExitCode::NothingRan);
        }
        if cancelled {
            code = code.combine(ExitCode::Interrupted);
        }
        code
    }
}

/// Engine events, in order. Serialised as ndjson with an `event` tag.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    RunStarted {
        run_id: Option<i64>,
        dry_run: bool,
        scope: String,
        sources: usize,
        configured: usize,
    },
    ScanStarted {
        source: String,
        path: String,
    },
    ScanProgress {
        source: String,
        files: u64,
        bytes: u64,
    },
    SourceScanned {
        source: String,
        path: String,
        files: u64,
        bytes: u64,
        excluded: u64,
        skipped: u64,
    },
    SourceLocked {
        source: String,
        holder: String,
    },
    SourceGuarded {
        source: String,
        reason: String,
    },
    JobPlanned {
        job: usize,
        source: String,
        target: String,
        kind: TargetKind,
        location: String,
        stats: PlanStats,
        #[serde(skip_serializing_if = "Option::is_none")]
        tripped: Option<TripReason>,
    },
    JobSkipped {
        job: usize,
        source: String,
        target: String,
        kind: TargetKind,
        location: String,
        status: JobStatus,
        reason: String,
    },
    ConfirmationRequired {
        jobs: Vec<TrippedJob>,
    },
    ConfirmationAnswered {
        confirmed: bool,
        /// `prompt`, `flag` (--yes) or `non_interactive`.
        how: &'static str,
    },
    JobStarted {
        job: usize,
        files: u64,
        bytes: u64,
    },
    Progress {
        job: usize,
        files_done: u64,
        bytes_done: u64,
    },
    /// Trash moves (or deletions) begin; on slow destinations (iCloud:
    /// ≈10 s per move) front-ends show this phase separately.
    TrashStarted {
        job: usize,
        /// Planned moves (a whole deleted folder is one move).
        items: u64,
        /// Files they contain.
        files: u64,
    },
    FileDone {
        job: usize,
        /// `copy`, `update`, `set_meta`, `symlink`, `mkdir`, `rename`, `trash`, `delete`.
        action: &'static str,
        path: String,
        bytes: u64,
    },
    Warning {
        #[serde(skip_serializing_if = "Option::is_none")]
        job: Option<usize>,
        source: String,
        #[serde(flatten)]
        issue: Issue,
    },
    TargetDone(Box<JobReport>),
    RunFinished {
        exit_code: u8,
        summary: Summary,
    },
}

/// Front-end hooks.
pub trait RunUi: Sync {
    /// Called for every event, possibly from worker threads.
    fn event(&self, e: &Event);

    /// Ask the single per-run deletion question. Return `None` when nobody
    /// can be asked (non-interactive), which counts as "no".
    fn confirm_deletions(&self, jobs: &[TrippedJob]) -> Option<bool>;

    /// The full plan of a job, right after its `JobPlanned` event. The GUI
    /// uses it to show sample paths in the dry-run preview and the deletion
    /// dialog; the default ignores it.
    fn job_plan(&self, _job: usize, _plan: &crate::plan::Plan) {}
}

/// A UI that ignores events and never confirms (tests, GUI watchers).
pub struct NullUi;

impl RunUi for NullUi {
    fn event(&self, _e: &Event) {}
    fn confirm_deletions(&self, _jobs: &[TrippedJob]) -> Option<bool> {
        None
    }
}
