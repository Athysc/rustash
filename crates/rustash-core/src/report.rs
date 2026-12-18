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

/// Phases of a job reported by [`Event::JobPhase`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPhase {
    /// Checking the destination is reachable (and signed in).
    Connecting,
    /// Reading what the destination already holds.
    Listing,
    /// Creating the job folder and marker, cleaning up leftovers, pruning the trash.
    Preparing,
    /// Creating the folder tree before any file is copied; where uploads
    /// create their own parent folders (iCloud, Google Drive), only the
    /// empty folders, after the files.
    Folders,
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
    /// What a job is doing between the bigger milestones. Slow destinations
    /// (iCloud: ≈10 s per folder) can spend minutes in one of these phases
    /// without any file finishing, so front-ends say what is going on.
    JobPhase {
        job: usize,
        source: String,
        kind: TargetKind,
        location: String,
        phase: JobPhase,
        /// Items in this phase (folders to create), when known.
        #[serde(skip_serializing_if = "Option::is_none")]
        count: Option<u64>,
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

/// A short desktop-notification text for a finished run (GUI notifications
/// and `rustash run --notify`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// `false` when the user should look (failures, sign-in, guards).
    pub ok: bool,
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl RunReport {
    /// Notification title and body (plain text, no secrets or full paths).
    pub fn notice(&self) -> Notice {
        let what = if self.dry_run { "Dry run" } else { "Backup" };
        let sign_in: Vec<&JobReport> = self
            .targets
            .iter()
            .filter(|j| j.status == JobStatus::SignInNeeded)
            .collect();
        let problems: Vec<&JobReport> = self
            .targets
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Partial
                        | JobStatus::Unavailable
                        | JobStatus::Guarded
                        | JobStatus::DeletesSkipped
                        | JobStatus::Locked
                )
            })
            .collect();
        let job_line = |j: &JobReport| {
            let why = match j.status {
                JobStatus::Partial => plural(j.failed, "file failed", "files failed"),
                JobStatus::Unavailable => "not reachable".into(),
                JobStatus::Guarded => "stopped by a safety check".into(),
                JobStatus::DeletesSkipped => "deletions skipped (not confirmed)".into(),
                JobStatus::Locked => "busy in another run".into(),
                JobStatus::SignInNeeded => "sign in again".into(),
                _ => "failed".into(),
            };
            format!("{} → {}: {why}", j.source, j.kind.display_name())
        };
        let s = &self.summary;
        let mut counts = vec![plural(s.files, "file", "files") + if self.dry_run { " to copy" } else { " copied" }];
        if s.trashed > 0 {
            counts.push(format!(
                "{} {}",
                s.trashed,
                if self.dry_run { "to trash" } else { "moved to trash" }
            ));
        }
        let counts = counts.join(", ");
        let (title, body, ok) = if self.cancelled {
            (format!("{what} cancelled"), counts, false)
        } else if !sign_in.is_empty() {
            let mut names: Vec<&str> = sign_in.iter().map(|j| j.kind.display_name()).collect();
            names.dedup();
            (
                format!("{what}: sign-in needed"),
                format!(
                    "{} needs you to sign in again. Open Rustash → Accounts.",
                    names.join(", ")
                ),
                false,
            )
        } else if !problems.is_empty() {
            let mut lines: Vec<String> = problems.iter().take(2).map(|j| job_line(j)).collect();
            if problems.len() > 2 {
                lines.push(format!("and {} more", problems.len() - 2));
            }
            let title = if self.exit_code == ExitCode::Partial.code() || self.targets.iter().any(|j| j.status.ran()) {
                format!("{what} finished with problems")
            } else {
                format!("{what} failed")
            };
            (title, lines.join("\n"), false)
        } else {
            (format!("{what} finished"), counts, true)
        };
        Notice { title, body, ok }
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    fn job(status: JobStatus, kind: TargetKind) -> JobReport {
        JobReport {
            job: 0,
            source: "Photos".into(),
            source_id: "s".into(),
            target_id: "t".into(),
            kind,
            location: "/x".into(),
            status,
            copied: 3,
            updated: 0,
            trashed: 0,
            bytes: 10,
            skipped: 0,
            failed: 2,
            excluded: 0,
            duration_ms: 1,
            planned: None,
            deletions: None,
            message: None,
            issues: Vec::new(),
            issues_total: 0,
        }
    }

    fn report(jobs: Vec<JobReport>, dry: bool) -> RunReport {
        let exit = RunReport::compute_exit(&jobs, false);
        RunReport {
            version: "0",
            run_id: Some(1),
            dry_run: dry,
            scope: "run_all".into(),
            exit_code: exit.code(),
            deletes_confirmed: None,
            summary: Summary {
                files: 3,
                trashed: 1,
                ..Summary::default()
            },
            sources: Vec::new(),
            targets: jobs,
            cancelled: false,
        }
    }

    #[test]
    fn ok_run() {
        let n = report(vec![job(JobStatus::Ok, TargetKind::Local)], false).notice();
        assert!(n.ok);
        assert_eq!(n.title, "Backup finished");
        assert_eq!(n.body, "3 files copied, 1 moved to trash");
        let d = report(vec![job(JobStatus::Ok, TargetKind::Local)], true).notice();
        assert_eq!(d.title, "Dry run finished");
        assert_eq!(d.body, "3 files to copy, 1 to trash");
    }

    #[test]
    fn problems_and_sign_in() {
        let n = report(vec![job(JobStatus::Partial, TargetKind::Onedrive)], false).notice();
        assert!(!n.ok);
        assert_eq!(n.title, "Backup finished with problems");
        assert_eq!(n.body, "Photos → OneDrive: 2 files failed");
        let n = report(vec![job(JobStatus::SignInNeeded, TargetKind::Gdrive)], false).notice();
        assert_eq!(n.title, "Backup: sign-in needed");
        assert!(n.body.starts_with("Google Drive needs you to sign in again"));
        let n = report(vec![job(JobStatus::Unavailable, TargetKind::Local)], false).notice();
        assert_eq!(n.title, "Backup failed");
    }
}
