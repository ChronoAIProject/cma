use serde::{Deserialize, Serialize};

use super::registry::{qualified_default, AcceptanceKey};
use crate::{Environment, Revision};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum DecisionSource {
    StartupExplicit = 0,
    StartupDefault = 1,
    PlatformOverride = 2,
    EnvironmentDefault = 3,
    Unavailable = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum Readiness {
    NotAdopted = 0,
    Ready = 1,
    Blocked = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum DecisionReason {
    Startup = 0,
    Resolved = 1,
    QualificationRequired = 2,
    DependencyUnavailable = 3,
    ProjectionUnavailable = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptanceDecision {
    pub enabled: Option<bool>,
    pub source: DecisionSource,
    pub readiness: Readiness,
    pub reason: DecisionReason,
    pub change_revision: Option<Revision>,
}

impl AcceptanceDecision {
    pub fn startup(enabled: bool, explicit: bool) -> Self {
        Self {
            enabled: Some(enabled),
            source: if explicit {
                DecisionSource::StartupExplicit
            } else {
                DecisionSource::StartupDefault
            },
            readiness: Readiness::NotAdopted,
            reason: DecisionReason::Startup,
            change_revision: None,
        }
    }

    pub(super) fn valid_for(
        self,
        key: AcceptanceKey,
        environment: Environment,
        revision: Revision,
    ) -> bool {
        use DecisionReason as Reason;
        use DecisionSource as Source;
        if self.change_revision.is_some_and(|change| change > revision) {
            return false;
        }
        match (self.source, self.readiness, self.reason) {
            (
                Source::StartupExplicit | Source::StartupDefault,
                Readiness::NotAdopted,
                Reason::Startup,
            ) => self.enabled.is_some() && self.change_revision.is_none(),
            (Source::PlatformOverride, Readiness::Ready, Reason::Resolved) => {
                self.enabled.is_some() && self.change_revision.is_some()
            }
            (Source::EnvironmentDefault, Readiness::Ready, Reason::Resolved) => {
                self.change_revision.is_some()
                    && self.enabled.is_some()
                    && self.enabled == qualified_default(key, environment)
            }
            (Source::EnvironmentDefault, Readiness::Blocked, Reason::DependencyUnavailable) => {
                self.enabled == Some(false)
                    && qualified_default(key, environment) == Some(true)
                    && self.change_revision.is_some()
            }
            (
                Source::Unavailable,
                Readiness::Blocked,
                Reason::QualificationRequired | Reason::ProjectionUnavailable,
            ) => self.enabled.is_none(),
            _ => false,
        }
    }
}
