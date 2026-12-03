//! Embeds the Google client secrets at build time, if available locally.
//! They are **never committed**. For each client the secret comes from
//!
//! 1. an environment variable at build time, or
//! 2. a git-ignored file under `secrets/` at the repository root (first line):
//!
//! | Client | Variable | File |
//! |---|---|---|
//! | Desktop (browser PKCE) | `RUSTASH_GOOGLE_CLIENT_SECRET` | `secrets/google-client-secret.txt` |
//! | TVs and Limited Input (device code) | `RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET` | `secrets/google-device-client-secret.txt` |
//!
//! Without them, the build works and the matching Google sign-in reports
//! "not configured in this build". See `docs/oauth-runbook.md` §2.7.

use std::path::Path;

const SECRETS: &[(&str, &str, &str)] = &[
    (
        "RUSTASH_GOOGLE_CLIENT_SECRET",
        "google-client-secret.txt",
        "RUSTASH_GOOGLE_CLIENT_SECRET_EMBEDDED",
    ),
    (
        "RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET",
        "google-device-client-secret.txt",
        "RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET_EMBEDDED",
    ),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
    let root = Path::new(&manifest).join("../..");
    let dir = root.join("secrets");
    for (env, name, out) in SECRETS {
        println!("cargo:rerun-if-env-changed={env}");
        let file = dir.join(name);
        // Watch the file if present, else whatever folder would change when it appears.
        if file.exists() {
            println!("cargo:rerun-if-changed={}", file.display());
        } else if dir.exists() {
            println!("cargo:rerun-if-changed={}", dir.display());
        } else {
            println!("cargo:rerun-if-changed={}", root.display());
        }
        let secret = std::env::var(env)
            .ok()
            .or_else(|| std::fs::read_to_string(&file).ok())
            .and_then(|s| s.lines().next().map(|l| l.trim().to_owned()))
            .filter(|s| !s.is_empty() && !s.contains(char::is_whitespace));
        if let Some(s) = secret {
            println!("cargo:rustc-env={out}={s}");
        }
    }
}
