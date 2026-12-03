//! The operations Rustash's `ICloudBackend` will need (plan §9.4 step 2),
//! exercised against a remote and recorded as a results report.

use crate::sidecar::Sidecar;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use unicode_normalization::UnicodeNormalization;

/// Fixed source mtime with sub-second precision, to measure what survives.
const SOURCE_MTIME: &str = "2021-03-04T05:06:07.123456789Z";
const BIG_FILE_MIB: usize = 8;
const UNICODE_NAME: &str = "Caf\u{e9} na\u{ef}ve.txt"; // NFC on purpose

pub struct Step {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
    pub took: Duration,
}

pub struct Report {
    pub remote_label: String,
    pub rclone_version: String,
    pub steps: Vec<Step>,
    pub findings: Vec<(String, String)>,
}

impl Report {
    pub fn all_ok(&self) -> bool {
        self.steps.iter().all(|s| s.ok)
    }

    pub fn to_markdown(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(
            s,
            "#### Harness run: {} ({})",
            self.remote_label,
            Utc::now().format("%Y-%m-%d %H:%M UTC")
        );
        let _ = writeln!(s, "\n- rclone: `{}`", self.rclone_version);
        let _ = writeln!(s, "- OS: {} {}", std::env::consts::OS, std::env::consts::ARCH);
        let _ = writeln!(s, "\n| Step | Result | Time | Detail |\n|---|---|---|---|");
        for st in &self.steps {
            let _ = writeln!(
                s,
                "| {} | {} | {:.1}s | {} |",
                st.name,
                if st.ok { "ok" } else { "FAIL" },
                st.took.as_secs_f64(),
                st.detail.replace('|', "\\|").replace('\n', " ")
            );
        }
        if !self.findings.is_empty() {
            let _ = writeln!(s, "\n| Finding | Value |\n|---|---|");
            for (k, v) in &self.findings {
                let _ = writeln!(s, "| {k} | {} |", v.replace('|', "\\|"));
            }
        }
        s
    }
}

struct Ctx<'a> {
    sc: &'a Sidecar,
    /// rclone fs string for the remote root, e.g. `icloud:`.
    fs: String,
    /// Folder for this run, relative to the root.
    run_dir: String,
    local: PathBuf,
    report: Report,
}

impl Ctx<'_> {
    fn step(&mut self, name: &'static str, f: impl FnOnce(&mut Self) -> Result<String>) -> bool {
        print!("  {name} ... ");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let start = Instant::now();
        let res = f(self);
        let took = start.elapsed();
        let (ok, detail) = match res {
            Ok(d) => (true, d),
            Err(e) => (false, format!("{e:#}")),
        };
        println!(
            "{} ({:.1}s){}",
            if ok { "ok" } else { "FAIL" },
            took.as_secs_f64(),
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        );
        self.report.steps.push(Step { name, ok, detail, took });
        ok
    }

    fn find(&self, dir: &str, name: &str) -> Result<Option<Value>> {
        let out = self
            .sc
            .call("operations/list", json!({ "fs": self.fs, "remote": dir, "opt": {} }))?;
        let list = out.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(list.into_iter().find(|e| {
            e.get("Name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.nfc().collect::<String>() == name.nfc().collect::<String>())
        }))
    }

    fn upload(&self, local_name: &str, remote: &str, is_async: bool) -> Result<Value> {
        let mut p = json!({
            "srcFs": self.local.to_string_lossy(),
            "srcRemote": local_name,
            "dstFs": self.fs,
            "dstRemote": remote,
        });
        if is_async {
            p["_async"] = json!(true);
        }
        self.sc.call("operations/copyfile", p)
    }

    fn finding(&mut self, k: &str, v: impl Into<String>) {
        self.report.findings.push((k.to_owned(), v.into()));
    }
}

fn write_file(path: &Path, data: &[u8], mtime: SystemTime) -> Result<()> {
    std::fs::write(path, data)?;
    filetime::set_file_mtime(path, filetime::FileTime::from_system_time(mtime))?;
    Ok(())
}

fn pseudo_random_bytes(n: usize) -> Vec<u8> {
    // xorshift: incompressible enough for a transfer test, reproducible.
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// Run the operation sequence against `fs` (e.g. `icloud:`), inside a fresh
/// `Rustash-spike/run-<timestamp>` folder.
pub fn run_suite(sc: &Sidecar, fs: &str, label: &str, keep: bool) -> Result<Report> {
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let tmp = std::env::temp_dir().join(format!("rustash-spike-{stamp}-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("download"))?;
    let src_mtime: SystemTime = DateTime::parse_from_rfc3339(SOURCE_MTIME)?.with_timezone(&Utc).into();
    let hello = b"Hello from the Rustash iCloud spike.\n".to_vec();
    let big = pseudo_random_bytes(BIG_FILE_MIB * 1024 * 1024);
    write_file(&tmp.join("hello.txt"), &hello, src_mtime)?;
    write_file(&tmp.join(UNICODE_NAME), b"unicode name test\n", src_mtime)?;
    write_file(&tmp.join("big.bin"), &big, src_mtime)?;

    let mut c = Ctx {
        sc,
        fs: fs.to_owned(),
        run_dir: format!("Rustash-spike/run-{stamp}"),
        local: tmp.clone(),
        report: Report {
            remote_label: label.to_owned(),
            rclone_version: sc.version.clone(),
            steps: vec![],
            findings: vec![],
        },
    };
    println!("\nRunning operations in {}{} ...", fs, c.run_dir);

    let fsinfo_ok = c.step("fsinfo (capabilities)", |c| {
        let info = c.sc.call("operations/fsinfo", json!({ "fs": c.fs }))?;
        let precision_ns = info.get("Precision").and_then(Value::as_i64).unwrap_or(-1);
        let hashes = info.get("Hashes").cloned().unwrap_or(json!([]));
        let feats = info
            .get("Features")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let on: Vec<&str> = feats
            .iter()
            .filter(|(_, v)| v.as_bool() == Some(true))
            .map(|(k, _)| k.as_str())
            .collect();
        let precision = match precision_ns {
            x if x >= 1_000_000_000 * 3600 => "mtime not supported".to_owned(),
            x if x >= 0 => format!("{x} ns"),
            _ => "unknown".to_owned(),
        };
        c.finding("Reported mtime precision", precision);
        c.finding("Hashes", hashes.to_string());
        c.finding(
            "CaseInsensitive",
            feats.get("CaseInsensitive").map(Value::to_string).unwrap_or_default(),
        );
        c.finding(
            "Server-side Move",
            feats.get("Move").map(Value::to_string).unwrap_or_default(),
        );
        Ok(format!("{} features on", on.len()))
    });
    if !fsinfo_ok
        && let Some(hint) = c
            .report
            .steps
            .last()
            .and_then(|s| crate::signin::explain_icloud_error(&s.detail))
    {
        // Account-setting problem: every further step would fail the same way.
        println!("\n{hint}\n");
        c.finding("Blocked by account setting", hint.lines().next().unwrap_or_default());
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(c.report);
    }

    let mkdir_ok = c.step("mkdir run folder", |c| {
        c.sc.call("operations/mkdir", json!({ "fs": c.fs, "remote": c.run_dir }))?;
        Ok(c.run_dir.clone())
    });
    if !mkdir_ok {
        return Ok(c.report);
    }

    let up_ok = c.step("upload small file", |c| {
        let remote = format!("{}/hello.txt", c.run_dir);
        c.upload("hello.txt", &remote, false)?;
        Ok("hello.txt".into())
    });

    if up_ok {
        c.step("list + size + mtime", |c| {
            let e = c
                .find(&c.run_dir.clone(), "hello.txt")?
                .ok_or_else(|| anyhow!("hello.txt not listed"))?;
            let size = e.get("Size").and_then(Value::as_u64).unwrap_or(0);
            if size != hello.len() as u64 {
                bail!("size {size}, expected {}", hello.len());
            }
            let mt = e.get("ModTime").and_then(Value::as_str).unwrap_or_default().to_owned();
            let remote_t = DateTime::parse_from_rfc3339(&mt)
                .context("parsing ModTime")?
                .with_timezone(&Utc);
            let src_t = DateTime::parse_from_rfc3339(SOURCE_MTIME)?.with_timezone(&Utc);
            let diff_ns = (remote_t - src_t).num_nanoseconds().unwrap_or(i64::MAX).abs();
            let verdict = match diff_ns {
                0 => "preserved exactly".to_owned(),
                d if d < 1_000_000_000 => format!("preserved, truncated by {d} ns"),
                d if d < 2_000_000_000 => "preserved to ~1 s".to_owned(),
                _ => format!("NOT preserved (remote shows {mt})"),
            };
            c.finding("mtime after upload", verdict.clone());
            Ok(format!("ModTime {mt}: {verdict}"))
        });
    }

    c.step("unicode (NFC) file name", |c| {
        let remote = format!("{}/{UNICODE_NAME}", c.run_dir);
        c.upload(UNICODE_NAME, &remote, false)?;
        let e = c
            .find(&c.run_dir.clone(), UNICODE_NAME)?
            .ok_or_else(|| anyhow!("not listed"))?;
        let name = e.get("Name").and_then(Value::as_str).unwrap_or_default().to_owned();
        let form = if name == UNICODE_NAME {
            "NFC (unchanged)"
        } else if name == UNICODE_NAME.nfd().collect::<String>() {
            "NFD (decomposed)"
        } else {
            "other"
        };
        c.finding("Listed form of an NFC name", form);
        Ok(form.into())
    });

    let big_ok = c.step("async upload 8 MiB + progress", |c| {
        let remote = format!("{}/big.bin", c.run_dir);
        let job = c.upload("big.bin", &remote, true)?;
        let id = job
            .get("jobid")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow!("no jobid in {job}"))?;
        let start = Instant::now();
        let mut samples = 0u32;
        let mut max_bytes = 0u64;
        loop {
            let st = c.sc.call("job/status", json!({ "jobid": id }))?;
            if let Ok(stats) = c.sc.call("core/stats", json!({ "group": format!("job/{id}") }))
                && let Some(b) = stats.get("bytes").and_then(Value::as_u64)
            {
                samples += 1;
                max_bytes = max_bytes.max(b);
            }
            if st.get("finished").and_then(Value::as_bool) == Some(true) {
                if st.get("success").and_then(Value::as_bool) != Some(true) {
                    bail!("job failed: {}", st.get("error").and_then(Value::as_str).unwrap_or("?"));
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(600) {
                bail!("job {id} still running after 10 min");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let secs = start.elapsed().as_secs_f64();
        let rate = BIG_FILE_MIB as f64 / secs.max(0.001);
        c.finding("Upload throughput (8 MiB, single file)", format!("{rate:.2} MiB/s"));
        Ok(format!(
            "{samples} core/stats samples, max {max_bytes} bytes seen, {rate:.2} MiB/s"
        ))
    });

    if up_ok && big_ok {
        c.step("download + verify content", |c| {
            for (name, want) in [("hello.txt", &hello), ("big.bin", &big)] {
                c.sc.call(
                    "operations/copyfile",
                    json!({
                        "srcFs": c.fs, "srcRemote": format!("{}/{name}", c.run_dir),
                        "dstFs": c.local.join("download").to_string_lossy(), "dstRemote": name,
                    }),
                )?;
                let got = std::fs::read(c.local.join("download").join(name))?;
                if &got != want {
                    bail!("{name}: downloaded bytes differ");
                }
            }
            Ok("hello.txt and big.bin match".into())
        });

        c.step("re-copy unchanged file is skipped", |c| {
            c.sc.call("core/stats-reset", json!({}))?;
            c.upload("hello.txt", &format!("{}/hello.txt", c.run_dir), false)?;
            let stats = c.sc.call("core/stats", json!({}))?;
            let transfers = stats.get("transfers").and_then(Value::as_u64).unwrap_or(0);
            let verdict = if transfers == 0 {
                "skipped (size+mtime matched)"
            } else {
                "re-uploaded"
            };
            c.finding("Unchanged file on re-copy", verdict);
            Ok(verdict.into())
        });
    }

    if up_ok {
        c.step("move into .rustash/trash (server-side)", |c| {
            let dest_dir = format!("{}/.rustash/trash/{stamp}", c.run_dir);
            c.sc.call(
                "operations/movefile",
                json!({
                    "srcFs": c.fs, "srcRemote": format!("{}/hello.txt", c.run_dir),
                    "dstFs": c.fs, "dstRemote": format!("{dest_dir}/hello.txt"),
                }),
            )?;
            if c.find(&c.run_dir.clone(), "hello.txt")?.is_some() {
                bail!("hello.txt still at the old path");
            }
            let e = c
                .find(&dest_dir, "hello.txt")?
                .ok_or_else(|| anyhow!("hello.txt not in trash folder"))?;
            let mt = e.get("ModTime").and_then(Value::as_str).unwrap_or_default();
            c.finding("mtime after move", mt.to_owned());
            Ok(format!("moved; ModTime now {mt}"))
        });

        c.step("delete file", |c| {
            let path = format!("{}/.rustash/trash/{stamp}/hello.txt", c.run_dir);
            c.sc.call("operations/deletefile", json!({ "fs": c.fs, "remote": path }))?;
            if c.find(&format!("{}/.rustash/trash/{stamp}", c.run_dir), "hello.txt")?
                .is_some()
            {
                bail!("still listed after deletefile");
            }
            Ok("gone".into())
        });
    }

    if keep {
        println!("  (keeping {}{} as requested)", c.fs, c.run_dir);
    } else {
        c.step("purge run folder", |c| {
            c.sc.call("operations/purge", json!({ "fs": c.fs, "remote": c.run_dir }))?;
            Ok(c.run_dir.clone())
        });
    }

    let _ = std::fs::remove_dir_all(&tmp);
    Ok(c.report)
}
