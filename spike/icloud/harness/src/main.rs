//! Phase 0 iCloud spike harness (implementation_plan.md §9.4, §16).
//!
//! Drives the slim rclone sidecar exactly the way Rustash will: `rclone rcd`
//! on localhost with a private encrypted config, non-interactive iCloud
//! sign-in including 2FA, then the file operations the iCloud backend needs.
//! See `spike/icloud/README.md` for how to run it.
//!
//! Throwaway code: once the go/no-go is recorded, the useful parts move into
//! `crates/rustash-rclone` (Phase 3).

mod ops;
mod sidecar;
mod signin;

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use sidecar::{CONFIG_PASS_ENV, Sidecar, StateDir};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "rustash-icloud-spike",
    version,
    about = "Rustash Phase 0 iCloud Drive spike harness"
)]
struct Cli {
    /// Path to the slim rclone binary (default: target/rclone-slim/rustash-rclone-<os>-<arch>).
    #[arg(long, global = true, env = "RUSTASH_SPIKE_RCLONE")]
    rclone: Option<PathBuf>,
    /// Private state directory (encrypted rclone config, key, log). Default: per-user data dir.
    #[arg(long, global = true)]
    state_dir: Option<PathBuf>,
    /// Write rclone DEBUG logs to <state dir>/rclone.log (cookie values are only fingerprinted, but review before sharing).
    #[arg(long, global = true)]
    debug: bool,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Exercise the sidecar against a local folder remote. No Apple account needed.
    Selftest {
        #[arg(long)]
        keep: bool,
    },
    /// Sign in to iCloud (Apple ID, password, 2FA), replacing any saved session.
    Signin,
    /// Sign in if needed, then list/upload/move/delete in iCloud Drive `Rustash-spike/`.
    Run {
        /// Do not purge the run folder afterwards.
        #[arg(long)]
        keep: bool,
    },
    /// Re-use the saved session without signing in; reports whether it still works.
    Check,
    /// Remove the iCloud folder `Rustash-spike/` left by earlier `--keep` runs.
    PurgeRemote,
    /// Delete the local state directory (saved session, key, log).
    Clean,
    /// Internal: used as rclone's --password-command when creating the encrypted config.
    #[command(hide = true)]
    PrintConfigPass,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn default_rclone() -> PathBuf {
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    let name = format!("rustash-rclone-{}-{arch}{ext}", std::env::consts::OS);
    // CARGO_MANIFEST_DIR is spike/icloud/harness; the build script writes to <repo>/target/rclone-slim.
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/rclone-slim")
        .join(name)
}

fn state_dir(explicit: Option<PathBuf>) -> Result<StateDir> {
    let root = match explicit {
        Some(p) => p,
        None => directories::ProjectDirs::from("dev", "rustash", "Rustash-spike")
            .ok_or_else(|| anyhow!("no home directory; pass --state-dir"))?
            .data_local_dir()
            .join("icloud"),
    };
    StateDir::new(root)
}

fn run(cli: Cli) -> Result<ExitCode> {
    if let Cmd::PrintConfigPass = cli.command {
        let pass = std::env::var(CONFIG_PASS_ENV).context("config key not provided")?;
        println!("{pass}");
        return Ok(ExitCode::SUCCESS);
    }
    let state = state_dir(cli.state_dir)?;
    if let Cmd::Clean = cli.command {
        std::fs::remove_dir_all(&state.root).with_context(|| format!("removing {}", state.root.display()))?;
        println!("Removed {}", state.root.display());
        return Ok(ExitCode::SUCCESS);
    }

    let rclone = cli.rclone.unwrap_or_else(default_rclone);
    if !rclone.exists() {
        return Err(anyhow!(
            "rclone binary not found at {}. Build it with tools/rclone-build/build-slim-rclone.sh (or .ps1), or pass --rclone",
            rclone.display()
        ));
    }
    println!("State dir: {}", state.root.display());
    let key = state.config_key()?;
    let sc = Sidecar::start(&rclone, &state, &key, cli.debug)?;
    if cli.debug {
        println!("rclone debug log: {}", state.log_file().display());
    }
    println!("Sidecar: {} ({})", sc.version, rclone.display());

    match cli.command {
        Cmd::Selftest { keep } => {
            let root = std::env::temp_dir().join(format!("rustash-spike-local-remote-{}", std::process::id()));
            std::fs::create_dir_all(&root)?;
            // A named local remote also exercises config/create without 2FA.
            sc.call(
                "config/create",
                json!({ "name": "spike-local", "type": "local", "parameters": {}, "opt": { "nonInteractive": true } }),
            )?;
            let fs = format!("spike-local:{}/", root.to_string_lossy().replace('\\', "/"));
            let report = ops::run_suite(&sc, &fs, "local selftest", keep)?;
            sc.call("config/delete", json!({ "name": "spike-local" }))?;
            if !keep {
                let _ = std::fs::remove_dir_all(&root);
            }
            Ok(finish(&report))
        }
        Cmd::Signin => {
            signin::sign_in(&sc, &state)?;
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Run { keep } => {
            if signin::has_remote(&sc)? {
                println!("Using the saved iCloud session (run `signin` to replace it).");
            } else {
                signin::sign_in(&sc, &state)?;
            }
            print_session_age(&state);
            let report = ops::run_suite(&sc, &format!("{}:", signin::REMOTE), "iCloud Drive", keep)?;
            Ok(finish(&report))
        }
        Cmd::Check => {
            if !signin::has_remote(&sc)? {
                println!("No saved iCloud session. Run `signin` or `run` first.");
                return Ok(ExitCode::from(3));
            }
            print_session_age(&state);
            match sc.call(
                "operations/list",
                json!({ "fs": "icloud:", "remote": "", "opt": { "dirsOnly": true } }),
            ) {
                Ok(v) => {
                    let n = v.get("list").and_then(Value::as_array).map_or(0, Vec::len);
                    println!("Session works: listed {n} top-level folders in iCloud Drive.");
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    println!("Session does NOT work: {msg}");
                    match signin::explain_icloud_error(&msg) {
                        Some(hint) => println!("\n{hint}"),
                        None => println!(
                            "This is the re-verify case (plan §9.4 step 5). Run `signin` to re-verify with a new 2FA code."
                        ),
                    }
                    Ok(ExitCode::from(3))
                }
            }
        }
        Cmd::PurgeRemote => {
            sc.call(
                "operations/purge",
                json!({ "fs": "icloud:", "remote": "Rustash-spike" }),
            )?;
            println!("Purged icloud:Rustash-spike");
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Clean | Cmd::PrintConfigPass => unreachable!("handled above"),
    }
}

fn print_session_age(state: &StateDir) {
    match signin::session_age(state) {
        Some((at, age)) => println!(
            "Signed in at {at} ({} days, {} hours ago).",
            age.num_days(),
            age.num_hours() % 24
        ),
        None => println!("Sign-in time unknown."),
    }
}

fn finish(report: &ops::Report) -> ExitCode {
    println!("\n----- results (paste into spike/icloud/README.md) -----\n");
    println!("{}", report.to_markdown());
    if report.all_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
