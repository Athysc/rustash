//! Finding the bundled sidecar binary (plan §4.2, §11).
//!
//! Search order:
//!
//! 1. `RUSTASH_RCLONE` (explicit override; also how tests and packagers
//!    point at a specific build);
//! 2. next to the running executable: `rustash-rclone[.exe]`. Tauri's
//!    `externalBin` bundling puts the sidecar there on Windows (NSIS) and in
//!    the AppImage, and strips the target-triple suffix; the CLI is installed
//!    beside the GUI, so both find it the same way;
//! 3. Linux packages: `../lib/rustash/rustash-rclone` relative to the
//!    executable (`/usr/bin/rustash` → `/usr/lib/rustash/rustash-rclone`, the
//!    Arch layout of §11);
//! 4. development builds: `target/rclone-slim/rustash-rclone-<os>-<arch>`,
//!    found by walking up from the executable (`target/debug/rustash`,
//!    `target/debug/deps/<test>`), as written by
//!    `tools/rclone-build/build-slim-rclone.sh`.

use std::path::{Path, PathBuf};

/// Environment variable naming the sidecar binary explicitly.
pub const RCLONE_ENV: &str = "RUSTASH_RCLONE";

/// File name of the installed sidecar.
pub fn installed_name() -> &'static str {
    if cfg!(windows) {
        "rustash-rclone.exe"
    } else {
        "rustash-rclone"
    }
}

/// File name the build script produces for this OS/arch.
pub fn dev_build_name() -> String {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    let ext = if cfg!(windows) { ".exe" } else { "" };
    format!("rustash-rclone-{}-{arch}{ext}", std::env::consts::OS)
}

/// Every place looked at, in order (for error messages and `doctor`).
pub fn candidates(exe: Option<&Path>, env: Option<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = env {
        out.push(p);
        // An explicit override is authoritative.
        return out;
    }
    let Some(exe) = exe else { return out };
    let Some(dir) = exe.parent() else { return out };
    out.push(dir.join(installed_name()));
    if cfg!(unix)
        && let Some(prefix) = dir.parent()
    {
        out.push(prefix.join("lib/rustash").join(installed_name()));
    }
    let dev = dev_build_name();
    for anc in dir.ancestors().take(4) {
        out.push(anc.join("rclone-slim").join(&dev));
    }
    out
}

/// The sidecar binary, or the list of places that were searched.
pub fn find_sidecar() -> Result<PathBuf, Vec<PathBuf>> {
    let env = std::env::var_os(RCLONE_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    let c = candidates(exe.as_deref(), env);
    c.iter().find(|p| p.is_file()).cloned().ok_or(c)
}

/// User-facing message when the sidecar is missing.
pub fn missing_message(searched: &[PathBuf]) -> String {
    let list: Vec<String> = searched.iter().map(|p| p.display().to_string()).collect();
    format!(
        "the iCloud helper (rustash-rclone) is missing from this installation; reinstall Rustash, \
         or for a source build run tools/rclone-build/build-slim-rclone.sh. Looked in: {}",
        list.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_is_authoritative() {
        let c = candidates(Some(Path::new("/opt/x/rustash")), Some(PathBuf::from("/custom/rclone")));
        assert_eq!(c, vec![PathBuf::from("/custom/rclone")]);
    }

    #[test]
    fn installed_package_and_dev_locations() {
        let exe = Path::new("/repo/target/debug/deps/cli-123");
        let c = candidates(Some(exe), None);
        assert_eq!(c[0], Path::new("/repo/target/debug/deps").join(installed_name()));
        let dev = dev_build_name();
        assert!(c.contains(&Path::new("/repo/target/rclone-slim").join(&dev)), "{c:?}");
        if cfg!(unix) {
            let c = candidates(Some(Path::new("/usr/bin/rustash")), None);
            assert_eq!(c[1], Path::new("/usr/lib/rustash/rustash-rclone"));
        }
        assert!(dev.starts_with("rustash-rclone-"));
        assert!(missing_message(&c).contains("build-slim-rclone"));
    }
}
