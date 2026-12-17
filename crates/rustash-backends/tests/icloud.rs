//! iCloud Drive backend end to end, without an Apple account:
//!
//! - **sign-in and Apple's errors** against the fake iCloud rc server
//!   (`rustash_fakecloud::icloud`): 2FA code, wrong password/code, SMS
//!   fallback, "Access iCloud Data on the Web" off (412 DRS), the stale
//!   session after turning it on (421), an expired trust token, ADP;
//! - **file operations through the real slim rclone sidecar**: the fake
//!   forwards them with `icloud:` rewritten to a local folder, and one test
//!   spawns the sidecar exactly as production does (config key from the
//!   vault, encrypted private config) against a local folder.
//!
//! Tests needing the sidecar binary are skipped with a note when it is not
//! built (`tools/rclone-build/build-slim-rclone.sh`), unless
//! `RUSTASH_REQUIRE_RCLONE=1`.

use rustash_backends::cloud::icloud::{self, ICloudOptions, Outcome};
use rustash_backends::cloud::{CloudOptions, Tuning};
use rustash_backends::{Cloud, open_with};
use rustash_core::backend::{Health, TRASH_DIR};
use rustash_core::cancel::Cancel;
use rustash_core::config::{self, Config, Target};
use rustash_core::engine::{self, RunEnv, RunRequest, Selection, Trigger};
use rustash_core::lock::LockDir;
use rustash_core::report::{Event, JobPhase, JobStatus, RunReport, RunUi, TrippedJob};
use rustash_core::state::StateDb;
use rustash_fakecloud::icloud::{FAKE_2FA_CODE, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD, FAKE_SMS_CODE, FakeICloud};
use rustash_rclone::Problem;
use rustash_rclone::signin::Step;
use rustash_vault::keystore::MemoryKeyStore;
use rustash_vault::{CreateOptions, KdfParams, Vault};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Keeps the events of a run; optionally presses Cancel shortly after
/// the folder phase starts (while folder jobs are in flight).
#[derive(Default)]
struct Record(Mutex<Vec<Event>>, Option<Cancel>);

impl RunUi for Record {
    fn event(&self, e: &Event) {
        if let (
            Some(c),
            Event::JobPhase {
                phase: JobPhase::Folders,
                ..
            },
        ) = (&self.1, e)
        {
            let c = c.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                c.cancel();
            });
        }
        self.0.lock().unwrap().push(e.clone());
    }
    fn confirm_deletions(&self, _: &[TrippedJob]) -> Option<bool> {
        None
    }
}

fn sidecar() -> Option<PathBuf> {
    match rustash_rclone::locate::find_sidecar() {
        Ok(p) => Some(p),
        Err(s) => {
            if std::env::var_os("RUSTASH_REQUIRE_RCLONE").is_some() {
                panic!("{}", rustash_rclone::locate::missing_message(&s));
            }
            eprintln!("skipping file operations: slim rclone not built");
            None
        }
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    src: PathBuf,
    /// Stands in for iCloud Drive's root.
    drive: PathBuf,
    fake: Option<FakeICloud>,
    cloud: Arc<Cloud>,
    db: StateDb,
    locks: LockDir,
    /// Events of the latest [`Fx::run`].
    events: Vec<Event>,
}

impl Fx {
    /// `fake`: talk to the fake rc server (sign-in + faults), else spawn the
    /// real sidecar against a local folder.
    fn new(fake: bool, rclone: Option<PathBuf>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let src = root.join("src");
        let drive = root.join("drive");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&drive).unwrap();
        let store = Arc::new(MemoryKeyStore::new());
        let data = root.join("data");
        let vault_path = data.join("vault.bin");
        Vault::create(
            &vault_path,
            CreateOptions {
                keyring: Some(&*store),
                passphrase: None,
                kdf: KdfParams::insecure_for_tests(),
            },
        )
        .unwrap();
        let mut io = ICloudOptions::standard(&data);
        io.rc = None;
        let fake = fake.then(|| FakeICloud::start(&drive, rclone.clone()));
        match &fake {
            Some(f) => io.rc = Some(f.endpoint().clone()),
            None => {
                io.binary = rclone;
                io.fs_root = format!("{}/", drive.to_string_lossy().replace('\\', "/"));
            }
        }
        let state_db = data.join("state.db");
        let cloud = Cloud::new(CloudOptions {
            vault_path,
            state_db: state_db.clone(),
            keystore: store,
            passphrase_command: None,
            env_passphrase: false,
            gdrive_client_id: None,
            onedrive_client_id: None,
            fake_base: None,
            tuning: Tuning::for_tests(),
            prompt: None,
            icloud: io,
        });
        Self {
            db: StateDb::open(&state_db).unwrap(),
            locks: LockDir::new(root.join("locks")),
            events: Vec::new(),
            _dir: dir,
            src,
            drive,
            fake,
            cloud,
        }
    }

    fn fake(&self) -> &FakeICloud {
        self.fake.as_ref().unwrap()
    }

    fn sign_in(&self) {
        let Outcome::Ask(flow) = icloud::begin_sign_in(&self.cloud, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD).unwrap() else {
            panic!("expected a code question")
        };
        let Outcome::Connected(row) = icloud::answer(&self.cloud, &flow, FAKE_2FA_CODE).unwrap() else {
            panic!("expected connected")
        };
        assert_eq!(row.account, FAKE_APPLE_ID);
    }

    fn config(&self) -> Config {
        let text = format!(
            r#"
version = 1
[settings.safety]
max_delete_count = 1000
[[sources]]
id = "src_a"
name = "Docs"
path = '{}'
[[sources.targets]]
id = "tgt_i"
kind = "icloud"
path = "Rustash/Docs"
"#,
            self.src.display()
        );
        let c = config::parse_str(&text).unwrap();
        assert!(c.validate().is_empty(), "{:?}", c.validate());
        c
    }

    fn run(&mut self) -> RunReport {
        self.run_with(&Record::default(), &Cancel::new())
    }

    fn run_with(&mut self, ui: &Record, cancel: &Cancel) -> RunReport {
        let cfg = self.config();
        let cloud = self.cloud.clone();
        let open = move |t: &Target| open_with(t, Some(&cloud));
        let r = engine::run(
            RunEnv {
                config: &cfg,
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
        .unwrap();
        self.cloud.stop_icloud();
        self.events = std::mem::take(&mut *ui.0.lock().unwrap());
        r
    }

    fn write(&self, rel: &str, data: &[u8]) {
        let p = self.src.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    fn job_root(&self) -> PathBuf {
        self.drive.join("Rustash/Docs")
    }
}

fn mtime_s(p: &Path) -> i64 {
    fs::metadata(p)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Mirror, re-run, modify, delete (file + whole folder to trash): shared by
/// the fake (forwarding) and the production-spawned sidecar.
fn mirror_cycle(fx: &mut Fx) {
    fx.write("a.txt", b"alpha");
    fx.write("sub/b.txt", b"bravo");
    fx.write("gone/c.txt", b"charlie");
    fx.write("gone/deep/d.txt", b"delta");
    fx.write("big.bin", &vec![9u8; 3 * 1024 * 1024]);
    let r = fx.run();
    assert_eq!(r.exit_code, 0, "{:#?}", r.targets);
    let t = &r.targets[0];
    assert_eq!((t.status, t.copied), (JobStatus::Ok, 5), "{t:#?}");
    // Every slow step is announced (the GUI's status bar shows them), and
    // each folder created on iCloud is reported before any file is copied.
    let phases: Vec<(JobPhase, Option<u64>)> = fx
        .events
        .iter()
        .filter_map(|e| match e {
            Event::JobPhase { phase, count, .. } => Some((*phase, *count)),
            _ => None,
        })
        .collect();
    assert_eq!(
        phases,
        vec![
            (JobPhase::Connecting, None),
            (JobPhase::Listing, None),
            (JobPhase::Preparing, None),
            (JobPhase::Folders, Some(3)),
        ]
    );
    let mkdirs = fx
        .events
        .iter()
        .filter(|e| matches!(e, Event::FileDone { action: "mkdir", .. }))
        .count();
    assert_eq!(mkdirs, 3);
    let started = fx
        .events
        .iter()
        .position(|e| matches!(e, Event::JobStarted { .. }))
        .unwrap();
    let last_mkdir = fx
        .events
        .iter()
        .rposition(|e| matches!(e, Event::FileDone { action: "mkdir", .. }))
        .unwrap();
    assert!(last_mkdir < started);
    let jr = fx.job_root();
    assert_eq!(fs::read(jr.join("sub/b.txt")).unwrap(), b"bravo");
    assert!(jr.join(".rustash-job").exists(), "marker written through the sidecar");
    // The run read the marker when it was missing, wrote it, and read it back
    // (same sidecar): reading it again still works (rclone path-cache regression).
    let b = open_with(&fx.config().sources[0].targets[0], Some(&fx.cloud)).unwrap();
    assert!(b.read_marker().unwrap().unwrap().contains("job = \"src_a/"));
    // mtime kept (to the second at least).
    assert_eq!(mtime_s(&jr.join("a.txt")), mtime_s(&fx.src.join("a.txt")));

    // Re-run: nothing to do.
    let r = fx.run();
    assert_eq!(
        (r.exit_code, r.targets[0].copied, r.targets[0].trashed),
        (0, 0, 0),
        "{:#?}",
        r.targets
    );

    // Delete a file and a whole folder; update one.
    fs::remove_file(fx.src.join("a.txt")).unwrap();
    fs::remove_dir_all(fx.src.join("gone")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fx.write("sub/b.txt", b"bravo two");
    let r = fx.run();
    let t = &r.targets[0];
    assert_eq!(r.exit_code, 0, "{t:#?}");
    assert_eq!((t.updated, t.trashed), (1, 3), "{t:#?}");
    assert!(!jr.join("a.txt").exists() && !jr.join("gone").exists());
    assert_eq!(fs::read(jr.join("sub/b.txt")).unwrap(), b"bravo two");
    let trash = jr.join(TRASH_DIR);
    let batch = fs::read_dir(&trash).unwrap().next().unwrap().unwrap().path();
    assert!(batch.join("a.txt").exists());
    // The deleted folder moved as one folder, contents intact.
    assert_eq!(fs::read(batch.join("gone/deep/d.txt")).unwrap(), b"delta");
}

#[test]
fn production_sidecar_against_local_folder() {
    let Some(bin) = sidecar() else { return };
    let mut fx = Fx::new(false, Some(bin));
    // Not signed in: no config key in the vault yet ⇒ exit 3.
    let r = fx.run();
    assert_eq!(r.exit_code, 3, "{:#?}", r.targets);
    // Store a key as sign-in would (the remote itself is a local folder here).
    {
        let v = fx.cloud.vault().unwrap();
        let mut v = v.lock().unwrap();
        v.set(
            rustash_rclone::VAULT_KEY,
            rustash_vault::SecretString::from(rustash_rclone::conf::new_config_password().to_string()),
        )
        .unwrap();
    }
    mirror_cycle(&mut fx);
    // The private config exists and is encrypted.
    assert!(fx.cloud.opts.icloud.dir.has_encrypted_config());
}

#[test]
fn signed_in_through_fake_then_mirror() {
    let Some(bin) = sidecar() else { return };
    let mut fx = Fx::new(true, Some(bin));
    // Not signed in yet ⇒ exit 3.
    let r = fx.run();
    assert_eq!(r.exit_code, 3);
    fx.sign_in();
    mirror_cycle(&mut fx);
    assert!(fx.fake().stats().forwarded > 0);
}

/// Cancel while iCloud is creating folders (each "takes" 30 s here): the
/// in-flight rclone jobs are stopped (`job/stop`), the run ends within
/// seconds as cancelled, and nothing was uploaded.
#[test]
fn cancel_during_folder_creation_stops_the_rclone_jobs() {
    let Some(bin) = sidecar() else { return };
    let mut fx = Fx::new(true, Some(bin));
    fx.sign_in();
    fx.write("top.txt", b"top");
    assert_eq!(fx.run().exit_code, 0);
    for d in ["a", "b", "c", "d", "e"] {
        fx.write(&format!("{d}/f.txt"), d.as_bytes());
    }
    fx.fake().set(|f| f.slow_mkdir_ms = 30_000);
    let cancel = Cancel::new();
    let ui = Record(Mutex::default(), Some(cancel.clone()));
    let t0 = std::time::Instant::now();
    let r = fx.run_with(&ui, &cancel);
    let took = t0.elapsed();
    assert!(took < std::time::Duration::from_secs(10), "took {took:?}");
    assert!(r.cancelled);
    assert_eq!(r.exit_code, 130);
    assert_eq!(r.targets[0].status, JobStatus::Cancelled, "{:#?}", r.targets);
    assert_eq!(r.targets[0].failed, 0, "a stopped folder job is not a failure");
    let st = fx.fake().stats();
    assert!(st.slow_jobs >= 1 && st.jobs_stopped >= 1, "{st:?}");
    // No folder or file of this run reached iCloud; the first run's file is intact.
    for d in ["a", "b", "c", "d", "e"] {
        assert!(!fx.job_root().join(d).exists(), "{d}");
    }
    assert_eq!(fs::read(fx.job_root().join("top.txt")).unwrap(), b"top");
    assert!(
        !fx.events
            .iter()
            .any(|e| matches!(e, Event::FileDone { action: "copy", .. }))
    );
    // The next run (folders fast again) completes.
    fx.fake().set(|f| f.slow_mkdir_ms = 0);
    let r = fx.run();
    assert_eq!(r.exit_code, 0, "{:#?}", r.targets);
    assert_eq!(fs::read(fx.job_root().join("e/f.txt")).unwrap(), b"e");
}

#[test]
fn sign_in_questions_and_errors() {
    let fx = Fx::new(true, None);
    let c = &fx.cloud;
    // Wrong password: nothing saved.
    let e = icloud::begin_sign_in(c, FAKE_APPLE_ID, "nope").unwrap_err();
    assert_eq!(e.problem(), Some(Problem::WrongPassword));
    assert!(!fx.fake().signed_in());

    // Wrong code, then the right one (same session).
    let Outcome::Ask(flow) = icloud::begin_sign_in(c, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD).unwrap() else {
        panic!()
    };
    assert!(matches!(flow.step(), Step::Code { sms: false, .. }));
    let e = icloud::answer(c, &flow, "000000").unwrap_err();
    assert_eq!(e.problem(), Some(Problem::WrongCode));
    assert!(matches!(
        icloud::answer(c, &flow, FAKE_2FA_CODE).unwrap(),
        Outcome::Connected(_)
    ));
    let row = fx.db.account("icloud").unwrap().unwrap();
    assert_eq!(row.account, FAKE_APPLE_ID);
    let ts = icloud::trust_status(&row, SystemTime::now()).unwrap();
    assert_eq!(ts.days_left, 29);

    // SMS fallback: sms → phone → SMS code.
    let Outcome::Ask(flow) = icloud::begin_sign_in(c, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD).unwrap() else {
        panic!()
    };
    let Outcome::Ask(flow) = icloud::answer(c, &flow, "sms").unwrap() else {
        panic!()
    };
    let Step::ChoosePhone { options, .. } = flow.step() else {
        panic!("{:?}", flow.step())
    };
    let first = options[0].value.clone();
    let Outcome::Ask(flow) = icloud::answer(c, &flow, &first).unwrap() else {
        panic!()
    };
    assert!(matches!(flow.step(), Step::Code { sms: true, .. }));
    assert!(matches!(
        icloud::answer(c, &flow, FAKE_SMS_CODE).unwrap(),
        Outcome::Connected(_)
    ));
    assert_eq!(fx.fake().stats().sms_sent, 1);

    // Sign out removes the account and the private folder.
    icloud::sign_out(c).unwrap();
    assert!(fx.db.account("icloud").unwrap().is_none());
    assert!(!c.opts.icloud.dir.root.exists());
}

#[test]
fn web_access_off_then_stale_session_then_reverify() {
    let mut fx = Fx::new(true, sidecar());
    fx.write("a.txt", b"alpha");
    fx.fake().set(|f| f.web_access_off = true);
    // 2FA succeeds, the Drive probe fails with 412: mapped, session dropped.
    let Outcome::Ask(flow) = icloud::begin_sign_in(&fx.cloud, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD).unwrap() else {
        panic!()
    };
    let e = icloud::answer(&fx.cloud, &flow, FAKE_2FA_CODE).unwrap_err();
    assert_eq!(e.problem(), Some(Problem::WebAccessOff));
    assert!(e.explain().contains("Access iCloud Data on the Web"));
    assert!(!fx.fake().signed_in(), "session discarded");
    assert!(fx.db.account("icloud").unwrap().is_none());

    // Signed in while web access was still on; then the user changes a
    // setting and the saved session goes stale (421) ⇒ exit 3 + Re-verify.
    fx.fake().set(|f| f.web_access_off = false);
    fx.sign_in();
    fx.fake().turn_on_web_access();
    let r = fx.run();
    assert_eq!(r.exit_code, 3, "{:#?}", r.targets);
    assert_eq!(r.targets[0].status, JobStatus::SignInNeeded);
    let row = fx.db.account("icloud").unwrap().unwrap();
    assert!(row.needs_reauth);
    assert!(row.last_error.unwrap().contains("stale"));
    // Probe reports it without calling iCloud.
    let b = open_with(&fx.config().sources[0].targets[0], Some(&fx.cloud)).unwrap();
    assert!(matches!(b.probe(), Health::SignInNeeded(m) if m.contains("re-verify")));

    // Re-verify: saved password, new code, cache cleared, flag reset.
    fs::create_dir_all(fx.cloud.opts.icloud.dir.cache_dir().join("icloud")).unwrap();
    let Outcome::Ask(flow) = icloud::begin_reverify(&fx.cloud).unwrap() else {
        panic!()
    };
    assert!(!fx.cloud.opts.icloud.dir.cache_dir().exists(), "cache cleared");
    assert!(matches!(
        icloud::answer(&fx.cloud, &flow, FAKE_2FA_CODE).unwrap(),
        Outcome::Connected(_)
    ));
    assert!(!fx.db.account("icloud").unwrap().unwrap().needs_reauth);
    if fx.fake().has_upstream() {
        assert_eq!(fx.run().exit_code, 0);
    }
}

#[test]
fn expired_trust_token_and_adp() {
    let mut fx = Fx::new(true, None);
    fx.write("a.txt", b"alpha");
    fx.sign_in();
    fx.fake().set(|f| f.trust_expired = true);
    let r = fx.run();
    assert_eq!(r.exit_code, 3, "{:#?}", r.targets);
    assert!(
        r.targets[0]
            .message
            .as_deref()
            .unwrap_or_default()
            .contains("verification code")
    );
    assert!(icloud::check(&fx.cloud).is_err());
    assert!(fx.db.account("icloud").unwrap().unwrap().needs_reauth);

    // ADP: the Drive probe after 2FA times out waiting for device approval.
    fx.fake().set(|f| {
        f.trust_expired = false;
        f.adp = true;
    });
    let Outcome::Ask(flow) = icloud::begin_sign_in(&fx.cloud, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD).unwrap() else {
        panic!()
    };
    let e = icloud::answer(&fx.cloud, &flow, FAKE_2FA_CODE).unwrap_err();
    assert_eq!(e.problem(), Some(Problem::AdvancedDataProtection));
    assert!(e.explain().contains("Advanced Data Protection"));
}

#[test]
fn reverify_without_saved_session_asks_for_password() {
    let fx = Fx::new(true, None);
    let e = icloud::begin_reverify(&fx.cloud).unwrap_err();
    assert_eq!(e.problem(), Some(Problem::NotSignedIn));
}
