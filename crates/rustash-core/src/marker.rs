//! The `.rustash-job` marker at the root of a destination folder (plan §5.4).
//!
//! Two kinds of marker exist:
//!
//! - **Job marker** (`job = "<source id>/<target id>"`), written by a
//!   *folder* source. The folder is a one-way mirror of that one job; every
//!   other job is kept out (another folder source has to confirm to adopt
//!   it, a file source is refused).
//! - **Shared-files marker** (`shared = "files"`), written by a *file*
//!   source. Any number of file sources, from any job, may add or update
//!   their own file in such a folder (same name ⇒ the last run wins). A
//!   folder source is refused: its mirror would trash their files.
//!
//! The shared marker deliberately names no owner. Its content is the same
//! whichever file source writes it, so it never has to be updated when a
//! file source joins or leaves, and two file sources writing it at the same
//! time cannot lose anything.
//!
//! Markers written by earlier versions are all job markers, including those
//! written by file sources. They are still read: a job marker whose source is
//! a file source in this config counts as a shared-files folder (and is
//! upgraded to the shared marker when a second file source joins).

use crate::config::{Config, Source, Target};
use crate::state::now_rfc3339;

/// Value of `shared = "..."` in a shared-files marker.
pub const SHARED_FILES: &str = "files";

/// What a marker says about its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marker {
    /// A job marker: `<source id>/<target id>`.
    Job(String),
    /// A folder shared by file sources.
    SharedFiles,
    /// Neither (corrupt, or written by a newer Rustash).
    Unreadable,
}

fn value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    contents.lines().find_map(|l| {
        let v = l.trim().strip_prefix(key)?.trim_start().strip_prefix('=')?.trim();
        v.strip_prefix('"')?.strip_suffix('"')
    })
}

/// Read a marker's contents.
pub fn parse(contents: &str) -> Marker {
    if value(contents, "shared") == Some(SHARED_FILES) {
        Marker::SharedFiles
    } else if let Some(j) = value(contents, "job") {
        Marker::Job(j.to_owned())
    } else {
        Marker::Unreadable
    }
}

/// The `job = "..."` value of a job marker.
pub fn marker_job(contents: &str) -> Option<&str> {
    value(contents, "job")
}

/// The job id written into a job marker.
pub fn job_id(source: &Source, target: &Target) -> String {
    format!("{}/{}", source.id, target.id)
}

/// Contents of the marker a job writes: a job marker for a folder source,
/// the shared-files marker for a file source.
pub fn contents(source: &Source, target: &Target) -> String {
    if source.is_file() {
        format!(
            "# Rustash destination folder shared by single-file backups.\n\
             # Each Rustash file source adds or updates only its own file here and never\n\
             # touches the others. Folder sources (mirrors) refuse this folder.\n\
             shared = \"{SHARED_FILES}\"\ncreated = \"{}\"\n",
            now_rfc3339()
        )
    } else {
        format!(
            "# Rustash job root: this folder is a one-way mirror managed by Rustash.\n\
             # Files deleted from the source wait in .rustash/trash for a while.\n\
             job = \"{}\"\nsource_name = \"{}\"\ncreated = \"{}\"\n",
            job_id(source, target),
            source.name.replace('"', "'"),
            now_rfc3339()
        )
    }
}

/// How a marker found at a destination relates to a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The folder is this job's (or shared by file sources, for a file source).
    Ours,
    /// A file source may use the folder, but the marker is the old job marker
    /// of another file source: rewrite it as the shared-files marker.
    Join,
    /// Another job's folder; the user may confirm to adopt it (the existing
    /// confirmable "foreign marker" guard). Carries the marker's job id.
    Foreign(String),
    /// Never usable by this job, whatever the user confirms.
    Refuse(String),
}

/// Decide what a marker means for `source` → `target`. `config` resolves the
/// owner of a job marker (folder or file source).
pub fn check(contents: &str, source: &Source, target: &Target, config: &Config) -> Verdict {
    let owner = |job: &str| {
        let sid = job.split_once('/').map_or(job, |(s, _)| s);
        config.sources.iter().find(|s| s.id == sid)
    };
    match (parse(contents), source.is_file()) {
        (Marker::Job(j), _) if j == job_id(source, target) => Verdict::Ours,
        (Marker::SharedFiles, true) => Verdict::Ours,
        (Marker::SharedFiles, false) => Verdict::Refuse(
            "this destination folder holds single-file backups shared by Rustash file sources; \
             mirroring a folder here would move them to the trash. Choose another destination folder"
                .into(),
        ),
        (Marker::Job(j), true) => match owner(&j) {
            Some(o) if o.is_file() => Verdict::Join,
            Some(o) => Verdict::Refuse(format!(
                "this destination folder is the mirror of folder source {:?}; its next run would move \
                 this file to the trash. Choose another destination folder",
                o.name
            )),
            None => Verdict::Foreign(j),
        },
        (Marker::Job(j), false) => match owner(&j) {
            Some(o) if o.is_file() && o.id != source.id => Verdict::Refuse(format!(
                "this destination folder holds the single-file backup of file source {:?}; mirroring a \
                 folder here would move it to the trash. Choose another destination folder",
                o.name
            )),
            _ => Verdict::Foreign(j),
        },
        (Marker::Unreadable, _) => Verdict::Foreign("unreadable marker".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SourceMode;
    use crate::model::TargetKind;

    fn src(id: &str, kind: SourceMode) -> Source {
        Source {
            id: id.into(),
            name: format!("Name \"{id}\""),
            path: format!("/x/{id}").into(),
            paths: Vec::new(),
            kind,
            include_in_run_all: true,
            exclude: Default::default(),
            deselected: Default::default(),
            targets: vec![Target {
                id: format!("t_{id}"),
                kind: TargetKind::Local,
                path: "/dest".into(),
            }],
            safety: None,
        }
    }

    fn cfg(sources: Vec<Source>) -> Config {
        let mut c = crate::config::parse_str("version = 1\n").expect("minimal config");
        c.sources = sources;
        c
    }

    #[test]
    fn markers_roundtrip_and_old_markers_parse() {
        let folder = src("src_1", SourceMode::Folder);
        let file = src("src_2", SourceMode::File);
        let t = &folder.targets[0];
        assert_eq!(parse(&contents(&folder, t)), Marker::Job("src_1/t_src_1".into()));
        assert_eq!(marker_job(&contents(&folder, t)), Some("src_1/t_src_1"));
        assert_eq!(parse(&contents(&file, &file.targets[0])), Marker::SharedFiles);
        // Exactly what versions before shared folders wrote (folder or file source).
        let old = "# Rustash job root: this folder is a one-way mirror managed by Rustash.\n\
                   job = \"src_9/tgt_1\"\nsource_name = \"Docs\"\ncreated = \"2026-12-01T10:00:00Z\"\n";
        assert_eq!(parse(old), Marker::Job("src_9/tgt_1".into()));
        assert_eq!(parse("nothing"), Marker::Unreadable);
        assert_eq!(marker_job("nothing"), None);
    }

    #[test]
    fn folder_and_file_rules() {
        let folder = src("f", SourceMode::Folder);
        let other_folder = src("g", SourceMode::Folder);
        let a = src("a", SourceMode::File);
        let b = src("b", SourceMode::File);
        let c = cfg(vec![folder.clone(), other_folder.clone(), a.clone(), b.clone()]);
        let shared = contents(&a, &a.targets[0]);
        let folder_m = contents(&folder, &folder.targets[0]);
        let a_old = contents(&folder, &folder.targets[0]).replace("f/t_f", "a/t_a");

        // File sources share.
        assert_eq!(check(&shared, &b, &b.targets[0], &c), Verdict::Ours);
        assert_eq!(check(&a_old, &a, &a.targets[0], &c), Verdict::Ours);
        assert_eq!(check(&a_old, &b, &b.targets[0], &c), Verdict::Join);
        // File source into a folder source's mirror: refused.
        assert!(matches!(check(&folder_m, &a, &a.targets[0], &c), Verdict::Refuse(m) if m.contains("folder source")));
        // Folder source into a shared folder, or one an old-format file source owns: refused.
        assert!(
            matches!(check(&shared, &folder, &folder.targets[0], &c), Verdict::Refuse(m) if m.contains("single-file"))
        );
        assert!(
            matches!(check(&a_old, &folder, &folder.targets[0], &c), Verdict::Refuse(m) if m.contains("file source"))
        );
        // Folder vs folder, unknown owners, unreadable: the old confirmable guard.
        assert_eq!(check(&folder_m, &folder, &folder.targets[0], &c), Verdict::Ours);
        assert_eq!(
            check(&folder_m, &other_folder, &other_folder.targets[0], &c),
            Verdict::Foreign("f/t_f".into())
        );
        let unknown = folder_m.replace("f/t_f", "gone/t");
        assert_eq!(
            check(&unknown, &a, &a.targets[0], &c),
            Verdict::Foreign("gone/t".into())
        );
        assert_eq!(
            check("x", &a, &a.targets[0], &c),
            Verdict::Foreign("unreadable marker".into())
        );
    }
}
