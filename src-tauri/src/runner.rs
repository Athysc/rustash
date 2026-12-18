//! Runs started from the GUI: the engine works on its own thread, its events
//! stream to the window (a Tauri channel in the app, a closure in tests), the
//! single deletion question (D5) waits for the dialog's answer, and Cancel
//! sets the engine's cancellation flag.
//!
//! Locking is the engine's: a source the CLI is running is reported as
//! `locked` and left alone, and the CLI sees the GUI's lock the same way.

use crate::dto::RunSelection;
use crate::service::{Ctx, GResult, GuiError};
use rustash_core::cancel::Cancel;
use rustash_core::engine::{self, RunEnv, RunRequest, Selection, Trigger};
use rustash_core::model::TargetKind;
use rustash_core::plan::{Op, Plan};
use rustash_core::report::{Event, RunReport, RunUi, TrippedJob};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Sample paths shown per operation kind.
pub const SAMPLE: usize = 12;
/// Engine `warning` events forwarded per run (all are stored in history).
const MAX_WARNINGS: usize = 200;
/// Minimum time between progress messages per job.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// No engine event for this long: tell the window the run looks stuck.
/// iCloud folder creation (≈10 s per folder, several in parallel) and
/// uploads report well within it; a long silence means a destination is not
/// answering (or a single very long listing).
pub const STALL_AFTER: Duration = Duration::from_secs(30);
/// While stalled, repeat the `stalled` message this often (fresh details).
const STALL_REPEAT: Duration = Duration::from_secs(5);
/// Watchdog tick.
const TICK: Duration = Duration::from_secs(1);

/// What the window receives. Engine events keep the CLI's ndjson shape.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum GuiEvent {
    /// An engine event (everything except per-file progress).
    Engine { event: Event },
    /// Throttled per-job progress with the file being worked on.
    #[serde(rename_all = "camelCase")]
    Progress {
        job: usize,
        files_done: u64,
        bytes_done: u64,
        /// Folders created so far (slow destinations create them first).
        folders_done: u64,
        current: Option<String>,
    },
    /// Nothing has happened for `idle_secs` (≥ [`STALL_AFTER`]). Not an
    /// error: the run goes on and the user may cancel. `detail` says what
    /// the destination reported meanwhile (throttling, rclone's log).
    #[serde(rename_all = "camelCase")]
    Stalled {
        job: Option<usize>,
        idle_secs: u64,
        detail: Vec<String>,
    },
    /// Sample paths from a job's plan (dry-run preview, deletion dialog).
    #[serde(rename_all = "camelCase")]
    PlanSample {
        job: usize,
        copy: Vec<String>,
        update: Vec<String>,
        trash: Vec<String>,
    },
    /// The run ended; same document as `rustash run --output json`.
    Finished { report: Box<RunReport> },
    /// The run could not start (config error, nothing selected, ...).
    Failed { message: String },
}

pub type Sink = Arc<dyn Fn(GuiEvent) + Send + Sync>;

#[derive(Default)]
struct JobProgress {
    files: u64,
    bytes: u64,
    folders: u64,
    current: Option<String>,
    last_emit: Option<Instant>,
    /// Changed since the last message (a throttled update is still owed).
    dirty: bool,
}

/// What the watchdog knows about the run's latest activity.
struct Activity {
    last: Instant,
    /// The job worked on most recently, and its destination kind.
    job: Option<usize>,
    kind: Option<TargetKind>,
    /// Waiting for the deletion question: silence is expected.
    confirming: bool,
    last_stall: Option<Instant>,
    /// Jobs at work and their latest activity. Destination types run side
    /// by side, so one stuck destination is reported even while another
    /// keeps the run busy. Only executing jobs (from "preparing" on) count;
    /// a job leaves when done.
    busy: HashMap<usize, Instant>,
    /// When each busy job's stall was last reported.
    job_stalls: HashMap<usize, Instant>,
    /// rclone's log/error mark at the latest activity (iCloud details).
    icloud_mark: Option<rustash_backends::cloud::icloud::IcloudMark>,
    marked: Option<Instant>,
}

/// [`RunUi`] for the GUI.
pub struct GuiUi {
    sink: Sink,
    answers: Mutex<Receiver<bool>>,
    cancel: Cancel,
    jobs: Mutex<HashMap<usize, JobProgress>>,
    warnings: Mutex<usize>,
    run_id: Arc<Mutex<Option<i64>>>,
    activity: Mutex<Activity>,
    kinds: Mutex<HashMap<usize, TargetKind>>,
    stall_after: Duration,
}

impl GuiUi {
    fn new(sink: Sink, answers: Receiver<bool>, cancel: Cancel, run_id: Arc<Mutex<Option<i64>>>) -> Self {
        Self {
            sink,
            answers: Mutex::new(answers),
            cancel,
            jobs: Mutex::new(HashMap::new()),
            warnings: Mutex::new(0),
            run_id,
            activity: Mutex::new(Activity {
                last: Instant::now(),
                job: None,
                kind: None,
                confirming: false,
                last_stall: None,
                busy: HashMap::new(),
                job_stalls: HashMap::new(),
                icloud_mark: None,
                marked: None,
            }),
            kinds: Mutex::new(HashMap::new()),
            stall_after: STALL_AFTER,
        }
    }

    fn flush(&self, job: usize, force: bool) {
        let msg = {
            let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
            let p = jobs.entry(job).or_default();
            let due = p.last_emit.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY);
            if !(force || due) {
                p.dirty = true;
                return;
            }
            p.last_emit = Some(Instant::now());
            p.dirty = false;
            GuiEvent::Progress {
                job,
                files_done: p.files,
                bytes_done: p.bytes,
                folders_done: p.folders,
                current: p.current.clone(),
            }
        };
        (self.sink)(msg);
    }

    /// Something happened (for `job`, if known; `at_work`: the job is
    /// working, not just planned or finished).
    fn touch(&self, job: Option<usize>, at_work: bool) {
        let kind = job.and_then(|j| self.kinds.lock().unwrap_or_else(|p| p.into_inner()).get(&j).copied());
        let mut a = self.activity.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        a.last = now;
        a.last_stall = None;
        if let Some(j) = job {
            a.job = job;
            a.kind = kind;
            a.job_stalls.remove(&j);
            if at_work {
                a.busy.insert(j, now);
            } else {
                a.busy.remove(&j);
            }
        }
    }

    /// Watchdog tick (about once a second): send throttled progress that is
    /// still owed, and report a stall when nothing happened for a while.
    fn tick(&self, cloud: Option<&rustash_backends::Cloud>) {
        let owed: Vec<usize> = self
            .jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, p)| p.dirty)
            .map(|(j, _)| *j)
            .collect();
        for j in owed {
            self.flush(j, false);
        }

        let mut a = self.activity.lock().unwrap_or_else(|p| p.into_inner());
        // The job quiet the longest; with none at work, the run as a whole.
        let quietest = a.busy.iter().min_by_key(|(_, t)| **t).map(|(j, t)| (*j, *t));
        let (job, since, kind) = match quietest {
            Some((j, t)) => (
                Some(j),
                t,
                self.kinds.lock().unwrap_or_else(|p| p.into_inner()).get(&j).copied(),
            ),
            None => (a.job, a.last, a.kind),
        };
        let icloud = kind == Some(TargetKind::Icloud);
        // Remember where rclone's log stood at the latest activity, so a
        // stall shows only what rclone said since.
        if icloud && a.marked != Some(since) {
            a.marked = Some(since);
            a.icloud_mark = cloud.map(|c| c.icloud_mark());
        }
        let idle = since.elapsed();
        let reported = match quietest {
            Some((j, _)) => a.job_stalls.get(&j).copied(),
            None => a.last_stall,
        };
        if a.confirming || idle < self.stall_after || reported.is_some_and(|t| t.elapsed() < STALL_REPEAT) {
            return;
        }
        match quietest {
            Some((j, _)) => {
                a.job_stalls.insert(j, Instant::now());
            }
            None => a.last_stall = Some(Instant::now()),
        }
        let mark = a.icloud_mark;
        drop(a);
        let mut detail = Vec::new();
        if let Some(n) = rustash_core::activity::latest_since(since) {
            detail.push(n);
        }
        if icloud && let Some(c) = cloud {
            detail.extend(c.icloud_status(mark.unwrap_or_default()));
        }
        (self.sink)(GuiEvent::Stalled {
            job,
            idle_secs: idle.as_secs(),
            detail,
        });
    }
}

impl RunUi for GuiUi {
    fn event(&self, e: &Event) {
        let (job, at_work) = match e {
            Event::JobPhase { job, kind, phase, .. } => {
                self.kinds.lock().unwrap_or_else(|p| p.into_inner()).insert(*job, *kind);
                // Connecting and listing belong to planning, one job after
                // another: the run-wide silence covers those.
                let executing = !matches!(
                    phase,
                    rustash_core::report::JobPhase::Connecting | rustash_core::report::JobPhase::Listing
                );
                (Some(*job), executing)
            }
            Event::JobPlanned { job, kind, .. } | Event::JobSkipped { job, kind, .. } => {
                self.kinds.lock().unwrap_or_else(|p| p.into_inner()).insert(*job, *kind);
                (Some(*job), false)
            }
            Event::JobStarted { job, .. }
            | Event::Progress { job, .. }
            | Event::FileDone { job, .. }
            | Event::TrashStarted { job, .. } => (Some(*job), true),
            Event::TargetDone(r) => (Some(r.job), false),
            _ => (None, false),
        };
        self.touch(job, at_work);
        match e {
            Event::ConfirmationRequired { .. } => {
                self.activity.lock().unwrap_or_else(|p| p.into_inner()).confirming = true;
            }
            Event::ConfirmationAnswered { .. } => {
                self.activity.lock().unwrap_or_else(|p| p.into_inner()).confirming = false;
            }
            _ => {}
        }
        match e {
            Event::RunStarted { run_id, .. } => {
                *self.run_id.lock().unwrap_or_else(|p| p.into_inner()) = *run_id;
            }
            Event::Progress {
                job,
                files_done,
                bytes_done,
            } => {
                {
                    let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
                    let p = jobs.entry(*job).or_default();
                    p.files = p.files.max(*files_done);
                    p.bytes = p.bytes.max(*bytes_done);
                }
                self.flush(*job, false);
                return;
            }
            Event::FileDone { job, path, action, .. } => {
                {
                    let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
                    let p = jobs.entry(*job).or_default();
                    p.current = Some(path.clone());
                    if *action == "mkdir" {
                        p.folders += 1;
                    }
                }
                // Folder creation sends no `progress` of its own.
                self.flush(*job, false);
                return;
            }
            Event::TargetDone(r) => self.flush(r.job, true),
            Event::Warning { .. } => {
                let mut n = self.warnings.lock().unwrap_or_else(|p| p.into_inner());
                *n += 1;
                if *n > MAX_WARNINGS {
                    return;
                }
            }
            _ => {}
        }
        (self.sink)(GuiEvent::Engine { event: e.clone() });
    }

    fn confirm_deletions(&self, _jobs: &[TrippedJob]) -> Option<bool> {
        // The `confirmation_required` event has already reached the window.
        let rx = self.answers.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if self.cancel.is_cancelled() {
                return Some(false);
            }
            match rx.recv_timeout(Duration::from_millis(150)) {
                Ok(a) => return Some(a),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Some(false),
            }
        }
    }

    fn job_plan(&self, job: usize, plan: &Plan) {
        let (mut copy, mut update, mut trash) = (Vec::new(), Vec::new(), Vec::new());
        for op in &plan.ops {
            let (list, path) = match op {
                Op::Copy { path, .. } => (&mut copy, path),
                Op::Update { path, .. } => (&mut update, path),
                Op::Trash {
                    path,
                    is_dir,
                    unchecked,
                    ..
                } => {
                    if trash.len() < SAMPLE {
                        let p = if *is_dir { format!("{path}/") } else { path.clone() };
                        // Say why when it is still in the source.
                        trash.push(if *unchecked { format!("{p} (unchecked)") } else { p });
                    }
                    continue;
                }
                Op::Displace { path, .. } => (&mut trash, path),
                _ => continue,
            };
            if list.len() < SAMPLE {
                list.push(path.clone());
            }
        }
        (self.sink)(GuiEvent::PlanSample {
            job,
            copy,
            update,
            trash,
        });
    }
}

struct Active {
    cancel: Cancel,
    answers: SyncSender<bool>,
    run_id: Arc<Mutex<Option<i64>>>,
    sources: Vec<String>,
}

/// At most one GUI run at a time.
#[derive(Default, Clone)]
pub struct RunManager {
    active: Arc<Mutex<Option<Active>>>,
}

impl RunManager {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Active>> {
        self.active.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Run id and source ids of the GUI's current run.
    pub fn current(&self) -> (Option<i64>, Vec<String>) {
        match &*self.lock() {
            Some(a) => (*a.run_id.lock().unwrap_or_else(|p| p.into_inner()), a.sources.clone()),
            None => (None, Vec::new()),
        }
    }

    /// Start a run on a worker thread. Events go to `sink`; the last one is
    /// `finished` or `failed`. Returns the worker's handle (tests join it).
    pub fn start(
        &self,
        ctx: Ctx,
        selection: RunSelection,
        dry_run: bool,
        sink: Sink,
        cloud: Option<Arc<rustash_backends::Cloud>>,
    ) -> GResult<std::thread::JoinHandle<()>> {
        self.start_to(ctx, selection, Vec::new(), dry_run, sink, cloud)
    }

    /// [`RunManager::start`] limited to some destinations: kinds (`local`,
    /// `icloud`, `gdrive`, `onedrive`) or target ids; empty means all.
    pub fn start_to(
        &self,
        ctx: Ctx,
        selection: RunSelection,
        targets: Vec<String>,
        dry_run: bool,
        sink: Sink,
        cloud: Option<Arc<rustash_backends::Cloud>>,
    ) -> GResult<std::thread::JoinHandle<()>> {
        let mut guard = self.lock();
        if guard.is_some() {
            return Err(GuiError("A run is already in progress in this window".into()));
        }
        let config = ctx.config()?;
        let sel = match selection {
            RunSelection::RunAll => Selection::RunAll,
            RunSelection::AllSources => Selection::AllSources,
            RunSelection::Sources { ids } => Selection::Named(ids),
        };
        let wanted = |t: &rustash_core::config::Target| {
            targets.is_empty()
                || targets
                    .iter()
                    .any(|f| f == &t.id || f.eq_ignore_ascii_case(t.kind.as_str()))
        };
        let sources = engine::select_sources(&config, &sel)
            .map_err(|e| GuiError(e.to_string()))?
            .iter()
            .filter(|s| s.targets.iter().any(wanted))
            .map(|s| s.id.clone())
            .collect();
        let cancel = Cancel::new();
        let (tx, rx) = sync_channel(1);
        let run_id = Arc::new(Mutex::new(None));
        *guard = Some(Active {
            cancel: cancel.clone(),
            answers: tx,
            run_id: run_id.clone(),
            sources,
        });
        drop(guard);
        let me = self.clone();
        let handle = std::thread::Builder::new()
            .name("rustash-run".into())
            .spawn(move || {
                let ui = GuiUi::new(sink.clone(), rx, cancel.clone(), run_id);
                let stop_cloud = cloud.clone();
                let (stop_watch, watch_stop) = std::sync::mpsc::channel::<()>();
                let res = std::thread::scope(|s| {
                    // Watchdog: owed progress, stall reports. Ends when
                    // `stop_watch` is dropped.
                    let (watch_ui, watch_cloud) = (&ui, cloud.clone());
                    s.spawn(move || {
                        while let Err(RecvTimeoutError::Timeout) = watch_stop.recv_timeout(TICK) {
                            watch_ui.tick(watch_cloud.as_deref());
                        }
                    });
                    let res = (|| -> GResult<RunReport> {
                        let mut state = ctx.state()?;
                        let locks = ctx.locks();
                        let open =
                            move |t: &rustash_core::config::Target| rustash_backends::open_with(t, cloud.as_ref());
                        engine::run(
                            RunEnv {
                                config: &config,
                                state: &mut state,
                                locks: &locks,
                                open: &open,
                                ui: &ui,
                                cancel: &cancel,
                                now: std::time::SystemTime::now(),
                            },
                            &RunRequest {
                                selection: sel,
                                targets,
                                dry_run,
                                yes: false,
                                allow_empty_source: false,
                                trigger: Trigger::Gui,
                            },
                        )
                        .map_err(|e| GuiError(e.to_string()))
                    })();
                    drop(stop_watch);
                    res
                });
                // The iCloud sidecar stops when the run ends (§9.4 step 1).
                if let Some(c) = &stop_cloud {
                    c.stop_icloud();
                }
                // Clear first, so the window can start the next run as soon as it hears the result.
                *me.lock() = None;
                match res {
                    Ok(report) => sink(GuiEvent::Finished {
                        report: Box::new(report),
                    }),
                    Err(e) => sink(GuiEvent::Failed { message: e.0 }),
                }
            })
            .map_err(|e| {
                *self.lock() = None;
                GuiError(e.to_string())
            })?;
        Ok(handle)
    }

    /// Answer the single deletion question of the current run.
    pub fn answer(&self, confirmed: bool) -> GResult<()> {
        match &*self.lock() {
            Some(a) => a
                .answers
                .try_send(confirmed)
                .map_err(|_| GuiError("The run is not waiting for an answer".into())),
            None => Err(GuiError("No run in progress".into())),
        }
    }

    /// Ask the current run to stop after the files in flight.
    pub fn cancel(&self) -> bool {
        match &*self.lock() {
            Some(a) => {
                a.cancel.cancel();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ProvidersDto;
    use crate::service::{self, tests::*};
    use rustash_core::lock::TryLock;
    use rustash_core::report::JobStatus;
    use std::path::Path;

    type Log = Arc<Mutex<Vec<GuiEvent>>>;

    fn sink() -> (Sink, Log) {
        let log: Log = Arc::default();
        let l = log.clone();
        (Arc::new(move |e| l.lock().unwrap().push(e)), log)
    }

    fn setup(dir: &Path, files: usize) -> (Ctx, String, std::path::PathBuf, std::path::PathBuf) {
        let c = ctx(dir);
        service::init_config(
            &c,
            ProvidersDto {
                icloud: true,
                gdrive: true,
                onedrive: true,
            },
        )
        .unwrap();
        let src = dir.join("src");
        let dst = dir.join("backup");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        for i in 0..files {
            std::fs::write(src.join(format!("sub/f{i}.txt")), format!("file {i}")).unwrap();
        }
        let id = service::save_source(&c, &local_source("Docs", &src, &dst)).unwrap();
        (c, id, src, dst)
    }

    fn report(log: &Log) -> RunReport {
        match log.lock().unwrap().last() {
            Some(GuiEvent::Finished { report }) => (**report).clone(),
            other => panic!("expected finished, got {other:?}"),
        }
    }

    fn wait_for(log: &Log, what: impl Fn(&GuiEvent) -> bool) {
        let t = Instant::now();
        while !log.lock().unwrap().iter().any(&what) {
            assert!(t.elapsed() < Duration::from_secs(20), "timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn dry_run_then_real_run_then_history() {
        let d = tempfile::tempdir().unwrap();
        let (c, id, _src, dst) = setup(d.path(), 5);
        let m = RunManager::default();

        let (s, log) = sink();
        m.start(c.clone(), RunSelection::RunAll, true, s, None)
            .unwrap()
            .join()
            .unwrap();
        let r = report(&log);
        assert!(r.dry_run && r.exit_code == 0);
        assert_eq!(r.targets[0].copied, 5);
        assert!(!dst.exists(), "dry run changes nothing");
        assert!(
            log.lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, GuiEvent::PlanSample { copy, .. } if copy.len() == 5))
        );

        let (s, log) = sink();
        m.start(
            c.clone(),
            RunSelection::Sources { ids: vec![id.clone()] },
            false,
            s,
            None,
        )
        .unwrap()
        .join()
        .unwrap();
        let r = report(&log);
        assert_eq!(r.exit_code, 0, "{r:?}");
        assert_eq!(r.targets[0].status, JobStatus::Ok);
        assert_eq!(std::fs::read_to_string(dst.join("sub/f3.txt")).unwrap(), "file 3");
        assert!(
            log.lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, GuiEvent::Progress { files_done: 5, .. }))
        );

        let snap = service::snapshot(&c);
        let v = &snap.sources[0];
        assert_eq!(v.stats.as_ref().unwrap().files, 5);
        assert_eq!(v.last_jobs[0].status, "ok");
        let h = service::history(&c, 50, Some(&id)).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].trigger, "gui");
        assert!(h[1].dry_run);
        assert!(m.current().0.is_none());
    }

    #[test]
    fn deletion_limit_asks_once_and_answers_are_honoured() {
        for confirm in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let (c, _id, src, dst) = setup(d.path(), 20);
            service::set_setting(&c, "maxDeleteCount", &serde_json::json!(5)).unwrap();
            let m = RunManager::default();
            let (s, log) = sink();
            m.start(c.clone(), RunSelection::RunAll, false, s, None)
                .unwrap()
                .join()
                .unwrap();
            assert_eq!(report(&log).exit_code, 0);
            for i in 0..12 {
                std::fs::remove_file(src.join(format!("sub/f{i}.txt"))).unwrap();
            }
            assert!(m.answer(true).is_err(), "nothing to answer");
            let (s, log) = sink();
            let h = m.start(c.clone(), RunSelection::RunAll, false, s, None).unwrap();
            wait_for(&log, |e| {
                matches!(
                    e,
                    GuiEvent::Engine {
                        event: Event::ConfirmationRequired { .. }
                    }
                )
            });
            // The trash sample arrived before the question.
            assert!(
                log.lock()
                    .unwrap()
                    .iter()
                    .any(|e| matches!(e, GuiEvent::PlanSample { trash, .. } if !trash.is_empty()))
            );
            m.answer(confirm).unwrap();
            h.join().unwrap();
            let r = report(&log);
            assert_eq!(r.deletes_confirmed, Some(confirm));
            let gone = !dst.join("sub/f0.txt").exists();
            assert_eq!(gone, confirm);
            assert_eq!(r.exit_code, if confirm { 0 } else { 5 });
            assert!(dst.join("sub/f19.txt").exists());
        }
    }

    #[test]
    fn cancel_while_waiting_for_confirmation() {
        let d = tempfile::tempdir().unwrap();
        let (c, _id, src, dst) = setup(d.path(), 20);
        service::set_setting(&c, "maxDeleteCount", &serde_json::json!(1)).unwrap();
        let m = RunManager::default();
        let (s, log) = sink();
        m.start(c.clone(), RunSelection::RunAll, false, s, None)
            .unwrap()
            .join()
            .unwrap();
        for i in 0..5 {
            std::fs::remove_file(src.join(format!("sub/f{i}.txt"))).unwrap();
        }
        let (s, log2) = sink();
        let h = m.start(c.clone(), RunSelection::RunAll, false, s, None).unwrap();
        assert!(
            m.start(c.clone(), RunSelection::RunAll, true, sink().0, None).is_err(),
            "one run at a time"
        );
        wait_for(&log2, |e| {
            matches!(
                e,
                GuiEvent::Engine {
                    event: Event::ConfirmationRequired { .. }
                }
            )
        });
        assert!(m.cancel());
        h.join().unwrap();
        let r = report(&log2);
        assert!(r.cancelled);
        assert_eq!(r.exit_code, 130);
        assert_eq!(r.deletes_confirmed, Some(false));
        // Nothing was deleted, and the record says the question was cancelled.
        assert!(dst.join("sub/f0.txt").exists());
        assert!(log2.lock().unwrap().iter().any(|e| matches!(
            e,
            GuiEvent::Engine {
                event: Event::ConfirmationAnswered { how: "cancelled", .. }
            }
        )));
        drop(log);
        let h = service::history(&c, 5, None).unwrap();
        assert_eq!(h[0].status, "cancelled");
    }

    #[test]
    fn source_locked_by_cli_is_left_alone_and_reported() {
        let d = tempfile::tempdir().unwrap();
        let (c, id, _src, dst) = setup(d.path(), 3);
        let locks = c.locks();
        let _cli = match locks.lock_source(&id, "pid 999 (cli, run 1)").unwrap() {
            TryLock::Acquired(g) => g,
            TryLock::Held(_) => panic!(),
        };
        let p = service::poll(&c, None, &[]);
        assert_eq!(p.locks.get(&id).map(String::as_str), Some("pid 999 (cli, run 1)"));

        let m = RunManager::default();
        let (s, log) = sink();
        m.start(c.clone(), RunSelection::RunAll, false, s, None)
            .unwrap()
            .join()
            .unwrap();
        let r = report(&log);
        assert_eq!(r.targets[0].status, JobStatus::Locked);
        assert_eq!(r.exit_code, 4);
        assert!(!dst.exists());
    }

    #[test]
    fn watchdog_sends_owed_progress_and_reports_stalls_with_details() {
        use rustash_core::report::JobPhase;
        let (s, log) = sink();
        let (_tx, rx) = sync_channel(1);
        let mut ui = GuiUi::new(s, rx, Cancel::new(), Arc::default());
        ui.stall_after = Duration::ZERO;
        ui.event(&Event::JobPhase {
            job: 3,
            source: "Docs".into(),
            kind: TargetKind::Gdrive,
            location: "Google Drive/Rustash/docs".into(),
            phase: JobPhase::Folders,
            count: Some(2),
        });
        // The second folder lands inside the throttle window: owed.
        for p in ["a", "a/b"] {
            ui.event(&Event::FileDone {
                job: 3,
                action: "mkdir",
                path: p.into(),
                bytes: 0,
            });
        }
        rustash_core::activity::note("Google Drive is throttling requests (HTTP 429); waiting 4 s before retrying");
        std::thread::sleep(PROGRESS_EVERY + Duration::from_millis(20));
        ui.tick(None);
        let events = log.lock().unwrap().clone();
        assert!(events.iter().any(|e| matches!(
            e,
            GuiEvent::Engine {
                event: Event::JobPhase {
                    phase: JobPhase::Folders,
                    count: Some(2),
                    ..
                }
            }
        )));
        assert!(
            matches!(events.iter().rev().find(|e| matches!(e, GuiEvent::Progress { .. })),
                Some(GuiEvent::Progress { job: 3, folders_done: 2, current: Some(c), .. }) if c == "a/b"),
            "{events:?}"
        );
        match events.last() {
            Some(GuiEvent::Stalled {
                job: Some(3), detail, ..
            }) => {
                assert!(detail.iter().any(|d| d.contains("HTTP 429")), "{detail:?}");
            }
            other => panic!("expected stalled, got {other:?}"),
        }
        // Not repeated within STALL_REPEAT, and never while the deletion
        // question waits for the user.
        let n = log.lock().unwrap().len();
        ui.tick(None);
        assert_eq!(log.lock().unwrap().len(), n);
        ui.event(&Event::ConfirmationRequired { jobs: Vec::new() });
        ui.activity.lock().unwrap().job_stalls.clear();
        let n = log.lock().unwrap().len();
        ui.tick(None);
        assert_eq!(log.lock().unwrap().len(), n);
        // Any engine event ends the stall; a fresh one is reported again later.
        ui.event(&Event::ConfirmationAnswered {
            confirmed: true,
            how: "prompt",
        });
        ui.tick(None);
        assert!(matches!(log.lock().unwrap().last(), Some(GuiEvent::Stalled { .. })));
    }

    /// Destinations run side by side: a stuck one is reported even while
    /// another keeps sending events; a planned job waiting its turn is not.
    #[test]
    fn one_stuck_destination_is_reported_while_another_works() {
        let (s, log) = sink();
        let (_tx, rx) = sync_channel(1);
        let mut ui = GuiUi::new(s, rx, Cancel::new(), Arc::default());
        ui.stall_after = Duration::from_millis(300);
        let phase = |job, kind| Event::JobPhase {
            job,
            source: "Docs".into(),
            kind,
            location: "x".into(),
            phase: rustash_core::report::JobPhase::Preparing,
            count: None,
        };
        ui.event(&phase(1, TargetKind::Icloud));
        ui.event(&phase(2, TargetKind::Gdrive));
        // Planned and waiting behind job 2 in its lane: not at work.
        ui.event(&Event::JobPlanned {
            job: 3,
            source: "Docs".into(),
            target: "t3".into(),
            kind: TargetKind::Gdrive,
            location: "y".into(),
            stats: Default::default(),
            tripped: None,
        });
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(80));
            ui.event(&Event::Progress {
                job: 2,
                files_done: 1,
                bytes_done: 1,
            });
        }
        ui.tick(None);
        let stalls: Vec<Option<usize>> = log
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                GuiEvent::Stalled { job, .. } => Some(*job),
                _ => None,
            })
            .collect();
        assert_eq!(stalls, [Some(1)]);
    }

    #[test]
    fn no_stall_while_events_keep_coming() {
        let (s, log) = sink();
        let (_tx, rx) = sync_channel(1);
        let ui = GuiUi::new(s, rx, Cancel::new(), Arc::default());
        ui.event(&Event::JobStarted {
            job: 0,
            files: 1,
            bytes: 1,
        });
        ui.tick(None);
        assert!(
            !log.lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, GuiEvent::Stalled { .. }))
        );
    }

    #[test]
    fn start_errors_are_reported_before_the_thread() {
        let d = tempfile::tempdir().unwrap();
        let (c, id, _src, _dst) = setup(d.path(), 1);
        service::set_include(&c, &id, false).unwrap();
        let m = RunManager::default();
        let e = m
            .start(c.clone(), RunSelection::RunAll, false, sink().0, None)
            .unwrap_err();
        assert!(e.0.contains("no sources to run"), "{e}");
        let e = m
            .start(
                c,
                RunSelection::Sources {
                    ids: vec!["nope".into()],
                },
                false,
                sink().0,
                None,
            )
            .unwrap_err();
        assert!(e.0.contains("nope"));
        assert!(m.current().0.is_none());
    }
}
