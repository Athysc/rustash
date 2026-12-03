//! Per-OS file locations (plan §7.2).

use directories::ProjectDirs;
use std::path::PathBuf;

/// Environment variable that overrides the config file path (also `--config`).
pub const CONFIG_ENV: &str = "RUSTASH_CONFIG";
/// Environment variable that overrides the data directory (state DB, locks,
/// later the vault). With `RUSTASH_CONFIG` this gives a portable setup.
pub const DATA_DIR_ENV: &str = "RUSTASH_DATA_DIR";

fn project_dirs() -> Option<ProjectDirs> {
    // Linux: ~/.config/rustash, ~/.local/share/rustash.
    // Windows: %APPDATA%\rustash\Rustash\config, %LOCALAPPDATA%\rustash\Rustash\data.
    // Confirmed in Phase 1: qualifier "dev", organisation "rustash",
    // application "Rustash" (directories 6 maps these as above).
    ProjectDirs::from("dev", "rustash", "Rustash")
}

/// Default `config.toml` path for this user, if a home directory is known.
pub fn default_config_path() -> Option<PathBuf> {
    project_dirs().map(|d| d.config_dir().join("config.toml"))
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Directory for state DB, vault and the private rclone config
/// (`RUSTASH_DATA_DIR` overrides it).
pub fn data_dir() -> Option<PathBuf> {
    env_dir(DATA_DIR_ENV).or_else(|| project_dirs().map(|d| d.data_local_dir().to_path_buf()))
}

/// `state.db` path.
pub fn state_db_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("state.db"))
}

/// `vault.bin` path (plan §8.3): next to the state DB.
pub fn vault_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("vault.bin"))
}

/// Lock directory, shared by the CLI and the GUI: `$XDG_RUNTIME_DIR/rustash`
/// on Linux (cleared at logout), else `<data dir>/locks`. With
/// `RUSTASH_DATA_DIR` set, always `<data dir>/locks`.
pub fn lock_dir() -> Option<PathBuf> {
    if let Some(d) = env_dir(DATA_DIR_ENV) {
        return Some(d.join("locks"));
    }
    if cfg!(target_os = "linux")
        && let Some(rt) = env_dir("XDG_RUNTIME_DIR")
    {
        return Some(rt.join("rustash"));
    }
    data_dir().map(|d| d.join("locks"))
}

/// Resolve the config path: explicit override, then `RUSTASH_CONFIG`, then the default.
pub fn resolve_config_path(explicit: Option<PathBuf>) -> Option<PathBuf> {
    explicit
        .or_else(|| {
            std::env::var_os(CONFIG_ENV)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .or_else(default_config_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_path_wins() {
        let p = PathBuf::from("custom.toml");
        assert_eq!(resolve_config_path(Some(p.clone())), Some(p));
    }

    #[test]
    fn default_ends_with_config_toml() {
        if let Some(p) = default_config_path() {
            assert!(p.ends_with("config.toml"));
        }
    }
}
