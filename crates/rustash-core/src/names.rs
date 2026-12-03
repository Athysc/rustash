//! Relative paths, Unicode/case normalisation and per-target name rules
//! (plan §5.7).
//!
//! Inside the engine every path below a source or target root is a
//! **relative path string**: `/`-separated on every OS, no leading or
//! trailing slash, no `.`/`..` segments, and spelled exactly as the source
//! file system spells it. Comparison keys are derived from it with
//! [`match_key`] (NFC, optionally case-folded).

use std::path::{Component, Path, PathBuf};
use unicode_normalization::{UnicodeNormalization, is_nfc_quick};

/// Join a relative path onto a root using the platform separator.
///
/// On Windows `std::fs` adds the `\\?\` long-path prefix itself for absolute
/// paths, so callers can pass the result straight to `std::fs`.
pub fn to_native(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    if !rel.is_empty() {
        for seg in rel.split('/') {
            p.push(seg);
        }
    }
    p
}

/// Join two relative path strings.
pub fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

/// Parent of a relative path (`""` for top-level entries).
pub fn parent(rel: &str) -> &str {
    rel.rfind('/').map_or("", |i| &rel[..i])
}

/// Last segment of a relative path.
pub fn file_name(rel: &str) -> &str {
    rel.rfind('/').map_or(rel, |i| &rel[i + 1..])
}

/// Number of segments (`""` has depth 0).
pub fn depth(rel: &str) -> usize {
    if rel.is_empty() { 0 } else { rel.split('/').count() }
}

/// `true` if `rel` equals `ancestor` or lies below it.
pub fn is_within(rel: &str, ancestor: &str) -> bool {
    ancestor.is_empty()
        || rel == ancestor
        || (rel.len() > ancestor.len() && rel.starts_with(ancestor) && rel.as_bytes()[ancestor.len()] == b'/')
}

/// Convert a relative native path into a relative path string.
/// Returns `None` for absolute paths, `..`, or names that are not valid UTF-8.
pub fn from_native_rel(p: &Path) -> Option<String> {
    let mut out = String::new();
    for c in p.components() {
        match c {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if !out.is_empty() {
                    out.push('/');
                }
                out.push_str(s);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// Unicode NFC form (cheap when the input already is NFC, as on Linux and Windows).
pub fn nfc(s: &str) -> String {
    if is_nfc_quick(s.chars()) == unicode_normalization::IsNormalized::Yes {
        s.to_owned()
    } else {
        s.nfc().collect()
    }
}

/// Key used to decide whether a source path and a target path are "the same
/// file" on a given target: NFC always, plus a case fold when the target is
/// case-insensitive.
///
/// The fold is Unicode `to_lowercase`, which matches NTFS and the cloud
/// providers for practically all names; it is not full Unicode case folding
/// (e.g. `ß` vs `SS` stays distinct), which errs on the side of copying.
pub fn match_key(rel: &str, case_insensitive: bool) -> String {
    let n = nfc(rel);
    if case_insensitive { n.to_lowercase() } else { n }
}

/// File-name restrictions of a destination (plan §5.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NameRules {
    /// Linux/Unix file systems: any name without `/` or NUL.
    Posix,
    /// NTFS/FAT via Win32, OneDrive and iCloud are close to this set.
    Windows,
}

/// Why a name cannot be written to a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameProblem {
    ReservedName(String),
    ForbiddenChar(char),
    TrailingDotOrSpace,
    ControlChar,
}

impl std::fmt::Display for NameProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReservedName(n) => write!(f, "{n:?} is a reserved name on Windows"),
            Self::ForbiddenChar(c) => write!(f, "contains {c:?}, which the target does not allow"),
            Self::TrailingDotOrSpace => f.write_str("ends with a dot or space, which the target does not allow"),
            Self::ControlChar => f.write_str("contains a control character"),
        }
    }
}

const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

impl NameRules {
    /// Rules of the file system Rustash runs on, for local targets.
    pub fn native() -> Self {
        if cfg!(windows) { Self::Windows } else { Self::Posix }
    }

    /// Check one path segment.
    pub fn check_segment(self, name: &str) -> Result<(), NameProblem> {
        match self {
            Self::Posix => {
                if name.contains('\0') {
                    Err(NameProblem::ControlChar)
                } else {
                    Ok(())
                }
            }
            Self::Windows => {
                if let Some(c) = name
                    .chars()
                    .find(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\'))
                {
                    return Err(NameProblem::ForbiddenChar(c));
                }
                if name.chars().any(|c| (c as u32) < 32) {
                    return Err(NameProblem::ControlChar);
                }
                if name.ends_with('.') || name.ends_with(' ') {
                    return Err(NameProblem::TrailingDotOrSpace);
                }
                let stem = name.split('.').next().unwrap_or("").trim_end();
                if WINDOWS_RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
                    return Err(NameProblem::ReservedName(name.to_owned()));
                }
                Ok(())
            }
        }
    }

    /// Check a whole relative path; reports the first bad segment.
    pub fn check_path(self, rel: &str) -> Result<(), NameProblem> {
        rel.split('/').try_for_each(|seg| self.check_segment(seg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_path_helpers() {
        assert_eq!(join("", "a"), "a");
        assert_eq!(join("a/b", "c"), "a/b/c");
        assert_eq!(parent("a/b/c"), "a/b");
        assert_eq!(parent("a"), "");
        assert_eq!(file_name("a/b/c"), "c");
        assert_eq!(depth(""), 0);
        assert_eq!(depth("a/b"), 2);
        assert!(is_within("a/b", "a"));
        assert!(is_within("a", "a"));
        assert!(is_within("a", ""));
        assert!(!is_within("ab", "a"));
        assert!(!is_within("a", "a/b"));
        assert_eq!(from_native_rel(Path::new("x/./y")), Some("x/y".into()));
        assert_eq!(from_native_rel(Path::new("../y")), None);
        let root = Path::new("root");
        assert_eq!(to_native(root, "a/b"), root.join("a").join("b"));
        assert_eq!(to_native(root, ""), root.to_path_buf());
    }

    #[test]
    fn nfc_and_case_keys() {
        let decomposed = "Cafe\u{301}.txt"; // e + combining acute (as macOS/iCloud may return)
        let composed = "Caf\u{e9}.txt";
        assert_ne!(decomposed, composed);
        assert_eq!(match_key(decomposed, false), match_key(composed, false));
        assert_ne!(match_key("Report.txt", false), match_key("report.txt", false));
        assert_eq!(match_key("Report.txt", true), match_key("report.txt", true));
        assert_eq!(match_key("ÄRGER/Ö", true), "ärger/ö");
    }

    #[test]
    fn windows_name_rules() {
        let w = NameRules::Windows;
        assert!(w.check_segment("normal name.txt").is_ok());
        assert!(matches!(w.check_segment("a:b"), Err(NameProblem::ForbiddenChar(':'))));
        assert!(matches!(w.check_segment("what?"), Err(NameProblem::ForbiddenChar('?'))));
        assert!(matches!(
            w.check_segment("trailing."),
            Err(NameProblem::TrailingDotOrSpace)
        ));
        assert!(matches!(
            w.check_segment("trailing "),
            Err(NameProblem::TrailingDotOrSpace)
        ));
        assert!(matches!(w.check_segment("con"), Err(NameProblem::ReservedName(_))));
        assert!(matches!(w.check_segment("NUL.txt"), Err(NameProblem::ReservedName(_))));
        assert!(matches!(
            w.check_segment("Lpt1.tar.gz"),
            Err(NameProblem::ReservedName(_))
        ));
        assert!(w.check_segment("console.txt").is_ok());
        assert!(matches!(w.check_segment("tab\there"), Err(NameProblem::ControlChar)));
        assert!(w.check_path("ok/also ok/bad|name").is_err());
        assert!(NameRules::Posix.check_path("a:b/c?*").is_ok());
    }
}
