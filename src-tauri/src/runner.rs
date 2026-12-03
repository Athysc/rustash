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
        current: Option<String>,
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
    current: Option<String>,
    last_emit: Option<Instant>,
}

/// [`RunUi`] for the GUI.
pub struct GuiUi {
    sink: Sink,
    answers: Mutex<Receiver<bool>>,
    cancel: Cancel,
    jobs: Mutex<HashMap<usize, JobProgress>>,
    warnings: Mutex<usize>,
    run_id: Arc<Mutex<Option<i64>>>,
}

impl GuiUi {
    fn flush(&self, job: usize, force: bool) {
        let msg = {
            let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
            let p = jobs.entry(job).or_default();
            let due = p.last_emit.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY);
            if !(force || due) {
                return;
            }
            p.last_emit = Some(Instant::now());
            GuiEvent::Progress {
                job,
                files_done: p.files,
                bytes_done: p.bytes,
                current: p.current.clone(),
            }
        };
        (self.sink)(msg);
    }
}

impl RunUi for GuiUi {
    fn event(&self, e: &Event) {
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
            Event::FileDone { job, path, .. } => {
                self.jobs
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .entry(*job)
                    .or_default()
                    .current = Some(path.clone());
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
                Op::Trash { path, is_dir, .. } => {
                    if trash.len() < SAMPLE {
                        trash.push(if *is_dir { format!("{path}/") } else { path.clone() });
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
        let sources = engine::select_sources(&config, &sel)
            .map_err(|e| GuiError(e.to_string()))?
            .iter()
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
                let ui = GuiUi {
                    sink: sink.clone(),
                    answers: Mutex::new(rx),
                    cancel: cancel.clone(),
                    jobs: Mutex::new(HashMap::new()),
                    warnings: Mutex::new(0),
                    run_id,
                };
                let stop_cloud = cloud.clone();
                let res = (|| -> GResult<RunReport> {
                    let mut state = ctx.state()?;
                    let locks = ctx.locks();
                    let open = move |t: &rustash_core::config::Target| rustash_backends::open_with(t, cloud.as_ref());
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
                            targets: Vec::new(),
                            dry_run,
                            yes: false,
                            allow_empty_source: false,
                            trigger: Trigger::Gui,
                        },
                    )
                    .map_err(|e| GuiError(e.to_string()))
                })();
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
        let (c, _id, src, _dst) = setup(d.path(), 20);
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
