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
use std::sync::Mutex;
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
