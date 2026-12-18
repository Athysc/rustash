//! Engine integration tests against real temp folders (plan §13).

use rustash_backends::LocalBackend;
use rustash_core::backend::{BResult, Backend, Capabilities, Health, Listing, Meta, RemoteEntry, TRASH_DIR};
use rustash_core::cancel::Cancel;
use rustash_core::config::{self, Config, Target};
use rustash_core::engine::{self, RunEnv, RunRequest, Selection, Trigger};
use rustash_core::lock::{LockDir, TryLock};
use rustash_core::model::TargetKind;
use rustash_core::report::{Event, JobStatus, NullUi, RunReport, RunUi, TrippedJob};
use rustash_core::state::StateDb;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    src: PathBuf,
    dst: PathBuf,
    db: StateDb,
    locks: LockDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let src = root.join("src");
        let dst = root.join("dst");
        fs::create_dir(&src).unwrap();
        Self {
            db: StateDb::open(&root.join("state/state.db")).unwrap(),
            locks: LockDir::new(root.join("locks")),
            _dir: dir,
            root,
            src,
            dst,
        }
    }

    fn config(&self, extra: &str) -> Config {
        let text = format!(
            r#"
version = 1
[settings.safety]
max_delete_count = 1000
{extra}
[[sources]]
id = "src_a"
name = "Docs"
path = '{}'
[sources.exclude]
patterns = ["*.log"]
[[sources.targets]]
id = "tgt_a"
kind = "local"
path = '{}'
"#,
            self.src.display(),
            self.dst.display()
        );
        let c = config::parse_str(&text).unwrap();
        assert!(c.validate().is_empty(), "{:?}", c.validate());
        c
    }

    fn run_with(
        &mut self,
        cfg: &Config,
        req: RunRequest,
        ui: &dyn RunUi,
        cancel: &Cancel,
        now: SystemTime,
    ) -> RunReport {
        let open = |t: &Target| rustash_backends::open(t);
        engine::run(
            RunEnv {
                config: cfg,
                state: &mut self.db,
                locks: &self.locks,
                open: &open,
                ui,
                cancel,
                now,
            },
            &req,
        )
        .unwrap()
    }

    fn run(&mut self, cfg: &Config, yes: bool) -> RunReport {
        self.run_with(cfg, req(yes), &NullUi, &Cancel::new(), SystemTime::now())
    }

    fn write(&self, rel: &str, content: &str) {
        let p = self.src.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
}

fn req(yes: bool) -> RunRequest {
    RunRequest {
        selection: Selection::RunAll,
        targets: vec![],
        dry_run: false,
        yes,
        allow_empty_source: false,
        trigger: Trigger::Cli,
    }
}

fn tree(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let mut items: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
        items.sort_by_key(|e| e.file_name());
        for e in items {
            let rel = e
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if e.file_type().unwrap().is_dir() {
                out.push(format!("{rel}/"));
                walk(root, &e.path(), out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    if root.exists() {
        walk(root, root, &mut out);
    }
    out
}

/// Target tree without Rustash's own entries.
fn user_tree(root: &Path) -> Vec<String> {
    tree(root).into_iter().filter(|p| !p.starts_with(".rustash")).collect()
}

fn trash_files(root: &Path) -> Vec<String> {
    tree(&root.join(TRASH_DIR))
        .into_iter()
        .filter(|p| !p.ends_with('/'))
        .map(|p| p.split_once('/').unwrap().1.to_owned())
        .collect()
}

#[test]
fn first_mirror_noop_modify_delete() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("a.txt", "alpha");
    f.write("sub/b.txt", "beta");
    f.write("sub/deep/c.txt", "gamma");
    f.write("skip.log", "excluded");
    let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    filetime::set_file_mtime(f.src.join("a.txt"), filetime::FileTime::from_system_time(mtime)).unwrap();

    // First mirror.
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].status, JobStatus::Ok);
    assert_eq!(r.targets[0].copied, 3);
    assert_eq!(
        user_tree(&f.dst),
        ["a.txt", "sub/", "sub/b.txt", "sub/deep/", "sub/deep/c.txt"]
    );
    assert!(f.dst.join(".rustash-job").is_file());
    assert_eq!(fs::read_to_string(f.dst.join("sub/b.txt")).unwrap(), "beta");
    assert_eq!(fs::metadata(f.dst.join("a.txt")).unwrap().modified().unwrap(), mtime);
    assert_eq!(f.db.index_count("tgt_a").unwrap(), 3);

    // No-op re-run.
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0);
    let p = r.targets[0].planned.unwrap();
    assert_eq!((p.copy, p.update, p.trash_files, p.mkdir), (0, 0, 0, 0));

    // Modify.
    f.write("a.txt", "alpha, longer now");
    let r = f.run(&cfg, false);
    assert_eq!(r.targets[0].updated, 1);
    assert_eq!(fs::read_to_string(f.dst.join("a.txt")).unwrap(), "alpha, longer now");

    // Delete a file and a folder: both go to the trash, not away.
    fs::remove_file(f.src.join("a.txt")).unwrap();
    fs::remove_dir_all(f.src.join("sub/deep")).unwrap();
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].trashed, 2);
    assert_eq!(user_tree(&f.dst), ["sub/", "sub/b.txt"]);
    let mut trashed = trash_files(&f.dst);
    trashed.sort();
    assert_eq!(trashed, ["a.txt", "sub/deep/c.txt"]);
    assert_eq!(f.db.index_count("tgt_a").unwrap(), 1);

    let h = f.db.history(10, None).unwrap();
    assert_eq!(h.len(), 4);
    assert_eq!(h[0].jobs[0].files_trashed, 2);
}

#[test]
fn deletion_limit_without_terminal_skips_deletes_and_exits_5() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    for i in 0..20 {
        f.write(&format!("f{i:02}.txt"), "x");
    }
    assert_eq!(f.run(&cfg, false).exit_code, 0);
    for i in 0..15 {
        fs::remove_file(f.src.join(format!("f{i:02}.txt"))).unwrap();
    }
    f.write("new.txt", "new");

    // 15 of 21 files (> 25 %, > 10 files): tripped. NullUi = nobody to ask.
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 5, "{r:#?}");
    assert_eq!(r.deletes_confirmed, Some(false));
    let j = &r.targets[0];
    assert_eq!(j.status, JobStatus::DeletesSkipped);
    assert_eq!(j.deletions, Some("skipped_over_limit"));
    assert_eq!(j.copied, 1, "copies still run");
    assert!(f.dst.join("new.txt").exists());
    assert!(f.dst.join("f00.txt").exists(), "nothing deleted");
    assert!(trash_files(&f.dst).is_empty());

    // --yes confirms: every delete proceeds.
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 0);
    assert_eq!(r.deletes_confirmed, Some(true));
    assert_eq!(r.targets[0].trashed, 15);
    assert!(!f.dst.join("f00.txt").exists());
}

/// A UI that answers the prompt and records whether it was asked.
struct Answer(bool, Mutex<Vec<usize>>);

impl RunUi for Answer {
    fn event(&self, _e: &Event) {}
    fn confirm_deletions(&self, jobs: &[TrippedJob]) -> Option<bool> {
        self.1.lock().unwrap().push(jobs.len());
        Some(self.0)
    }
}

#[test]
fn confirmation_is_asked_once_for_all_jobs() {
    let mut f = Fixture::new();
    let dst2 = f.root.join("dst2");
    let text = format!(
        r#"version = 1
[[sources]]
id = "s1"
name = "One"
path = '{src}'
[[sources.targets]]
id = "t1"
kind = "local"
path = '{d1}'
[[sources.targets]]
id = "t2"
kind = "local"
path = '{d2}'
"#,
        src = f.src.display(),
        d1 = f.dst.display(),
        d2 = dst2.display()
    );
    let cfg = config::parse_str(&text).unwrap();
    for i in 0..12 {
        f.write(&format!("{i}"), "x");
    }
    f.run(&cfg, false);
    for i in 0..12 {
        fs::remove_file(f.src.join(format!("{i}"))).unwrap();
    }
    f.write("keep", "k");
    let ui = Answer(true, Mutex::new(vec![]));
    let r = f.run_with(&cfg, req(false), &ui, &Cancel::new(), SystemTime::now());
    assert_eq!(*ui.1.lock().unwrap(), [2], "one prompt listing both jobs");
    assert_eq!(r.exit_code, 0);
    assert!(r.targets.iter().all(|t| t.trashed == 12));

    // Declining: copies happen, deletes do not, exit 5.
    for i in 0..12 {
        f.write(&format!("{i}"), "x");
    }
    f.run(&cfg, false);
    for i in 0..12 {
        fs::remove_file(f.src.join(format!("{i}"))).unwrap();
    }
    let ui = Answer(false, Mutex::new(vec![]));
    let r = f.run_with(&cfg, req(false), &ui, &Cancel::new(), SystemTime::now());
    assert_eq!(r.exit_code, 5);
    assert!(r.targets.iter().all(|t| t.status == JobStatus::DeletesSkipped));
}

#[test]
fn missing_or_empty_source_is_a_hard_stop() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("a", "1");
    f.write("b", "2");
    assert_eq!(f.run(&cfg, false).exit_code, 0);

    // Source emptied (e.g. unmounted): --yes does not override.
    fs::remove_file(f.src.join("a")).unwrap();
    fs::remove_file(f.src.join("b")).unwrap();
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 5);
    assert_eq!(r.targets[0].status, JobStatus::Guarded);
    assert!(r.sources[0].guard.as_deref().unwrap().contains("empty"));
    assert_eq!(user_tree(&f.dst), ["a", "b"]);

    // Missing source folder.
    fs::remove_dir(&f.src).unwrap();
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 5);
    assert!(r.sources[0].guard.as_deref().unwrap().contains("missing"));
    assert_eq!(user_tree(&f.dst), ["a", "b"]);

    // Explicit override mirrors the empty folder (into the trash).
    fs::create_dir(&f.src).unwrap();
    let mut rq = req(true);
    rq.allow_empty_source = true;
    let r = f.run_with(&cfg, rq, &NullUi, &Cancel::new(), SystemTime::now());
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(user_tree(&f.dst).is_empty());
    assert_eq!(trash_files(&f.dst).len(), 2);
}

#[test]
fn exclusions_are_not_copied_and_excluded_target_files_stay() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("keep.txt", "k");
    f.write("app.log", "excluded");
    f.write("Thumbs.db", "junk");
    fs::create_dir_all(&f.dst).unwrap();
    f.run(&cfg, true); // adopt the (empty) folder
    assert_eq!(user_tree(&f.dst), ["keep.txt"]);
    // A file at the target that the rules now exclude is left alone.
    fs::write(f.dst.join("old.log"), "kept").unwrap();
    let r = f.run(&cfg, false);
    assert_eq!(r.targets[0].planned.unwrap().excluded_at_target, 1);
    assert!(f.dst.join("old.log").exists());
    assert_eq!(r.targets[0].excluded, 2);
}

#[test]
fn trash_is_pruned_after_retention() {
    let mut f = Fixture::new();
    let cfg = f.config("trash_retention_days = 30");
    f.write("a", "1");
    f.write("b", "2");
    let t0 = SystemTime::now();
    f.run_with(&cfg, req(false), &NullUi, &Cancel::new(), t0);
    fs::remove_file(f.src.join("a")).unwrap();
    f.run_with(&cfg, req(false), &NullUi, &Cancel::new(), t0);
    assert_eq!(trash_files(&f.dst), ["a"]);
    // 29 days later: kept. 31 days later: pruned.
    f.run_with(
        &cfg,
        req(false),
        &NullUi,
        &Cancel::new(),
        t0 + Duration::from_secs(29 * 86_400),
    );
    assert_eq!(trash_files(&f.dst), ["a"]);
    f.run_with(
        &cfg,
        req(false),
        &NullUi,
        &Cancel::new(),
        t0 + Duration::from_secs(31 * 86_400),
    );
    assert!(trash_files(&f.dst).is_empty());
}

#[test]
fn locked_source_exits_4() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("a", "1");
    let _held = match f.locks.lock_source("src_a", "pid 1 (gui)").unwrap() {
        TryLock::Acquired(g) => g,
        TryLock::Held(_) => unreachable!(),
    };
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 4);
    assert_eq!(r.targets[0].status, JobStatus::Locked);
    assert!(r.sources[0].locked_by.as_deref().unwrap().contains("gui"));
    assert!(!f.dst.exists());
}

#[test]
fn unmarked_non_empty_target_is_not_touched_without_confirmation() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("a", "1");
    fs::create_dir_all(&f.dst).unwrap();
    fs::write(f.dst.join("precious.doc"), "someone else's").unwrap();
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 5);
    assert_eq!(r.targets[0].status, JobStatus::Guarded);
    assert_eq!(user_tree(&f.dst), ["precious.doc"]);
    assert!(!f.dst.join(".rustash-job").exists());

    // Confirmed: adopted, mirrored, the stranger goes to the trash.
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["a"]);
    assert_eq!(trash_files(&f.dst), ["precious.doc"]);
}

#[test]
fn unavailable_and_disabled_targets() {
    let mut f = Fixture::new();
    let gone = f.root.join("not-mounted/Backup");
    let text = format!(
        r#"version = 1
[providers.onedrive]
enabled = false
[[sources]]
id = "s1"
name = "One"
path = '{src}'
[[sources.targets]]
id = "t1"
kind = "local"
path = '{gone}'
[[sources.targets]]
id = "t2"
kind = "onedrive"
path = "Docs"
"#,
        src = f.src.display(),
        gone = gone.display()
    );
    let cfg = config::parse_str(&text).unwrap();
    f.write("a", "1");
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 6, "nothing could run: {r:#?}");
    assert_eq!(r.targets[0].status, JobStatus::Unavailable);
    assert_eq!(r.targets[1].status, JobStatus::SkippedDisabled);
    assert!(!gone.exists(), "never creates a missing drive path");

    // With a working target next to it, the disabled one is just skipped.
    let text = text.replace(&gone.display().to_string(), &f.dst.display().to_string());
    let cfg = config::parse_str(&text).unwrap();
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0);
    assert_eq!(r.summary.skipped, 1);
}

#[test]
fn dry_run_changes_nothing() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("a", "1");
    let mut rq = req(false);
    rq.dry_run = true;
    let r = f.run_with(&cfg, rq, &NullUi, &Cancel::new(), SystemTime::now());
    assert_eq!(r.exit_code, 0);
    assert_eq!(r.targets[0].copied, 1);
    assert!(!f.dst.exists());
    assert!(f.db.history(1, None).unwrap()[0].dry_run);
}

#[test]
fn type_changes_replace_through_trash() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("x", "file");
    f.write("y/inner", "in dir");
    f.run(&cfg, false);
    fs::remove_file(f.src.join("x")).unwrap();
    f.write("x/now-a-dir", "d");
    fs::remove_dir_all(f.src.join("y")).unwrap();
    f.write("y", "now a file");
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["x/", "x/now-a-dir", "y"]);
    let mut t = trash_files(&f.dst);
    t.sort();
    assert_eq!(t, ["x", "y/inner"]);
}

/// Local backend that claims to be case-insensitive (like NTFS, exFAT or a
/// cloud drive), to exercise collision handling on a Linux test machine.
struct CaseInsensitive(LocalBackend);

impl Backend for CaseInsensitive {
    fn kind(&self) -> TargetKind {
        self.0.kind()
    }
    fn location(&self) -> String {
        self.0.location()
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            case_insensitive: true,
            ..self.0.capabilities()
        }
    }
    fn probe(&self) -> Health {
        self.0.probe()
    }
    fn root_exists(&self) -> BResult<bool> {
        self.0.root_exists()
    }
    fn create_root(&self) -> BResult<()> {
        self.0.create_root()
    }
    fn read_marker(&self) -> BResult<Option<String>> {
        self.0.read_marker()
    }
    fn write_marker(&self, c: &str) -> BResult<()> {
        self.0.write_marker(c)
    }
    fn list(&self, c: &Cancel) -> BResult<Listing> {
        self.0.list(c)
    }
    fn list_dir_names(&self, r: &str) -> BResult<Vec<String>> {
        self.0.list_dir_names(r)
    }
    fn mkdir_all(&self, r: &str) -> BResult<()> {
        self.0.mkdir_all(r)
    }
    fn put(&self, r: &str, s: &Path, m: &Meta, p: &mut dyn FnMut(u64), c: &Cancel) -> BResult<()> {
        self.0.put(r, s, m, p, c)
    }
    fn set_meta(&self, r: &str, m: &Meta) -> BResult<()> {
        self.0.set_meta(r, m)
    }
    fn rename(&self, a: &str, b: &str) -> BResult<()> {
        self.0.rename(a, b)
    }
    fn remove_all(&self, r: &str) -> BResult<()> {
        self.0.remove_all(r)
    }
    fn hash(&self, r: &str, c: &Cancel) -> BResult<Option<String>> {
        self.0.hash(r, c)
    }
    fn stat(&self, r: &str) -> BResult<Option<RemoteEntry>> {
        self.0.stat(r)
    }
}

#[test]
fn unicode_and_case_collisions() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("Report.txt", "upper");
    f.write("report.txt", "lower");
    f.write("Caf\u{e9}.txt", "nfc");
    let open =
        |t: &Target| -> Result<Box<dyn Backend>, String> { Ok(Box::new(CaseInsensitive(LocalBackend::new(&t.path)))) };
    let cancel = Cancel::new();
    let r = engine::run(
        RunEnv {
            config: &cfg,
            state: &mut f.db,
            locks: &f.locks,
            open: &open,
            ui: &NullUi,
            cancel: &cancel,
            now: SystemTime::now(),
        },
        &req(false),
    )
    .unwrap();
    assert_eq!(r.exit_code, 0);
    let j = &r.targets[0];
    assert_eq!(j.copied, 2);
    // A case-insensitive source (NTFS default) cannot hold both names: the
    // second write replaced the first, so there is no collision to report.
    let source_case_sensitive = fs::read_dir(&f.src).unwrap().count() == 3;
    if source_case_sensitive {
        assert!(
            j.issues
                .iter()
                .any(|i| i.kind == "case_conflict" && i.path.as_deref() == Some("report.txt"))
        );
        assert_eq!(fs::read_to_string(f.dst.join("Report.txt")).unwrap(), "upper");
        assert!(!user_tree(&f.dst).contains(&"report.txt".to_string()));
    } else {
        assert!(j.issues.iter().all(|i| i.kind != "case_conflict"), "{:?}", j.issues);
        assert_eq!(fs::read_to_string(f.dst.join("Report.txt")).unwrap(), "lower");
    }

    // A target holding the decomposed (NFD) spelling is renamed, not duplicated.
    let mut g = Fixture::new();
    let cfg = g.config("");
    g.write("Caf\u{e9}.txt", "nfc");
    g.run(&cfg, false);
    fs::rename(g.dst.join("Caf\u{e9}.txt"), g.dst.join("Cafe\u{301}.txt")).unwrap();
    let r = g.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(user_tree(&g.dst), ["Caf\u{e9}.txt"]);
    assert!(trash_files(&g.dst).is_empty());
}

/// Cancels the run in the middle of the first file copy (after one chunk).
struct CancelOnStart(Cancel);

impl RunUi for CancelOnStart {
    fn event(&self, e: &Event) {
        if matches!(e, Event::Progress { bytes_done, .. } if *bytes_done > 0) {
            self.0.cancel();
        }
    }
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}

#[test]
fn cancellation_leaves_no_partial_files_and_exits_130() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    fs::write(f.src.join("big.bin"), vec![1u8; 4 << 20]).unwrap();
    let cancel = Cancel::new();
    let ui = CancelOnStart(cancel.clone());
    let r = f.run_with(&cfg, req(false), &ui, &cancel, SystemTime::now());
    assert_eq!(r.exit_code, 130);
    assert!(r.cancelled);
    assert_eq!(r.targets[0].status, JobStatus::Cancelled);
    assert!(
        !f.dst.join("big.bin").exists(),
        "the interrupted file is not at the target"
    );
    assert!(
        tree(&f.dst).iter().all(|p| !p.contains(".rustash-part-")),
        "{:?}",
        tree(&f.dst)
    );
    assert_eq!(f.db.history(1, None).unwrap()[0].status, "cancelled");
    // The next run completes normally.
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0);
    assert_eq!(user_tree(&f.dst), ["big.bin"]);
    assert_eq!(fs::metadata(f.dst.join("big.bin")).unwrap().len(), 4 << 20);
}

#[test]
fn leftover_part_files_are_cleaned_up() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("a", "1");
    f.run(&cfg, false);
    fs::write(f.dst.join(".a.rustash-part-dead"), "partial").unwrap();
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0);
    assert_eq!(tree(&f.dst).iter().filter(|p| p.contains("rustash-part")).count(), 0);
}

/// A config with one local target and a custom `[[sources]]` body.
fn config_with(f: &Fixture, path: &Path, source_extra: &str) -> Config {
    let text = format!(
        r#"
version = 1
[[sources]]
id = "src_a"
name = "Docs"
path = '{}'
{source_extra}
[[sources.targets]]
id = "tgt_a"
kind = "local"
path = '{}'
"#,
        path.display(),
        f.dst.display()
    );
    let c = config::parse_str(&text).unwrap();
    assert!(c.validate().is_empty(), "{:?}", c.validate());
    c
}

/// Items unchecked in the GUI's "What to back up" tree are stored in
/// `[sources.deselected]` (always anchored at the source root): they are not
/// copied, and anything new inside a checked folder is.
#[test]
fn tree_selection_skips_unchecked_items_and_picks_up_new_files() {
    let mut f = Fixture::new();
    let cfg = config_with(
        &f,
        &f.src.clone(),
        "[sources.deselected]\nfolders = [\"Archive\"]\nfiles = [\"/Work/draft.txt\"]",
    );
    f.write("top.txt", "t");
    f.write("Work/a.txt", "a");
    f.write("Work/draft.txt", "d");
    f.write("Archive/x.txt", "x");
    f.write(
        "Other/Archive/y.txt",
        "anchored: only the top-level Archive is unchecked",
    );
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(
        user_tree(&f.dst),
        [
            "Other/",
            "Other/Archive/",
            "Other/Archive/y.txt",
            "Work/",
            "Work/a.txt",
            "top.txt"
        ]
    );

    // New files in checked folders (and new folders in them) are backed up
    // without touching the selection.
    f.write("Work/new.txt", "n");
    f.write("Work/sub/deep.txt", "d");
    f.write("added-later.txt", "l");
    f.write("Archive/more.txt", "still unchecked");
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let t = user_tree(&f.dst);
    for want in ["Work/new.txt", "Work/sub/deep.txt", "added-later.txt"] {
        assert!(t.contains(&want.to_owned()), "{want} missing from {t:?}");
    }
    assert!(
        !t.iter().any(|p| p.starts_with("Archive") || p == "Work/draft.txt"),
        "{t:?}"
    );
}

/// Unchecking something in the tree that was already backed up removes it
/// from the destination on the next run: it goes to the trash and counts as
/// a deletion (deletion limit included), like a file deleted from the source.
#[test]
fn unchecking_backed_up_items_trashes_them_at_the_destination() {
    let mut f = Fixture::new();
    f.write("keep.txt", "k");
    f.write("Archive/a.txt", "a");
    f.write("Archive/b.txt", "b");
    f.write("draft.txt", "d");
    let whole = config_with(&f, &f.src.clone(), "");
    assert_eq!(f.run(&whole, true).exit_code, 0);
    assert_eq!(
        user_tree(&f.dst),
        ["Archive/", "Archive/a.txt", "Archive/b.txt", "draft.txt", "keep.txt"]
    );

    let partial = config_with(
        &f,
        &f.src.clone(),
        "[sources.deselected]\nfolders = [\"Archive\"]\nfiles = [\"draft.txt\"]",
    );
    // A dry run shows them as deletions and changes nothing.
    let mut dry = req(false);
    dry.dry_run = true;
    let r = f.run_with(&partial, dry, &NullUi, &Cancel::new(), SystemTime::now());
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let planned = r.targets[0].planned.unwrap();
    assert_eq!(planned.trash_files, 3);
    assert_eq!(planned.excluded_at_target, 0);
    assert_eq!(user_tree(&f.dst).len(), 5);
    // The exclusion preview lists them as "moved to the trash", not "kept".
    let open = |t: &Target| rustash_backends::open(t);
    let pv = rustash_core::preview::preview(&partial, &partial.sources[0], &open, &Cancel::new()).unwrap();
    assert!(pv.targets[0].now_excluded.is_empty(), "{:?}", pv.targets[0]);
    let mut to_trash = pv.targets[0].to_trash.clone();
    to_trash.sort();
    assert_eq!(to_trash, ["Archive/a.txt", "Archive/b.txt", "draft.txt"]);
    assert!(pv.rules.is_empty(), "tree unchecks are not listed as rules");

    // yes = false: a 4-file folder is under the small-folder floor, so no
    // confirmation is needed and the deletes go ahead, to the trash.
    let r = f.run(&partial, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].trashed, 3, "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["keep.txt"]);
    let mut trashed = trash_files(&f.dst);
    trashed.sort();
    assert_eq!(trashed, ["Archive/a.txt", "Archive/b.txt", "draft.txt"]);
    // Nothing more happens on the next run.
    let r = f.run(&partial, false);
    assert_eq!(r.targets[0].planned.unwrap().trash_files, 0);
}

/// Tree unchecks that exceed the deletion limit trigger the usual one-time
/// confirmation; without it nothing is deleted.
#[test]
fn unchecking_over_the_deletion_limit_asks_first() {
    let mut f = Fixture::new();
    for i in 0..20 {
        f.write(&format!("Archive/f{i:02}.txt"), "x");
    }
    f.write("keep.txt", "k");
    let whole = config_with(&f, &f.src.clone(), "");
    assert_eq!(f.run(&whole, true).exit_code, 0);

    let partial = config_with(&f, &f.src.clone(), "[sources.deselected]\nfolders = [\"Archive\"]");
    // 20 of 21 files: over 25 %. NullUi = nobody to ask.
    let r = f.run(&partial, false);
    assert_eq!(r.exit_code, 5, "{r:#?}");
    assert_eq!(r.deletes_confirmed, Some(false));
    assert_eq!(r.targets[0].status, JobStatus::DeletesSkipped);
    assert_eq!(r.targets[0].deletions, Some("skipped_over_limit"));
    assert_eq!(r.targets[0].planned.unwrap().trash_files, 20);
    assert_eq!(user_tree(&f.dst).len(), 22, "nothing deleted");
    assert!(trash_files(&f.dst).is_empty());

    // Confirmed: they go to the trash.
    let r = f.run(&partial, true);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].trashed, 20);
    assert_eq!(user_tree(&f.dst), ["keep.txt"]);
    assert_eq!(trash_files(&f.dst).len(), 20);
}

/// Exclusion rules (the Exclusions tab, hand-written rules, and anchored
/// `/rel` entries saved by the old "Choose subfolders" tree) still keep their
/// copies at the destination: nothing reaches the trash or the limit.
#[test]
fn exclusion_rules_keep_destination_copies() {
    let mut f = Fixture::new();
    f.write("keep.txt", "k");
    f.write("Archive/a.txt", "a");
    f.write("Archive/b.txt", "b");
    f.write("draft.txt", "d");
    f.write("notes.tmp", "t");
    let whole = config_with(&f, &f.src.clone(), "");
    assert_eq!(f.run(&whole, true).exit_code, 0);
    assert_eq!(user_tree(&f.dst).len(), 6);

    let partial = config_with(
        &f,
        &f.src.clone(),
        "[sources.exclude]\nfolders = [\"/Archive\"]\nfiles = [\"/draft.txt\"]\npatterns = [\"*.tmp\"]",
    );
    // yes = false: a delete would need confirmation; none is needed.
    let r = f.run(&partial, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let planned = r.targets[0].planned.unwrap();
    assert_eq!(planned.trash_files, 0);
    assert_eq!(planned.excluded_at_target, 4);
    assert_eq!(
        user_tree(&f.dst),
        [
            "Archive/",
            "Archive/a.txt",
            "Archive/b.txt",
            "draft.txt",
            "keep.txt",
            "notes.tmp"
        ]
    );
    assert!(trash_files(&f.dst).is_empty());
    // ... and they are no longer updated.
    f.write("draft.txt", "changed");
    f.run(&partial, false);
    assert_eq!(fs::read_to_string(f.dst.join("draft.txt")).unwrap(), "d");
}

/// `kind = "file"`: the source manages only its own file at the target.
#[test]
fn file_source_backs_up_just_that_file() {
    let mut f = Fixture::new();
    f.write("report.pdf", "v1");
    f.write("other.txt", "not part of the source");
    f.write("sub/x.txt", "nor this");
    let file = f.src.join("report.pdf");
    // Rules cannot drop the picked file (even a matching pattern).
    let cfg = config_with(&f, &file, "kind = \"file\"\n[sources.exclude]\npatterns = [\"*.pdf\"]");
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["report.pdf"]);

    f.write("report.pdf", "v2 longer");
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 0);
    assert_eq!(r.targets[0].planned.unwrap().update, 1);
    assert_eq!(fs::read_to_string(f.dst.join("report.pdf")).unwrap(), "v2 longer");

    // A folder where the file was is not backed up (and nothing is deleted).
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    let r = f.run(&cfg, true);
    assert_ne!(r.exit_code, 0);
    assert!(r.sources[0].guard.as_deref().unwrap().contains("not a file"), "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["report.pdf"]);
}

/// A file source never cleans its destination folder: other files and
/// folders there (made before or after) are left alone, not trashed.
#[test]
fn file_source_leaves_other_destination_entries_alone() {
    let mut f = Fixture::new();
    f.write("report.pdf", "v1");
    let file = f.src.join("report.pdf");
    // The destination already holds a sibling file and folder.
    fs::create_dir_all(f.dst.join("Photos/2024")).unwrap();
    fs::write(f.dst.join("Photos/2024/a.jpg"), "jpg").unwrap();
    fs::write(f.dst.join("notes.txt"), "mine").unwrap();
    let cfg = config_with(&f, &file, "kind = \"file\"");

    // yes = false: nothing may need a confirmation, nothing is deleted.
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let planned = r.targets[0].planned.unwrap();
    assert_eq!((planned.copy, planned.trash_files), (1, 0));
    assert_eq!(r.deletes_confirmed, None, "no confirmation was needed: {r:#?}");
    let want = [
        "Photos/",
        "Photos/2024/",
        "Photos/2024/a.jpg",
        "notes.txt",
        "report.pdf",
    ];
    assert_eq!(user_tree(&f.dst), want);

    // Later additions next to it are left alone too; the file still updates.
    fs::write(f.dst.join("later.txt"), "added by hand").unwrap();
    f.write("report.pdf", "v2 longer");
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let planned = r.targets[0].planned.unwrap();
    assert_eq!((planned.update, planned.trash_files), (1, 0));
    assert_eq!(fs::read_to_string(f.dst.join("report.pdf")).unwrap(), "v2 longer");
    assert_eq!(fs::read_to_string(f.dst.join("later.txt")).unwrap(), "added by hand");
    assert_eq!(fs::read_to_string(f.dst.join("notes.txt")).unwrap(), "mine");
    assert!(f.dst.join("Photos/2024/a.jpg").exists());
    assert!(trash_files(&f.dst).is_empty());

    // Missing source file: a hard stop that changes nothing.
    fs::remove_file(&file).unwrap();
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 5, "{r:#?}");
    let guard = r.sources[0].guard.as_deref().unwrap();
    assert!(guard.contains("source file") && guard.contains("missing"), "{guard}");
    assert!(f.dst.join("report.pdf").exists());

    // Even with --allow-empty-source the copy is not deleted.
    let mut allow = req(true);
    allow.allow_empty_source = true;
    let r = f.run_with(&cfg, allow, &NullUi, &Cancel::new(), SystemTime::now());
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].planned.unwrap().trash_files, 0);
    assert_eq!(
        user_tree(&f.dst),
        [
            "Photos/",
            "Photos/2024/",
            "Photos/2024/a.jpg",
            "later.txt",
            "notes.txt",
            "report.pdf"
        ]
    );
    assert!(trash_files(&f.dst).is_empty());
}

/// A folder with the file's name at the destination is not replaced.
#[test]
fn file_source_does_not_replace_a_folder_of_the_same_name() {
    let mut f = Fixture::new();
    f.write("report.pdf", "v1");
    fs::create_dir_all(f.dst.join("report.pdf")).unwrap();
    fs::write(f.dst.join("report.pdf/inner.txt"), "keep").unwrap();
    let cfg = config_with(&f, &f.src.join("report.pdf"), "kind = \"file\"");
    let r = f.run(&cfg, true);
    assert_ne!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].status, JobStatus::Failed, "{r:#?}");
    assert!(f.dst.join("report.pdf/inner.txt").exists());
    assert!(trash_files(&f.dst).is_empty());
}

/// Several sources, all backing up into the fixture's one destination folder.
/// Each entry: (id, name, path, kind). Target ids are `t_<id>`.
fn shared_config(f: &Fixture, sources: &[(&str, &str, &Path, &str)]) -> Config {
    let mut text = String::from("version = 1\n");
    for (id, name, path, kind) in sources {
        text.push_str(&format!(
            "[[sources]]\nid = \"{id}\"\nname = \"{name}\"\npath = '{}'\nkind = \"{kind}\"\n\
             [[sources.targets]]\nid = \"t_{id}\"\nkind = \"local\"\npath = '{}'\n",
            path.display(),
            f.dst.display()
        ));
    }
    let c = config::parse_str(&text).unwrap();
    assert!(c.validate().is_empty(), "{:?}", c.validate());
    c
}

fn run_named(f: &mut Fixture, cfg: &Config, name: &str, yes: bool) -> RunReport {
    let mut r = req(yes);
    r.selection = Selection::Named(vec![name.into()]);
    f.run_with(cfg, r, &NullUi, &Cancel::new(), SystemTime::now())
}

fn marker(f: &Fixture) -> String {
    fs::read_to_string(f.dst.join(".rustash-job")).unwrap()
}

/// File sources from different jobs share one destination folder: each adds
/// and updates only its own file, on every run, separately or together.
#[test]
fn file_sources_share_a_destination_folder() {
    let mut f = Fixture::new();
    f.write("a/report.pdf", "r1");
    f.write("b/budget.xlsx", "b1");
    fs::create_dir_all(&f.dst).unwrap();
    fs::write(f.dst.join("by-hand.txt"), "mine").unwrap();
    let cfg = shared_config(
        &f,
        &[
            ("src_r", "Report", &f.src.join("a/report.pdf"), "file"),
            ("src_b", "Budget", &f.src.join("b/budget.xlsx"), "file"),
        ],
    );
    // One at a time: the second joins the folder the first set up.
    let r = run_named(&mut f, &cfg, "Report", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(marker(&f).contains("shared = \"files\""), "{}", marker(&f));
    let r = run_named(&mut f, &cfg, "Budget", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.deletes_confirmed, None, "nothing to confirm: {r:#?}");
    assert_eq!(user_tree(&f.dst), ["budget.xlsx", "by-hand.txt", "report.pdf"]);

    // Repeated runs, both in one run: each updates only its own file.
    for i in 2..4 {
        f.write("a/report.pdf", &format!("r{i} {}", "x".repeat(i)));
        let r = f.run(&cfg, false);
        assert_eq!(r.exit_code, 0, "{r:#?}");
        let p: Vec<_> = r.targets.iter().map(|t| t.planned.unwrap()).collect();
        assert_eq!((p[0].update, p[0].trash_files), (1, 0));
        assert_eq!((p[1].copy, p[1].update, p[1].trash_files), (0, 0, 0));
        assert_eq!(
            fs::read_to_string(f.dst.join("report.pdf")).unwrap(),
            format!("r{i} {}", "x".repeat(i))
        );
        assert_eq!(fs::read_to_string(f.dst.join("budget.xlsx")).unwrap(), "b1");
        assert_eq!(fs::read_to_string(f.dst.join("by-hand.txt")).unwrap(), "mine");
    }
    assert!(trash_files(&f.dst).is_empty());

    // A fresh folder set up by both in the same run works too.
    fs::remove_dir_all(&f.dst).unwrap();
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["budget.xlsx", "report.pdf"]);
}

/// Two file sources with the same file name in one folder: the last run
/// wins, without an error or a confirmation.
#[test]
fn same_name_file_sources_last_run_wins() {
    let mut f = Fixture::new();
    f.write("laptop/notes.txt", "from laptop");
    f.write("desk/notes.txt", "from desk, longer");
    let cfg = shared_config(
        &f,
        &[
            ("src_l", "Laptop", &f.src.join("laptop/notes.txt"), "file"),
            ("src_d", "Desk", &f.src.join("desk/notes.txt"), "file"),
        ],
    );
    let r = run_named(&mut f, &cfg, "Laptop", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let r = run_named(&mut f, &cfg, "Desk", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.deletes_confirmed, None);
    assert_eq!(
        fs::read_to_string(f.dst.join("notes.txt")).unwrap(),
        "from desk, longer"
    );
    let r = run_named(&mut f, &cfg, "Laptop", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(fs::read_to_string(f.dst.join("notes.txt")).unwrap(), "from laptop");
    assert!(trash_files(&f.dst).is_empty(), "an overwrite is not a delete");
    assert_eq!(user_tree(&f.dst), ["notes.txt"]);
}

/// A folder source refuses a folder that file sources use (its mirror would
/// trash their files), even with --yes; nothing is touched.
#[test]
fn folder_source_refuses_a_folder_shared_by_file_sources() {
    let mut f = Fixture::new();
    f.write("a/report.pdf", "r1");
    f.write("tree/x.txt", "x");
    let cfg = shared_config(
        &f,
        &[
            ("src_r", "Report", &f.src.join("a/report.pdf"), "file"),
            ("src_t", "Tree", &f.src.join("tree"), "folder"),
        ],
    );
    let r = run_named(&mut f, &cfg, "Report", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let r = run_named(&mut f, &cfg, "Tree", true);
    assert_ne!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].status, JobStatus::Failed, "{r:#?}");
    let msg = r.targets[0].message.as_deref().unwrap();
    assert!(
        msg.contains("single-file backups") && msg.contains("Choose another destination folder"),
        "{msg}"
    );
    assert_eq!(user_tree(&f.dst), ["report.pdf"]);
    assert!(marker(&f).contains("shared = \"files\""));
    // The dry run says so too.
    let mut dry = req(true);
    dry.dry_run = true;
    dry.selection = Selection::Named(vec!["Tree".into()]);
    let r = f.run_with(&cfg, dry, &NullUi, &Cancel::new(), SystemTime::now());
    assert_eq!(r.targets[0].status, JobStatus::Failed, "{r:#?}");

    // Both in one run, into a fresh folder: the folder source (first in the
    // config here) takes it, and the file source is refused before copying.
    fs::remove_dir_all(&f.dst).unwrap();
    let cfg = shared_config(
        &f,
        &[
            ("src_t", "Tree", &f.src.join("tree"), "folder"),
            ("src_r", "Report", &f.src.join("a/report.pdf"), "file"),
        ],
    );
    let r = f.run(&cfg, true);
    assert_eq!(r.targets[0].status, JobStatus::Ok, "{r:#?}");
    assert_eq!(r.targets[1].status, JobStatus::Failed, "{r:#?}");
    assert!(
        r.targets[1]
            .message
            .as_deref()
            .unwrap()
            .contains("folder source \"Tree\""),
        "{r:#?}"
    );
    assert_eq!(user_tree(&f.dst), ["x.txt"]);
}

/// A file source refuses a folder that a folder source mirrors (the mirror's
/// next run would trash the file), even with --yes.
#[test]
fn file_source_refuses_a_folder_source_mirror() {
    let mut f = Fixture::new();
    f.write("a/report.pdf", "r1");
    f.write("tree/x.txt", "x");
    let cfg = shared_config(
        &f,
        &[
            ("src_t", "Tree", &f.src.join("tree"), "folder"),
            ("src_r", "Report", &f.src.join("a/report.pdf"), "file"),
        ],
    );
    let r = run_named(&mut f, &cfg, "Tree", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let r = run_named(&mut f, &cfg, "Report", true);
    assert_ne!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].status, JobStatus::Failed, "{r:#?}");
    let msg = r.targets[0].message.as_deref().unwrap();
    assert!(msg.contains("mirror of folder source \"Tree\""), "{msg}");
    assert_eq!(user_tree(&f.dst), ["x.txt"]);
    assert!(marker(&f).contains("job = \"src_t/t_src_t\""));
    // The mirror keeps working.
    let r = run_named(&mut f, &cfg, "Tree", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
}

/// Markers written before folders could be shared (`job = "..."`, also by
/// file sources) are still read: the owner keeps working, another file
/// source joins (and the marker becomes the shared one), a folder source is
/// refused, and a marker of an unknown job still asks first.
#[test]
fn old_single_owner_markers_still_work() {
    let mut f = Fixture::new();
    f.write("a/report.pdf", "r1");
    f.write("b/budget.xlsx", "b1");
    f.write("tree/x.txt", "x");
    let cfg = shared_config(
        &f,
        &[
            ("src_r", "Report", &f.src.join("a/report.pdf"), "file"),
            ("src_b", "Budget", &f.src.join("b/budget.xlsx"), "file"),
            ("src_t", "Tree", &f.src.join("tree"), "folder"),
        ],
    );
    let old = |job: &str| {
        format!(
            "# Rustash job root: this folder is a one-way mirror managed by Rustash.\n\
             # Files deleted from the source wait in .rustash/trash for a while.\n\
             job = \"{job}\"\nsource_name = \"Report\"\ncreated = \"2026-12-01T10:00:00Z\"\n"
        )
    };
    fs::create_dir_all(&f.dst).unwrap();
    fs::write(f.dst.join("report.pdf"), "r0 older").unwrap();
    fs::write(f.dst.join(".rustash-job"), old("src_r/t_src_r")).unwrap();

    // The owner: unchanged marker, normal update.
    let r = run_named(&mut f, &cfg, "Report", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(fs::read_to_string(f.dst.join("report.pdf")).unwrap(), "r1");
    assert_eq!(
        marker(&f),
        old("src_r/t_src_r"),
        "an owner does not rewrite its old marker"
    );
    // A folder source is refused by the old marker of a file source.
    let r = run_named(&mut f, &cfg, "Tree", true);
    assert_eq!(r.targets[0].status, JobStatus::Failed, "{r:#?}");
    assert!(
        r.targets[0]
            .message
            .as_deref()
            .unwrap()
            .contains("file source \"Report\""),
        "{r:#?}"
    );
    // Another file source joins; the marker becomes the shared one.
    let r = run_named(&mut f, &cfg, "Budget", false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(marker(&f).contains("shared = \"files\""), "{}", marker(&f));
    let r = f.run(&cfg, false);
    assert_eq!(r.targets[0].status, JobStatus::Ok, "{r:#?}");
    assert_eq!(r.targets[1].status, JobStatus::Ok, "{r:#?}");
    assert_eq!(r.targets[2].status, JobStatus::Failed, "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["budget.xlsx", "report.pdf"]);

    // An old marker of a job not in this config: the old confirmable guard.
    fs::write(f.dst.join(".rustash-job"), old("src_gone/t_1")).unwrap();
    let r = run_named(&mut f, &cfg, "Budget", false);
    assert_eq!(r.exit_code, 5, "{r:#?}");
    assert_eq!(r.targets[0].status, JobStatus::Guarded, "{r:#?}");
    assert!(marker(&f).contains("src_gone"), "declined: nothing changed");
    // Confirmed: adopted as a shared folder.
    let r = run_named(&mut f, &cfg, "Budget", true);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(marker(&f).contains("shared = \"files\""));
}

/// Another run (here: simulated by writing the marker between planning and
/// setup) that claims the folder first wins; this run changes nothing.
#[test]
fn a_folder_claimed_during_planning_is_not_overwritten() {
    struct ClaimOnPlanned(PathBuf);
    impl RunUi for ClaimOnPlanned {
        fn event(&self, e: &Event) {
            if matches!(e, Event::JobPlanned { .. }) {
                fs::create_dir_all(&self.0).unwrap();
                fs::write(self.0.join(".rustash-job"), "job = \"src_t/t_src_t\"\n").unwrap();
            }
        }
        fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
            None
        }
    }
    let mut f = Fixture::new();
    f.write("a/report.pdf", "r1");
    f.write("tree/x.txt", "x");
    let cfg = shared_config(
        &f,
        &[
            ("src_r", "Report", &f.src.join("a/report.pdf"), "file"),
            ("src_t", "Tree", &f.src.join("tree"), "folder"),
        ],
    );
    let mut r = req(false);
    r.selection = Selection::Named(vec!["Report".into()]);
    let ui = ClaimOnPlanned(f.dst.clone());
    let r = f.run_with(&cfg, r, &ui, &Cancel::new(), SystemTime::now());
    assert_eq!(r.targets[0].status, JobStatus::Failed, "{r:#?}");
    assert!(!f.dst.join("report.pdf").exists());
    assert_eq!(marker(&f), "job = \"src_t/t_src_t\"\n");
}

/// A run on this machine waits while another holds the folder's marker lock.
#[test]
fn marker_setup_waits_for_another_run_on_the_same_folder() {
    let mut f = Fixture::new();
    f.write("a/report.pdf", "r1");
    let cfg = shared_config(&f, &[("src_r", "Report", &f.src.join("a/report.pdf"), "file")]);
    let loc = LockDir::new(f.root.join("locks"));
    let held = match loc
        .lock_marker(&f.dst.display().to_string(), "other run", Duration::ZERO)
        .unwrap()
    {
        TryLock::Acquired(g) => g,
        TryLock::Held(_) => panic!("free"),
    };
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
    });
    let r = f.run(&cfg, false);
    t.join().unwrap();
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(f.dst.join("report.pdf").exists());
}

/// Presses Cancel when the first event matching `at` arrives.
struct CancelAt(Cancel, fn(&Event) -> bool);

impl RunUi for CancelAt {
    fn event(&self, e: &Event) {
        if (self.1)(e) {
            self.0.cancel();
        }
    }
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}

/// A mirrored target with one file deleted from the source since (a
/// pending trash move), and the run cancelled at `at`.
fn cancelled_at(at: fn(&Event) -> bool) -> (Fixture, RunReport) {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("keep.txt", "k");
    f.write("gone.txt", "g");
    assert_eq!(f.run(&cfg, false).exit_code, 0);
    fs::remove_file(f.src.join("gone.txt")).unwrap();
    f.write("new/n.txt", "n");
    let cancel = Cancel::new();
    let ui = CancelAt(cancel.clone(), at);
    let r = f.run_with(&cfg, req(true), &ui, &cancel, SystemTime::now());
    assert!(r.cancelled, "{r:#?}");
    assert_eq!(r.exit_code, 130);
    assert_eq!(r.targets[0].status, JobStatus::Cancelled, "{:#?}", r.targets);
    assert_eq!(f.db.history(1, None).unwrap()[0].status, "cancelled");
    // Nothing was trashed or deleted, and no temp file is left behind.
    assert!(f.dst.join("gone.txt").exists());
    assert!(trash_files(&f.dst).is_empty());
    assert!(tree(&f.dst).iter().all(|p| !p.contains(".rustash-part-")));
    (f, r)
}

#[test]
fn cancel_during_scan() {
    let (f, _) = cancelled_at(|e| matches!(e, Event::ScanStarted { .. }));
    assert!(!f.dst.join("new").exists(), "nothing copied after a cancelled scan");
}

#[test]
fn cancel_while_connecting_to_the_destination() {
    let (f, r) = cancelled_at(|e| matches!(e, Event::JobPhase { .. }));
    assert!(!f.dst.join("new").exists());
    assert_eq!(r.targets[0].message.as_deref(), Some("interrupted"));
}

#[test]
fn cancel_while_preparing_skips_cleanup_and_prune() {
    let (f, _) = cancelled_at(|e| {
        matches!(
            e,
            Event::JobPhase {
                phase: rustash_core::report::JobPhase::Preparing,
                ..
            }
        )
    });
    assert!(!f.dst.join("new").exists());
}

#[test]
fn cancel_before_trash_moves_keeps_everything() {
    // Cancelled once the copies are done: the trash phase never starts.
    let (f, r) = cancelled_at(|e| matches!(e, Event::FileDone { action: "copy", .. }));
    assert_eq!(fs::read_to_string(f.dst.join("new/n.txt")).unwrap(), "n");
    assert_eq!(r.targets[0].trashed, 0);
}

#[test]
fn cancel_while_preparing_does_not_prune_expired_trash() {
    let mut f = Fixture::new();
    let cfg = f.config("trash_retention_days = 30");
    f.write("a", "1");
    f.write("b", "2");
    let t0 = SystemTime::now();
    f.run_with(&cfg, req(false), &NullUi, &Cancel::new(), t0);
    fs::remove_file(f.src.join("a")).unwrap();
    f.run_with(&cfg, req(false), &NullUi, &Cancel::new(), t0);
    assert_eq!(trash_files(&f.dst), ["a"]);
    // 31 days later the trash would be pruned, but the run is cancelled first.
    let cancel = Cancel::new();
    let ui = CancelAt(cancel.clone(), |e| {
        matches!(
            e,
            Event::JobPhase {
                phase: rustash_core::report::JobPhase::Preparing,
                ..
            }
        )
    });
    let r = f.run_with(&cfg, req(false), &ui, &cancel, t0 + Duration::from_secs(31 * 86_400));
    assert!(r.cancelled);
    assert_eq!(r.targets[0].status, JobStatus::Cancelled);
    assert_eq!(trash_files(&f.dst), ["a"], "a cancelled run deletes nothing");
}

/// A source with several items (`paths`): two folders from different places
/// and a file. Each lands under its own name at the destination; new items
/// inside a chosen folder are picked up, new siblings of it are not.
#[test]
fn multi_item_source_mirrors_each_item_under_its_name() {
    let mut f = Fixture::new();
    let a = f.root.join("Projects/A");
    let b = f.root.join("Projects/B");
    let c = f.root.join("Elsewhere/C");
    let note = f.root.join("notes.txt");
    for d in [&a, &b, &c] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(a.join("x.txt"), "x").unwrap();
    fs::write(a.join("skip.txt"), "unchecked").unwrap();
    fs::write(a.join("debug.log"), "rule").unwrap();
    fs::write(b.join("not-chosen.txt"), "b").unwrap();
    fs::write(c.join("y.txt"), "y").unwrap();
    fs::write(&note, "n").unwrap();
    let text = format!(
        r#"
version = 1
[[sources]]
id = "src_m"
name = "Mixed"
paths = ['{}', '{}', '{}']
[sources.exclude]
patterns = ["*.log"]
[sources.deselected]
files = ["A/skip.txt"]
[[sources.targets]]
id = "tgt_m"
kind = "local"
path = '{}'
"#,
        a.display(),
        c.display(),
        note.display(),
        f.dst.display()
    );
    let cfg = config::parse_str(&text).unwrap();
    assert!(cfg.validate().is_empty(), "{:?}", cfg.validate());

    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(user_tree(&f.dst), ["A/", "A/x.txt", "C/", "C/y.txt", "notes.txt"]);

    // New file inside a chosen folder: backed up. New sibling folder of a
    // chosen folder: not part of the source.
    fs::write(a.join("new.txt"), "new").unwrap();
    fs::create_dir_all(f.root.join("Projects/D")).unwrap();
    fs::write(f.root.join("Projects/D/d.txt"), "d").unwrap();
    let r = f.run(&cfg, false);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(
        user_tree(&f.dst),
        ["A/", "A/new.txt", "A/x.txt", "C/", "C/y.txt", "notes.txt"]
    );

    // One item emptied (e.g. an unmounted drive): guarded, nothing trashed.
    fs::remove_file(c.join("y.txt")).unwrap();
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 5, "{r:#?}");
    assert!(r.sources[0].guard.as_deref().unwrap().contains("empty"), "{r:#?}");
    assert!(f.dst.join("C/y.txt").is_file());

    // One item missing: guarded too.
    fs::write(c.join("y.txt"), "y").unwrap();
    fs::remove_file(&note).unwrap();
    let r = f.run(&cfg, true);
    assert_eq!(r.exit_code, 5, "{r:#?}");
    assert!(r.sources[0].guard.as_deref().unwrap().contains("missing"), "{r:#?}");
    assert!(f.dst.join("notes.txt").is_file());
}

/// A destination filter (`--target local`, the app's "Run all to Local
/// folders") runs only those destinations, and a source without any of them
/// is not part of the run at all (not locked, not scanned).
#[test]
fn destination_filter_skips_sources_without_such_destinations() {
    let mut f = Fixture::new();
    f.write("a.txt", "a");
    let other = f.root.join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("o.txt"), "o").unwrap();
    let text = format!(
        r#"
version = 1
[providers.onedrive]
enabled = false
[[sources]]
id = "src_a"
name = "Docs"
path = '{}'
[[sources.targets]]
id = "tgt_a"
kind = "local"
path = '{}'
[[sources]]
id = "src_b"
name = "Cloudy"
path = '{}'
[[sources.targets]]
id = "tgt_b"
kind = "onedrive"
path = "Cloudy"
"#,
        f.src.display(),
        f.dst.display(),
        other.display()
    );
    let cfg = config::parse_str(&text).unwrap();
    assert!(cfg.validate().is_empty(), "{:?}", cfg.validate());
    let mut rq = req(false);
    rq.targets = vec!["local".into()];
    let r = f.run_with(&cfg, rq, &NullUi, &Cancel::new(), SystemTime::now());
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.sources.len(), 1, "{r:#?}");
    assert_eq!(r.targets.len(), 1);
    assert_eq!(r.targets[0].target_id, "tgt_a");
    assert!(f.dst.join("a.txt").is_file());
}

/// `deletion_limit = false`: a run that would trip the limit goes ahead
/// without asking (deletes still go to the trash).
#[test]
fn deletion_limit_can_be_switched_off() {
    let mut f = Fixture::new();
    let cfg = f.config("deletion_limit = false");
    assert!(!cfg.settings.safety.deletion_limit);
    for i in 0..20 {
        f.write(&format!("f{i:02}.txt"), "x");
    }
    assert_eq!(f.run(&cfg, false).exit_code, 0);
    for i in 0..15 {
        fs::remove_file(f.src.join(format!("f{i:02}.txt"))).unwrap();
    }
    let ui = Answer(false, Mutex::new(Vec::new()));
    let r = f.run_with(&cfg, req(false), &ui, &Cancel::new(), SystemTime::now());
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(ui.1.lock().unwrap().is_empty(), "never asked");
    assert_eq!(r.targets[0].trashed, 15);
    assert_eq!(trash_files(&f.dst).len(), 15);
}

/// Local backend that behaves like iCloud through rclone for folder
/// creation: slow metadata, and uploads create their parent folders. Records
/// every explicit folder creation, and which happened before the first upload.
struct UploadsMakeFolders {
    inner: LocalBackend,
    mkdirs: Arc<Mutex<Vec<(String, bool)>>>,
    uploaded: Arc<std::sync::atomic::AtomicBool>,
}

impl Backend for UploadsMakeFolders {
    fn kind(&self) -> TargetKind {
        self.inner.kind()
    }
    fn location(&self) -> String {
        self.inner.location()
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            slow_metadata: true,
            put_creates_parents: true,
            ..self.inner.capabilities()
        }
    }
    fn probe(&self) -> Health {
        self.inner.probe()
    }
    fn root_exists(&self) -> BResult<bool> {
        self.inner.root_exists()
    }
    fn create_root(&self) -> BResult<()> {
        self.inner.create_root()
    }
    fn read_marker(&self) -> BResult<Option<String>> {
        self.inner.read_marker()
    }
    fn write_marker(&self, c: &str) -> BResult<()> {
        self.inner.write_marker(c)
    }
    fn list(&self, c: &Cancel) -> BResult<Listing> {
        self.inner.list(c)
    }
    fn list_dir_names(&self, r: &str) -> BResult<Vec<String>> {
        self.inner.list_dir_names(r)
    }
    fn mkdir_all(&self, r: &str) -> BResult<()> {
        let before_uploads = !self.uploaded.load(std::sync::atomic::Ordering::SeqCst);
        if !r.starts_with(".rustash") {
            self.mkdirs.lock().unwrap().push((r.to_owned(), before_uploads));
        }
        self.inner.mkdir_all(r)
    }
    fn put(&self, r: &str, s: &Path, m: &Meta, p: &mut dyn FnMut(u64), c: &Cancel) -> BResult<()> {
        self.uploaded.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some((parent, _)) = r.rsplit_once('/') {
            self.inner.mkdir_all(parent)?;
        }
        self.inner.put(r, s, m, p, c)
    }
    fn set_meta(&self, r: &str, m: &Meta) -> BResult<()> {
        self.inner.set_meta(r, m)
    }
    fn rename(&self, a: &str, b: &str) -> BResult<()> {
        self.inner.rename(a, b)
    }
    fn remove_all(&self, r: &str) -> BResult<()> {
        self.inner.remove_all(r)
    }
    fn hash(&self, r: &str, c: &Cancel) -> BResult<Option<String>> {
        self.inner.hash(r, c)
    }
    fn stat(&self, r: &str) -> BResult<Option<RemoteEntry>> {
        self.inner.stat(r)
    }
}

/// Where uploads create their own folders (iCloud), only empty folders are
/// created separately, and only after the files: uploads start at once.
#[test]
fn uploads_create_their_folders_and_empty_ones_come_after() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("a/b/c/deep.txt", "d");
    f.write("a/top.txt", "t");
    f.write("x/y.txt", "y");
    fs::create_dir_all(f.src.join("a/empty/inner")).unwrap();
    fs::create_dir_all(f.src.join("lonely")).unwrap();
    let mkdirs = Arc::new(Mutex::new(Vec::new()));
    let uploaded = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (m2, u2) = (mkdirs.clone(), uploaded.clone());
    let open = move |t: &Target| -> Result<Box<dyn Backend>, String> {
        Ok(Box::new(UploadsMakeFolders {
            inner: LocalBackend::new(&t.path),
            mkdirs: m2.clone(),
            uploaded: u2.clone(),
        }))
    };
    let cancel = Cancel::new();
    let r = engine::run(
        RunEnv {
            config: &cfg,
            state: &mut f.db,
            locks: &f.locks,
            open: &open,
            ui: &NullUi,
            cancel: &cancel,
            now: SystemTime::now(),
        },
        &req(false),
    )
    .unwrap();
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert_eq!(r.targets[0].copied, 3);
    let mut made: Vec<(String, bool)> = mkdirs.lock().unwrap().clone();
    made.sort();
    // Only the empty folders, all after the uploads.
    assert_eq!(
        made,
        [
            ("a/empty".to_owned(), false),
            ("a/empty/inner".to_owned(), false),
            ("lonely".to_owned(), false)
        ]
    );
    assert_eq!(
        user_tree(&f.dst),
        [
            "a/",
            "a/b/",
            "a/b/c/",
            "a/b/c/deep.txt",
            "a/empty/",
            "a/empty/inner/",
            "a/top.txt",
            "lonely/",
            "x/",
            "x/y.txt"
        ]
    );
}

/// Records every event.
#[derive(Default)]
struct Events(Mutex<Vec<Event>>);

impl RunUi for Events {
    fn event(&self, e: &Event) {
        self.0.lock().unwrap().push(e.clone());
    }
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}

/// Skipped symbolic links (the default) are one warning with a count, not
/// one per link.
#[cfg(unix)]
#[test]
fn skipped_symlinks_are_one_counted_warning() {
    let mut f = Fixture::new();
    let cfg = f.config("");
    f.write("real.txt", "r");
    for i in 0..3 {
        std::os::unix::fs::symlink("real.txt", f.src.join(format!("link{i}"))).unwrap();
    }
    let ui = Events::default();
    let cancel = Cancel::new();
    let r = engine::run(
        RunEnv {
            config: &cfg,
            state: &mut f.db,
            locks: &f.locks,
            open: &|t: &Target| -> Result<Box<dyn Backend>, String> { Ok(Box::new(LocalBackend::new(&t.path))) },
            ui: &ui,
            cancel: &cancel,
            now: SystemTime::now(),
        },
        &req(false),
    )
    .unwrap();
    assert_eq!((r.exit_code, r.targets[0].copied), (0, 1));
    let warnings: Vec<rustash_core::report::Issue> =
        ui.0.lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                Event::Warning { issue, .. } => Some(issue.clone()),
                _ => None,
            })
            .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].path, None);
    assert!(
        warnings[0].message.starts_with("3 symbolic links skipped"),
        "{warnings:?}"
    );
}

/// Local backend posing as another destination type, recording which types
/// are uploading at the same moment.
struct Lane {
    inner: LocalBackend,
    kind: TargetKind,
    busy: Arc<Mutex<std::collections::HashMap<TargetKind, usize>>>,
    overlap: Arc<std::sync::atomic::AtomicBool>,
}

impl Backend for Lane {
    fn kind(&self) -> TargetKind {
        self.kind
    }
    fn location(&self) -> String {
        self.inner.location()
    }
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
    fn probe(&self) -> Health {
        self.inner.probe()
    }
    fn root_exists(&self) -> BResult<bool> {
        self.inner.root_exists()
    }
    fn create_root(&self) -> BResult<()> {
        self.inner.create_root()
    }
    fn read_marker(&self) -> BResult<Option<String>> {
        self.inner.read_marker()
    }
    fn write_marker(&self, c: &str) -> BResult<()> {
        self.inner.write_marker(c)
    }
    fn list(&self, c: &Cancel) -> BResult<Listing> {
        self.inner.list(c)
    }
    fn list_dir_names(&self, r: &str) -> BResult<Vec<String>> {
        self.inner.list_dir_names(r)
    }
    fn mkdir_all(&self, r: &str) -> BResult<()> {
        self.inner.mkdir_all(r)
    }
    fn put(&self, r: &str, s: &Path, m: &Meta, p: &mut dyn FnMut(u64), c: &Cancel) -> BResult<()> {
        {
            let mut b = self.busy.lock().unwrap();
            *b.entry(self.kind).or_default() += 1;
            if b.iter().any(|(k, n)| *k != self.kind && *n > 0) {
                self.overlap.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        let out = self.inner.put(r, s, m, p, c);
        *self.busy.lock().unwrap().get_mut(&self.kind).unwrap() -= 1;
        out
    }
    fn set_meta(&self, r: &str, m: &Meta) -> BResult<()> {
        self.inner.set_meta(r, m)
    }
    fn rename(&self, a: &str, b: &str) -> BResult<()> {
        self.inner.rename(a, b)
    }
    fn remove_all(&self, r: &str) -> BResult<()> {
        self.inner.remove_all(r)
    }
    fn hash(&self, r: &str, c: &Cancel) -> BResult<Option<String>> {
        self.inner.hash(r, c)
    }
    fn stat(&self, r: &str) -> BResult<Option<RemoteEntry>> {
        self.inner.stat(r)
    }
}

/// Destinations of different types run side by side (one lane per type);
/// the report keeps the configured order.
#[test]
fn destination_types_run_side_by_side() {
    let mut f = Fixture::new();
    for i in 0..3 {
        f.write(&format!("f{i}.txt"), "x");
    }
    let cloud = f.root.join("cloud");
    let text = format!(
        r#"
version = 1
[[sources]]
id = "src_a"
name = "Docs"
path = '{}'
[[sources.targets]]
id = "tgt_local"
kind = "local"
path = '{}'
[[sources.targets]]
id = "tgt_drive"
kind = "gdrive"
path = "Docs"
"#,
        f.src.display(),
        f.dst.display(),
    );
    let cfg = config::parse_str(&text).unwrap();
    assert!(cfg.validate().is_empty(), "{:?}", cfg.validate());
    let busy = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let overlap = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (b2, o2, c2) = (busy.clone(), overlap.clone(), cloud.clone());
    let open = move |t: &Target| -> Result<Box<dyn Backend>, String> {
        let path = if t.kind == TargetKind::Local {
            t.path.clone().into()
        } else {
            c2.clone()
        };
        Ok(Box::new(Lane {
            inner: LocalBackend::new(&path),
            kind: t.kind,
            busy: b2.clone(),
            overlap: o2.clone(),
        }))
    };
    let cancel = Cancel::new();
    let mut cfg_one = cfg.clone();
    cfg_one.settings.concurrency = 1;
    let r = engine::run(
        RunEnv {
            config: &cfg_one,
            state: &mut f.db,
            locks: &f.locks,
            open: &open,
            ui: &NullUi,
            cancel: &cancel,
            now: SystemTime::now(),
        },
        &req(false),
    )
    .unwrap();
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let ids: Vec<&str> = r.targets.iter().map(|t| t.target_id.as_str()).collect();
    assert_eq!(ids, ["tgt_local", "tgt_drive"]);
    assert!(r.targets.iter().all(|t| t.copied == 3), "{r:#?}");
    assert!(
        overlap.load(std::sync::atomic::Ordering::SeqCst),
        "the two destinations never overlapped"
    );
    assert!(cloud.join("f2.txt").is_file() && f.dst.join("f2.txt").is_file());
}
