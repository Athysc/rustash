//! `rustash run`: renderers for human (progress bars or plain lines), json
//! and ndjson output, the single deletion prompt, and Ctrl-C handling.

use crate::Output;
use crate::style::{self, Style, n, pad, tilde};
use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};
use rustash_core::cancel::Cancel;
use rustash_core::model::TargetKind;
use rustash_core::report::{Event, JobPhase, JobReport, JobStatus, RunUi, TripReason, TrippedJob};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, IsTerminal, Write};
use std::sync::Mutex;
use std::time::Duration;

/// Display options for a run.
#[derive(Debug, Clone, Copy)]
pub struct Display {
    pub progress: bool,
    pub quiet: bool,
    pub verbose: u8,
    pub interactive: bool,
    pub style: Style,
}

impl Display {
    pub fn new(output: Output, no_progress: bool, quiet: bool, verbose: u8) -> Self {
        let tty_out = std::io::stdout().is_terminal();
        let tty_in = std::io::stdin().is_terminal();
        let human = matches!(output, Output::Human);
        Self {
            progress: human && tty_out && !no_progress && !quiet,
            quiet,
            verbose,
            interactive: human && tty_out && tty_in,
            style: Style::detect(),
        }
    }
}

fn kind_label(k: TargetKind) -> &'static str {
    match k {
        TargetKind::Local => "Local",
        TargetKind::Icloud => "iCloud",
        TargetKind::Gdrive => "Google",
        TargetKind::Onedrive => "OneDrive",
    }
}

struct JobInfo {
    source: String,
    kind: TargetKind,
    location: String,
}

#[derive(Default)]
struct State {
    spinner: Option<ProgressBar>,
    bars: HashMap<usize, ProgressBar>,
    jobs: HashMap<usize, JobInfo>,
    /// Source name -> (path, scanned line)
    sources: HashMap<String, (String, Option<String>)>,
    guards: HashMap<String, String>,
    printed_sources: HashSet<String>,
    /// The source whose heading was printed last: destinations run side by
    /// side, so another source's lines may come in between.
    last_heading: Option<String>,
    results: Vec<JobReport>,
    tripped_non_interactive: Vec<TrippedJob>,
    dry_run: bool,
}

/// Human renderer.
pub struct HumanUi {
    d: Display,
    mp: MultiProgress,
    st: Mutex<State>,
    /// Ctrl-C's flag: the deletion prompt stops waiting when it is set.
    cancel: Cancel,
}

impl HumanUi {
    pub fn new(d: Display, cancel: Cancel) -> Self {
        let mp = MultiProgress::with_draw_target(if d.progress {
            ProgressDrawTarget::stdout()
        } else {
            ProgressDrawTarget::hidden()
        });
        Self {
            d,
            mp,
            st: Mutex::new(State::default()),
            cancel,
        }
    }

    fn println(&self, line: &str) {
        if self.d.progress {
            let _ = self.mp.println(line);
        } else {
            println!("{line}");
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn label(kind: TargetKind) -> String {
        pad(&format!("→ {}", kind_label(kind)), 11)
    }

    fn ensure_source_header(&self, st: &mut State, source: &str) {
        if self.d.quiet || st.last_heading.as_deref() == Some(source) {
            return;
        }
        st.last_heading = Some(source.to_owned());
        let s = self.d.style;
        if !st.printed_sources.insert(source.to_owned()) {
            // Back to a source after another one's lines: its name again.
            self.println(&s.bold(&format!("▸ {source}")));
            return;
        }
        let (path, scanned) = st.sources.get(source).cloned().unwrap_or_default();
        self.println("");
        self.println(&format!("{}  {}", s.bold(&format!("▸ {source}")), s.dim(&tilde(&path))));
        if let Some(line) = scanned {
            self.println(&format!("  {}", s.dim(&line)));
        }
        if let Some(g) = st.guards.get(source) {
            self.println(&format!("  {}", s.yellow(&format!("⚠ {g}"))));
        }
    }

    fn result_line(&self, r: &JobReport, dry: bool) -> String {
        let s = self.d.style;
        let label = Self::label(r.kind);
        let loc = format!("{}  ", pad(&tilde(&r.location), 32));
        let time = s.dim(&style::duration(r.duration_ms));
        let body = match r.status {
            JobStatus::Ok | JobStatus::DeletesSkipped | JobStatus::Partial => {
                let mut parts = Vec::new();
                for (count, past, verb) in [
                    (r.copied, "copied", "copy"),
                    (r.updated, "updated", "update"),
                    (r.trashed, "to trash", "trash"),
                ] {
                    if count > 0 {
                        parts.push(if dry {
                            format!("would {verb} {}", n(count))
                        } else {
                            format!("{} {past}", n(count))
                        });
                    }
                }
                let mut text = if parts.is_empty() {
                    "up to date".to_owned()
                } else {
                    parts.join(" · ")
                };
                if r.bytes > 0 {
                    text.push_str(&format!(" ({})", style::bytes(r.bytes)));
                }
                match r.status {
                    JobStatus::Ok => format!("{} {text}", s.green("✔")),
                    JobStatus::DeletesSkipped => {
                        format!(
                            "{} {text} · {}",
                            s.yellow("⚠"),
                            s.yellow("deletions skipped (over the limit)")
                        )
                    }
                    _ => format!("{} {text} · {}", s.red("✖"), s.red(&format!("{} failed", n(r.failed)))),
                }
            }
            JobStatus::SkippedDisabled | JobStatus::NotSupported => {
                s.yellow(&format!("⚠ skipped: {}", r.message.as_deref().unwrap_or("")))
            }
            JobStatus::Unavailable => s.red(&format!("✖ unavailable: {}", r.message.as_deref().unwrap_or(""))),
            JobStatus::SignInNeeded => s.red(&format!("✖ sign-in needed: {}", r.message.as_deref().unwrap_or(""))),
            JobStatus::Guarded => s.yellow(&format!("⚠ {}", r.message.as_deref().unwrap_or("safety guard"))),
            JobStatus::Locked => s.yellow(&format!("⚠ {}", r.message.as_deref().unwrap_or("locked"))),
            JobStatus::Cancelled => s.yellow("⚠ interrupted"),
            JobStatus::Failed => s.red(&format!("✖ failed: {}", r.message.as_deref().unwrap_or(""))),
        };
        let mut line = format!("  {label}{}{body}", s.dim(&loc));
        if r.status.ran() {
            line.push_str(&format!("   {time}"));
        }
        if dry && let Some(m) = &r.message {
            line.push_str(&format!("\n             {}", s.yellow(&format!("⚠ {m}"))));
        }
        line
    }

    fn summary(&self, st: &State, exit: u8, files: u64, bytes: u64, ms: u64) {
        let s = self.d.style;
        let rs = &st.results;
        if !self.d.quiet && !rs.is_empty() {
            self.println("");
            self.println(&s.dim(&format!(
                "  {}{:>8}{:>9}{:>9}{:>11}  STATUS",
                pad("SOURCE → TARGET", 24),
                "COPIED",
                "UPDATED",
                "TRASHED",
                "SIZE"
            )));
            for r in rs {
                let name: String = format!("{} → {}", r.source, kind_label(r.kind))
                    .chars()
                    .take(23)
                    .collect();
                let status = match r.status {
                    JobStatus::Ok => s.green("✔ ok"),
                    JobStatus::DeletesSkipped => s.yellow("⚠ deletes skipped"),
                    st if st.is_skip() => s.yellow("⚠ skipped"),
                    JobStatus::Locked => s.yellow("⚠ locked"),
                    JobStatus::Guarded => s.yellow("⚠ guarded"),
                    JobStatus::Cancelled => s.yellow("⚠ interrupted"),
                    other => s.red(&format!("✖ {}", other.as_str().replace('_', " "))),
                };
                self.println(&format!(
                    "  {}{:>8}{:>9}{:>9}{:>11}  {status}",
                    pad(&name, 24),
                    n(r.copied),
                    n(r.updated),
                    n(r.trashed),
                    style::bytes(r.bytes)
                ));
            }
        }
        let ok = rs.iter().filter(|r| r.status == JobStatus::Ok).count();
        let skipped = rs.iter().filter(|r| r.status.is_skip()).count();
        let dskip = rs.iter().filter(|r| r.status == JobStatus::DeletesSkipped).count();
        let failed = rs
            .iter()
            .filter(|r| !r.status.is_skip() && !matches!(r.status, JobStatus::Ok | JobStatus::DeletesSkipped))
            .count();
        let mut line = format!("{}  {}", s.bold("Summary"), s.green(&format!("✔ {ok} ok")));
        if skipped > 0 {
            line.push_str(&format!("   {}", s.yellow(&format!("⚠ {skipped} skipped"))));
        }
        if dskip > 0 {
            line.push_str(&format!(
                "   {}",
                s.yellow(&format!("⚠ {dskip} with deletions skipped"))
            ));
        }
        let fail = format!("✖ {failed} not ok");
        line.push_str(&format!("   {}", if failed > 0 { s.red(&fail) } else { s.dim(&fail) }));
        line.push_str(&format!(
            "   {} files · {} · {}",
            n(files),
            style::bytes(bytes),
            style::duration_short(ms)
        ));
        if st.dry_run {
            line.push_str(&format!("   {}", s.yellow("(dry run: nothing changed)")));
        }
        self.println("");
        self.println(&line);
        if exit != 0 && !self.d.quiet {
            let hint = match exit {
                5 => Some("Review with `rustash run --dry-run`, then re-run with --yes to allow the deletions."),
                4 => Some("Another Rustash run is using this source; try again when it finishes."),
                6 => Some("Nothing could run: connect the drive (or enable the provider) and try again."),
                _ => None,
            };
            if let Some(h) = hint {
                self.println(&s.dim(h));
            }
        }
    }
}

impl RunUi for HumanUi {
    fn event(&self, e: &Event) {
        let s = self.d.style;
        let mut st = self.lock();
        match e {
            Event::RunStarted {
                dry_run,
                scope,
                sources,
                configured,
                ..
            } => {
                st.dry_run = *dry_run;
                if self.d.quiet {
                    return;
                }
                let what = match scope.as_str() {
                    "run_all" => format!("Run all ({sources} of {configured} sources included)"),
                    "all_sources" => format!("all {sources} sources"),
                    _ => format!("{sources} source{}", if *sources == 1 { "" } else { "s" }),
                };
                let mut line = format!("{} — {what}", s.bold(&format!("Rustash {}", rustash_core::VERSION)));
                if *dry_run {
                    line.push_str(&format!(" · {}", s.yellow("DRY RUN, nothing will be changed")));
                }
                self.println(&line);
            }
            Event::ScanStarted { source, path } => {
                st.sources.insert(source.clone(), (path.clone(), None));
                if self.d.progress {
                    let pb = self.mp.add(ProgressBar::new_spinner());
                    pb.set_style(ProgressStyle::with_template("{spinner} {msg}").expect("valid template"));
                    pb.enable_steady_tick(Duration::from_millis(100));
                    pb.set_message(format!("Scanning {source}…"));
                    st.spinner = Some(pb);
                }
            }
            Event::ScanProgress { source, files, bytes } => {
                if let Some(pb) = &st.spinner {
                    pb.set_message(format!(
                        "Scanning {source}… {} files ({})",
                        n(*files),
                        style::bytes(*bytes)
                    ));
                }
            }
            Event::SourceScanned {
                source,
                path,
                files,
                bytes,
                excluded,
                skipped,
            } => {
                if let Some(pb) = st.spinner.take() {
                    pb.finish_and_clear();
                }
                let mut line = format!(
                    "scanned {} files ({}) · {} excluded",
                    n(*files),
                    style::bytes(*bytes),
                    n(*excluded)
                );
                if *skipped > 0 {
                    line.push_str(&format!(" · {} skipped", n(*skipped)));
                }
                st.sources.insert(source.clone(), (path.clone(), Some(line)));
            }
            Event::SourceLocked { source, holder } => {
                st.guards
                    .insert(source.clone(), format!("locked: being backed up by {holder}"));
            }
            Event::SourceGuarded { source, reason } => {
                st.guards.insert(source.clone(), reason.clone());
            }
            Event::JobPlanned {
                job,
                source,
                kind,
                location,
                ..
            }
            | Event::JobSkipped {
                job,
                source,
                kind,
                location,
                ..
            } => {
                st.jobs.insert(
                    *job,
                    JobInfo {
                        source: source.clone(),
                        kind: *kind,
                        location: location.clone(),
                    },
                );
            }
            Event::ConfirmationRequired { jobs } => {
                if !self.d.interactive {
                    st.tripped_non_interactive = jobs.clone();
                }
            }
            Event::ConfirmationAnswered { confirmed, how } => {
                if *how == "non_interactive" && !*confirmed {
                    self.println("");
                    self.println(&s.yellow("⚠ Over the deletion limit and there is no terminal to ask:"));
                    for t in &st.tripped_non_interactive {
                        self.println(&format!(
                            "    {} → {}  {}",
                            t.source,
                            kind_label(t.kind),
                            s.yellow(&t.reason.describe())
                        ));
                    }
                    self.println(
                        &s.dim("  deletions skipped, copies continue. Review with --dry-run, then re-run with --yes."),
                    );
                } else if *how == "flag" && !self.d.quiet {
                    self.println(&s.dim("Deletions over the limit confirmed by --yes."));
                }
            }
            Event::JobPhase {
                source,
                kind,
                location,
                phase,
                count,
                ..
            } => {
                if self.d.quiet {
                    return;
                }
                match phase {
                    // Slow destinations (iCloud: ≈10 s per folder) get their
                    // own line, so a first run does not look hung.
                    JobPhase::Folders if *kind == TargetKind::Icloud || self.d.verbose > 0 => {
                        self.ensure_source_header(&mut st, source);
                        let n = count.unwrap_or(0);
                        let what = if n == 1 { "folder" } else { "folders" };
                        self.println(&s.dim(&format!(
                            "    {} {}: creating {n} {what}…",
                            kind_label(*kind),
                            tilde(location)
                        )));
                    }
                    JobPhase::Connecting | JobPhase::Listing if self.d.verbose > 0 => {
                        let what = if *phase == JobPhase::Connecting {
                            "connecting to"
                        } else {
                            "reading"
                        };
                        self.println(&s.dim(&format!("    {what} {} {}…", kind_label(*kind), tilde(location))));
                    }
                    _ => {}
                }
            }
            Event::JobStarted { job, files, bytes } => {
                let Some(info) = st.jobs.get(job).map(|i| (i.source.clone(), i.kind, i.location.clone())) else {
                    return;
                };
                self.ensure_source_header(&mut st, &info.0);
                if self.d.progress && *files > 0 {
                    let pb = self.mp.add(ProgressBar::new(*bytes.max(&1)));
                    let label = Self::label(info.1);
                    let loc = format!("{}  ", pad(&tilde(&info.2), 32));
                    pb.set_style(
                        ProgressStyle::with_template(&format!(
                            "  {label}{loc}{{spinner}} {{bar:22}} {{percent:>3}}%  {{binary_bytes}}/{{binary_total_bytes}}  {{binary_bytes_per_sec}}"
                        ))
                        .expect("valid template")
                        .progress_chars("█░ "),
                    );
                    pb.enable_steady_tick(Duration::from_millis(120));
                    st.bars.insert(*job, pb);
                }
            }
            Event::Progress { job, bytes_done, .. } => {
                if let Some(pb) = st.bars.get(job) {
                    pb.set_position(*bytes_done);
                }
            }
            Event::TrashStarted { job, items, files } => {
                // Slow destinations (iCloud: ≈10 s per move) get their own line,
                // so a large delete does not look hung.
                let slow = st.jobs.get(job).is_some_and(|i| i.kind == TargetKind::Icloud);
                if (slow || self.d.verbose > 0) && !self.d.quiet && *items > 0 {
                    let what = if *items == 1 { "item" } else { "items" };
                    self.println(&s.dim(&format!(
                        "    moving {items} {what} ({files} files) to the trash folder…"
                    )));
                }
            }
            Event::FileDone { action, path, .. } => {
                if self.d.verbose > 0 {
                    let sym = match *action {
                        "copy" => s.green("+"),
                        "update" | "set_meta" => s.blue("~"),
                        "trash" | "delete" => s.red("−"),
                        _ => s.dim("·"),
                    };
                    self.println(&format!("      {sym} {path}"));
                }
            }
            Event::Warning { issue, source, .. } => {
                let path = issue.path.as_deref().map(|p| format!("{p}: ")).unwrap_or_default();
                let mark = if issue.level == "error" {
                    s.red("✖")
                } else {
                    s.yellow("⚠")
                };
                // Scan-time skips (symlinks, special files) are routine: only with -v.
                let routine = matches!(issue.kind.as_str(), "symlink" | "specialfile");
                if !routine || self.d.verbose > 0 {
                    self.println(&format!(
                        "    {mark} {}{}{}",
                        s.dim(&format!("[{source}] ")),
                        path,
                        issue.message
                    ));
                }
            }
            Event::TargetDone(r) => {
                if let Some(pb) = st.bars.remove(&r.job) {
                    pb.finish_and_clear();
                }
                let quiet_ok = self.d.quiet && matches!(r.status, JobStatus::Ok);
                if !quiet_ok {
                    self.ensure_source_header(&mut st, &r.source);
                    let line = self.result_line(r, st.dry_run);
                    self.println(&line);
                }
                st.results.push((**r).clone());
            }
            Event::RunFinished { exit_code, summary } => {
                let st = &*st;
                self.summary(st, *exit_code, summary.files, summary.bytes, summary.duration_ms);
            }
        }
    }

    fn confirm_deletions(&self, jobs: &[TrippedJob]) -> Option<bool> {
        if !self.d.interactive {
            return None;
        }
        let s = self.d.style;
        let all_limit = jobs
            .iter()
            .all(|j| matches!(j.reason, TripReason::DeletionLimit { .. }));
        let files: u64 = jobs
            .iter()
            .map(|j| match j.reason {
                TripReason::DeletionLimit { files, .. } => files,
                _ => 0,
            })
            .sum();
        self.mp.suspend(|| {
            println!();
            println!(
                "{}",
                s.yellow(if all_limit {
                    "⚠ Deletion limit exceeded"
                } else {
                    "⚠ Confirmation needed"
                })
            );
            for j in jobs {
                println!(
                    "  {} → {}  {}  {}",
                    j.source,
                    kind_label(j.kind),
                    s.dim(&tilde(&j.location)),
                    j.reason.describe()
                );
            }
            let q = if all_limit {
                format!("Move these {} files to the target trash folders?", n(files))
            } else {
                "Proceed? Deletions go to each target's .rustash/trash folder.".to_owned()
            };
            print!("{} {} {} ", s.cyan("?"), s.bold(&q), s.dim("[y/N]"));
            let _ = std::io::stdout().flush();
            // Read the answer on its own thread, so Ctrl-C (which only sets
            // the flag) ends the wait at once instead of after Enter.
            let Some(line) = read_line_or_cancel(&self.cancel) else {
                println!();
                println!("{}", s.dim("  cancelled: nothing is deleted"));
                return Some(false);
            };
            let yes = matches!(line.trim().to_lowercase().as_str(), "y" | "yes");
            if yes {
                println!("{}", s.dim("  ok, all remaining deletions in this run will proceed"));
            } else {
                println!("{}", s.dim("  deletions over the limit are skipped; copies continue"));
            }
            Some(yes)
        })
    }
}

/// One line from stdin (empty if it is closed), or `None` when `cancel` is
/// set first. The reader thread may stay blocked until the process exits.
fn read_line_or_cancel(cancel: &Cancel) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // A read error or a closed stdin answers "no" (an empty line).
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).is_err() {
            line.clear();
        }
        let _ = tx.send(line);
    });
    loop {
        if cancel.is_cancelled() {
            return None;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => return Some(line),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Some(String::new()),
        }
    }
}

/// ndjson: one event per line (progress ticks omitted).
pub struct NdjsonUi;

impl RunUi for NdjsonUi {
    fn event(&self, e: &Event) {
        if matches!(e, Event::ScanProgress { .. } | Event::Progress { .. }) {
            return;
        }
        if let Ok(line) = serde_json::to_string(e) {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
    }
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}

/// json: silent while running; the report is printed at the end.
pub struct JsonUi;

impl RunUi for JsonUi {
    fn event(&self, _e: &Event) {}
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}
