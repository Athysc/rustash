//! Per-OS file locations (plan §7.2).

use directories::ProjectDirs;
use std::path::PathBuf;

/// Environment variable that overrides the config file path (also `--config`).
pub const CONFIG_ENV: &str = "RUSTASH_CONFIG";

fn project_dirs() -> Option<ProjectDirs> {
    // Linux: ~/.config/rustash, ~/.local/share/rustash.
    // Windows: %APPDATA%\rustash\Rustash\config, %LOCALAPPDATA%\rustash\Rustash\data.
    // TODO(phase-1): confirm the final Windows qualifiers (plan §7.2 note).
    ProjectDirs::from("dev", "rustash", "Rustash")
}

/// Default `config.toml` path for this user, if a home directory is known.
pub fn default_config_path() -> Option<PathBuf> {
    project_dirs().map(|d| d.config_dir().join("config.toml"))
}

/// Directory for state DB, vault and the private rclone config.
pub fn data_dir() -> Option<PathBuf> {
    project_dirs().map(|d| d.data_local_dir().to_path_buf())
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
