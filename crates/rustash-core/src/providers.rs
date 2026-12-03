//! Provider registry (plan §9.1, §7.4).
//!
//! One place answers *which destination kinds can be offered* and *is this
//! target runnable*, combining the global `[providers.*].enabled` switches
//! (D3), what this build supports, and (from Phase 2) the sign-in state.
//! Neither the CLI nor the GUI re-implement this logic.

use crate::config::{Config, Target};
use crate::model::TargetKind;
use serde::Serialize;

/// Whether this build ships a backend for a kind.
///
/// Phase 3 ships every kind: local folders, OneDrive, Google Drive and
/// iCloud Drive (rclone sidecar).
pub fn build_supports(kind: TargetKind) -> bool {
    matches!(
        kind,
        TargetKind::Local | TargetKind::Gdrive | TargetKind::Onedrive | TargetKind::Icloud
    )
}

/// Phase that delivers a backend kind (for messages).
pub fn delivered_in_phase(kind: TargetKind) -> u8 {
    match kind {
        TargetKind::Local => 1,
        TargetKind::Gdrive | TargetKind::Onedrive => 2,
        TargetKind::Icloud => 3,
    }
}

/// Can a target run, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Availability {
    Runnable,
    /// The provider is switched off in Settings (§7.4): skipped, not a failure.
    ProviderDisabled,
    /// This build has no backend for the kind yet.
    NotInThisBuild {
        phase: u8,
    },
}

impl Availability {
    pub fn is_runnable(self) -> bool {
        matches!(self, Self::Runnable)
    }

    /// Message for run summaries.
    pub fn message(self, kind: TargetKind) -> String {
        match self {
            Self::Runnable => "runnable".into(),
            Self::ProviderDisabled => format!("{} is disabled in Settings", kind.display_name()),
            Self::NotInThisBuild { phase } => {
                format!(
                    "{} targets are not supported yet (planned for Phase {phase})",
                    kind.display_name()
                )
            }
        }
    }
}

/// Status of one provider for `rustash list providers` and Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderStatus {
    pub kind: TargetKind,
    pub name: &'static str,
    pub enabled: bool,
    pub supported_in_build: bool,
    /// Number of targets of this kind across all sources.
    pub targets: usize,
    /// Sources that have a target of this kind (for "N sources will be skipped").
    pub sources: usize,
}

/// Read-only view over a config.
#[derive(Debug, Clone, Copy)]
pub struct Registry<'a> {
    config: &'a Config,
}

impl<'a> Registry<'a> {
    pub fn new(config: &'a Config) -> Self {
        Self { config }
    }

    /// Kinds a destination picker may offer: enabled and supported.
    pub fn offered_kinds(&self) -> Vec<TargetKind> {
        TargetKind::ALL
            .into_iter()
            .filter(|k| self.config.providers.is_enabled(*k) && build_supports(*k))
            .collect()
    }

    /// Whether a target is runnable now. A disabled provider takes precedence
    /// over "not in this build" so the message matches what Settings shows.
    pub fn availability(&self, target: &Target) -> Availability {
        if !self.config.providers.is_enabled(target.kind) {
            Availability::ProviderDisabled
        } else if !build_supports(target.kind) {
            Availability::NotInThisBuild {
                phase: delivered_in_phase(target.kind),
            }
        } else {
            Availability::Runnable
        }
    }

    /// One entry per kind, in UI order.
    pub fn statuses(&self) -> Vec<ProviderStatus> {
        TargetKind::ALL
            .into_iter()
            .map(|kind| {
                let sources = self
                    .config
                    .sources
                    .iter()
                    .filter(|s| s.targets.iter().any(|t| t.kind == kind))
                    .count();
                let targets = self
                    .config
                    .sources
                    .iter()
                    .flat_map(|s| &s.targets)
                    .filter(|t| t.kind == kind)
                    .count();
                ProviderStatus {
                    kind,
                    name: kind.display_name(),
                    enabled: self.config.providers.is_enabled(kind),
                    supported_in_build: build_supports(kind),
                    targets,
                    sources,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_str;

    #[test]
    fn registry_combines_switches_and_build_support() {
        let c = parse_str(include_str!("../fixtures/plan_sample_config.toml")).unwrap();
        let r = Registry::new(&c);
        // The sample enables iCloud and Google Drive and disables OneDrive.
        assert_eq!(
            r.offered_kinds(),
            [TargetKind::Local, TargetKind::Icloud, TargetKind::Gdrive]
        );
        let t = &c.sources[0].targets;
        assert_eq!(r.availability(&t[0]), Availability::Runnable);
        assert_eq!(r.availability(&t[1]), Availability::Runnable);
        assert_eq!(r.availability(&t[2]), Availability::ProviderDisabled);
        let st = r.statuses();
        assert_eq!(st.len(), 4);
        let od = st.iter().find(|s| s.kind == TargetKind::Onedrive).unwrap();
        assert!(!od.enabled);
        assert_eq!((od.targets, od.sources), (1, 1));
        assert!(
            Availability::ProviderDisabled
                .message(TargetKind::Onedrive)
                .contains("disabled")
        );
    }
}
