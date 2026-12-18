//! `rustash`: the command-line front-end (plan §4.4).
//!
//! A thin adapter over `rustash-core`: argument parsing, rendering and the
//! deletion prompt live here; every behaviour lives in the engine, so the
//! GUI and the CLI always agree.

mod cloud_cmds;
mod cmds;
mod notify;
mod run_cmd;
mod style;

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use rustash_core::cancel::Cancel;
use rustash_core::config::{self, Config};
use rustash_core::engine::{self, RunEnv, RunRequest, Selection, Trigger};
use rustash_core::lock::LockDir;
use rustash_core::state::StateDb;
use rustash_core::{ExitCode, paths};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "rustash",
    version,
    about = "One-way mirror backups to local folders, iCloud Drive, Google Drive and OneDrive",
    after_help = "Exit codes: 0 ok, 1 partial failure, 2 usage/config error, 3 sign-in needed, \
4 source locked, 5 safety guard, 6 nothing could run, 130 interrupted.\n\
Environment: RUSTASH_CONFIG (config file), RUSTASH_DATA_DIR (state, locks, vault), \
RUSTASH_PASSPHRASE_COMMAND (vault passphrase for unattended runs), RUSTASH_NO_KEYRING=1 (never use the \
system keyring), RUSTASH_LOG (log level, e.g. debug), RUSTASH_LOG_DIR (log folder), NO_COLOR."
)]
struct Cli {
    /// Use this config file instead of the default (also: RUSTASH_CONFIG).
    #[arg(long, global = true, value_name = "FILE", env = paths::CONFIG_ENV)]
    config: Option<PathBuf>,

    /// Command that prints the vault's recovery passphrase (unattended runs
    /// on machines without a keyring; also: RUSTASH_PASSPHRASE_COMMAND).
    #[arg(long, global = true, value_name = "CMD", env = rustash_vault::unlock::PASSPHRASE_COMMAND_ENV)]
    passphrase_command: Option<String>,

    /// Append the log to this file instead of the daily files in the log
    /// folder (`run` and `account` log there by default; see `rustash doctor`).
    #[arg(long, global = true, value_name = "FILE", env = "RUSTASH_LOG_FILE")]
    log_file: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Mirror sources to their targets (default: sources included in "Run all").
    Run(RunArgs),
    /// Show which files a source includes and excludes, and why.
    Preview {
        #[arg(long, value_name = "NAME|ID")]
        source: String,
        /// Only list excluded paths.
        #[arg(long)]
        excluded_only: bool,
        /// Only list entries up to this folder depth (1 = top level).
        #[arg(long, value_name = "N")]
        max_depth: Option<usize>,
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// List sources, targets or providers.
    List {
        #[arg(value_enum, default_value_t = ListWhat::Sources)]
        what: ListWhat,
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// Last run per job, lock state and target availability.
    Status {
        #[arg(long, value_name = "NAME|ID")]
        source: Option<String>,
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// Past runs (newest first).
    History {
        #[arg(long, value_name = "N", default_value_t = 20)]
        limit: u32,
        #[arg(long, value_name = "NAME|ID")]
        source: Option<String>,
        /// Show the warnings and errors of one run.
        #[arg(long, value_name = "RUN_ID")]
        run: Option<i64>,
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// Check config, folders, targets, state and locks.
    Doctor {
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// Sign in to or out of a cloud provider, and show who is signed in.
    #[command(subcommand, visible_alias = "auth")]
    Account(AccountCommand),
    /// Manage the encrypted credential vault.
    #[command(subcommand)]
    Vault(VaultCommand),
    /// Inspect and edit config.toml (comments are preserved).
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Print a shell completion script.
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(Args, Debug)]
struct RunArgs {
    /// Run this source (name or id) even if it is not in "Run all". Repeatable.
    #[arg(long, value_name = "NAME|ID")]
    source: Vec<String>,
    /// Run every source, ignoring the "Run all" toggle.
    #[arg(long, conflicts_with = "source")]
    all_sources: bool,
    /// Only use these targets: local, icloud, gdrive, onedrive, or a target id. Repeatable.
    #[arg(long, value_name = "KIND|ID")]
    target: Vec<String>,
    /// Plan only; change nothing.
    #[arg(long)]
    dry_run: bool,
    /// Confirm deletions over the deletion limit without asking.
    #[arg(short = 'y', long, visible_alias = "force-deletes")]
    yes: bool,
    /// Allow mirroring a source folder that is missing or empty (its targets are emptied into their trash).
    #[arg(long)]
    allow_empty_source: bool,
    #[arg(long, value_enum, default_value_t = Output::Human)]
    output: Output,
    /// No progress bars (automatic when output is not a terminal).
    #[arg(long)]
    no_progress: bool,
    /// Show a desktop notification when the run finishes (or cannot start,
    /// or iCloud needs re-verifying soon). For scheduled runs.
    #[arg(long)]
    notify: bool,
    /// Only print problems and the summary.
    #[arg(short, long, conflicts_with = "verbose")]
    quiet: bool,
    /// List every file operation (-v); debug logging to stderr (-vv).
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
}

#[derive(Subcommand, Debug)]
enum AccountCommand {
    /// Sign in (opens the browser; --device-code for machines without one).
    /// iCloud: Apple ID, password and a two-factor code, asked on this
    /// terminal; with a saved session it re-verifies (new code only).
    Login {
        #[arg(value_enum)]
        provider: cloud_cmds::ProviderArg,
        /// iCloud: the Apple ID (asked if missing).
        #[arg(long)]
        apple_id: Option<String>,
        /// iCloud: sign in from scratch even if a session is saved.
        #[arg(long)]
        new_session: bool,
        /// iCloud: run this command to get the Apple ID password (first line
        /// of its output) instead of asking. Codes are then read from stdin
        /// when it is not a terminal.
        #[arg(long)]
        password_command: Option<String>,
        /// Use the device-code flow: enter a code on any other device.
        #[arg(long)]
        device_code: bool,
        /// Print the sign-in address instead of opening a browser.
        #[arg(long, conflicts_with = "device_code")]
        no_browser: bool,
    },
    /// Sign out and remove the provider's tokens from the vault.
    Logout {
        #[arg(value_enum)]
        provider: cloud_cmds::ProviderArg,
    },
    /// Show sign-in state and storage per provider.
    Status {
        /// Confirm each sign-in online and refresh the storage figures (exit 3 if one needs signing in again).
        #[arg(long)]
        check: bool,
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
}

#[derive(Subcommand, Debug)]
enum VaultCommand {
    /// Show how the vault is unlocked (keyring, recovery passphrase).
    Status {
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// Add a recovery passphrase (asked twice; or --new-passphrase-command).
    SetPassphrase {
        #[arg(long, value_name = "CMD")]
        new_passphrase_command: Option<String>,
    },
    /// Replace the recovery passphrase.
    ChangePassphrase {
        #[arg(long, value_name = "CMD")]
        new_passphrase_command: Option<String>,
    },
    /// Remove the recovery passphrase (only if the keyring unlocks the vault).
    RemovePassphrase,
    /// Let the system keyring unlock the vault.
    AddKeyringSlot,
    /// Stop using the system keyring (needs a recovery passphrase).
    RemoveKeyringSlot,
    /// Write an encrypted backup of the vault, protected by its own passphrase.
    Export {
        file: PathBuf,
        #[arg(long, value_name = "CMD")]
        new_passphrase_command: Option<String>,
    },
    /// Restore sign-ins from a backup made with `vault export`.
    Import {
        file: PathBuf,
        #[arg(long, value_name = "CMD")]
        backup_passphrase_command: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
enum ConfigCommand {
    /// Print the config file path in use.
    Path,
    /// Parse and validate the config file (including exclusion rules).
    Validate,
    /// Write a commented starter config.
    Init {
        /// Overwrite an existing file.
        #[arg(long)]
        force: bool,
    },
    /// Open the config file in $VISUAL / $EDITOR, then validate it.
    Edit,
    /// Add a source: a folder, or a single file (an existing file is
    /// detected; use --file for one that does not exist yet).
    AddSource {
        name: String,
        /// The folder or file to back up. Give several to back them up as one
        /// source: each keeps its own name at the destination (a folder
        /// becomes a subfolder).
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
        /// Leave it out of "Run all".
        #[arg(long)]
        exclude_from_run_all: bool,
        /// Back up just this one file (`kind = "file"`).
        #[arg(long)]
        file: bool,
    },
    /// Add a target to a source (local folders in this version).
    AddTarget {
        /// Source name or id.
        source: String,
        /// Absolute folder path (local), or a path relative to the provider root (cloud).
        path: String,
        #[arg(long, value_enum, default_value_t = KindArg::Local)]
        kind: KindArg,
    },
    /// Remove a source from the config (nothing at its targets is touched).
    RemoveSource { source: String },
    /// Remove a target by id (nothing at the target is touched).
    RemoveTarget { target: String },
    /// Set a value: settings.*, settings.safety.*, providers.<kind>.enabled, sources.<name>.include_in_run_all.
    Set { key: String, value: String },
    /// Print the config (it never holds secrets; back up sign-ins with `rustash vault export`).
    Export {
        #[arg(long)]
        with_secrets: bool,
    },
    /// Validate a config file and install it (the current file is kept as config.toml.bak).
    Import { file: PathBuf },
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum ListWhat {
    Sources,
    Targets,
    Providers,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Human,
    Json,
    Ndjson,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum KindArg {
    Local,
    Icloud,
    Gdrive,
    Onedrive,
}

impl From<KindArg> for rustash_core::TargetKind {
    fn from(k: KindArg) -> Self {
        match k {
            KindArg::Local => Self::Local,
            KindArg::Icloud => Self::Icloud,
            KindArg::Gdrive => Self::Gdrive,
            KindArg::Onedrive => Self::Onedrive,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum Shell {
    Bash,
    Fish,
    Zsh,
    Powershell,
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let verbose = match &cli.command {
        Command::Run(a) => a.verbose,
        _ => 0,
    };
    let daily = matches!(cli.command, Command::Run(_) | Command::Account(_));
    init_logging(verbose, cli.log_file.clone(), daily);
    dispatch(cli).into()
}

/// stderr: warnings (`-vv` debug, `-vvv` trace). File: `info` (or
/// `RUSTASH_LOG`), daily files for `run` and `account`, or `--log-file`.
fn init_logging(verbose: u8, log_file: Option<PathBuf>, daily: bool) {
    use rustash_core::logging::{self, FileLog, LogSetup};
    let stderr = match verbose {
        0 | 1 => "warn",
        2 => "debug",
        _ => "trace",
    };
    let file = match (log_file, daily) {
        (Some(f), _) => FileLog::Exact(f),
        (None, true) => logging::log_dir().map_or(FileLog::Off, FileLog::Daily),
        (None, false) => FileLog::Off,
    };
    let explicit = matches!(file, FileLog::Exact(_));
    let info = logging::init(&LogSetup {
        app: "cli",
        stderr_default: Some(stderr),
        file,
    });
    if let Some(e) = info.error {
        // A missing default log folder should not clutter scripted runs.
        if explicit {
            eprintln!("rustash: {e}");
        } else {
            tracing::warn!("{e}");
        }
    }
}

fn dispatch(cli: Cli) -> ExitCode {
    let cfg = cli.config;
    cloud_cmds::set_passphrase_command(cli.passphrase_command);
    match cli.command {
        Command::Run(args) => run(cfg, args),
        Command::Preview {
            source,
            excluded_only,
            max_depth,
            output,
        } => cmds::preview(cfg, &source, excluded_only, max_depth, output),
        Command::List { what, output } => cmds::list(
            cfg,
            match what {
                ListWhat::Sources => "sources",
                ListWhat::Targets => "targets",
                ListWhat::Providers => "providers",
            },
            output,
        ),
        Command::Status { source, output } => cmds::status(cfg, source.as_deref(), output),
        Command::History {
            limit,
            source,
            run,
            output,
        } => cmds::history(cfg, limit, source.as_deref(), run, output),
        Command::Doctor { output } => cmds::doctor(cfg, output),
        Command::Config(c) => match c {
            ConfigCommand::Path => cmds::config_path(cfg),
            ConfigCommand::Validate => cmds::config_validate(cfg),
            ConfigCommand::Init { force } => cmds::config_init(cfg, force),
            ConfigCommand::Edit => cmds::config_edit(cfg),
            ConfigCommand::AddSource {
                name,
                paths,
                exclude_from_run_all,
                file,
            } => cmds::config_add_source(cfg, &name, &paths, exclude_from_run_all, file),
            ConfigCommand::AddTarget { source, path, kind } => {
                cmds::config_add_target(cfg, &source, &path, kind.into())
            }
            ConfigCommand::RemoveSource { source } => cmds::config_mutate(cfg, |d| d.remove_source(&source)),
            ConfigCommand::RemoveTarget { target } => cmds::config_mutate(cfg, |d| d.remove_target(&target)),
            ConfigCommand::Set { key, value } => cmds::config_mutate(cfg, |d| d.set_key(&key, &value)),
            ConfigCommand::Export { with_secrets } => cmds::config_export(cfg, with_secrets),
            ConfigCommand::Import { file } => cmds::config_import(cfg, &file),
        },
        Command::Completions { shell } => completions(shell),
        Command::Account(a) => match a {
            AccountCommand::Login {
                provider: cloud_cmds::ProviderArg::Icloud,
                apple_id,
                new_session,
                password_command,
                ..
            } => cloud_cmds::icloud_login(cfg, apple_id, new_session, password_command),
            AccountCommand::Login {
                provider,
                device_code,
                no_browser,
                ..
            } => cloud_cmds::login(cfg, provider, device_code, no_browser),
            AccountCommand::Logout { provider } => cloud_cmds::logout(cfg, provider),
            AccountCommand::Status { check, output } => cloud_cmds::status(cfg, output, check),
        },
        Command::Vault(v) => {
            use cloud_cmds::SlotChange as S;
            match v {
                VaultCommand::Status { output } => cloud_cmds::vault_status(output),
                VaultCommand::SetPassphrase { new_passphrase_command } => {
                    cloud_cmds::vault_change(cfg, S::SetPassphrase, new_passphrase_command.as_deref())
                }
                VaultCommand::ChangePassphrase { new_passphrase_command } => {
                    cloud_cmds::vault_change(cfg, S::ChangePassphrase, new_passphrase_command.as_deref())
                }
                VaultCommand::RemovePassphrase => cloud_cmds::vault_change(cfg, S::RemovePassphrase, None),
                VaultCommand::AddKeyringSlot => cloud_cmds::vault_change(cfg, S::AddKeyring, None),
                VaultCommand::RemoveKeyringSlot => cloud_cmds::vault_change(cfg, S::RemoveKeyring, None),
                VaultCommand::Export {
                    file,
                    new_passphrase_command,
                } => cloud_cmds::vault_export(cfg, &file, new_passphrase_command.as_deref()),
                VaultCommand::Import {
                    file,
                    backup_passphrase_command,
                } => cloud_cmds::vault_import(cfg, &file, backup_passphrase_command.as_deref()),
            }
        }
    }
}

/// Resolve the config path or explain why not.
pub fn resolve(explicit: Option<PathBuf>) -> Result<PathBuf, ExitCode> {
    paths::resolve_config_path(explicit).ok_or_else(|| {
        eprintln!("rustash: cannot determine a config location (no home directory); use --config <FILE>");
        ExitCode::UsageOrConfig
    })
}

/// Load and validate the config (exit 2 with a friendly message on error).
pub fn load_config(explicit: Option<PathBuf>) -> Result<(PathBuf, Config), ExitCode> {
    let path = resolve(explicit)?;
    match config::load(&path) {
        Ok(c) => Ok((path, c)),
        Err(config::ConfigError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "rustash: no config at {}. Create one with `rustash config init`, then `rustash config add-source`.",
                path.display()
            );
            Err(ExitCode::UsageOrConfig)
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            Err(ExitCode::UsageOrConfig)
        }
    }
}

/// Open the state DB and lock directory.
pub fn open_state() -> Result<(StateDb, LockDir), ExitCode> {
    let (Some(db), Some(locks)) = (paths::state_db_path(), paths::lock_dir()) else {
        eprintln!("rustash: cannot determine a data directory (no home directory); set RUSTASH_DATA_DIR");
        return Err(ExitCode::UsageOrConfig);
    };
    match StateDb::open(&db) {
        Ok(s) => Ok((s, LockDir::new(locks))),
        Err(e) => {
            eprintln!("rustash: {e} ({})", db.display());
            Err(ExitCode::Partial)
        }
    }
}

fn run(explicit: Option<PathBuf>, a: RunArgs) -> ExitCode {
    let (_, cfg) = match load_config(explicit) {
        Ok(c) => c,
        Err(code) => return code,
    };
    let (mut state, locks) = match open_state() {
        Ok(s) => s,
        Err(code) => return code,
    };
    let cancel = Cancel::new();
    {
        let c = cancel.clone();
        let _ = ctrlc::set_handler(move || {
            if c.is_cancelled() {
                // Destructors do not run on exit: stop the iCloud sidecar here.
                rustash_rclone::kill_all_sidecars();
                std::process::exit(130);
            }
            eprintln!("\nrustash: stopping after the current files (Ctrl-C again to quit immediately)…");
            c.cancel();
        });
    }
    let selection = if a.all_sources {
        Selection::AllSources
    } else if !a.source.is_empty() {
        Selection::Named(a.source.clone())
    } else {
        Selection::RunAll
    };
    let req = RunRequest {
        selection,
        targets: a.target.clone(),
        dry_run: a.dry_run,
        yes: a.yes,
        allow_empty_source: a.allow_empty_source,
        trigger: Trigger::Cli,
    };
    let display = run_cmd::Display::new(a.output, a.no_progress, a.quiet, a.verbose);
    let human;
    let ui: &dyn rustash_core::report::RunUi = match a.output {
        Output::Human => {
            human = run_cmd::HumanUi::new(display, cancel.clone());
            &human
        }
        Output::Json => &run_cmd::JsonUi,
        Output::Ndjson => &run_cmd::NdjsonUi,
    };
    // iCloud trust-token reminder (§9.4 step 5): stderr for human output,
    // and a notification with --notify.
    let uses_icloud = cfg.providers.is_enabled(rustash_core::model::TargetKind::Icloud)
        && cfg.sources.iter().any(|s| {
            s.targets
                .iter()
                .any(|t| t.kind == rustash_core::model::TargetKind::Icloud)
        });
    if uses_icloud && let Some(msg) = cloud_cmds::icloud_reminder() {
        if a.output == Output::Human && !a.quiet {
            eprintln!("⚠ {msg}");
        }
        if a.notify {
            notify::plain("iCloud Drive: re-verify", &msg, false);
        }
    }
    let cloud = cloud_cmds::cloud(&cfg);
    let cloud_for_stop = cloud.clone();
    let open = move |t: &config::Target| rustash_backends::open_with(t, cloud.as_ref());
    let res = engine::run(
        RunEnv {
            config: &cfg,
            state: &mut state,
            locks: &locks,
            open: &open,
            ui,
            cancel: &cancel,
            now: std::time::SystemTime::now(),
        },
        &req,
    );
    // The sidecar is stopped when the run ends (§9.4 step 1).
    if let Some(c) = &cloud_for_stop {
        c.stop_icloud();
    }
    match res {
        Ok(report) => {
            if a.output == Output::Json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            }
            if a.notify {
                notify::send(&report.notice());
            }
            code_from(report.exit_code)
        }
        Err(e) => {
            if a.notify {
                notify::plain("Backup could not start", &e.to_string(), false);
            }
            if a.output == Output::Json {
                println!(
                    "{}",
                    serde_json::json!({ "version": rustash_core::VERSION, "exit_code": 2, "error": e.to_string() })
                );
            } else {
                eprintln!("rustash: {e}");
            }
            e.exit_code()
        }
    }
}

fn code_from(c: u8) -> ExitCode {
    match c {
        0 => ExitCode::Ok,
        1 => ExitCode::Partial,
        2 => ExitCode::UsageOrConfig,
        3 => ExitCode::SignInNeeded,
        4 => ExitCode::Locked,
        5 => ExitCode::SafetyGuard,
        6 => ExitCode::NothingRan,
        _ => ExitCode::Interrupted,
    }
}

fn completions(shell: Shell) -> ExitCode {
    use clap_complete::Shell as S;
    let shell = match shell {
        Shell::Bash => S::Bash,
        Shell::Fish => S::Fish,
        Shell::Zsh => S::Zsh,
        Shell::Powershell => S::PowerShell,
    };
    clap_complete::generate(shell, &mut Cli::command(), "rustash", &mut std::io::stdout());
    ExitCode::Ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_definition_is_consistent() {
        Cli::command().debug_assert();
    }
}
