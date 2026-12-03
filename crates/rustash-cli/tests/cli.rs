//! Black-box tests of the `rustash` binary: version, help, exit codes.

use assert_cmd::Command;
use predicates::prelude::*;

fn rustash() -> Command {
    let mut cmd = Command::cargo_bin("rustash").unwrap();
    cmd.env_remove("RUSTASH_CONFIG");
    cmd
}

#[test]
fn version_prints_package_version() {
    rustash()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains(concat!("rustash ", env!("CARGO_PKG_VERSION"))));
}

#[test]
fn help_lists_planned_subcommands() {
    let assert = rustash().arg("--help").assert().success();
    let out = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    for cmd in [
        "run",
        "preview",
        "list",
        "status",
        "history",
        "doctor",
        "auth",
        "vault",
        "config",
        "completions",
    ] {
        assert!(out.contains(cmd), "--help is missing `{cmd}`:\n{out}");
    }
}

#[test]
fn unimplemented_command_exits_2_with_phase() {
    rustash()
        .args(["run", "--dry-run"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("not implemented yet (planned for Phase 1)"));
}

#[test]
fn run_rejects_source_with_all_sources() {
    rustash()
        .args(["run", "--source", "Docs", "--all-sources"])
        .assert()
        .code(2);
}

#[test]
fn config_path_honours_flag_and_env() {
    rustash()
        .args(["config", "path", "--config", "custom.toml"])
        .assert()
        .success()
        .stdout("custom.toml\n");
    rustash()
        .args(["config", "path"])
        .env("RUSTASH_CONFIG", "from-env.toml")
        .assert()
        .success()
        .stdout("from-env.toml\n");
}

#[test]
fn config_validate_ok_and_error() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good.toml");
    std::fs::write(&good, "version = 1\n").unwrap();
    rustash()
        .args(["config", "validate", "--config"])
        .arg(&good)
        .assert()
        .success()
        .stdout(predicate::str::contains("OK (0 source(s)"));

    let bad = dir.path().join("bad.toml");
    std::fs::write(
        &bad,
        "version = 1\n[[sources]]\nid = \"s\"\nname = \"S\"\npath = \"relative\"\n",
    )
    .unwrap();
    rustash()
        .args(["config", "validate", "--config"])
        .arg(&bad)
        .assert()
        .code(2)
        .stderr(predicate::str::contains("has no targets").and(predicate::str::contains("must be absolute")));
}

#[test]
fn completions_generate_for_each_shell() {
    for shell in ["bash", "fish", "zsh", "powershell"] {
        rustash()
            .args(["completions", shell])
            .assert()
            .success()
            .stdout(predicate::str::contains("rustash"));
    }
}
