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
        Self::with_tuning(|_| {})
    }

    /// Like [`Fx::new`], with test tuning adjusted by `f`.
    fn with_tuning(f: impl FnOnce(&mut Tuning)) -> Self {
        let mut tuning = Tuning::for_tests();
        f(&mut tuning);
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
            tuning,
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

/// Drive requests of a run, by kind (from the fake's request log).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct DriveReqs {
    /// `GET files?q=…`: listings and "does this exist?" lookups.
    lookups: usize,
    /// `POST files` (folder creation).
    mkdirs: usize,
    /// `POST upload/files` (new files, the marker included).
    uploads: usize,
    /// `GET files/generateIds` (folder ids, fetched in batches).
    generate_ids: usize,
    total: usize,
}

fn drive_reqs(reqs: &[String]) -> DriveReqs {
    DriveReqs {
        lookups: reqs.iter().filter(|r| *r == "GET /drive/v3/files").count(),
        mkdirs: reqs.iter().filter(|r| *r == "POST /drive/v3/files").count(),
        uploads: reqs
            .iter()
            .filter(|r| r.starts_with("POST /upload/drive/v3/files"))
            .count(),
        generate_ids: reqs.iter().filter(|r| *r == "GET /drive/v3/files/generateIds").count(),
        total: reqs.len(),
    }
}

/// The tree of the request-count baseline: 30 folders (10 × 3 deep) with a
/// file each, and 10 empty folders. 40 folders, 30 files.
fn baseline_tree(fx: &Fx) {
    for i in 0..10 {
        for d in [format!("d{i}"), format!("d{i}/s"), format!("d{i}/s/t")] {
            fx.write(&format!("{d}/f.txt"), b"x");
        }
        fs::create_dir_all(fx.src.join(format!("empty{i}"))).unwrap();
    }
}

/// Records the order of phase and folder events.
#[derive(Default)]
struct Phases(std::sync::Mutex<Vec<String>>);

impl RunUi for Phases {
    fn event(&self, e: &Event) {
        let line = match e {
            Event::JobStarted { files, .. } => format!("started {files}"),
            Event::JobPhase { phase, count, .. } => format!("phase {phase:?} {count:?}"),
            Event::FileDone { action, .. } => (*action).to_owned(),
            _ => return,
        };
        self.0.lock().unwrap().push(line);
    }
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}

/// Drive, first run into a destination folder that does not exist yet:
/// the folder is known to be empty, so no folder or file is looked up
/// before it is created (baseline before this change: 77 lookups, 152
/// requests). Uploads make their own folders; only the empty folders are
/// created separately, after the files; every folder exists once.
#[test]
fn drive_first_run_needs_no_lookups_and_creates_empty_folders_last() {
    let mut fx = Fx::new();
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    let cfg = fx.config(TargetKind::Gdrive, "");
    let before = fx.fake.world().stats.requests.len();
    let ui = Phases::default();
    let r = fx.run_with(&cfg, &ui, &Cancel::new());
    assert_eq!((r.exit_code, job(&r).copied), (0, 30), "{r:?}");
    let reqs = fx.fake.world().stats.requests[before..].to_vec();
    let n = drive_reqs(&reqs);
    eprintln!("first run: {n:?}");
    // 40 folders + "Rustash" + "Docs"; 30 files + the marker; one batch of
    // folder ids for all 42.
    assert_eq!((n.mkdirs, n.uploads, n.generate_ids), (42, 31, 1), "{reqs:#?}");
    // Only the job root's own path ("Rustash", looked up while planning and
    // again before creating it): nothing per folder or file.
    assert!(n.lookups <= 4, "{n:?}: {reqs:#?}");
    assert!(n.total <= 80, "{n:?} (baseline 152): {reqs:#?}");
    assert!(
        fx.fake
            .world()
            .find(GROOT, "Rustash/Docs/d3/s/t")
            .unwrap()
            .id
            .starts_with("gen"),
        "folders are created under generated ids"
    );

    let w = fx.fake.world();
    for i in 0..10 {
        for d in [
            format!("d{i}"),
            format!("d{i}/s"),
            format!("d{i}/s/t"),
            format!("empty{i}"),
        ] {
            assert_eq!(w.folder_count(GROOT, &format!("Rustash/Docs/{d}")), 1, "{d}");
        }
    }
    assert_eq!(w.folder_count(GROOT, "Rustash/Docs"), 1);
    drop(w);
    assert_eq!(fx.remote(TargetKind::Gdrive).len(), 30);

    // Files first, then the 10 empty folders.
    let ev = ui.0.lock().unwrap().clone();
    let started = ev.iter().position(|e| e == "started 30").expect("job started");
    let folders = ev
        .iter()
        .position(|e| e == "phase Folders Some(10)")
        .unwrap_or_else(|| panic!("{ev:#?}"));
    assert!(started < folders, "{ev:#?}");
    assert_eq!(ev[folders..].iter().filter(|e| *e == "mkdir").count(), 10, "{ev:#?}");
    assert!(!ev[folders..].iter().any(|e| e == "copy"), "{ev:#?}");

    // Second run: nothing to do; a new tree goes up without lookups either.
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied), (0, 0), "{r:?}");
    fx.write("n/s/t/f.txt", b"y");
    fs::create_dir_all(fx.src.join("n/empty")).unwrap();
    let before = fx.fake.world().stats.requests.len();
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied), (0, 1), "{r:?}");
    let n = drive_reqs(&fx.fake.world().stats.requests[before..]);
    assert_eq!(n.mkdirs, 4, "n, n/s, n/s/t, n/empty: {n:?}");
    assert_eq!(fx.fake.world().folder_count(GROOT, "Rustash/Docs/n/empty"), 1);
}

/// Drive folders are created in parallel (siblings at once), and never
/// twice, however many workers ask for the same folder at the same time.
#[test]
fn drive_parallel_folder_creation_never_duplicates() {
    let fx = Fx::new();
    fx.sign_in(Provider::Google);
    let t = fx.target(TargetKind::Gdrive);
    let b = Arc::new(open_with(&t, Some(&fx.cloud)).unwrap());
    b.create_root().unwrap();
    // Latency, so that requests of different workers overlap.
    fx.fake.world().faults.delay_ms = 40;
    fx.fake.world().stats.max_in_flight = 0;
    let before = fx.fake.world().stats.requests.len();
    let meta = Meta {
        mtime_ns: 1_764_736_867_000_000_000,
        mode: None,
        readonly: false,
    };
    for i in 0..16 {
        fx.write(
            &format!("p{}/{}/f{i}.txt", i % 4, if i < 8 { "q" } else { "new" }),
            b"z",
        );
    }
    // Folders only: four siblings, each asked for by four workers, two deep.
    std::thread::scope(|s| {
        for i in 0..16 {
            let b = b.clone();
            s.spawn(move || b.mkdir_all(&format!("p{}/q/r{}", i % 4, (i / 4) % 2)).unwrap());
        }
    });
    let mkdir_parallel = fx.fake.world().stats.max_in_flight;
    // Uploads into new folders (they create them) and existing ones, at once.
    let src = fx.src.clone();
    std::thread::scope(|s| {
        for i in 0..16 {
            let (b, src) = (b.clone(), &src);
            s.spawn(move || {
                let rel = format!("p{}/{}/f{i}.txt", i % 4, if i < 8 { "q" } else { "new" });
                b.put(&rel, &src.join(&rel), &meta, &mut |_| {}, &Cancel::new())
                    .unwrap();
            });
        }
    });
    let w = fx.fake.world();
    for p in 0..4 {
        for d in [
            format!("p{p}"),
            format!("p{p}/q"),
            format!("p{p}/q/r0"),
            format!("p{p}/q/r1"),
            format!("p{p}/new"),
        ] {
            assert_eq!(w.folder_count(GROOT, &format!("Rustash/Docs/{d}")), 1, "{d}");
        }
    }
    assert_eq!(w.files_under(GROOT).len(), 16);
    let n = drive_reqs(&w.stats.requests[before..]);
    assert_eq!(n.mkdirs, 20, "4 × (p, q, r0, r1, new), each once: {n:?}");
    assert_eq!(n.lookups, 0, "a destination made this run needs no lookups: {n:?}");
    assert!(
        mkdir_parallel >= 3,
        "sibling folders were not created in parallel (max {mkdir_parallel} requests at once)"
    );
}

/// Cancel during the uploads, and again while the empty folders are being
/// created: the run stops, nothing is duplicated, and the next run finishes
/// the job (every file, every empty folder, each folder once).
#[test]
fn drive_cancel_mid_run_then_resume() {
    struct CancelOn(Cancel, &'static str);
    impl RunUi for CancelOn {
        fn event(&self, e: &Event) {
            let hit = match e {
                Event::FileDone { action, .. } => *action == self.1,
                Event::JobPhase { phase, .. } => format!("{phase:?}") == self.1,
                _ => false,
            };
            if hit {
                self.0.cancel();
            }
        }
        fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
            None
        }
    }
    let mut fx = Fx::new();
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    let cfg = fx.config(TargetKind::Gdrive, "");
    fx.fake.world().faults.delay_ms = 15;
    let check = |fx: &Fx| {
        let w = fx.fake.world();
        for i in 0..10 {
            for d in [
                format!("d{i}"),
                format!("d{i}/s"),
                format!("d{i}/s/t"),
                format!("empty{i}"),
            ] {
                assert!(
                    w.folder_count(GROOT, &format!("Rustash/Docs/{d}")) <= 1,
                    "{d} duplicated"
                );
            }
        }
    };

    // 1. Cancel at the first uploaded file.
    let cancel = Cancel::new();
    let r = fx.run_with(&cfg, &CancelOn(cancel.clone(), "copy"), &cancel);
    assert!(r.cancelled, "{r:?}");
    assert_eq!(r.exit_code, 130);
    assert_eq!(job(&r).status, JobStatus::Cancelled, "{r:?}");
    assert!(job(&r).copied < 30, "{r:?}");
    check(&fx);

    // 2. Cancel when the empty folders start.
    let cancel = Cancel::new();
    let r = fx.run_with(&cfg, &CancelOn(cancel.clone(), "Folders"), &cancel);
    assert!(r.cancelled, "{r:?}");
    assert_eq!(job(&r).status, JobStatus::Cancelled, "{r:?}");
    check(&fx);

    // 3. The next run finishes.
    fx.fake.world().faults.delay_ms = 0;
    let r = fx.run(&cfg);
    assert_eq!(job(&r).status, JobStatus::Ok, "{r:?}");
    check(&fx);
    let w = fx.fake.world();
    for i in 0..10 {
        for d in [
            format!("d{i}"),
            format!("d{i}/s"),
            format!("d{i}/s/t"),
            format!("empty{i}"),
        ] {
            assert_eq!(w.folder_count(GROOT, &format!("Rustash/Docs/{d}")), 1, "{d}");
        }
    }
    drop(w);
    assert_eq!(fx.remote(TargetKind::Gdrive).len(), 30);
}

/// With pacing on (as in production, faster), a Drive run still completes,
/// and writes are spread out instead of sent all at once.
#[test]
fn drive_writes_are_paced() {
    // Pacing on: 40 writes/s, burst 5.
    let mut fx = Fx::with_tuning(|t| {
        t.g_writes_per_s = 40.0;
        t.g_write_burst = 5;
    });
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    let cfg = fx.config(TargetKind::Gdrive, "");
    let t0 = std::time::Instant::now();
    let r = fx.run(&cfg);
    let took = t0.elapsed();
    assert_eq!((r.exit_code, job(&r).copied), (0, 30), "{r:?}");
    // 73 writes (42 folders, 31 uploads) at 40/s after a burst of 5: ≥ 1.7 s.
    assert!(took >= Duration::from_millis(1500), "{took:?}");
    assert_eq!(fx.fake.world().folder_count(GROOT, "Rustash/Docs/d3/s/t"), 1);
}

/// Drive: a folder create that succeeds on the server while the client sees
/// a network error (lost reply, as on a timeout) is retried under the same
/// generated id: Drive answers `409`, and no second folder is made.
#[test]
fn drive_lost_create_replies_make_no_duplicate_folders() {
    let mut fx = Fx::new();
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    let cfg = fx.config(TargetKind::Gdrive, "");
    // The root's own folders, then folders made by uploads and empty ones.
    fx.fake.world().faults.lose_create_replies = 12;
    let before = fx.fake.world().stats.requests.len();
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied), (0, 30), "{r:?}");
    let w = fx.fake.world();
    assert_eq!(w.faults.lose_create_replies, 0, "every lost reply happened");
    assert_eq!(w.folder_count(GROOT, "Rustash"), 1);
    assert_eq!(w.folder_count(GROOT, "Rustash/Docs"), 1);
    for i in 0..10 {
        for d in [
            format!("d{i}"),
            format!("d{i}/s"),
            format!("d{i}/s/t"),
            format!("empty{i}"),
        ] {
            assert_eq!(w.folder_count(GROOT, &format!("Rustash/Docs/{d}")), 1, "{d}");
        }
    }
    // Each lost reply costs one retry (answered 409) and one check of the id.
    let n = drive_reqs(&w.stats.requests[before..]);
    assert_eq!(n.mkdirs, 42 + 12, "{n:?}");
    drop(w);
    assert_eq!(fx.remote(TargetKind::Gdrive).len(), 30);
}

/// Drive refuses `files.generateIds`: folders are still created, once each
/// (without ids, one creator per path), and the job succeeds.
#[test]
fn drive_without_generated_ids_still_creates_each_folder_once() {
    let mut fx = Fx::new();
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    fx.fake.world().faults.refuse_generate_ids = true;
    fx.fake.world().faults.delay_ms = 10;
    let cfg = fx.config(TargetKind::Gdrive, "");
    let before = fx.fake.world().stats.requests.len();
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied), (0, 30), "{r:?}");
    let w = fx.fake.world();
    for i in 0..10 {
        for d in [
            format!("d{i}"),
            format!("d{i}/s"),
            format!("d{i}/s/t"),
            format!("empty{i}"),
        ] {
            assert_eq!(w.folder_count(GROOT, &format!("Rustash/Docs/{d}")), 1, "{d}");
        }
    }
    let n = drive_reqs(&w.stats.requests[before..]);
    assert_eq!((n.mkdirs, n.generate_ids), (42, 1), "asked once, then not again: {n:?}");
}

/// Everything under the job root as the fake holds it: (path, is folder),
/// the marker and Rustash's internal folder left out.
fn fake_tree(fx: &Fx) -> Vec<(String, bool)> {
    let w = fx.fake.world();
    let mut out: Vec<(String, bool)> = w
        .items_under(GROOT)
        .into_iter()
        .filter_map(|(p, folder)| Some((p.strip_prefix("Rustash/Docs/")?.to_owned(), folder)))
        .filter(|(p, _)| p != ".rustash-target" && !p.starts_with(INTERNAL_DIR))
        .collect();
    out.sort();
    out
}

/// Drive's listing of an existing destination: many folders per request
/// (`'a' in parents or 'b' in parents …`), the same entries as the fake
/// holds (nested tree, empty folders, names with quotes and " or "), with
/// paging, and far fewer requests than one per folder.
#[test]
fn drive_listing_batches_folders_and_matches_the_tree() {
    // Production page size: one page per request where it fits.
    let mut fx = Fx::with_tuning(|t| t.page_size = 1000);
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    fx.write("it's or 'x' in parents/a b/c.txt", b"q");
    fs::create_dir_all(fx.src.join("deep/1/2/3/4/5/6")).unwrap();
    let cfg = fx.config(TargetKind::Gdrive, "");
    assert_eq!(fx.run(&cfg).exit_code, 0);

    let expected = fake_tree(&fx);
    assert_eq!(expected.iter().filter(|(_, f)| *f).count(), 49, "{expected:#?}");
    // A fresh backend (no cached ids), as at the start of the next run.
    let list = |fx: &Fx| -> (Vec<(String, bool)>, DriveReqs) {
        let b = open_with(&fx.target(TargetKind::Gdrive), Some(&fx.cloud)).unwrap();
        let before = fx.fake.world().stats.requests.len();
        let l = b.list(&Cancel::new()).unwrap();
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        let reqs = fx.fake.world().stats.requests[before..].to_vec();
        let mut got: Vec<(String, bool)> = l
            .entries
            .iter()
            .map(|e| (e.rel.clone(), e.kind == rustash_core::backend::EntryKind::Dir))
            .collect();
        got.sort();
        (got, drive_reqs(&reqs))
    };
    let (got, n) = list(&fx);
    assert_eq!(got, expected);
    eprintln!("listing 49 folders: {n:?}");
    // The root and 7 levels below it; each level fits one request (≤ 50
    // folders). One request per folder before: 50.
    assert_eq!(n.lookups, 8, "{n:?}");
    // Cancel stops the listing.
    let cancelled = Cancel::new();
    cancelled.cancel();
    let b = open_with(&fx.target(TargetKind::Gdrive), Some(&fx.cloud)).unwrap();
    assert!(matches!(b.list(&cancelled), Err(BackendError::Cancelled)));

    // Small pages: same result, more requests (paging across folders).
    let mut fx2 = Fx::with_tuning(|t| t.page_size = 3);
    std::mem::swap(&mut fx2.src, &mut fx.src);
    fx2.sign_in(Provider::Google);
    let cfg2 = fx2.config(TargetKind::Gdrive, "");
    assert_eq!(fx2.run(&cfg2).exit_code, 0);
    let (got2, n2) = list(&fx2);
    assert_eq!(got2, fake_tree(&fx2));
    assert_eq!(got2, expected);
    assert!(n2.lookups > n.lookups, "{n2:?}");
    std::mem::swap(&mut fx2.src, &mut fx.src);
}

/// Drive rejects folder creates that supply a pre-generated id (`400` about
/// the id): the first such folder is created again without the id, and the
/// rest of the run creates folders without ids. Parallel workers, latency:
/// still every folder once, and the job succeeds.
#[test]
fn drive_rejected_folder_ids_switch_the_run_to_plain_creates() {
    let mut fx = Fx::new();
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    {
        let mut w = fx.fake.world();
        w.faults.reject_supplied_ids = true;
        w.faults.delay_ms = 10;
    }
    let cfg = fx.config(TargetKind::Gdrive, "");
    let before = fx.fake.world().stats.requests.len();
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied), (0, 30), "{r:?}");
    let w = fx.fake.world();
    assert_eq!(w.folder_count(GROOT, "Rustash"), 1);
    assert_eq!(w.folder_count(GROOT, "Rustash/Docs"), 1);
    for i in 0..10 {
        for d in [
            format!("d{i}"),
            format!("d{i}/s"),
            format!("d{i}/s/t"),
            format!("empty{i}"),
        ] {
            assert_eq!(w.folder_count(GROOT, &format!("Rustash/Docs/{d}")), 1, "{d}");
        }
    }
    assert!(!w.find(GROOT, "Rustash/Docs/d0").unwrap().id.starts_with("gen"));
    // 42 folders. Rejected tries: the first one (the switch), plus at most
    // one per worker that had already sent its id (4 upload workers).
    let n = drive_reqs(&w.stats.requests[before..]);
    assert!(n.mkdirs >= 43 && n.mkdirs <= 42 + 5, "{n:?}");
    assert_eq!(n.generate_ids, 1, "no more ids after the switch: {n:?}");
}

/// A 400 on a folder create that has nothing to do with the id does not
/// switch ids off: that folder fails (reported), the others keep their
/// generated ids.
#[test]
fn drive_unrelated_bad_request_keeps_folder_ids() {
    let mut fx = Fx::new();
    fx.sign_in(Provider::Google);
    baseline_tree(&fx);
    fx.fake.world().faults.bad_request_name = Some("empty3".into());
    let cfg = fx.config(TargetKind::Gdrive, "");
    let r = fx.run(&cfg);
    assert_ne!(r.exit_code, 0, "{r:?}");
    assert_eq!(job(&r).copied, 30, "{r:?}");
    assert!(
        job(&r).issues.iter().any(|i| i.path.as_deref() == Some("empty3")),
        "{:?}",
        job(&r).issues
    );
    assert_eq!(fx.fake.world().folder_count(GROOT, "Rustash/Docs/empty3"), 0);

    // In order: the bad request first, then a new folder still gets an id.
    let b = open_with(&fx.target(TargetKind::Gdrive), Some(&fx.cloud)).unwrap();
    assert!(b.mkdir_all("x/empty3").is_err());
    b.mkdir_all("x/fine").unwrap();
    let w = fx.fake.world();
    let id = &w.find(GROOT, "Rustash/Docs/x/fine").unwrap().id;
    assert!(id.starts_with("gen"), "ids still on: {id}");
}

/// The switch to plain creates while many workers create folders at once
/// (each already holding a generated id): every folder once.
#[test]
fn drive_id_rejection_mid_flight_in_parallel_makes_no_duplicates() {
    let fx = Fx::new();
    fx.sign_in(Provider::Google);
    let b = Arc::new(open_with(&fx.target(TargetKind::Gdrive), Some(&fx.cloud)).unwrap());
    b.create_root().unwrap(); // under a generated id
    {
        let mut w = fx.fake.world();
        w.faults.reject_supplied_ids = true;
        w.faults.delay_ms = 30;
        w.stats.max_in_flight = 0;
    }
    std::thread::scope(|s| {
        for i in 0..16 {
            let b = b.clone();
            s.spawn(move || b.mkdir_all(&format!("p{}/q/r{}", i % 4, (i / 4) % 2)).unwrap());
        }
    });
    let w = fx.fake.world();
    assert!(w.stats.max_in_flight >= 3, "parallel: {}", w.stats.max_in_flight);
    for p in 0..4 {
        for d in [
            format!("p{p}"),
            format!("p{p}/q"),
            format!("p{p}/q/r0"),
            format!("p{p}/q/r1"),
        ] {
            let n = w.folder_count(GROOT, &format!("Rustash/Docs/{d}"));
            assert_eq!(n, 1, "{d}");
            assert!(
                !w.find(GROOT, &format!("Rustash/Docs/{d}"))
                    .unwrap()
                    .id
                    .starts_with("gen")
            );
        }
    }
}

/// A level wider than one listing batch: split over several requests (sent
/// in parallel), same result.
#[test]
fn drive_listing_splits_wide_levels() {
    let mut fx = Fx::with_tuning(|t| t.page_size = 1000);
    fx.sign_in(Provider::Google);
    for i in 0..120 {
        fx.write(&format!("w{i:03}/f.txt"), b"w");
    }
    let cfg = fx.config(TargetKind::Gdrive, "");
    assert_eq!(fx.run(&cfg).exit_code, 0);
    let b = open_with(&fx.target(TargetKind::Gdrive), Some(&fx.cloud)).unwrap();
    let before = fx.fake.world().stats.requests.len();
    let l = b.list(&Cancel::new()).unwrap();
    let n = drive_reqs(&fx.fake.world().stats.requests[before..]);
    let mut got: Vec<(String, bool)> = l
        .entries
        .iter()
        .map(|e| (e.rel.clone(), e.kind == rustash_core::backend::EntryKind::Dir))
        .collect();
    got.sort();
    assert_eq!(got, fake_tree(&fx));
    assert_eq!(got.len(), 240);
    // The root, then 120 folders in batches of 50, 50 and 20.
    assert_eq!(n.lookups, 4, "{n:?}");
}

/// One Drive upload scenario for the concurrency measurement.
struct UploadLoad {
    files: usize,
    /// Size of each file; large loads vary it (×0.5 to ×1.5) so that files
    /// do not finish in lockstep waves.
    size: usize,
    vary: bool,
    stream_bps: u64,
    link_bps: u64,
}

/// Run a first backup of `load` at `concurrency` parallel uploads, with
/// 50 ms latency per request and the write pacer at 30/s (Google's ~3/s,
/// with time compressed 10×). Returns (seconds, most uploads in flight).
fn timed_drive_upload(load: &UploadLoad, concurrency: u32) -> (f64, u32) {
    let mut fx = Fx::with_tuning(|t| {
        t.g_writes_per_s = 30.0;
        t.g_write_burst = 10;
    });
    fx.sign_in(Provider::Google);
    for i in 0..load.files {
        let size = if load.vary {
            load.size / 2 + load.size * (i * 37 % 11) / 10
        } else {
            load.size
        };
        fx.write(&format!("f{i:03}.bin"), &pattern(size, i as u8));
    }
    let cfg = fx.config(
        TargetKind::Gdrive,
        &format!("[providers.gdrive]\nconcurrency = {concurrency}\n"),
    );
    {
        let mut w = fx.fake.world();
        w.faults.delay_ms = 50;
        w.faults.upload_stream_bps = load.stream_bps;
        w.faults.upload_link_bps = load.link_bps;
    }
    let t0 = std::time::Instant::now();
    let r = fx.run(&cfg);
    let secs = t0.elapsed().as_secs_f64();
    assert_eq!((r.exit_code, job(&r).copied as usize), (0, load.files), "{r:?}");
    (secs, fx.fake.world().stats.max_uploads_in_flight)
}

/// Measurement (not run by default): `cargo test -p rustash-backends --test
/// cloud measure_drive_upload_concurrency -- --ignored --nocapture`.
#[test]
#[ignore = "measurement, about 2 minutes"]
fn measure_drive_upload_concurrency() {
    const MIB: u64 = 1024 * 1024;
    let loads = [
        (
            "small: 90 × 8 KiB",
            UploadLoad {
                files: 90,
                size: 8 * 1024,
                vary: false,
                stream_bps: 2 * MIB,
                link_bps: 24 * MIB,
            },
        ),
        (
            "large, per-stream bound: 24 × ~2 MiB, 1 MiB/s per stream, 24 MiB/s link",
            UploadLoad {
                files: 24,
                size: 2 * MIB as usize,
                vary: true,
                stream_bps: MIB,
                link_bps: 24 * MIB,
            },
        ),
        (
            "large, fast link: 24 × ~2 MiB, 2 MiB/s per stream, 24 MiB/s link",
            UploadLoad {
                files: 24,
                size: 2 * MIB as usize,
                vary: true,
                stream_bps: 2 * MIB,
                link_bps: 24 * MIB,
            },
        ),
        (
            "large, home uplink: 24 × ~2 MiB, 2 MiB/s per stream, 6 MiB/s link",
            UploadLoad {
                files: 24,
                size: 2 * MIB as usize,
                vary: true,
                stream_bps: 2 * MIB,
                link_bps: 6 * MIB,
            },
        ),
    ];
    for (name, load) in &loads {
        for c in [4, 6, 8, 12] {
            let (secs, peak) = timed_drive_upload(load, c);
            eprintln!("MEASURE | {name} | concurrency {c:>2} | {secs:>6.2} s | peak uploads in flight {peak}");
        }
    }
}

/// Drive uploads run as many at once as configured, never more: the
/// default (8), `[providers.gdrive] concurrency`, and a value clamped to 12.
#[test]
fn drive_upload_concurrency_follows_the_config() {
    for (extra, want) in [
        ("", 8),
        ("[providers.gdrive]\nconcurrency = 6\n", 6),
        ("[providers.gdrive]\nconcurrency = 40\n", 12),
        ("[settings]\nconcurrency = 2\n", 2),
    ] {
        let mut fx = Fx::new();
        fx.sign_in(Provider::Google);
        for i in 0..30 {
            fx.write(&format!("f{i:02}.bin"), &pattern(200 * 1024, i as u8));
        }
        let cfg = fx.config(TargetKind::Gdrive, extra);
        fx.fake.world().faults.delay_ms = 40;
        let r = fx.run(&cfg);
        assert_eq!((r.exit_code, job(&r).copied), (0, 30), "{extra}: {r:?}");
        let peak = fx.fake.world().stats.max_uploads_in_flight;
        assert_eq!(peak, want, "{extra:?}: peak uploads in flight");
    }
}

/// At the highest concurrency, Drive writes still keep to the limiter:
/// no one-second window holds more than the rate plus the burst.
#[test]
fn drive_write_limiter_holds_at_high_concurrency() {
    let mut fx = Fx::with_tuning(|t| {
        t.g_writes_per_s = 20.0;
        t.g_write_burst = 5;
    });
    fx.sign_in(Provider::Google);
    for i in 0..60 {
        fx.write(&format!("d{}/f{i:02}.txt", i % 6), b"s");
    }
    // A resumable upload too: its chunks are not writes.
    fx.write("big.bin", &pattern(1_500_000, 3));
    let cfg = fx.config(TargetKind::Gdrive, "[providers.gdrive]\nconcurrency = 12\n");
    fx.fake.world().faults.delay_ms = 10;
    let before = fx.fake.world().stats.requests.len();
    let r = fx.run(&cfg);
    assert_eq!((r.exit_code, job(&r).copied), (0, 61), "{r:?}");
    let w = fx.fake.world();
    let writes: Vec<std::time::Instant> = w.stats.requests[before..]
        .iter()
        .zip(&w.stats.request_times[before..])
        .filter(|(r, _)| !r.starts_with("GET ") && !r.contains("/upload/google/"))
        .map(|(_, t)| *t)
        .collect();
    assert!(writes.len() >= 60 + 6 + 2, "{}", writes.len());
    let worst = writes
        .iter()
        .map(|t0| {
            writes
                .iter()
                .filter(|t| **t >= *t0 && t.duration_since(*t0) < Duration::from_secs(1))
                .count()
        })
        .max()
        .unwrap();
    // 20/s plus a burst of 5, and one for timing slack at the window edges.
    assert!(worst <= 26, "{worst} writes within one second");
    // Paced: 68+ writes at 20/s after a burst of 5 take about 3 s or more.
    let span = writes.last().unwrap().duration_since(writes[0]);
    assert!(span >= Duration::from_millis(2800), "{span:?}");
}
