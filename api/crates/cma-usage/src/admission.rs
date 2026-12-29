//! Admission limits and typed refusals shared with the lifecycle orchestrator.

use cma_types::{admission::CapacityKind, StoreError, SubjectId};
use serde::{Deserialize, Serialize};

use crate::budget::BudgetError;

pub const ADMISSION_PAUSED_GUIDANCE: &str =
    "New work is temporarily paused. Existing work continues.";
/// A step of an operation durably admitted before the stop keeps its authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionCause {
    Fresh,
    Continuation,
}

/// Typed refusal shared by public admission projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionRefusal {
    #[error(transparent)]
    Capacity(#[from] CapacityKind),
    #[error(transparent)]
    Budget(#[from] BudgetError),
    #[error("new work is temporarily paused; existing work continues")]
    Paused,
}

impl AdmissionRefusal {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Budget(reason) => reason.code(),
            Self::Capacity(kind) => kind.code(),
            Self::Paused => "admission_paused",
        }
    }

    pub const fn guidance(&self) -> &'static str {
        match self {
            Self::Budget(reason) => reason.guidance(),
            Self::Capacity(kind) => kind.guidance(),
            Self::Paused => ADMISSION_PAUSED_GUIDANCE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorStop {
    pub since: u64,
    pub revision: u64,
    pub actor: SubjectId,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExistingReserve {
    pub retained_homes: Option<u32>,
    pub active_sessions: Option<u32>,
}

/// None is unlimited. A configured zero admits no additional capacity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdmissionCeilings {
    pub registrations: Option<u32>,
    pub retained_homes: Option<u32>,
    pub active_sessions: Option<u32>,
    pub owner_active_sessions: Option<u32>,
    pub existing_reserve: ExistingReserve,
}

impl AdmissionCeilings {
    pub fn validate(&self) -> Result<(), StoreError> {
        for (reserve, ceiling) in [
            (self.existing_reserve.retained_homes, self.retained_homes),
            (self.existing_reserve.active_sessions, self.active_sessions),
        ] {
            if matches!((reserve, ceiling), (Some(reserve), Some(ceiling)) if reserve > ceiling) {
                return Err(StoreError::Malformed(
                    "existing reserve exceeds its ceiling".into(),
                ));
            }
        }
        Ok(())
    }
    // formal: blocked — Preserve the configured home ceiling when the deployment cap is absent. | retained_home_limit_uses_zero_only_as_absent_deployment_cap
    pub fn effective_retained_homes(&self, deployment_limit: u16) -> Option<u32> {
        crate::rules::retained_home_limit(self.retained_homes, deployment_limit)
    }
}
