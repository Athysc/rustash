//! Log files for the CLI and the GUI (plan §10.2).
//!
//! - Daily files `<log dir>/rustash-<app>.YYYY-MM-DD.log`, the newest
//!   [`KEEP_FILES`] kept (`tracing-appender`), or one exact file
//!   (`rustash --log-file PATH`), which is rotated to `PATH.1` once it
//!   passes [`MAX_EXACT_BYTES`].
//! - The log directory is `<data dir>/logs`, or `RUSTASH_LOG_DIR`.
//! - Level: `RUSTASH_LOG` (an `EnvFilter`, e.g. `debug` or
//!   `rustash_core=debug`), default `info` in files.
//! - Every line passes through [`redact`] before it is written: tokens,
//!   secrets, passwords and authorization headers never reach a log file even
//!   if a library logs them.

use std::borrow::Cow;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// Overrides the log directory.
pub const LOG_DIR_ENV: &str = "RUSTASH_LOG_DIR";
/// Log filter for files and stderr (`EnvFilter` syntax).
pub const LOG_ENV: &str = "RUSTASH_LOG";
/// Daily log files kept per app (about two weeks).
pub const KEEP_FILES: usize = 14;
/// An exact `--log-file` is moved to `<file>.1` above this size.
pub const MAX_EXACT_BYTES: u64 = 10 * 1024 * 1024;

/// The default log directory: `RUSTASH_LOG_DIR`, else `<data dir>/logs`.
pub fn log_dir() -> Option<PathBuf> {
    std::env::var_os(LOG_DIR_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| crate::paths::data_dir().map(|d| d.join("logs")))
}

/// Where file logging goes.
#[derive(Debug, Clone)]
pub enum FileLog {
    /// No log file.
    Off,
    /// Daily files in this directory.
    Daily(PathBuf),
    /// Append to exactly this file.
    Exact(PathBuf),
}

/// What [`init`] sets up.
#[derive(Debug, Clone)]
pub struct LogSetup {
    /// `cli` or `gui`: the file name prefix is `rustash-<app>`.
    pub app: &'static str,
    /// stderr filter when `RUSTASH_LOG` is not set; `None` = no stderr output.
    pub stderr_default: Option<&'static str>,
    pub file: FileLog,
}

/// Result of [`init`].
#[derive(Debug, Clone, Default)]
pub struct LogInfo {
    /// The folder log files are written to (shown in Settings).
    pub dir: Option<PathBuf>,
    /// File name pattern or exact file.
    pub file: Option<PathBuf>,
    /// Why file logging is off, if it was asked for and failed.
    pub error: Option<String>,
}

fn filter(default: &str) -> EnvFilter {
    EnvFilter::try_from_env(LOG_ENV).unwrap_or_else(|_| EnvFilter::new(default))
}

/// Install the global subscriber. Safe to call once per process; later calls
/// keep the first subscriber. File problems never stop the program: they are
/// reported in [`LogInfo::error`].
pub fn init(setup: &LogSetup) -> LogInfo {
    let mut info = LogInfo::default();
    let stderr = setup.stderr_default.map(|d| {
        tracing_subscriber::fmt::layer()
            .with_writer(io::stderr)
            .without_time()
            .with_target(false)
            .with_filter(filter(d))
    });
    let prefix = format!("rustash-{}", setup.app);
    let file: Option<Box<dyn Layer<_> + Send + Sync>> = match &setup.file {
        FileLog::Off => None,
        FileLog::Daily(dir) => match daily(dir, &prefix) {
            Ok(w) => {
                info.dir = Some(dir.clone());
                info.file = Some(dir.join(format!("{prefix}.YYYY-MM-DD.log")));
                Some(file_layer(w))
            }
            Err(e) => {
                info.error = Some(format!("cannot write logs to {}: {e}", dir.display()));
                None
            }
        },
        FileLog::Exact(path) => match exact(path) {
            Ok(w) => {
                info.dir = path.parent().map(Path::to_path_buf);
                info.file = Some(path.clone());
                Some(file_layer(w))
            }
            Err(e) => {
                info.error = Some(format!("cannot write the log file {}: {e}", path.display()));
                None
            }
        },
    };
    let _ = tracing_subscriber::registry().with(stderr).with(file).try_init();
    info
}

fn file_layer<S, W>(w: W) -> Box<dyn Layer<S> + Send + Sync>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt::layer()
        .with_writer(Redacting(w))
        .with_ansi(false)
        .with_filter(filter("info"))
        .boxed()
}

fn daily(dir: &Path, prefix: &str) -> io::Result<tracing_appender::rolling::RollingFileAppender> {
    std::fs::create_dir_all(dir)?;
    tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(prefix)
        .filename_suffix("log")
        .max_log_files(KEEP_FILES)
        .build(dir)
        .map_err(io::Error::other)
}

fn exact(path: &Path) -> io::Result<Mutex<std::fs::File>> {
    if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_EXACT_BYTES) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        std::fs::rename(path, PathBuf::from(old))?;
    }
    let f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    Ok(Mutex::new(f))
}

/// A [`MakeWriter`] whose writers pass every line through [`redact`].
struct Redacting<M>(M);

impl<'a, M: MakeWriter<'a>> MakeWriter<'a> for Redacting<M> {
    type Writer = RedactingWriter<M::Writer>;
    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter(self.0.make_writer())
    }
}

/// Writer that redacts secrets. The fmt layer writes one whole event per
/// `write_all`, so redaction sees complete lines.
pub struct RedactingWriter<W>(W);

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        self.0.write_all(redact(&text).as_bytes())?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Keys whose values are secrets, in `key=value`, `key: value` and
/// `"key":"value"` forms (case-insensitive).
const SECRET_KEYS: &[&str] = &[
    "access_token",
    "refresh_token",
    "id_token",
    "client_secret",
    "code_verifier",
    "device_code",
    "password",
    "passphrase",
    "rclone_config_pass",
    "trust_token",
    "session_token",
    "authorization",
    "pass",
];

const REDACTED: &str = "[redacted]";

/// Replace secrets in a log line with `[redacted]`: values of
/// [`SECRET_KEYS`], `Bearer …` tokens, Google client secrets (`GOCSPX-…`)
/// and `?code=` / `&code=` authorization codes in URLs.
pub fn redact(line: &str) -> Cow<'_, str> {
    let lower = line.to_ascii_lowercase();
    // Byte ranges to replace (start of value, end of value).
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let bytes = line.as_bytes();
    let value_end = |mut i: usize| {
        while i < bytes.len()
            && !matches!(
                bytes[i],
                b' ' | b'&' | b'"' | b'\'' | b',' | b'}' | b']' | b'\n' | b'\r' | b';'
            )
        {
            i += 1;
        }
        i
    };
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for key in SECRET_KEYS {
        let mut from = 0;
        while let Some(off) = lower[from..].find(key) {
            let start = from + off;
            let mut i = start + key.len();
            from = i;
            // Whole key only (not `passport`, `bypass`, `pass_through`).
            if (start > 0 && is_word(bytes[start - 1])) || (i < bytes.len() && is_word(bytes[i])) {
                continue;
            }
            // Optional closing quote of a JSON key, then `=` or `:`, then spaces/quote.
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            if i >= bytes.len() || !matches!(bytes[i], b'=' | b':') {
                continue;
            }
            i += 1;
            while i < bytes.len() && matches!(bytes[i], b' ' | b'"' | b'\'') {
                i += 1;
            }
            // `Authorization: Bearer x` → keep the scheme word, cut the token.
            if lower[i..].starts_with("bearer ") || lower[i..].starts_with("basic ") {
                i += lower[i..].find(' ').unwrap_or(0) + 1;
            }
            let end = value_end(i);
            if end > i {
                cuts.push((i, end));
            }
        }
    }
    for pat in ["bearer ", "gocspx-", "?code=", "&code="] {
        let mut from = 0;
        while let Some(off) = lower[from..].find(pat) {
            let start = from + off;
            let i = if pat == "gocspx-" { start } else { start + pat.len() };
            let end = value_end(start + pat.len());
            from = end.max(start + pat.len());
            if end > i {
                cuts.push((i, end));
            }
        }
    }
    if cuts.is_empty() {
        return Cow::Borrowed(line);
    }
    cuts.sort_unstable();
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    for (s, e) in cuts {
        if e <= at {
            continue;
        }
        let s = s.max(at);
        out.push_str(&line[at..s]);
        out.push_str(REDACTED);
        at = e;
    }
    out.push_str(&line[at..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_known_secret_shapes() {
        let cases = [
            ("refresh_token=abc.def&x=1", "refresh_token=[redacted]&x=1"),
            (
                r#"{"access_token":"ya29.x","expires_in":3599}"#,
                r#"{"access_token":"[redacted]","expires_in":3599}"#,
            ),
            ("Authorization: Bearer eyJ.abc", "Authorization: Bearer [redacted]"),
            ("header bearer tok123 rest", "header bearer [redacted] rest"),
            ("secret GOCSPX-abcdef here", "secret [redacted] here"),
            ("GET /cb?code=4/0Ab&state=s", "GET /cb?code=[redacted]&state=s"),
            ("password: hunter2", "password: [redacted]"),
            ("RCLONE_CONFIG_PASS=xyz", "RCLONE_CONFIG_PASS=[redacted]"),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    #[test]
    fn leaves_ordinary_lines_alone() {
        for s in [
            "run finished run=4 exit=0 files=12",
            "passport photo copied",
            "exit code=0",
            "the password field is empty", // no `=`/`:` after the key
        ] {
            assert!(matches!(redact(s), Cow::Borrowed(_)), "{s}");
        }
    }

    #[test]
    fn exact_file_logging_redacts_and_rotates() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/rustash.log");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, vec![b'x'; (MAX_EXACT_BYTES + 1) as usize]).unwrap();
        let w = Redacting(exact(&p).unwrap());
        let mut rw = w.make_writer();
        rw.write_all(b"token refresh_token=SECRET1 ok\n").unwrap();
        drop(rw);
        let s = std::fs::read_to_string(&p).unwrap();
        assert_eq!(s, "token refresh_token=[redacted] ok\n");
        assert!(d.path().join("sub/rustash.log.1").exists());
    }

    #[test]
    fn daily_files_go_to_the_directory() {
        let d = tempfile::tempdir().unwrap();
        let a = daily(d.path(), "rustash-test").unwrap();
        let a = Redacting(a);
        let mut w = a.make_writer();
        w.write_all(b"hello client_secret=abc\n").unwrap();
        w.flush().unwrap();
        let files: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        let name = files[0].file_name().to_string_lossy().into_owned();
        assert!(name.starts_with("rustash-test.") && name.ends_with(".log"), "{name}");
        let s = std::fs::read_to_string(files[0].path()).unwrap();
        assert_eq!(s, "hello client_secret=[redacted]\n");
    }
}
