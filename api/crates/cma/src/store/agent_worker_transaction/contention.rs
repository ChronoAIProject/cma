//! Report publication refusals through the core store and keep this transaction's error type.
use super::*;
use crate::store::agent_ownership::FenceError;
use cma_core_store::agent_worker_transaction::contention as reports;
pub(super) use reports::{
    backoff, diagnose, diagnose_prepared_commit, diagnose_write_conflict, exhausted,
    PublicationFailure, PublicationTiming,
};

pub(super) fn ownership_error(mutation: &AgentWorkMutation, error: FenceError) -> ApplyError {
    match error {
        FenceError::Domain(error) => {
            reports::diagnose_authority(mutation, &error);
            ApplyError::Domain(error)
        }
        FenceError::Driver(error) => ApplyError::Driver(error),
    }
}

pub(super) fn validation_error(
    current: &Agent,
    mutation: &AgentWorkMutation,
    error: SandboxStoreError,
) -> ApplyError {
    reports::diagnose_validation(current, mutation, &error);
    ApplyError::Domain(error)
}

pub(super) fn phase(
    mutation: &AgentWorkMutation,
    phase: &'static str,
    error: ApplyError,
) -> ApplyError {
    if let ApplyError::Driver(driver) = &error {
        reports::diagnose_phase(mutation, phase, driver);
    }
    error
}
