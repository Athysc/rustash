//! Cloud backends end to end against the local fake cloud
//! (`rustash-fakecloud`): no real account is ever contacted.
//!
//! Covers: mirroring through the engine (small and chunked uploads,
//! no-op re-runs, trash moves), throttling (`429` + `Retry-After`, Drive
//! `403 userRateLimitExceeded`, `503`s), interrupted chunks, resuming an
//! upload after the process stopped, access-token expiry and refresh-token
//! rotation, revoked sign-ins (exit 3), not signed in, disabled providers,
//! Drive duplicates, OAuth sign-in through the loopback redirect, and
//! account status/sign-out.

use rustash_auth::{BrowserSignIn, Provider, TokenSet};
use rustash_backends::cloud::{CloudOptions, Tuning, accounts};
use rustash_backends::{Cloud, open_with};
use rustash_core::backend::{BackendError, INTERNAL_DIR, Meta, TRASH_DIR};
use rustash_core::cancel::Cancel;
use rustash_core::config::{self, Config, Target};
use rustash_core::engine::{self, RunEnv, RunRequest, Selection, Trigger};
use rustash_core::lock::LockDir;
use rustash_core::model::TargetKind;
use rustash_core::report::{Event, JobStatus, NullUi, RunReport, RunUi, TrippedJob};
use rustash_core::state::{AccountRow, StateDb};
use rustash_fakecloud::{APPROOT, FAKE_EMAIL, FakeCloud, GROOT, Svc};
use rustash_vault::keystore::MemoryKeyStore;
use rustash_vault::{CreateOptions, KdfParams, Vault};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    src: PathBuf,
    fake: FakeCloud,
    cloud: Arc<Cloud>,
    db: StateDb,
    locks: LockDir,
}

fn tokens_from(v: &serde_json::Value) -> TokenSet {
    TokenSet {
        access_token: v["access_token"].as_str().unwrap().to_owned(),
        refresh_token: v["refresh_token"].as_str().unwrap().to_owned(),
        expires_at: rustash_auth::oauth::now_secs() + v["expires_in"].as_u64().unwrap(),
        scope: v["scope"].as_str().unwrap_or("").to_owned(),
        client_id: None,
    }
}

fn svc(p: Provider) -> Svc {
    match p {
        Provider::Google => Svc::Google,
        Provider::Microsoft => Svc::Ms,
    }
}

impl Fx {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        let fake = FakeCloud::start();
        let store = Arc::new(MemoryKeyStore::new());
        let vault_path = root.join("data/vault.bin");
        Vault::create(
            &vault_path,
            CreateOptions {
                keyring: Some(&*store),
                passphrase: None,
                kdf: KdfParams::insecure_for_tests(),
            },
        )
        .unwrap();
        let state_db = root.join("data/state.db");
        let cloud = Cloud::new(CloudOptions {
            vault_path,
            state_db: state_db.clone(),
            keystore: store,
            passphrase_command: None,
            env_passphrase: false,
            gdrive_client_id: None,
            onedrive_client_id: None,
            fake_base: Some(fake.base().to_owned()),
            tuning: Tuning::for_tests(),
            prompt: None,
            icloud: rustash_backends::cloud::icloud::ICloudOptions::standard(&root.join("data")),
        });
        Self {
            db: StateDb::open(&state_db).unwrap(),
            locks: LockDir::new(root.join("locks")),
            _dir: dir,
            root,
            src,
            fake,
            cloud,
        }
    }

    /// Sign in by storing tokens the fake issued (as a finished OAuth flow would).
    fn sign_in(&self, p: Provider) {
        let t = tokens_from(&self.fake.issue_tokens(svc(p)));
        accounts::complete_sign_in(&self.cloud, p, &t).unwrap();
    }

    fn config(&self, kind: TargetKind, extra: &str) -> Config {
        let text = format!(
            r#"
version = 1
{extra}
[settings.safety]
max_delete_count = 1000
[[sources]]
id = "src_a"
name = "Docs"
path = '{}'
[[sources.targets]]
id = "tgt_c"
kind = "{}"
path = "Rustash/Docs"
"#,
            self.src.display(),
            kind.as_str()
        );
        let c = config::parse_str(&text).unwrap();
        assert!(c.validate().is_empty(), "{:?}", c.validate());
        c
    }

    fn run(&mut self, cfg: &Config) -> RunReport {
        self.run_with(cfg, &NullUi, &Cancel::new())
    }

    fn run_with(&mut self, cfg: &Config, ui: &dyn RunUi, cancel: &Cancel) -> RunReport {
        let cloud = self.cloud.clone();
        let open = move |t: &Target| open_with(t, Some(&cloud));
        engine::run(
            RunEnv {
                config: cfg,
                state: &mut self.db,
                locks: &self.locks,
                open: &open,
                ui,
                cancel,
                now: SystemTime::now(),
            },
            &RunRequest {
                selection: Selection::RunAll,
                targets: vec![],
                dry_run: false,
                yes: true,
                allow_empty_source: false,
                trigger: Trigger::Cli,
            },
        )
        .unwrap()
    }

    fn write(&self, rel: &str, data: &[u8]) {
        let p = self.src.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    /// Files at the destination (job-root relative), internal folder excluded.
    fn remote(&self, kind: TargetKind) -> Vec<(String, Vec<u8>)> {
        let (root, prefix) = match kind {
            TargetKind::Onedrive => (APPROOT, "Rustash/Docs/"),
            _ => (GROOT, "Rustash/Docs/"),
        };
        self.fake
            .world()
            .files_under(root)
            .into_iter()
            .filter_map(|(p, d)| Some((p.strip_prefix(prefix)?.to_owned(), d)))
            .filter(|(p, _)| !p.starts_with(INTERNAL_DIR) && p != ".rustash-target")
            .collect()
    }

    fn target(&self, kind: TargetKind) -> Target {
        self.config(kind, "").sources[0].targets[0].clone()
    }
}

fn pattern(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

const KINDS: [TargetKind; 2] = [TargetKind::Onedrive, TargetKind::Gdrive];

fn job(r: &RunReport) -> &rustash_core::report::JobReport {
    &r.targets[0]
}

#[test]
fn mirror_roundtrip_both_providers() {
    for kind in KINDS {
        let mut fx = Fx::new();
        let p = rustash_backends::cloud::provider_of(kind).unwrap();
        fx.sign_in(p);
        let big = pattern(1_300_000, 7); // chunked (several fragments, not a multiple)
        fx.write("a.txt", b"hello");
        fx.write("sub/deeper/b.bin", &pattern(40_000, 1));
        fx.write("sub/big.bin", &big);
        fx.write("it's #1 ü.txt", b"odd name");
        let cfg = fx.config(kind, "");
        let r = fx.run(&cfg);
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {:?}", r);
        assert_eq!(job(&r).copied, 4, "{kind:?}");
        assert_eq!(r.exit_code, 0);
        let remote = fx.remote(kind);
        let names: Vec<&str> = remote.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            names,
            ["a.txt", "it's #1 ü.txt", "sub/big.bin", "sub/deeper/b.bin"],
            "{kind:?}"
        );
        assert_eq!(remote[2].1, big);
        assert!(
            fx.fake.world().stats.sessions_created >= 1,
            "{kind:?}: big file used a session"
        );

        // Unchanged: nothing is uploaded again.
        let before = fx.fake.world().stats.upload_bytes;
        let r = fx.run(&cfg);
        assert_eq!(job(&r).status, JobStatus::Ok);
        assert_eq!(
            (job(&r).copied, job(&r).updated, job(&r).trashed),
            (0, 0, 0),
            "{kind:?}"
        );
        assert_eq!(fx.fake.world().stats.upload_bytes, before, "{kind:?}");

        // Change one, delete one: update + server-side move into the trash.
        fx.write("a.txt", b"hello again");
        fs::remove_file(fx.src.join("sub/deeper/b.bin")).unwrap();
        let r = fx.run(&cfg);
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert_eq!((job(&r).updated, job(&r).trashed), (1, 1), "{kind:?}");
        let root = if kind == TargetKind::Onedrive { APPROOT } else { GROOT };
        let w = fx.fake.world();
        let all = w.files_under(root);
        assert!(
            all.iter()
                .any(|(p, _)| p.starts_with(&format!("Rustash/Docs/{TRASH_DIR}/")) && p.ends_with("sub/deeper/b.bin")),
            "{kind:?}: {:?}",
            all.iter().map(|x| &x.0).collect::<Vec<_>>()
        );
        assert_eq!(
            w.find(root, "Rustash/Docs/a.txt").unwrap().data,
            b"hello again",
            "{kind:?}"
        );
    }
}

#[test]
fn throttling_and_server_errors_are_retried() {
    for kind in KINDS {
        let mut fx = Fx::new();
        fx.sign_in(rustash_backends::cloud::provider_of(kind).unwrap());
        fx.write("a.txt", b"x");
        fx.write("b/c.txt", b"y");
        {
            let mut w = fx.fake.world();
            w.faults.throttle = 3;
            w.faults.retry_after_s = 0;
            w.faults.unavailable = 2;
            w.faults.google_rate_limit = 2;
        }
        let r = fx.run(&fx.config(kind, ""));
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert_eq!(fx.remote(kind).len(), 2);
        assert!(fx.fake.world().stats.throttled >= 3, "{kind:?}");
    }
}

#[test]
fn interrupted_chunks_resume_from_server_state() {
    for kind in KINDS {
        let mut fx = Fx::new();
        fx.sign_in(rustash_backends::cloud::provider_of(kind).unwrap());
        let big = pattern(1_500_000, 3);
        fx.write("big.bin", &big);
        fx.fake.world().faults.interrupt_chunks = 2;
        let r = fx.run(&fx.config(kind, ""));
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert_eq!(fx.remote(kind)[0].1, big, "{kind:?}");
        let w = fx.fake.world();
        assert_eq!(w.faults.interrupt_chunks, 0);
        assert!(w.stats.sessions_resumed_queries >= 2, "{kind:?}");
        assert_eq!(w.stats.sessions_created, 1, "{kind:?}");
    }
}

#[test]
fn upload_resumes_after_the_process_stopped() {
    for kind in KINDS {
        let fx = Fx::new();
        fx.sign_in(rustash_backends::cloud::provider_of(kind).unwrap());
        let big = pattern(2_000_000, 9);
        fx.write("big.bin", &big);
        let src = fx.src.join("big.bin");
        let meta = Meta {
            mtime_ns: 1_764_736_867_000_000_000,
            mode: None,
            readonly: false,
        };
        let t = fx.target(kind);
        let b = open_with(&t, Some(&fx.cloud)).unwrap();
        b.create_root().unwrap();
        // "Kill" the upload after the first confirmed chunk.
        let cancel = Cancel::new();
        let c2 = cancel.clone();
        let err = b
            .put(
                "big.bin",
                &src,
                &meta,
                &mut |n| {
                    if n > 0 {
                        c2.cancel();
                    }
                },
                &cancel,
            )
            .unwrap_err();
        assert!(matches!(err, BackendError::Cancelled), "{kind:?}: {err:?}");
        drop(b);
        assert_eq!(fx.cloud.state().unwrap().upload_session_count().unwrap(), 1);
        let sent_before = fx.fake.world().stats.upload_bytes;
        assert!(sent_before > 0 && sent_before < big.len() as u64);

        // A new process (backend) continues the same session.
        let b = open_with(&t, Some(&fx.cloud)).unwrap();
        let mut last = 0;
        b.put("big.bin", &src, &meta, &mut |n| last = n, &Cancel::new())
            .unwrap();
        assert_eq!(last, big.len() as u64);
        let w = fx.fake.world();
        assert_eq!(w.stats.sessions_created, 1, "{kind:?}: resumed, not restarted");
        assert!(
            w.stats.upload_bytes < sent_before + big.len() as u64,
            "{kind:?}: did not send everything twice"
        );
        drop(w);
        assert_eq!(fx.remote(kind)[0].1, big);
        assert_eq!(fx.cloud.state().unwrap().upload_session_count().unwrap(), 0);
        // Same mtime as the source, at the provider's precision.
        let st = b.stat("big.bin").unwrap().unwrap();
        assert_eq!(st.mtime_ns, meta.mtime_ns);
        assert_eq!(st.size, big.len() as u64);
    }
}

#[test]
fn expired_access_tokens_are_refreshed_and_ms_refresh_tokens_rotate() {
    for kind in KINDS {
        let mut fx = Fx::new();
        let p = rustash_backends::cloud::provider_of(kind).unwrap();
        fx.sign_in(p);
        fx.write("a.txt", b"1");
        let cfg = fx.config(kind, "");
        assert_eq!(job(&fx.run(&cfg)).status, JobStatus::Ok);
        fx.fake.world().expire_access_tokens();
        fx.write("b.txt", b"2");
        let r = fx.run(&cfg);
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert!(fx.fake.world().stats.unauthorized >= 1);
        // The rotated (Microsoft) / kept (Google) refresh token works again
        // from a fresh process.
        fx.cloud.lock();
        fx.fake.world().expire_access_tokens();
        fx.write("c.txt", b"3");
        let r = fx.run(&cfg);
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert_eq!(fx.remote(kind).len(), 3);
    }
}

#[test]
fn revoked_sign_in_is_exit_3_and_marks_the_account() {
    for kind in KINDS {
        let mut fx = Fx::new();
        let p = rustash_backends::cloud::provider_of(kind).unwrap();
        fx.sign_in(p);
        fx.write("a.txt", b"1");
        {
            let mut w = fx.fake.world();
            w.faults.revoke_refresh = true;
            w.expire_access_tokens();
        }
        let r = fx.run(&fx.config(kind, ""));
        assert_eq!(job(&r).status, JobStatus::SignInNeeded, "{kind:?}: {r:?}");
        assert_eq!(r.exit_code, 3);
        let acct: AccountRow = fx.db.account(kind.as_str()).unwrap().unwrap();
        assert!(acct.needs_reauth, "{kind:?}");
    }
}

#[test]
fn not_signed_in_is_exit_3_and_disabled_is_skipped() {
    for kind in KINDS {
        let mut fx = Fx::new();
        fx.write("a.txt", b"1");
        let r = fx.run(&fx.config(kind, ""));
        assert_eq!(job(&r).status, JobStatus::SignInNeeded, "{kind:?}");
        assert_eq!(r.exit_code, 3);

        let section = format!("[providers.{}]\nenabled = false", kind.as_str());
        let r = fx.run(&fx.config(kind, &section));
        assert_eq!(job(&r).status, JobStatus::SkippedDisabled, "{kind:?}");
        assert_eq!(fx.fake.world().stats.requests.len(), 0, "disabled: no network at all");
    }
}

#[test]
fn no_vault_means_sign_in_needed() {
    let mut fx = Fx::new();
    fs::remove_file(fx.root.join("data/vault.bin")).unwrap();
    fx.write("a.txt", b"1");
    let r = fx.run(&fx.config(TargetKind::Onedrive, ""));
    assert_eq!(job(&r).status, JobStatus::SignInNeeded);
}

#[test]
fn drive_duplicates_are_reported_and_left_alone() {
    let mut fx = Fx::new();
    fx.sign_in(Provider::Google);
    fx.write("a.txt", b"1");
    fx.write("dup.txt", b"local");
    let cfg = fx.config(TargetKind::Gdrive, "");
    assert_eq!(job(&fx.run(&cfg)).status, JobStatus::Ok);
    // Someone (another app) creates a second "dup.txt" in the same folder.
    {
        let mut w = fx.fake.world();
        let folder = w.find(GROOT, "Rustash/Docs").unwrap().id.clone();
        w.create(&folder, "dup.txt", false, b"other".to_vec(), None);
    }
    fx.write("dup.txt", b"local changed");
    let r = fx.run(&cfg);
    assert_eq!(job(&r).status, JobStatus::Partial, "{r:?}");
    let w = fx.fake.world();
    let dups: Vec<_> = w
        .files_under(GROOT)
        .into_iter()
        .filter(|(p, _)| p == "Rustash/Docs/dup.txt")
        .map(|(_, d)| d)
        .collect();
    assert_eq!(dups.len(), 2, "both duplicates stay");
    assert!(dups.contains(&b"other".to_vec()) && dups.contains(&b"local".to_vec()));
}

/// Follow the authorize URL like a browser would (the fake signs in at once).
fn fake_browser(url: String) {
    std::thread::spawn(move || {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let _ = agent.get(&url).call();
    });
}

#[test]
fn oauth_loopback_sign_in_account_status_and_sign_out() {
    for p in [Provider::Microsoft, Provider::Google] {
        let fx = Fx::new();
        let client = fx.cloud.client(p).unwrap();
        let flow = BrowserSignIn::start(client).unwrap();
        fake_browser(flow.url().to_owned());
        let tokens = flow.finish(Duration::from_secs(20), &|| false).unwrap();
        let row = accounts::complete_sign_in(&fx.cloud, p, &tokens).unwrap();
        assert_eq!(row.account, FAKE_EMAIL);
        assert!(row.quota_total.unwrap() > row.quota_used.unwrap());
        let info = accounts::refresh(&fx.cloud, p).unwrap();
        assert_eq!(info.email, FAKE_EMAIL);

        // The vault holds the tokens; the state DB never does.
        let db_bytes = fs::read(fx.root.join("data/state.db")).unwrap();
        let needle = tokens.refresh_token.as_bytes();
        assert!(!db_bytes.windows(needle.len()).any(|w| w == needle));

        assert!(accounts::sign_out(&fx.cloud, p).unwrap());
        assert!(
            fx.db
                .account(rustash_backends::cloud::kind_of(p).as_str())
                .unwrap()
                .is_none()
        );
        assert!(matches!(fx.cloud.api(p), Err(rustash_auth::AuthError::NotSignedIn)));
    }
}

#[test]
fn denied_consent_is_reported() {
    let fx = Fx::new();
    fx.fake.world().faults.deny_authorize = true;
    let flow = BrowserSignIn::start(fx.cloud.client(Provider::Microsoft).unwrap()).unwrap();
    fake_browser(flow.url().to_owned());
    let err = flow.finish(Duration::from_secs(20), &|| false).unwrap_err();
    assert!(matches!(err, rustash_auth::AuthError::Denied(_)), "{err:?}");
}

#[test]
fn device_code_sign_in() {
    for p in [Provider::Microsoft, Provider::Google] {
        let fx = Fx::new();
        fx.fake.world().faults.device_pending_polls = 2;
        // Like Google: only the "TVs and Limited Input" client may start a device flow.
        fx.fake.world().faults.google_device_client = Some(rustash_auth::clients::GOOGLE_DEVICE_CLIENT_ID.into());
        let client = fx.cloud.device_client(p).unwrap();
        let dc = client.device_start().unwrap();
        assert!(!dc.user_code.is_empty());
        let t = client.device_poll(&dc, &|| false).unwrap();
        assert_eq!(t.client_id.as_deref(), Some(client.client_id.as_str()));
        accounts::complete_sign_in(&fx.cloud, p, &t).unwrap();
        assert!(fx.cloud.api(p).is_ok());
        // Refreshing must use the client that issued the tokens (the fake
        // rejects a refresh token presented by another client).
        fx.fake.world().expire_access_tokens();
        fx.cloud.forget_tokens(p);
        let src = fx.cloud.token_source(p).unwrap();
        let old = t.access_token.clone();
        let new = src.after_unauthorized(&old).unwrap();
        assert_ne!(new, old);
    }
}

#[test]
fn google_desktop_client_cannot_start_device_flow() {
    let fx = Fx::new();
    fx.fake.world().faults.google_device_client = Some(rustash_auth::clients::GOOGLE_DEVICE_CLIENT_ID.into());
    let err = fx.cloud.client(Provider::Google).unwrap().device_start().unwrap_err();
    assert!(matches!(err, rustash_auth::AuthError::NotConfigured(_)), "{err:?}");
}

#[test]
fn concurrent_uploads_create_each_folder_once() {
    for kind in KINDS {
        let fx = Fx::new();
        fx.sign_in(rustash_backends::cloud::provider_of(kind).unwrap());
        let t = fx.target(kind);
        let b = std::sync::Arc::new(open_with(&t, Some(&fx.cloud)).unwrap());
        b.create_root().unwrap();
        let meta = Meta {
            mtime_ns: 1_764_736_867_000_000_000,
            mode: None,
            readonly: false,
        };
        let mut hs = Vec::new();
        for i in 0..8 {
            let rel = format!("new/deep/f{i}.txt");
            fx.write(&rel, format!("{i}").as_bytes());
            let (b, src) = (b.clone(), fx.src.join(&rel));
            hs.push(std::thread::spawn(move || {
                b.put(&rel, &src, &meta, &mut |_| {}, &Cancel::new()).unwrap();
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        let root = if kind == TargetKind::Onedrive { APPROOT } else { GROOT };
        let w = fx.fake.world();
        let files = w.files_under(root);
        assert_eq!(files.len(), 8, "{kind:?}");
        assert!(
            files.iter().all(|(p, _)| p.starts_with("Rustash/Docs/new/deep/f")),
            "{kind:?}: {files:?}"
        );
        assert_eq!(w.folder_count(root, "Rustash/Docs/new"), 1, "{kind:?}");
        assert_eq!(w.folder_count(root, "Rustash/Docs/new/deep"), 1, "{kind:?}");
    }
}

/// File sources share one cloud folder (shared marker read and written
/// through the provider); a folder source is refused there; an old
/// single-owner marker of a file source is still read and upgraded on join.
#[test]
fn file_sources_share_a_cloud_folder() {
    for kind in KINDS {
        let mut fx = Fx::new();
        fx.sign_in(rustash_backends::cloud::provider_of(kind).unwrap());
        fx.write("a/report.pdf", b"r1");
        fx.write("b/budget.xlsx", b"b1");
        fx.write("tree/x.txt", b"x");
        let mut text = String::from("version = 1\n");
        for (id, name, path, k) in [
            ("src_r", "Report", "a/report.pdf", "file"),
            ("src_b", "Budget", "b/budget.xlsx", "file"),
            ("src_t", "Tree", "tree", "folder"),
        ] {
            text.push_str(&format!(
                "[[sources]]\nid = \"{id}\"\nname = \"{name}\"\npath = '{}'\nkind = \"{k}\"\n\
                 [[sources.targets]]\nid = \"t_{id}\"\nkind = \"{}\"\npath = \"Rustash/Docs\"\n",
                fx.src.join(path).display(),
                kind.as_str()
            ));
        }
        let cfg = config::parse_str(&text).unwrap();
        assert!(cfg.validate().is_empty(), "{:?}", cfg.validate());
        let named = |name: &str| {
            let mut c = cfg.clone();
            for s in &mut c.sources {
                s.include_in_run_all = s.name == name;
            }
            c
        };
        let backend = open_with(&cfg.sources[0].targets[0], Some(&fx.cloud)).unwrap();
        let files = |fx: &Fx| -> Vec<String> {
            fx.remote(kind)
                .into_iter()
                .map(|(p, _)| p)
                .filter(|p| p != ".rustash-job")
                .collect()
        };

        // An old-format marker written by the Report file source.
        backend.create_root().unwrap();
        backend
            .write_marker("job = \"src_r/t_src_r\"\nsource_name = \"Report\"\ncreated = \"2026-12-01T10:00:00Z\"\n")
            .unwrap();
        let r = fx.run(&named("Report"));
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert!(
            backend.read_marker().unwrap().unwrap().contains("src_r/t_src_r"),
            "{kind:?}"
        );
        let r = fx.run(&named("Budget"));
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert!(
            backend.read_marker().unwrap().unwrap().contains("shared = \"files\""),
            "{kind:?}: joined, marker upgraded"
        );
        assert_eq!(files(&fx), ["budget.xlsx", "report.pdf"], "{kind:?}");

        // Repeated runs: each updates only its own file.
        fx.write("b/budget.xlsx", b"b2 changed");
        let r = fx.run(&named("Budget"));
        assert_eq!((job(&r).updated, job(&r).trashed), (1, 0), "{kind:?}: {r:?}");
        let r = fx.run(&named("Report"));
        assert_eq!(
            (job(&r).copied, job(&r).updated, job(&r).trashed),
            (0, 0, 0),
            "{kind:?}: {r:?}"
        );
        assert_eq!(files(&fx), ["budget.xlsx", "report.pdf"], "{kind:?}");

        // The folder source is refused, nothing changes.
        let r = fx.run(&named("Tree"));
        assert_eq!(job(&r).status, JobStatus::Failed, "{kind:?}: {r:?}");
        assert!(
            job(&r).message.as_deref().unwrap().contains("single-file backups"),
            "{kind:?}"
        );
        assert_eq!(files(&fx), ["budget.xlsx", "report.pdf"], "{kind:?}");
    }
}

/// Presses Cancel once some bytes of a file went up.
struct CancelMidUpload(Cancel);

impl RunUi for CancelMidUpload {
    fn event(&self, e: &Event) {
        if matches!(e, Event::Progress { bytes_done, .. } if *bytes_done > 0) {
            self.0.cancel();
        }
    }
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}

#[test]
fn cancel_during_upload_leaves_no_file_and_deletes_nothing() {
    for kind in KINDS {
        let mut fx = Fx::new();
        fx.sign_in(rustash_backends::cloud::provider_of(kind).unwrap());
        fx.write("old.txt", b"old");
        let cfg = fx.config(kind, "");
        assert_eq!(fx.run(&cfg).exit_code, 0, "{kind:?}");
        fs::remove_file(fx.src.join("old.txt")).unwrap();
        let big = pattern(2_000_000, 5);
        fx.write("big.bin", &big);
        let cancel = Cancel::new();
        let r = fx.run_with(&cfg, &CancelMidUpload(cancel.clone()), &cancel);
        assert!(r.cancelled, "{kind:?}");
        assert_eq!(r.exit_code, 130);
        assert_eq!(job(&r).status, JobStatus::Cancelled, "{kind:?}: {r:?}");
        // The half-sent file is not visible as a file; the deleted one is
        // not trashed (deletions come after copies).
        let names: Vec<String> = fx.remote(kind).into_iter().map(|(p, _)| p).collect();
        assert_eq!(names, ["old.txt"], "{kind:?}");
        // The next run finishes the job.
        let r = fx.run(&cfg);
        assert_eq!(job(&r).status, JobStatus::Ok, "{kind:?}: {r:?}");
        assert_eq!(fx.remote(kind)[0], ("big.bin".to_owned(), big.clone()), "{kind:?}");
    }
}

#[test]
fn cancel_while_waiting_out_throttling_is_quick() {
    for kind in KINDS {
        let mut fx = Fx::new();
        fx.sign_in(rustash_backends::cloud::provider_of(kind).unwrap());
        fx.write("a.txt", b"x");
        {
            let mut w = fx.fake.world();
            w.faults.throttle = 100;
            w.faults.retry_after_s = 60;
        }
        let cancel = Cancel::new();
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            c.cancel();
        });
        let t0 = std::time::Instant::now();
        let r = fx.run_with(&fx.config(kind, ""), &NullUi, &cancel);
        assert!(t0.elapsed() < Duration::from_secs(5), "{kind:?}: {:?}", t0.elapsed());
        assert!(r.cancelled, "{kind:?}: {r:?}");
        assert_eq!(job(&r).status, JobStatus::Cancelled, "{kind:?}: {r:?}");
    }
}

/// Drive: after the listing at the start of a job, new files are uploaded
/// without asking Drive whether each one exists (the listing already said),
/// and a deep tree is listed correctly with its folders read in parallel.
#[test]
fn drive_uploads_need_no_lookup_after_the_listing() {
    let mut fx = Fx::new();
    fx.sign_in(rustash_backends::cloud::provider_of(TargetKind::Gdrive).unwrap());
    for d in ["a", "a/b", "a/b/c", "x", "y", "z"] {
        fx.write(&format!("{d}/seed.txt"), d.as_bytes());
    }
    let cfg = fx.config(TargetKind::Gdrive, "");
    assert_eq!(fx.run(&cfg).exit_code, 0);

    for i in 0..12 {
        fx.write(&format!("a/b/new{i}.txt"), b"n");
        fx.write(&format!("fresh/deep/f{i}.txt"), b"f");
    }
    let before = fx.fake.world().stats.requests.len();
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied), (0, 24), "{r:?}");
    let reqs: Vec<String> = fx.fake.world().stats.requests[before..].to_vec();
    let listings = reqs
        .iter()
        .filter(|r| r.starts_with("GET ") && r.ends_with("/files"))
        .count();
    // One listing per folder (root, a, a/b, a/b/c, x, y, z, .rustash) and a
    // few for the job root itself: not one per uploaded file.
    assert!(listings <= 12, "{listings} listings: {reqs:#?}");
    let names: Vec<String> = fx.remote(TargetKind::Gdrive).into_iter().map(|(p, _)| p).collect();
    assert!(names.contains(&"a/b/c/seed.txt".to_owned()), "{names:?}");
    assert!(names.contains(&"fresh/deep/f11.txt".to_owned()), "{names:?}");
    assert_eq!(fx.fake.world().folder_count(GROOT, "Rustash/Docs/fresh/deep"), 1);

    // Nothing changed: the next run copies nothing (the listing is complete).
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied, job(&r).trashed), (0, 0, 0));
}
