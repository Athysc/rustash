//! `rustash`: the command-line front-end (plan §4.4).
//!
//! Phase 0: the full command surface is declared so `--help` documents the
//! planned interface. `config path`, `config validate` and `completions` work;
//! every other command exits with code 2 and says which phase delivers it.

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use rustash_core::{ExitCode, config, paths};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "rustash",
    version,
    about = "One-way mirror backups to local folders, iCloud Drive, Google Drive and OneDrive",
    after_help = "Exit codes: 0 ok, 1 partial failure, 2 usage/config error, 3 sign-in needed, \
4 source locked, 5 safety guard, 6 nothing could run, 130 interrupted."
)]
struct Cli {
    /// Use this config file instead of the default (also: RUSTASH_CONFIG).
    #[arg(long, global = true, value_name = "FILE", env = paths::CONFIG_ENV)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Mirror sources to their targets (default: sources included in "Run all").
    Run(RunArgs),
    /// Show which files a source includes and excludes.
    Preview {
        #[arg(long, value_name = "NAME")]
        source: String,
        /// Only list excluded paths.
        #[arg(long)]
        excluded_only: bool,
        #[arg(long, value_name = "N")]
        max_depth: Option<usize>,
    },
    /// List sources, targets or providers.
    List {
        #[arg(value_enum, default_value_t = ListWhat::Sources)]
        what: ListWhat,
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// Last run per job, lock state and health.
    Status {
        #[arg(long, value_name = "NAME")]
        source: Option<String>,
        #[arg(long, value_enum, default_value_t = Output::Human)]
        output: Output,
    },
    /// Past runs.
    History {
        #[arg(long, value_name = "N")]
        limit: Option<usize>,
        #[arg(long, value_name = "NAME")]
        source: Option<String>,
    },
    /// Check config, targets, sign-ins, keyring and the rclone sidecar.
    Doctor,
    /// Sign in to or out of a cloud provider.
    #[command(subcommand)]
    Auth(AuthCommand),
    /// Manage the encrypted credential vault.
    #[command(subcommand)]
    Vault(VaultCommand),
    /// Inspect and manage config.toml.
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
    /// Allow mirroring a source folder that is missing or empty.
    #[arg(long)]
    allow_empty_source: bool,
    #[arg(long, value_enum, default_value_t = Output::Human)]
    output: Output,
    #[arg(long)]
    no_progress: bool,
    /// Desktop notification when the run finishes.
    #[arg(long)]
    notify: bool,
    #[arg(short, long, conflicts_with = "verbose")]
    quiet: bool,
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
}

#[derive(Subcommand, Debug)]
enum AuthCommand {
    /// Sign in (opens the browser; iCloud asks for Apple ID and a 2FA code).
    Login {
        #[arg(value_enum)]
        provider: Provider,
        /// Use the device-code flow (Google Drive / OneDrive, headless machines).
        #[arg(long)]
        device_code: bool,
    },
    /// Sign out and remove saved credentials.
    Logout {
        #[arg(value_enum)]
        provider: Provider,
    },
    /// Show sign-in state per provider.
    Status,
}

#[derive(Subcommand, Debug)]
enum VaultCommand {
    SetPassphrase,
    ChangePassphrase,
    AddKeyringSlot,
    RemoveKeyringSlot,
}

#[derive(Subcommand, Debug)]
enum ConfigCommand {
    /// Print the config file path in use.
    Path,
    /// Parse and validate the config file.
    Validate,
    /// Open the config file in $EDITOR.
    Edit,
    /// Export the config (secrets excluded unless --with-secrets).
    Export {
        #[arg(long)]
        with_secrets: bool,
    },
    /// Import a config file.
    Import { file: PathBuf },
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum ListWhat {
    Sources,
    Targets,
    Providers,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum Output {
    Human,
    Json,
    Ndjson,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum Provider {
    Gdrive,
    Onedrive,
    Icloud,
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
    dispatch(cli).into()
}

fn dispatch(cli: Cli) -> ExitCode {
    match cli.command {
        Command::Config(ConfigCommand::Path) => config_path(cli.config),
        Command::Config(ConfigCommand::Validate) => config_validate(cli.config),
        Command::Completions { shell } => completions(shell),
        // TODO(phase-1): engine-backed commands.
        Command::Run(_) => not_yet("run", 1),
        Command::Preview { .. } => not_yet("preview", 1),
        Command::List { .. } => not_yet("list", 1),
        Command::Status { .. } => not_yet("status", 1),
        Command::History { .. } => not_yet("history", 1),
        Command::Doctor => not_yet("doctor", 1),
        Command::Config(ConfigCommand::Edit) => not_yet("config edit", 1),
        Command::Config(ConfigCommand::Export { .. }) => not_yet("config export", 1),
        Command::Config(ConfigCommand::Import { .. }) => not_yet("config import", 1),
        // TODO(phase-2): vault and OAuth sign-in; TODO(phase-3): iCloud sign-in.
        Command::Auth(AuthCommand::Login {
            provider: Provider::Icloud,
            ..
        }) => not_yet("auth login icloud", 3),
        Command::Auth(_) => not_yet("auth", 2),
        Command::Vault(_) => not_yet("vault", 2),
    }
}

fn not_yet(command: &str, phase: u8) -> ExitCode {
    eprintln!("rustash: `{command}` is not implemented yet (planned for Phase {phase}).");
    ExitCode::UsageOrConfig
}

fn resolve(explicit: Option<PathBuf>) -> Result<PathBuf, ExitCode> {
    paths::resolve_config_path(explicit).ok_or_else(|| {
        eprintln!("rustash: cannot determine a config location (no home directory); use --config <FILE>");
        ExitCode::UsageOrConfig
    })
}

fn config_path(explicit: Option<PathBuf>) -> ExitCode {
    match resolve(explicit) {
        Ok(p) => {
            println!("{}", p.display());
            ExitCode::Ok
        }
        Err(code) => code,
    }
}

fn config_validate(explicit: Option<PathBuf>) -> ExitCode {
    let path = match resolve(explicit) {
        Ok(p) => p,
        Err(code) => return code,
    };
    match config::load(&path) {
        Ok(cfg) => {
            let targets: usize = cfg.sources.iter().map(|s| s.targets.len()).sum();
            println!(
                "{}: OK ({} source(s), {} target(s), {} in Run all)",
                path.display(),
                cfg.sources.len(),
                targets,
                cfg.run_all_sources().count()
            );
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            ExitCode::UsageOrConfig
        }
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
