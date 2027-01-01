//! Admission limits and typed refusals shared with the lifecycle orchestrator.

use cma_sandbox_domain::agent_operation_error::AgentOperationError;
use cma_sandbox_domain::command_ledger_error::CommandLedgerError;
use cma_types::StoreError;
use cma_types::{admission::CapacityKind, SubjectId};
use serde::{Deserialize, Serialize};

use crate::budget::BudgetError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

pub const ADMISSION_PAUSED_GUIDANCE: &str =
    "New work is temporarily paused. Existing work continues.";
/// A step of an operation durably admitted before the stop keeps its authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionCause {
    Fresh,
    Continuation,
}

/// Typed refusal shared by public admission projections.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AdmissionRefusal {
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Capacity(#[cfg_attr(not(verus_keep_ghost), from)] CapacityKind),
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Budget(#[cfg_attr(not(verus_keep_ghost), from)] BudgetError),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("new work is temporarily paused; existing work continues")
    )]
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

impl From<AdmissionRefusal> for AgentOperationError {
    // formal: core — Convert the original admission refusal into the exact Agent operation error. | admission::agent_operation_admission_refusal
    fn from(refusal: AdmissionRefusal) -> Self {
        agent_operation_admission_refusal(refusal)
    }
}

impl From<AdmissionRefusal> for CommandLedgerError {
    // formal: core — Convert the original admission refusal to the exact command ledger error. | admission::command_ledger_admission_refusal
    fn from(refusal: AdmissionRefusal) -> Self {
        command_ledger_admission_refusal(refusal)
    }
}

// Rule — Preserve budget and pause errors and distinguish active session capacity from other capacity refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_ledger_admission_refusal_rule(refusal, &result)))]
pub fn command_ledger_admission_refusal(refusal: AdmissionRefusal) -> CommandLedgerError {
    match refusal {
        AdmissionRefusal::Budget(reason) => CommandLedgerError::Budget(reason),
        AdmissionRefusal::Paused => CommandLedgerError::AdmissionPaused,
        AdmissionRefusal::Capacity(CapacityKind::ActiveSessions) => {
            CommandLedgerError::SessionCapacityUnavailable
        }
        AdmissionRefusal::Capacity(_) => CommandLedgerError::Unavailable,
    }
}

// Rule — Preserve budget and pause results, and return the exact capacity refusal for each dimension.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_operation_admission_refusal_rule(refusal, &result)))]
pub fn agent_operation_admission_refusal(refusal: AdmissionRefusal) -> AgentOperationError {
    match refusal {
        AdmissionRefusal::Budget(reason) => AgentOperationError::Budget(reason),
        AdmissionRefusal::Paused => AgentOperationError::AdmissionPaused,
        AdmissionRefusal::Capacity(CapacityKind::ActiveSessions) => {
            AgentOperationError::SessionCapacityUnavailable
        }
        AdmissionRefusal::Capacity(CapacityKind::Registrations) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { reveal_strlit("registration capacity is unavailable"); }
            AgentOperationError::Unavailable("registration capacity is unavailable".to_owned())
        }
        AdmissionRefusal::Capacity(CapacityKind::RetainedHomes) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { reveal_strlit("retained home capacity is unavailable"); }
            AgentOperationError::Unavailable("retained home capacity is unavailable".to_owned())
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct OperatorStop {
    pub since: u64,
    pub revision: u64,
    pub actor: SubjectId,
    pub reason: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(default, deny_unknown_fields))]
pub struct ExistingReserve {
    pub retained_homes: Option<u32>,
    pub active_sessions: Option<u32>,
}

/// None is unlimited. A configured zero admits no additional capacity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(default, deny_unknown_fields))]
pub struct AdmissionCeilings {
    pub registrations: Option<u32>,
    pub retained_homes: Option<u32>,
    pub active_sessions: Option<u32>,
    pub owner_active_sessions: Option<u32>,
    pub existing_reserve: ExistingReserve,
}

impl AdmissionCeilings {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_validation_rule(self, result)))]
    pub fn validate(&self) -> Result<(), StoreError> {
        if !self.reserves_fit() {
            return Err(StoreError::Malformed(
                "existing reserve exceeds its ceiling".to_owned(),
            ));
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserves_fit_rule(self, result)))]
    pub fn reserves_fit(&self) -> bool {
        reserve_fits(self.existing_reserve.retained_homes, self.retained_homes)
            && reserve_fits(self.existing_reserve.active_sessions, self.active_sessions)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effective_home_limit_rule(self, deployment_limit, result)))]
    pub fn effective_retained_homes(&self, deployment_limit: u16) -> Option<u32> {
        crate::rules::retained_home_limit(self.retained_homes, deployment_limit)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserve_fits_rule(reserve, ceiling, result)))]
pub fn reserve_fits(reserve: Option<u32>, ceiling: Option<u32>) -> bool {
    match (reserve, ceiling) {
        (Some(reserved), Some(limit)) => reserved <= limit,
        _ => true,
    }
}
