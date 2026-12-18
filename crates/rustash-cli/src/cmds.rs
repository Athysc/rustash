//! `preview`, `list`, `status`, `history`, `doctor` and `config ...`.

use crate::style::{self, Style, n, pad, tilde};
use crate::{Output, load_config, open_state, resolve};
use rustash_core::ExitCode;
use rustash_core::backend::Health;
use rustash_core::cancel::Cancel;
use rustash_core::config::{self, Config, Target, path_within};
use rustash_core::config_edit::{ConfigDocument, EditError, write_atomic};
use rustash_core::exclude::ExcludeMatcher;
use rustash_core::marker::{self, Verdict};
use rustash_core::model::TargetKind;
use rustash_core::names;
use rustash_core::preview::preview as build_preview;
use rustash_core::providers::{Availability, Registry};
use rustash_core::state::JobRow;
use serde::Serialize;
use std::path::{Path, PathBuf};

fn print_json<T: Serialize>(v: &T) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn kind_short(k: TargetKind) -> &'static str {
    match k {
        TargetKind::Local => "Local",
        TargetKind::Icloud => "iCloud",
        TargetKind::Gdrive => "Google",
        TargetKind::Onedrive => "OneDrive",
    }
}

fn open_backend(c: &Config, t: &Target) -> Result<Box<dyn rustash_core::backend::Backend>, String> {
    rustash_backends::open_with(t, crate::cloud_cmds::cloud(c).as_ref())
}

// ---------------------------------------------------------------- preview

pub fn preview(
    cfg: Option<PathBuf>,
    source: &str,
    excluded_only: bool,
    max_depth: Option<usize>,
    output: Output,
) -> ExitCode {
    let (_, c) = match load_config(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(src) = c.find_source(source) else {
        eprintln!("rustash: no source named or with id {source:?}");
        return ExitCode::UsageOrConfig;
    };
    let rep = match build_preview(
        &c,
        src,
        &{
            let cl = crate::cloud_cmds::cloud(&c);
            move |t: &Target| rustash_backends::open_with(t, cl.as_ref())
        },
        &Cancel::new(),
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("rustash: {e}");
            return ExitCode::UsageOrConfig;
        }
    };
    if output != Output::Human {
        let mut rep = rep;
        rep.entries.retain(|e| {
            (!excluded_only || e.status != "included") && max_depth.is_none_or(|d| names::depth(&e.path) <= d)
        });
        print_json(&rep);
        return ExitCode::Ok;
    }
    let s = Style::detect();
    println!(
        "{}  {}",
        s.bold(&format!("Preview: {}", rep.source)),
        s.dim(&tilde(&rep.path))
    );
    if rep.root_state != rustash_core::scan::RootState::Ok {
        println!(
            "  {}",
            s.red(&format!("✖ source folder: {:?}", rep.root_state).to_lowercase())
        );
        return ExitCode::SafetyGuard;
    }
    println!(
        "  included  {} files ({}) in {} folders",
        n(rep.included_files),
        style::bytes(rep.included_bytes),
        n(rep.included_dirs)
    );
    println!("  excluded  {} entries (excluded folders count once)", n(rep.excluded));
    if rep.skipped > 0 {
        println!("  skipped   {} entries", n(rep.skipped));
    }
    println!();
    for e in &rep.entries {
        if excluded_only && e.status == "included" {
            continue;
        }
        if max_depth.is_some_and(|d| names::depth(&e.path) > d) {
            continue;
        }
        let name = if e.is_dir {
            format!("{}/", e.path)
        } else {
            e.path.clone()
        };
        match e.status {
            "included" => println!("  {} {name}", s.green("✔")),
            "excluded" => println!(
                "  {} {}  {}",
                s.dim("✖"),
                s.dim(&name),
                s.dim(e.reason.as_deref().unwrap_or(""))
            ),
            _ => println!(
                "  {} {name}  {}",
                s.yellow("~"),
                s.dim(e.reason.as_deref().unwrap_or(""))
            ),
        }
    }
    if !rep.rules.is_empty() {
        println!();
        println!("{}", s.bold("Rules"));
        for r in &rep.rules {
            let scope = if r.from_defaults { "defaults " } else { "" };
            let label = format!("{scope}{:?} #{}", r.field, r.index + 1);
            let hits = format!("{} hit{}", n(r.hits), if r.hits == 1 { "" } else { "s" });
            let warn = r
                .warning
                .as_deref()
                .map(|w| s.yellow(&format!("  ⚠ {w}")))
                .unwrap_or_default();
            println!("  {}{}{}{warn}", pad(&label, 22), pad(&r.text, 24), s.dim(&hits));
        }
    }
    println!();
    println!("{}", s.bold("Targets"));
    for t in &rep.targets {
        let label = pad(&format!("→ {}", kind_short(t.kind)), 11);
        let what = if let Some(note) = &t.note {
            s.yellow(&format!("⚠ {note}"))
        } else if t.now_excluded.is_empty() {
            s.green("✔ nothing there is excluded now")
        } else {
            s.yellow(&format!(
                "⚠ {} files there are now excluded (left in place)",
                n(t.now_excluded.len() as u64)
            ))
        };
        println!("  {label}{}  {what}", s.dim(&tilde(&t.location)));
        for p in t.now_excluded.iter().take(20) {
            println!("      {}", s.dim(p));
        }
        if !t.to_trash.is_empty() {
            println!(
                "  {}{}",
                pad("", 11),
                s.red(&format!(
                    "− {} files there were unchecked in What to back up: the next run moves them to the trash \
                     (deletion limit applies)",
                    n(t.to_trash.len() as u64)
                ))
            );
            for p in t.to_trash.iter().take(20) {
                println!("      {}", s.dim(p));
            }
        }
    }
    ExitCode::Ok
}

// ---------------------------------------------------------------- list

#[derive(Serialize)]
struct SourceRow<'a> {
    id: &'a str,
    name: &'a str,
    path: String,
    /// `folder` or `file`.
    kind: &'static str,
    include_in_run_all: bool,
    targets: usize,
}

#[derive(Serialize)]
struct TargetRow<'a> {
    id: &'a str,
    source: &'a str,
    kind: TargetKind,
    path: &'a str,
    availability: Availability,
}

pub fn list(cfg: Option<PathBuf>, what: &str, output: Output) -> ExitCode {
    let (_, c) = match load_config(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let s = Style::detect();
    let reg = Registry::new(&c);
    match what {
        "sources" => {
            let rows: Vec<SourceRow<'_>> = c
                .sources
                .iter()
                .map(|x| SourceRow {
                    id: &x.id,
                    name: &x.name,
                    path: x.location(),
                    kind: x.noun(),
                    include_in_run_all: x.include_in_run_all,
                    targets: x.targets.len(),
                })
                .collect();
            if output != Output::Human {
                print_json(&rows);
                return ExitCode::Ok;
            }
            if rows.is_empty() {
                println!("No sources yet. Add one with `rustash config add-source <NAME> <PATH>`.");
            }
            for r in rows {
                let flag = if r.include_in_run_all {
                    s.green("● Run all")
                } else {
                    s.dim("○ not in Run all")
                };
                let shown = if r.kind == "file" {
                    format!("{} (file)", tilde(&r.path))
                } else {
                    tilde(&r.path)
                };
                println!(
                    "{}  {}  {}  {}",
                    pad(r.name, 16),
                    s.dim(&pad(&shown, 36)),
                    flag,
                    s.dim(&format!("{} target(s) · {}", r.targets, r.id))
                );
            }
        }
        "targets" => {
            let rows: Vec<TargetRow<'_>> = c
                .sources
                .iter()
                .flat_map(|src| {
                    src.targets.iter().map(|t| TargetRow {
                        id: &t.id,
                        source: &src.name,
                        kind: t.kind,
                        path: &t.path,
                        availability: reg.availability(t),
                    })
                })
                .collect();
            if output != Output::Human {
                print_json(&rows);
                return ExitCode::Ok;
            }
            for r in rows {
                let avail = match r.availability {
                    Availability::Runnable => s.green("✔"),
                    a => s.yellow(&format!("⚠ {}", a.message(r.kind))),
                };
                println!(
                    "{} → {}  {}  {}  {}",
                    pad(r.source, 14),
                    pad(kind_short(r.kind), 9),
                    pad(&tilde(r.path), 36),
                    s.dim(r.id),
                    avail
                );
            }
        }
        _ => {
            let st = reg.statuses();
            if output != Output::Human {
                print_json(&st);
                return ExitCode::Ok;
            }
            for p in st {
                let state = if !p.enabled {
                    s.yellow(&format!(
                        "disabled — {} source(s) have {} destinations that will be skipped",
                        p.sources, p.name
                    ))
                } else if !p.supported_in_build {
                    s.dim(&format!(
                        "enabled · not in this build yet (Phase {})",
                        rustash_core::providers::delivered_in_phase(p.kind)
                    ))
                } else {
                    s.green("enabled")
                };
                println!(
                    "{}  {}  {}",
                    pad(p.name, 14),
                    state,
                    s.dim(&format!("{} target(s)", p.targets))
                );
            }
        }
    }
    ExitCode::Ok
}

// ---------------------------------------------------------------- status

#[derive(Serialize)]
struct StatusRow {
    source: String,
    source_id: String,
    source_path: String,
    /// `folder` or `file`.
    source_kind: &'static str,
    source_present: bool,
    include_in_run_all: bool,
    locked_by: Option<String>,
    targets: Vec<StatusTarget>,
}

#[derive(Serialize)]
struct StatusTarget {
    target_id: String,
    kind: TargetKind,
    location: String,
    availability: String,
    last: Option<JobRow>,
}

fn target_health(c: &Config, t: &Target) -> String {
    let reg = Registry::new(c);
    match reg.availability(t) {
        Availability::Runnable => match open_backend(c, t).map(|b| b.probe()) {
            Ok(Health::Ready) => "ready".into(),
            Ok(Health::Unavailable(m)) => format!("unavailable: {m}"),
            Ok(Health::SignInNeeded(m)) => format!("sign-in needed: {m}"),
            Err(e) => e,
        },
        a => a.message(t.kind),
    }
}

pub fn status(cfg: Option<PathBuf>, source: Option<&str>, output: Output) -> ExitCode {
    let (_, c) = match load_config(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let (db, locks) = match open_state() {
        Ok(x) => x,
        Err(e) => return e,
    };
    let last = db.last_jobs().unwrap_or_default();
    let selected: Vec<_> = match source {
        Some(sel) => match c.find_source(sel) {
            Some(s) => vec![s],
            None => {
                eprintln!("rustash: no source named or with id {sel:?}");
                return ExitCode::UsageOrConfig;
            }
        },
        None => c.sources.iter().collect(),
    };
    let rows: Vec<StatusRow> = selected
        .iter()
        .map(|src| StatusRow {
            source: src.name.clone(),
            source_id: src.id.clone(),
            source_path: src.location(),
            source_kind: src.noun(),
            source_present: src.present(),
            include_in_run_all: src.include_in_run_all,
            locked_by: locks.source_holder(&src.id).ok().flatten(),
            targets: src
                .targets
                .iter()
                .map(|t| StatusTarget {
                    target_id: t.id.clone(),
                    kind: t.kind,
                    location: t.path.clone(),
                    availability: target_health(&c, t),
                    last: last
                        .iter()
                        .find(|j| j.source_id == src.id && j.target_id == t.id)
                        .cloned(),
                })
                .collect(),
        })
        .collect();
    if output != Output::Human {
        print_json(&rows);
        return ExitCode::Ok;
    }
    let s = Style::detect();
    for r in rows {
        let mut head = format!(
            "{}  {}",
            s.bold(&format!("▸ {}", r.source)),
            s.dim(&tilde(&r.source_path))
        );
        if !r.source_present {
            head.push_str(&format!("  {}", s.red(&format!("✖ {} missing", r.source_kind))));
        }
        if !r.include_in_run_all {
            head.push_str(&format!("  {}", s.dim("(not in Run all)")));
        }
        if let Some(h) = &r.locked_by {
            head.push_str(&format!("  {}", s.yellow(&format!("● running: {h}"))));
        }
        println!("{head}");
        for t in r.targets {
            let label = pad(&format!("→ {}", kind_short(t.kind)), 11);
            let last = match &t.last {
                None => s.dim("never backed up"),
                Some(j) => {
                    let mark = match j.status.as_str() {
                        "ok" => s.green("✔"),
                        "deletes_skipped" | "guarded" | "skipped_disabled" | "not_supported" => s.yellow("⚠"),
                        _ => s.red("✖"),
                    };
                    format!(
                        "{mark} last run {} · {} · {} copied · {} updated · {} trashed",
                        j.started_at,
                        j.status.replace('_', " "),
                        n(j.files_copied),
                        n(j.files_updated),
                        n(j.files_trashed)
                    )
                }
            };
            let avail = if t.availability == "ready" {
                String::new()
            } else {
                format!("  {}", s.yellow(&format!("⚠ {}", t.availability)))
            };
            println!("  {label}{}  {last}{avail}", s.dim(&pad(&tilde(&t.location), 34)));
        }
    }
    ExitCode::Ok
}

// ---------------------------------------------------------------- history

pub fn history(cfg: Option<PathBuf>, limit: u32, source: Option<&str>, run: Option<i64>, output: Output) -> ExitCode {
    let source_id = match source {
        Some(sel) => {
            let (_, c) = match load_config(cfg) {
                Ok(c) => c,
                Err(e) => return e,
            };
            match c.find_source(sel) {
                Some(s) => Some(s.id.clone()),
                None => {
                    eprintln!("rustash: no source named or with id {sel:?}");
                    return ExitCode::UsageOrConfig;
                }
            }
        }
        None => None,
    };
    let (db, _) = match open_state() {
        Ok(x) => x,
        Err(e) => return e,
    };
    let s = Style::detect();
    if let Some(id) = run {
        let Ok(Some(r)) = db.run(id) else {
            eprintln!("rustash: no run {id} in history");
            return ExitCode::UsageOrConfig;
        };
        let events = db.events(id).unwrap_or_default();
        if output != Output::Human {
            print_json(&serde_json::json!({ "run": r, "events": events }));
            return ExitCode::Ok;
        }
        println!("{}", s.bold(&format!("Run {} · {} · {}", r.id, r.started_at, r.status)));
        for e in events {
            let mark = if e.level == "error" {
                s.red("✖")
            } else {
                s.yellow("⚠")
            };
            println!(
                "  {mark} {} {}: {}",
                s.dim(&e.kind),
                e.rel_path.unwrap_or_default(),
                e.message.unwrap_or_default()
            );
        }
        return ExitCode::Ok;
    }
    let runs = match db.history(limit, source_id.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("rustash: {e}");
            return ExitCode::Partial;
        }
    };
    if output != Output::Human {
        print_json(&runs);
        return ExitCode::Ok;
    }
    if runs.is_empty() {
        println!("No runs yet.");
    }
    for r in runs {
        let mark = match r.status.as_str() {
            "ok" => s.green("✔"),
            "guarded" | "running" => s.yellow("⚠"),
            "cancelled" | "interrupted" => s.yellow("⚠"),
            _ => s.red("✖"),
        };
        let asked = match r.deletes_confirmed {
            None => String::new(),
            Some(true) => " · deletions confirmed".into(),
            Some(false) => " · deletions declined".into(),
        };
        let dry = if r.dry_run { " · dry run" } else { "" };
        println!(
            "{mark} {}  {}  {}{}{}{}",
            s.bold(&format!("#{}", r.id)),
            r.started_at,
            r.status,
            s.dim(&format!(" · {} · {}", r.trigger, r.scope.replace('_', " "))),
            s.dim(dry),
            s.dim(&asked)
        );
        for j in r.jobs {
            println!(
                "    {} → {}  {}  {} copied · {} updated · {} trashed · {} failed ({})",
                pad(&j.source_name, 14),
                pad(&j.target_kind, 8),
                pad(&j.status.replace('_', " "), 16),
                n(j.files_copied),
                n(j.files_updated),
                n(j.files_trashed),
                n(j.files_failed),
                style::bytes(j.bytes_copied)
            );
        }
    }
    ExitCode::Ok
}

// ---------------------------------------------------------------- doctor

#[derive(Serialize)]
struct Check {
    level: &'static str,
    what: String,
    detail: String,
}

pub fn doctor(cfg: Option<PathBuf>, output: Output) -> ExitCode {
    let mut checks: Vec<Check> = Vec::new();
    let mut add = |level: &'static str, what: String, detail: String| checks.push(Check { level, what, detail });
    let path = match resolve(cfg) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let mut config_ok = false;
    let cfg = match config::load(&path) {
        Ok(c) => {
            add("ok", "config".into(), format!("{} is valid", path.display()));
            config_ok = true;
            Some(c)
        }
        Err(e) => {
            add("error", "config".into(), e.to_string());
            None
        }
    };
    match open_state() {
        Ok((db, locks)) => {
            add(
                "ok",
                "state".into(),
                format!(
                    "{} history entries",
                    db.history(1000, None).map(|h| h.len()).unwrap_or(0)
                ),
            );
            match std::fs::create_dir_all(locks.path()) {
                Ok(()) => add("ok", "locks".into(), locks.path().display().to_string()),
                Err(e) => add("error", "locks".into(), format!("{}: {e}", locks.path().display())),
            }
        }
        Err(_) => add("error", "state".into(), "cannot open the state database".into()),
    }
    if let Some(d) = rustash_core::logging::log_dir() {
        add(
            "ok",
            "logs".into(),
            format!("{} (rustash-cli.*.log, rustash-gui.*.log; kept 14 days)", d.display()),
        );
    }
    if let Some(c) = &cfg {
        let reg = Registry::new(c);
        for p in reg.statuses() {
            if p.targets > 0 && !p.supported_in_build {
                add(
                    "warn",
                    format!("provider {}", p.name),
                    format!(
                        "{} target(s) configured; supported from Phase {} (skipped until then)",
                        p.targets,
                        rustash_core::providers::delivered_in_phase(p.kind)
                    ),
                );
            } else if p.targets > 0 && !p.enabled {
                add(
                    "warn",
                    format!("provider {}", p.name),
                    format!(
                        "disabled: {} source(s) have destinations that will be skipped",
                        p.sources
                    ),
                );
            }
        }
        for src in &c.sources {
            let what = format!("source {}", src.name);
            if let Err(e) = ExcludeMatcher::for_source(&c.defaults.exclude, src) {
                add("error", what.clone(), e.to_string());
                config_ok = false;
            }
            for item in src.items() {
                let shown = item.display();
                if src.is_file() || (src.is_multi() && item.is_file()) {
                    match std::fs::File::open(item) {
                        Ok(_) if item.is_file() => add("ok", what.clone(), format!("{shown} readable (file)")),
                        Ok(_) => add("error", what.clone(), format!("{shown} is not a file")),
                        Err(e) => add("error", what.clone(), format!("{shown}: {e}")),
                    }
                } else {
                    match std::fs::read_dir(item) {
                        Ok(mut rd) => {
                            if rd.next().is_none() {
                                add("warn", what.clone(), format!("{shown} is empty"));
                            } else {
                                add("ok", what.clone(), format!("{shown} readable"));
                            }
                        }
                        Err(e) => add("error", what.clone(), format!("{shown}: {e}")),
                    }
                }
            }
            let canon_src: Vec<PathBuf> = src
                .items()
                .iter()
                .filter_map(|p| std::fs::canonicalize(p).ok())
                .collect();
            for t in &src.targets {
                let what = format!("{} → {} {}", src.name, kind_short(t.kind), t.id);
                if reg.availability(t) != Availability::Runnable {
                    add("warn", what, reg.availability(t).message(t.kind));
                    continue;
                }
                let b = match open_backend(c, t) {
                    Ok(b) => b,
                    Err(e) => {
                        add("error", what, e);
                        continue;
                    }
                };
                match b.probe() {
                    Health::Ready => {}
                    Health::Unavailable(m) => {
                        add("warn", what, format!("unavailable: {m}"));
                        continue;
                    }
                    Health::SignInNeeded(m) => {
                        add("error", what, format!("sign-in needed: {m}"));
                        continue;
                    }
                }
                // Overlap through symlinks (validation only compares text).
                if let Ok(ct) = std::fs::canonicalize(&t.path)
                    && canon_src.iter().any(|cs| path_within(&ct, cs) || path_within(cs, &ct))
                {
                    add(
                        "error",
                        what.clone(),
                        "target and source overlap (through a symbolic link)".into(),
                    );
                    continue;
                }
                let caps = b.capabilities();
                let mut detail = format!(
                    "{} · {}",
                    b.location(),
                    if caps.case_insensitive {
                        "case-insensitive"
                    } else {
                        "case-sensitive"
                    }
                );
                let level = match b.root_exists() {
                    Ok(false) => {
                        detail.push_str(" · will be created on the first run");
                        "ok"
                    }
                    Ok(true) => {
                        match b.read_marker() {
                            Ok(Some(m)) => match marker::check(&m, src, t, c) {
                                Verdict::Ours if marker::parse(&m) == marker::Marker::SharedFiles => {
                                    detail.push_str(" · folder shared by single-file backups");
                                    "ok"
                                }
                                Verdict::Ours => "ok",
                                Verdict::Join => {
                                    detail.push_str(" · folder used by another file source (shared; the next run updates the marker)");
                                    "ok"
                                }
                                Verdict::Foreign(j) => {
                                    detail.push_str(&format!(
                                        " · folder belongs to another job ({j}); the first run asks before adopting it"
                                    ));
                                    "warn"
                                }
                                Verdict::Refuse(msg) => {
                                    detail.push_str(&format!(" · {msg}"));
                                    "error"
                                }
                            },
                            Ok(None) => {
                                detail.push_str(" · no .rustash-job marker yet (the first run asks before mirroring into a non-empty folder)");
                                "ok"
                            }
                            Err(e) => {
                                detail.push_str(&format!(" · {e}"));
                                "error"
                            }
                        }
                    }
                    Err(e) => {
                        detail.push_str(&format!(" · {e}"));
                        "error"
                    }
                };
                add(level, what, detail);
            }
        }
    }
    if let Some(vp) = rustash_core::paths::vault_path() {
        let store = rustash_vault::keystore::default_store();
        let st = rustash_vault::status(&vp, &*store);
        match (&st.error, st.exists) {
            (Some(e), _) => add("error", "vault".into(), e.clone()),
            (None, false) => add(
                "info",
                "vault".into(),
                "not created yet (created at the first sign-in)".into(),
            ),
            (None, true) => {
                let mut how = Vec::new();
                if st.keyring_slot {
                    how.push(match st.keyring_has_key {
                        Some(true) => format!("keyring ({})", st.keyring_name),
                        Some(false) => format!("keyring key MISSING from {}", st.keyring_name),
                        None => format!("keyring ({} not reachable)", st.keyring_name),
                    });
                }
                if st.passphrase_slot {
                    how.push("recovery passphrase".into());
                }
                let level = if st.keyring_slot && st.keyring_has_key == Some(true) || st.passphrase_slot {
                    if st.passphrase_slot { "ok" } else { "warn" }
                } else {
                    "error"
                };
                let mut detail = format!("unlocks with: {}", how.join(", "));
                if !st.passphrase_slot {
                    detail.push_str(" · no recovery passphrase (rustash vault set-passphrase)");
                }
                add(level, "vault".into(), detail);
            }
        }
    }
    if let Some(db) = rustash_core::paths::state_db_path()
        && let Ok(rows) = rustash_core::state::StateDb::open(&db).and_then(|d| d.accounts())
    {
        for r in rows {
            let what = format!("account {}", r.provider);
            if r.needs_reauth {
                add(
                    "error",
                    what,
                    format!("{}: sign in again (rustash account login {})", r.account, r.provider),
                );
            } else {
                add("ok", what, r.account);
            }
        }
    }
    match rustash_rclone::locate::find_sidecar() {
        Ok(p) => add("ok", "iCloud helper (rclone)".into(), p.display().to_string()),
        Err(searched) => add(
            "warn",
            "iCloud helper (rclone)".into(),
            rustash_rclone::locate::missing_message(&searched),
        ),
    }

    if output != Output::Human {
        print_json(&checks);
    } else {
        let s = Style::detect();
        for c in &checks {
            let mark = match c.level {
                "ok" => s.green("✔"),
                "warn" => s.yellow("⚠"),
                "error" => s.red("✖"),
                _ => s.dim("·"),
            };
            println!("{mark} {}  {}", pad(&c.what, 28), s.dim(&c.detail));
        }
    }
    if !config_ok {
        ExitCode::UsageOrConfig
    } else if checks.iter().any(|c| c.level == "error") {
        ExitCode::Partial
    } else {
        ExitCode::Ok
    }
}

// ---------------------------------------------------------------- config

pub fn config_path(explicit: Option<PathBuf>) -> ExitCode {
    match resolve(explicit) {
        Ok(p) => {
            println!("{}", p.display());
            ExitCode::Ok
        }
        Err(code) => code,
    }
}

pub fn config_validate(explicit: Option<PathBuf>) -> ExitCode {
    let path = match resolve(explicit) {
        Ok(p) => p,
        Err(code) => return code,
    };
    match config::load(&path) {
        Ok(cfg) => {
            for src in &cfg.sources {
                if let Err(e) = ExcludeMatcher::for_source(&cfg.defaults.exclude, src) {
                    eprintln!("rustash: {}: source {:?}: {e}", path.display(), src.name);
                    return ExitCode::UsageOrConfig;
                }
            }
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

pub fn config_init(explicit: Option<PathBuf>, force: bool) -> ExitCode {
    let path = match resolve(explicit) {
        Ok(p) => p,
        Err(c) => return c,
    };
    if path.exists() && !force {
        eprintln!("rustash: {} already exists (use --force to overwrite)", path.display());
        return ExitCode::UsageOrConfig;
    }
    match ConfigDocument::starter().save(&path) {
        Ok(()) => {
            println!("Wrote {}", path.display());
            println!(
                "Next: rustash config add-source <NAME> <PATH>, then rustash config add-target <NAME> <BACKUP FOLDER>"
            );
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            ExitCode::UsageOrConfig
        }
    }
}

fn load_doc(explicit: Option<PathBuf>) -> Result<(PathBuf, ConfigDocument), ExitCode> {
    let path = resolve(explicit)?;
    match ConfigDocument::load(&path) {
        Ok(d) => Ok((path, d)),
        Err(EditError::Read { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "rustash: no config at {} yet; create one with `rustash config init`",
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

fn save_doc(path: &Path, d: &ConfigDocument) -> ExitCode {
    match d.save(path) {
        Ok(()) => ExitCode::Ok,
        Err(e) => {
            eprintln!("rustash: {e}");
            ExitCode::UsageOrConfig
        }
    }
}

fn absolute(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    // Lexically clean `.` and `..` so the config holds a tidy absolute path.
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

pub fn config_add_source(explicit: Option<PathBuf>, name: &str, paths: &[PathBuf], off: bool, file: bool) -> ExitCode {
    let (cfg_path, mut d) = match load_doc(explicit) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let items: Vec<PathBuf> = paths.iter().map(|p| absolute(p)).collect();
    if items.len() > 1 {
        if file {
            eprintln!("rustash: --file takes one path; several paths may each be a file or a folder");
            return ExitCode::UsageOrConfig;
        }
        for p in items.iter().filter(|p| !p.exists()) {
            eprintln!("rustash: warning: {} does not exist (yet)", p.display());
        }
        let id = match d.add_source_items(name, &items) {
            Ok(id) => id,
            Err(e) => {
                eprintln!("rustash: {e}");
                return ExitCode::UsageOrConfig;
            }
        };
        return finish_add_source(&cfg_path, &mut d, name, &id, off, |id| {
            println!("Added source {name:?} ({id}) with {} items:", items.len());
            for p in &items {
                println!("  {}", p.display());
            }
        });
    }
    let abs = items[0].clone();
    let kind = if file || abs.is_file() {
        rustash_core::config::SourceMode::File
    } else {
        rustash_core::config::SourceMode::Folder
    };
    let is_file = kind == rustash_core::config::SourceMode::File;
    if is_file && abs.is_dir() {
        eprintln!(
            "rustash: {} is a folder; leave out --file to back up a folder",
            abs.display()
        );
        return ExitCode::UsageOrConfig;
    }
    if !abs.exists() {
        eprintln!("rustash: warning: {} does not exist (yet)", abs.display());
    }
    let id = match d.add_source_of_kind(name, &abs, kind) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("rustash: {e}");
            return ExitCode::UsageOrConfig;
        }
    };
    finish_add_source(&cfg_path, &mut d, name, &id, off, |id| {
        let what = if is_file { " (single file)" } else { "" };
        println!("Added source {name:?} ({id}) → {}{what}", abs.display());
    })
}

/// Shared tail of `config add-source`: the Run-all switch, the write, and
/// the next-step hint. A source needs a target to be valid; it is written
/// anyway so the user can add one next (validation runs again on add-target).
fn finish_add_source(
    cfg_path: &Path,
    d: &mut ConfigDocument,
    name: &str,
    id: &str,
    off: bool,
    added: impl FnOnce(&str),
) -> ExitCode {
    if off && let Err(e) = d.set_include_in_run_all(id, false) {
        eprintln!("rustash: {e}");
        return ExitCode::UsageOrConfig;
    }
    match write_atomic(cfg_path, d.text().as_bytes()) {
        Ok(()) => {
            added(id);
            println!("Next: rustash config add-target {name:?} <BACKUP FOLDER>");
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: cannot write {}: {e}", cfg_path.display());
            ExitCode::UsageOrConfig
        }
    }
}

pub fn config_add_target(explicit: Option<PathBuf>, source: &str, path: &str, kind: TargetKind) -> ExitCode {
    let (cfg_path, mut d) = match load_doc(explicit) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let stored = if kind == TargetKind::Local {
        absolute(Path::new(path)).display().to_string()
    } else {
        path.to_owned()
    };
    let id = match d.add_target(source, kind, &stored) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("rustash: {e}");
            return ExitCode::UsageOrConfig;
        }
    };
    let code = save_doc(&cfg_path, &d);
    if code == ExitCode::Ok {
        println!("Added {} target {id} → {stored}", kind.display_name());
        if !rustash_core::providers::build_supports(kind) {
            println!(
                "Note: {} targets are skipped until Phase {}.",
                kind.display_name(),
                rustash_core::providers::delivered_in_phase(kind)
            );
        }
    }
    code
}

pub fn config_mutate(
    explicit: Option<PathBuf>,
    f: impl FnOnce(&mut ConfigDocument) -> Result<(), EditError>,
) -> ExitCode {
    let (cfg_path, mut d) = match load_doc(explicit) {
        Ok(x) => x,
        Err(c) => return c,
    };
    if let Err(e) = f(&mut d) {
        eprintln!("rustash: {e}");
        return ExitCode::UsageOrConfig;
    }
    let code = save_doc(&cfg_path, &d);
    if code == ExitCode::Ok {
        println!("Updated {}", cfg_path.display());
    }
    code
}

pub fn config_edit(explicit: Option<PathBuf>) -> ExitCode {
    let path = match resolve(explicit) {
        Ok(p) => p,
        Err(c) => return c,
    };
    if !path.exists() {
        let code = config_init(Some(path.clone()), false);
        if code != ExitCode::Ok {
            return code;
        }
    }
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| if cfg!(windows) { "notepad".into() } else { "nano".into() });
    let mut parts = editor.split_whitespace();
    let prog = parts.next().unwrap_or("nano");
    let status = std::process::Command::new(prog).args(parts).arg(&path).status();
    match status {
        Ok(s) if s.success() => config_validate(Some(path)),
        Ok(s) => {
            eprintln!("rustash: editor exited with {s}");
            ExitCode::UsageOrConfig
        }
        Err(e) => {
            eprintln!("rustash: cannot start editor {prog:?}: {e} (set $EDITOR)");
            ExitCode::UsageOrConfig
        }
    }
}

pub fn config_export(explicit: Option<PathBuf>, with_secrets: bool) -> ExitCode {
    if with_secrets {
        eprintln!(
            "rustash: the config never holds secrets. Back up your sign-ins separately, encrypted: rustash vault export <FILE>"
        );
        return ExitCode::UsageOrConfig;
    }
    let path = match resolve(explicit) {
        Ok(p) => p,
        Err(c) => return c,
    };
    if let Err(e) = config::load(&path) {
        eprintln!("rustash: {e}");
        return ExitCode::UsageOrConfig;
    }
    match std::fs::read_to_string(&path) {
        Ok(t) => {
            print!("{t}");
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            ExitCode::UsageOrConfig
        }
    }
}

pub fn config_import(explicit: Option<PathBuf>, file: &Path) -> ExitCode {
    let path = match resolve(explicit) {
        Ok(p) => p,
        Err(c) => return c,
    };
    let new = match config::load(file) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("rustash: {e}");
            return ExitCode::UsageOrConfig;
        }
    };
    let s = Style::detect();
    println!("Importing {} source(s) from {}", new.sources.len(), file.display());
    for src in &new.sources {
        let mark = if src.present() {
            s.green("✔")
        } else {
            s.yellow("⚠ missing on this machine")
        };
        println!(
            "  {} {}  {mark}",
            pad(&src.name, 16),
            src.items()
                .iter()
                .map(|p| tilde(&p.display().to_string()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for t in src.targets.iter().filter(|t| t.kind == TargetKind::Local) {
            if !Path::new(&t.path).parent().is_some_and(Path::is_dir) {
                println!(
                    "      → {}  {}",
                    t.path,
                    s.yellow("⚠ not reachable here (remap with `config set`/edit)")
                );
            }
        }
    }
    if path.exists() {
        let bak = path.with_extension("toml.bak");
        if let Err(e) = std::fs::copy(&path, &bak) {
            eprintln!("rustash: cannot back up {}: {e}", path.display());
            return ExitCode::UsageOrConfig;
        }
        println!("Previous config kept as {}", bak.display());
    }
    match std::fs::read(file).and_then(|b| write_atomic(&path, &b)) {
        Ok(()) => {
            println!("Installed {}", path.display());
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            ExitCode::UsageOrConfig
        }
    }
}
