//! Embeds the Google "Desktop app" client secret at build time, if one is
//! available locally. The secret is **never committed**: it comes from
//!
//! 1. the `RUSTASH_GOOGLE_CLIENT_SECRET` environment variable at build time, or
//! 2. the git-ignored file `secrets/google-client-secret.txt` at the
//!    repository root (first line).
//!
//! Without either, the build works and Google sign-in reports "not
//! configured in this build". See `docs/oauth-runbook.md` §2.7.

use std::path::Path;

const ENV: &str = "RUSTASH_GOOGLE_CLIENT_SECRET";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed={ENV}");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
    let root = Path::new(&manifest).join("../..");
    let dir = root.join("secrets");
    let file = dir.join("google-client-secret.txt");
    // Watch the file if present, else whatever folder would change when it appears.
    if file.exists() {
        println!("cargo:rerun-if-changed={}", file.display());
    } else if dir.exists() {
        println!("cargo:rerun-if-changed={}", dir.display());
    } else {
        println!("cargo:rerun-if-changed={}", root.display());
    }
    let secret = std::env::var(ENV)
        .ok()
        .or_else(|| std::fs::read_to_string(&file).ok())
        .and_then(|s| s.lines().next().map(|l| l.trim().to_owned()))
        .filter(|s| !s.is_empty() && !s.contains(char::is_whitespace));
    if let Some(s) = secret {
        println!("cargo:rustc-env=RUSTASH_GOOGLE_CLIENT_SECRET_EMBEDDED={s}");
    }
}
