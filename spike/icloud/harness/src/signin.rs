//! Non-interactive iCloud sign-in over rc `config/create` + `config/update`
//! (plan §9.4 step 3), with the questions answered from this terminal.
//!
//! Credentials are read at runtime, sent only to the local rclone process and
//! never printed or written by this harness. rclone stores the Apple ID, the
//! obscured password, session cookies and trust token inside its encrypted
//! config in the harness state directory.

use crate::sidecar::{Sidecar, StateDir, write_private};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

pub const REMOTE: &str = "icloud";

fn prompt_line(label: &str) -> Result<String> {
    print!("{label}");
    std::io::stdout().flush()?;
    let mut s = String::new();
    if std::io::stdin().lock().read_line(&mut s)? == 0 {
        bail!("stdin closed");
    }
    Ok(s.trim().to_owned())
}

/// Whether a remote named `icloud` already exists in the private config.
pub fn has_remote(sc: &Sidecar) -> Result<bool> {
    let out = sc.call("config/listremotes", json!({}))?;
    Ok(out
        .get("remotes")
        .and_then(Value::as_array)
        .is_some_and(|r| r.iter().any(|v| v.as_str() == Some(REMOTE))))
}

/// Run the whole sign-in. Returns the number of question rounds rclone asked.
pub fn sign_in(sc: &Sidecar, state: &StateDir) -> Result<usize> {
    println!("\niCloud sign-in. Requirements: Advanced Data Protection OFF, \"Access iCloud Data on the Web\" ON.");
    println!("Your Apple ID and password go only to the local rclone process. Nothing is logged by this harness.\n");
    let apple_id = prompt_line("Apple ID (email): ")?;
    if apple_id.is_empty() {
        bail!("no Apple ID entered");
    }
    let password = rpassword::prompt_password("Apple ID password (hidden): ")?;
    if password.is_empty() {
        bail!("no password entered");
    }

    if has_remote(sc)? {
        sc.call("config/delete", json!({ "name": REMOTE }))?;
    }
    // rclone caches the account's webservices map (incl. `pcsRequired`) under
    // --cache-dir and reuses it without revalidating. A cache from before an
    // account-setting change (e.g. "Access iCloud Data on the Web") makes it
    // keep calling /requestPCS with a dead session (HTTP 421). Start clean.
    let cache = state.cache_dir();
    if cache.exists() {
        std::fs::remove_dir_all(&cache).with_context(|| format!("clearing {}", cache.display()))?;
    }

    println!("\nSigning in... Apple should now send a code to your trusted devices.");
    let first = sc.call(
        "config/create",
        json!({
            "name": REMOTE,
            "type": "iclouddrive",
            "parameters": { "apple_id": apple_id, "password": password, "service": "drive" },
            "opt": { "nonInteractive": true, "obscure": true },
        }),
    );
    drop(password);
    let mut out = match first {
        Ok(v) => v,
        Err(e) => {
            let _ = sc.call("config/delete", json!({ "name": REMOTE }));
            return Err(e.context("Apple sign-in failed (wrong password, ADP on, web access off, or Apple refused)"));
        }
    };

    let mut rounds = 0;
    loop {
        let next_state = field(&out, "State");
        if next_state.is_empty() {
            break;
        }
        rounds += 1;
        if rounds > 10 {
            bail!("sign-in did not finish after 10 questions; stopping");
        }
        let err = field(&out, "Error");
        if !err.is_empty() {
            println!("rclone: {err}");
        }
        let option = out.get("Option").cloned().unwrap_or(Value::Null);
        let help = field(&option, "Help");
        println!(
            "\n{}",
            if help.is_empty() {
                "rclone asks for input:"
            } else {
                &help
            }
        );
        let answer = match option
            .get("Examples")
            .and_then(Value::as_array)
            .filter(|e| !e.is_empty())
        {
            Some(examples) => choose(examples)?,
            None => prompt_line("> ")?,
        };
        let res = sc.call(
            "config/update",
            json!({
                "name": REMOTE,
                "parameters": {},
                "opt": { "nonInteractive": true, "continue": true, "state": next_state, "result": answer },
            }),
        );
        out = match res {
            Ok(v) => v,
            Err(e) => {
                let _ = sc.call("config/delete", json!({ "name": REMOTE }));
                return Err(e.context("2FA step failed"));
            }
        };
    }

    // Record only the time of sign-in, to observe the ~30-day trust-token expiry later.
    let session = json!({ "signed_in_at": chrono::Utc::now().to_rfc3339(), "question_rounds": rounds });
    write_private(
        &state.session_file(),
        serde_json::to_string_pretty(&session)?.as_bytes(),
    )?;
    println!("\nSigned in. Session saved in the encrypted private rclone config.");
    probe_access(sc)?;
    Ok(rounds)
}

/// Sign-in can succeed while iCloud Drive itself stays unreachable (account
/// settings). List the root once so that case is reported at sign-in time,
/// as plan §9.4 step 6 requires, rather than on the first backup.
pub fn probe_access(sc: &Sidecar) -> Result<()> {
    match sc.call(
        "operations/list",
        json!({ "fs": format!("{REMOTE}:"), "remote": "", "opt": { "dirsOnly": true } }),
    ) {
        Ok(_) => {
            println!("iCloud Drive is reachable.");
            Ok(())
        }
        Err(e) => {
            let msg = format!("{e:#}");
            match explain_icloud_error(&msg) {
                Some(hint) => bail!("signed in, but iCloud Drive is not reachable.\n\n{hint}\n\nrclone said: {msg}"),
                None => Err(e.context("signed in, but listing iCloud Drive failed")),
            }
        }
    }
}

/// Plain-language guidance for known Apple account-setting errors.
///
/// `requestPCS ... 412 "User has not disabled iCloud DRS"`: Apple marked iCloud
/// Drive as needing PCS (per-service web keys). With Advanced Data Protection
/// OFF, the iCloud Data Recovery Service (DRS) is on and Apple will not issue
/// PCS cookies through `/requestPCS`; this happens when "Access iCloud Data on
/// the Web" is OFF. Seen on Athy's account 2026-12-02 with rclone v1.76.0.
pub fn explain_icloud_error(msg: &str) -> Option<&'static str> {
    if msg.contains("has not disabled iCloud DRS") {
        Some(
            "Apple is blocking web access to iCloud Drive for this Apple ID.\n\
             Turn ON \"Access iCloud Data on the Web\":\n\
             - iPhone/iPad: Settings > [your name] > iCloud > Access iCloud Data on the Web\n\
             - Mac: System Settings > [your name] > iCloud > Access iCloud Data on the Web\n\
             Then sign in again so the new setting applies: `rustash-icloud-spike signin`.",
        )
    } else if msg.contains("requestPCS") && msg.contains("421") {
        // rclone treats 401/421 as "session expired" elsewhere (api/client.go), but
        // /requestPCS runs inside Authenticate without that re-auth retry, and the
        // cached webservices map (pcsRequired) is reused without revalidation.
        Some(
            "The saved iCloud session is stale (it predates an account change such as turning on\n\
             \"Access iCloud Data on the Web\", or it has expired). Sign in again to discard it:\n\
             `rustash-icloud-spike signin` (or `clean` followed by `run` for a completely fresh start).",
        )
    } else if msg.contains("Missing PCS cookies") || msg.contains("requestPCS") {
        Some(
            "Apple did not grant web access keys for iCloud Drive. Check that \"Access iCloud Data on the Web\"\n\
             is ON, approve any prompt on your trusted device, then sign in again: `rustash-icloud-spike signin`.\n\
             If Advanced Data Protection is ON, approval on a trusted device is required for every new sign-in.",
        )
    } else {
        None
    }
}

fn choose(examples: &[Value]) -> Result<String> {
    for (i, ex) in examples.iter().enumerate() {
        println!("  {}) {}", i + 1, field(ex, "Help"));
    }
    loop {
        let pick = prompt_line("Choose a number: ")?;
        if let Ok(n) = pick.parse::<usize>()
            && (1..=examples.len()).contains(&n)
        {
            return Ok(field(&examples[n - 1], "Value"));
        }
        println!("Please enter 1-{}.", examples.len());
    }
}

/// rclone's rc output uses Go field names (`State`, `Option`, ...); accept either case.
pub fn field(v: &Value, name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    v.get(name)
        .or_else(|| v.get(&lower))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Session age, if a sign-in was recorded.
pub fn session_age(state: &StateDir) -> Option<(String, chrono::TimeDelta)> {
    let text = std::fs::read_to_string(state.session_file()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let at = v.get("signed_in_at")?.as_str()?;
    let t = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    Some((at.to_owned(), chrono::Utc::now().signed_duration_since(t)))
}

#[cfg(test)]
mod tests {
    use super::explain_icloud_error;

    // Verbatim errors from Athy's Arch run, 2026-12-02 (rclone v1.76.0-rustash-slim).
    const DRS_412: &str = r#"rc operations/fsinfo failed (HTTP 500): requestPCS(iclouddrive): HTTP error 412 (412 Precondition Failed) returned body: "{\"message\":\"User has not disabled iCloud DRS.\",\"status\":\"failure\"}""#;
    const STALE_421: &str = r#"rc operations/fsinfo failed (HTTP 500): requestPCS(iclouddrive): HTTP error 421 (421 Misdirected Request) returned body: "{\"success\":false,\"error\":1}""#;

    #[test]
    fn drs_412_points_to_web_access_setting() {
        let hint = explain_icloud_error(DRS_412).unwrap();
        assert!(hint.contains("Access iCloud Data on the Web"), "{hint}");
        assert!(hint.contains("signin"), "{hint}");
    }

    #[test]
    fn requestpcs_421_points_to_stale_session() {
        let hint = explain_icloud_error(STALE_421).unwrap();
        assert!(hint.contains("stale"), "{hint}");
        assert!(hint.contains("signin"), "{hint}");
    }

    #[test]
    fn unrelated_errors_get_no_hint() {
        assert!(explain_icloud_error("rc operations/list failed (HTTP 500): directory not found").is_none());
    }
}
