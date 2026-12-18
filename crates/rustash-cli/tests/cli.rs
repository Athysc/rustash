//! Black-box tests of the `rustash` binary: commands, output modes, exit codes.

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("Documents/sub")).unwrap();
        fs::write(root.join("Documents/a.txt"), "alpha").unwrap();
        fs::write(root.join("Documents/sub/b.txt"), "beta").unwrap();
        fs::write(root.join("Documents/debug.log"), "log").unwrap();
        fs::create_dir_all(root.join("Backup")).unwrap();
        Self { _dir: dir, root }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::cargo_bin("rustash").unwrap();
        c.env("RUSTASH_CONFIG", self.root.join("config.toml"))
            .env("RUSTASH_DATA_DIR", self.root.join("data"))
            .env("NO_COLOR", "1")
            .env_remove("XDG_RUNTIME_DIR");
        c
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    /// init + one source + one local target, `*.log` excluded.
    fn setup(&self) {
        self.cmd().args(["config", "init"]).assert().success();
        self.cmd()
            .args(["config", "add-source", "Documents"])
            .arg(self.p("Documents"))
            .assert()
            .success();
        self.cmd()
            .args(["config", "add-target", "Documents"])
            .arg(self.p("Backup/Documents"))
            .assert()
            .success();
        let cfg = fs::read_to_string(self.p("config.toml")).unwrap();
        let cfg = cfg.replace("patterns     = [\"*.tmp\"]", "patterns     = [\"*.tmp\", \"*.log\"]");
        fs::write(self.p("config.toml"), cfg).unwrap();
    }

    fn json(&self, args: &[&str]) -> (i32, serde_json::Value) {
        let out = self.cmd().args(args).output().unwrap();
        let v = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)));
        (out.status.code().unwrap(), v)
    }
}

fn exists(p: &Path) -> bool {
    p.exists()
}

#[test]
fn version_prints_package_version() {
    Command::cargo_bin("rustash")
        .unwrap()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains(concat!("rustash ", env!("CARGO_PKG_VERSION"))));
}

#[test]
fn help_lists_subcommands() {
    let out = Command::cargo_bin("rustash").unwrap().arg("--help").output().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    for cmd in [
        "run",
        "preview",
        "list",
        "status",
        "history",
        "doctor",
        "account",
        "vault",
        "config",
        "completions",
    ] {
        assert!(out.contains(cmd), "--help is missing `{cmd}`:\n{out}");
    }
}

#[test]
fn icloud_login_without_terminal_exits_2() {
    let e = Env::new();
    e.cmd()
        .args(["account", "login", "icloud"])
        .write_stdin("")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("needs a terminal"));
}

#[test]
fn run_without_config_explains_and_exits_2() {
    let e = Env::new();
    e.cmd()
        .arg("run")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("rustash config init"));
}

#[test]
fn run_rejects_source_with_all_sources() {
    Env::new()
        .cmd()
        .args(["run", "--source", "Docs", "--all-sources"])
        .assert()
        .code(2);
}

#[test]
fn full_session_mirror_noop_modify_delete() {
    let e = Env::new();
    e.setup();
    e.cmd().args(["config", "validate"]).assert().success();

    // First mirror (plain output: not a terminal).
    e.cmd()
        .arg("run")
        .assert()
        .success()
        .stdout(predicate::str::contains("▸ Documents"))
        .stdout(predicate::str::contains("✔ 2 copied"))
        .stdout(predicate::str::contains("Summary  ✔ 1 ok"));
    assert!(exists(&e.p("Backup/Documents/a.txt")));
    assert!(exists(&e.p("Backup/Documents/sub/b.txt")));
    assert!(!exists(&e.p("Backup/Documents/debug.log")), "excluded");

    // No-op.
    let (code, v) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 0);
    assert_eq!(v["targets"][0]["status"], "ok");
    assert_eq!(v["targets"][0]["copied"], 0);
    assert_eq!(v["summary"]["ok"], 1);

    // Modify + delete.
    fs::write(e.p("Documents/a.txt"), "alpha v2, longer").unwrap();
    fs::remove_file(e.p("Documents/sub/b.txt")).unwrap();
    let (code, v) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 0, "{v:#}");
    assert_eq!(v["targets"][0]["updated"], 1);
    assert_eq!(v["targets"][0]["trashed"], 1);
    assert!(!exists(&e.p("Backup/Documents/sub/b.txt")));
    let trash = fs::read_dir(e.p("Backup/Documents/.rustash/trash")).unwrap().count();
    assert_eq!(trash, 1);

    // History and status know about it.
    let (code, h) = e.json(&["history", "--output", "json"]);
    assert_eq!(code, 0);
    assert_eq!(h.as_array().unwrap().len(), 3);
    let (_, st) = e.json(&["status", "--output", "json"]);
    assert_eq!(st[0]["targets"][0]["last"]["status"], "ok");
    assert_eq!(st[0]["targets"][0]["availability"], "ready");
    e.cmd()
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("✔ config"));
}

#[test]
fn deletion_limit_non_interactive_exits_5_then_yes() {
    let e = Env::new();
    e.setup();
    for i in 0..20 {
        fs::write(e.p(&format!("Documents/f{i}.txt")), "x").unwrap();
    }
    e.cmd().args(["run", "-q"]).assert().success();
    for i in 0..20 {
        fs::remove_file(e.p(&format!("Documents/f{i}.txt"))).unwrap();
    }
    e.cmd()
        .arg("run")
        .assert()
        .code(5)
        .stdout(predicate::str::contains("no terminal to ask"))
        .stdout(predicate::str::contains("deletions skipped"));
    assert!(exists(&e.p("Backup/Documents/f0.txt")));

    // ndjson streams the decision.
    let out = e.cmd().args(["run", "--output", "ndjson"]).output().unwrap();
    assert_eq!(out.status.code(), Some(5));
    let events: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        events
            .iter()
            .any(|e| e["event"] == "confirmation_answered" && e["how"] == "non_interactive")
    );
    assert_eq!(events.last().unwrap()["event"], "run_finished");

    e.cmd().args(["run", "--force-deletes"]).assert().success();
    assert!(!exists(&e.p("Backup/Documents/f0.txt")));
}

#[test]
fn missing_source_is_guarded_even_with_yes() {
    let e = Env::new();
    e.setup();
    e.cmd().arg("run").assert().success();
    fs::remove_dir_all(e.p("Documents")).unwrap();
    e.cmd()
        .args(["run", "--yes"])
        .assert()
        .code(5)
        .stdout(predicate::str::contains("missing"));
    assert!(exists(&e.p("Backup/Documents/a.txt")));
}

#[test]
fn unavailable_target_exits_6() {
    let e = Env::new();
    e.cmd().args(["config", "init"]).assert().success();
    e.cmd()
        .args(["config", "add-source", "Documents"])
        .arg(e.p("Documents"))
        .assert()
        .success();
    e.cmd()
        .args(["config", "add-target", "Documents"])
        .arg(e.p("NotMounted/Backup"))
        .assert()
        .success();
    e.cmd()
        .arg("run")
        .assert()
        .code(6)
        .stdout(predicate::str::contains("is the drive mounted"));
}

#[test]
fn locked_source_exits_4() {
    let e = Env::new();
    e.setup();
    let (_, sources) = e.json(&["list", "sources", "--output", "json"]);
    let id = sources[0]["id"].as_str().unwrap().to_owned();
    let locks = rustash_core::lock::LockDir::new(e.p("data/locks"));
    let _g = locks.lock_source(&id, "pid 42 (gui, run 1)").unwrap();
    e.cmd()
        .arg("run")
        .assert()
        .code(4)
        .stdout(predicate::str::contains("pid 42"));
}

#[test]
fn selection_rules_and_errors() {
    let e = Env::new();
    e.setup();
    e.cmd()
        .args(["config", "set", "sources.Documents.include_in_run_all", "false"])
        .assert()
        .success();
    // Plain `run` has nothing to do: exit 2 with a hint.
    e.cmd()
        .arg("run")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("Include in Run all"));
    // Naming the source runs it regardless of the toggle.
    e.cmd().args(["run", "--source", "documents"]).assert().success();
    e.cmd().args(["run", "--all-sources", "--dry-run"]).assert().success();
    e.cmd()
        .args(["run", "--source", "Nope"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("Nope"));
    e.cmd()
        .args(["run", "--all-sources", "--target", "bogus"])
        .assert()
        .code(2);
    e.cmd()
        .args(["run", "--all-sources", "--target", "onedrive"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("no sources").not());
}

#[test]
fn preview_lists_exclusions_with_rules() {
    let e = Env::new();
    e.setup();
    e.cmd()
        .args(["preview", "--source", "Documents", "--excluded-only"])
        .assert()
        .success()
        .stdout(predicate::str::contains("debug.log"))
        .stdout(predicate::str::contains("rule `*.log` (Defaults · Patterns #2)"))
        .stdout(predicate::str::contains("a.txt").not());
    let (code, v) = e.json(&["preview", "--source", "Documents", "--output", "json"]);
    assert_eq!(code, 0);
    assert_eq!(v["included_files"], 2);
    let tmp_rule = v["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["text"] == "*.tmp")
        .unwrap();
    assert_eq!(tmp_rule["hits"], 0);
    assert!(tmp_rule["warning"].is_string());
}

#[test]
fn config_edits_keep_comments_and_validate() {
    let e = Env::new();
    e.setup();
    e.cmd()
        .args(["config", "set", "settings.safety.max_delete_count", "50"])
        .assert()
        .success();
    e.cmd()
        .args(["config", "set", "providers.onedrive.enabled", "false"])
        .assert()
        .success();
    e.cmd()
        .args(["config", "set", "settings.safety.max_delete_percent", "150"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("between 0 and 100"));
    let text = fs::read_to_string(e.p("config.toml")).unwrap();
    assert!(text.contains("max_delete_count     = 50"));
    assert!(text.contains("# deletion limit: ask once per run when exceeded"));
    let (_, prov) = e.json(&["list", "providers", "--output", "json"]);
    let od = prov
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["kind"] == "onedrive")
        .unwrap();
    assert_eq!(od["enabled"], false);

    // Export prints the file; import installs a validated file and keeps a backup.
    let out = e.cmd().args(["config", "export"]).output().unwrap();
    fs::write(e.p("exported.toml"), &out.stdout).unwrap();
    e.cmd()
        .args(["config", "import"])
        .arg(e.p("exported.toml"))
        .assert()
        .success();
    assert!(exists(&e.p("config.toml.bak")));
    e.cmd().args(["config", "init"]).assert().code(2);
}

#[test]
fn completions_generate_for_each_shell() {
    for shell in ["bash", "fish", "zsh", "powershell"] {
        Command::cargo_bin("rustash")
            .unwrap()
            .args(["completions", shell])
            .assert()
            .success()
            .stdout(predicate::str::contains("rustash"));
    }
}

#[test]
fn config_path_honours_flag_and_env() {
    Command::cargo_bin("rustash")
        .unwrap()
        .args(["config", "path", "--config", "custom.toml"])
        .assert()
        .success()
        .stdout("custom.toml\n");
    Command::cargo_bin("rustash")
        .unwrap()
        .args(["config", "path"])
        .env("RUSTASH_CONFIG", "from-env.toml")
        .assert()
        .success()
        .stdout("from-env.toml\n");
}

/// The y/N prompt on a real terminal (pty via util-linux `script`; Linux only,
/// skipped when `script` is not installed).
#[cfg(target_os = "linux")]
#[test]
fn tty_prompt_confirms_or_declines_once() {
    if std::process::Command::new("script").arg("--version").output().is_err() {
        eprintln!("skipping: `script` not available");
        return;
    }
    let e = Env::new();
    e.setup();
    let bin = assert_cmd::cargo::cargo_bin("rustash");
    let make = |n: usize| {
        for i in 0..n {
            fs::write(e.p(&format!("Documents/t{i}.txt")), "x").unwrap();
        }
    };
    let drop_all = |n: usize| {
        for i in 0..n {
            fs::remove_file(e.p(&format!("Documents/t{i}.txt"))).unwrap();
        }
    };
    let tty_run = |answer: &str| {
        let mut c = std::process::Command::new("script");
        c.args(["-q", "-e", "-c"])
            .arg(format!("{} run", bin.display()))
            .arg("/dev/null")
            .env("RUSTASH_CONFIG", e.p("config.toml"))
            .env("RUSTASH_DATA_DIR", e.p("data"))
            .env("NO_COLOR", "1");
        let out = assert_cmd::Command::from_std(c).write_stdin(answer).output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
    };
    make(15);
    e.cmd().arg("run").assert().success();
    drop_all(15);
    let (code, out) = tty_run("n\n");
    assert_eq!(code, Some(5), "{out}");
    assert!(out.contains("Move these 15 files"), "{out}");
    assert!(exists(&e.p("Backup/Documents/t0.txt")));
    let (code, out) = tty_run("y\n");
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(out.matches("[y/N]").count(), 1, "asked exactly once");
    assert!(!exists(&e.p("Backup/Documents/t0.txt")));
}

/// Ctrl-C while the deletion question waits: the run stops at once (no
/// Enter needed), nothing is deleted, and it exits 130 as cancelled.
#[cfg(target_os = "linux")]
#[test]
fn ctrl_c_at_the_deletion_prompt_cancels() {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    if std::process::Command::new("script").arg("--version").output().is_err() {
        eprintln!("skipping: `script` not available");
        return;
    }
    let e = Env::new();
    e.setup();
    for i in 0..15 {
        fs::write(e.p(&format!("Documents/t{i}.txt")), "x").unwrap();
    }
    e.cmd().arg("run").assert().success();
    for i in 0..15 {
        fs::remove_file(e.p(&format!("Documents/t{i}.txt"))).unwrap();
    }
    let bin = assert_cmd::cargo::cargo_bin("rustash");
    let mut child = std::process::Command::new("script")
        .args(["-q", "-e", "-c"])
        .arg(format!("{} run", bin.display()))
        .arg("/dev/null")
        .env("RUSTASH_CONFIG", e.p("config.toml"))
        .env("RUSTASH_DATA_DIR", e.p("data"))
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let out = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut stdout = child.stdout.take().unwrap();
    let o = out.clone();
    let reader = std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            o.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    });
    let t0 = Instant::now();
    while !out.lock().unwrap().contains("[y/N]") {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "no prompt: {}",
            out.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut stdin = child.stdin.take().unwrap();
    // ^C typed at the terminal: the pty sends SIGINT to rustash.
    stdin.write_all(b"\x03").unwrap();
    stdin.flush().unwrap();
    let t1 = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if t1.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("still waiting at the prompt after Ctrl-C: {}", out.lock().unwrap());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(stdin);
    reader.join().unwrap();
    let out = out.lock().unwrap().clone();
    assert_eq!(status.code(), Some(130), "{out}");
    assert!(out.contains("nothing is deleted"), "{out}");
    assert!(exists(&e.p("Backup/Documents/t0.txt")), "nothing was trashed");
}

#[test]
fn notify_and_log_files() {
    let e = Env::new();
    e.setup();
    let notes = e.p("notes.jsonl");
    // Daily log files in <data>/logs by default for `run`.
    e.cmd()
        .args(["run", "-q", "--notify"])
        .env("RUSTASH_TEST_NOTIFY", &notes)
        .assert()
        .success();
    let n: serde_json::Value =
        serde_json::from_str(fs::read_to_string(&notes).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!(n["title"], "Backup finished");
    assert_eq!(n["ok"], true);
    assert!(n["body"].as_str().unwrap().contains("2 files copied"), "{n}");
    let logs: Vec<_> = fs::read_dir(e.p("data/logs")).unwrap().flatten().collect();
    assert_eq!(logs.len(), 1);
    let name = logs[0].file_name().to_string_lossy().into_owned();
    assert!(name.starts_with("rustash-cli.") && name.ends_with(".log"), "{name}");
    let text = fs::read_to_string(logs[0].path()).unwrap();
    assert!(text.contains("run finished"), "{text}");
    assert!(text.contains("job finished"), "{text}");

    // Exact --log-file; a run that cannot start still notifies.
    let log = e.p("custom/run.log");
    e.cmd()
        .args(["run", "--notify", "--source", "Nope", "--log-file"])
        .arg(&log)
        .env("RUSTASH_TEST_NOTIFY", &notes)
        .assert()
        .code(2);
    let last: serde_json::Value =
        serde_json::from_str(fs::read_to_string(&notes).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!(last["title"], "Backup could not start");
    assert!(log.exists());

    // Commands other than run/account do not create log files.
    let before = fs::read_dir(e.p("data/logs")).unwrap().count();
    e.cmd().args(["list"]).assert().success();
    assert_eq!(fs::read_dir(e.p("data/logs")).unwrap().count(), before);
}

#[test]
fn file_sources_from_the_command_line() {
    let e = Env::new();
    e.cmd().args(["config", "init"]).assert().success();
    // An existing file is detected; --file is only needed for one not there yet.
    for (name, file, flag) in [
        ("Alpha", "Documents/a.txt", None),
        ("Later", "Documents/later.txt", Some("--file")),
    ] {
        let mut c = e.cmd();
        c.args(["config", "add-source", name]).arg(e.p(file));
        if let Some(f) = flag {
            c.arg(f);
        }
        c.assert().success().stdout(predicate::str::contains("(single file)"));
        e.cmd()
            .args(["config", "add-target", name])
            .arg(e.p(&format!("Backup/{name}")))
            .assert()
            .success();
    }
    e.cmd()
        .args(["config", "add-source", "Bad", "--file"])
        .arg(e.p("Documents"))
        .assert()
        .code(2);
    let cfg = fs::read_to_string(e.p("config.toml")).unwrap();
    assert_eq!(cfg.matches("kind = \"file\"").count(), 2, "{cfg}");
    let (_, list) = e.json(&["list", "sources", "--output", "json"]);
    assert_eq!(list[0]["kind"], "file");

    let (code, v) = e.json(&["run", "--source", "Alpha", "--output", "json"]);
    assert_eq!(code, 0, "{v:#}");
    assert!(exists(&e.p("Backup/Alpha/a.txt")));
    assert!(!exists(&e.p("Backup/Alpha/sub")), "only the file");
    // The file that does not exist yet stops safely.
    let (code, _) = e.json(&["run", "--source", "Later", "--output", "json"]);
    assert_eq!(code, 5);
    let (_, st) = e.json(&["status", "--source", "Later", "--output", "json"]);
    assert_eq!(st[0]["source_kind"], "file");
    assert_eq!(st[0]["source_present"], false);
}

#[test]
fn multi_item_sources_from_the_command_line() {
    let e = Env::new();
    fs::create_dir_all(e.p("Pictures")).unwrap();
    fs::write(e.p("Pictures/p.jpg"), "jpg").unwrap();
    fs::write(e.p("todo.txt"), "todo").unwrap();
    e.cmd().args(["config", "init"]).assert().success();
    e.cmd()
        .args(["config", "add-source", "Personal"])
        .arg(e.p("Documents"))
        .arg(e.p("Pictures"))
        .arg(e.p("todo.txt"))
        .assert()
        .success()
        .stdout(predicate::str::contains("with 3 items"));
    e.cmd()
        .args(["config", "add-source", "Bad", "--file"])
        .arg(e.p("Documents"))
        .arg(e.p("Pictures"))
        .assert()
        .code(2);
    e.cmd()
        .args(["config", "add-target", "Personal"])
        .arg(e.p("Backup/Personal"))
        .assert()
        .success();
    let cfg = fs::read_to_string(e.p("config.toml")).unwrap();
    assert!(cfg.contains("paths = ["), "{cfg}");
    let (_, list) = e.json(&["list", "sources", "--output", "json"]);
    assert_eq!(list[0]["kind"], "items");

    let (code, v) = e.json(&["run", "--source", "Personal", "--output", "json"]);
    assert_eq!(code, 0, "{v:#}");
    assert!(exists(&e.p("Backup/Personal/Documents/sub/b.txt")));
    assert!(exists(&e.p("Backup/Personal/Pictures/p.jpg")));
    assert!(exists(&e.p("Backup/Personal/todo.txt")));
    e.cmd()
        .arg("doctor")
        .assert()
        .stdout(predicate::str::contains("todo.txt readable (file)"));
}
