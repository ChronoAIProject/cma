//! Bind the original reservation receipts to the lower permission owner.
use crate::ingress_budget::{diagnostic::text, IngressBudget, IngressReservation, IngressOwnershipPolicy, SharedOwned, IngressClass};
use crate::{AdapterError, PermissionOption, Result};
use cma_sandbox_adapter::hosted_permission_state::{self, PermissionRetentionAdmission};
use std::sync::Arc;
use tokio::sync::Semaphore;

pub(super) use hosted_permission_state::MAX_OPTION_BYTES;
#[cfg(test)]
pub(super) use hosted_permission_state::MAX_ENTRIES;
#[cfg(test)]
use hosted_permission_state::{MAX_OPTIONS, PROCESS_BYTES};
#[cfg(test)]
use crate::{PermissionDecision, PermissionOptionKind};

pub(super) type PermissionState = hosted_permission_state::PermissionState<RetainedPermissionStorage>;
pub(super) type Entry = hosted_permission_state::Entry<RetainedPermissionStorage>;

#[repr(transparent)]
pub(super) struct RetainedPermissionStorage {
    _reservation: IngressReservation,
}

impl PermissionRetentionAdmission for RetainedPermissionStorage {
    type Aggregate = IngressBudget;
    type Policy = IngressOwnershipPolicy;
    type Answer = SharedOwned<serde_json::Value>;
    type Error = AdapterError;

    // formal: blocked — Preserve the complete original component and aggregate admission. | Tokio and ingress owner | Request the exact bytes and propagate refusal without publishing an entry. | hosted::permission_state::tests::permission_refusal_and_last_replay_owner_preserve_aggregate_accounting
    fn reserve(budget: &Arc<Semaphore>, aggregate: Option<&IngressBudget>, bytes: usize) -> Result<Self> {
        IngressReservation::try_acquire(budget, aggregate, bytes)
            .map(|reservation| Self { _reservation: reservation })
            .ok_or_else(Self::capacity)
    }

    // formal: blocked — Admit the original control answer before JSON materialization. | Ingress control reservation | Retain the complete plan and original initialization order. | hosted::acp::ingress::permission_tests::selected_permission_survives_data_pressure_and_replay_table_overflow
    fn reserve_answer(policy: &IngressOwnershipPolicy, answer: impl FnOnce() -> serde_json::Value) -> Result<Self::Answer> {
        let storage = policy.reserve(IngressClass::Control, reply_plan()?)?;
        Ok(storage.initialize(answer))
    }

    // formal: no decision — Preserve the original capacity refusal text.
    fn capacity() -> AdapterError {
        AdapterError::Unavailable(text("runtime permission retention capacity exhausted"))
    }

    // formal: no decision — Preserve the original shape refusal text.
    fn invalid() -> AdapterError {
        AdapterError::Rejected(text("runtime permission retention shape exceeds its bounds"))
    }
}

// formal: blocked — Call the existing Wire validator with the exact original option roster. | ACP schema and Wire validation | Preserve the original Adapter error. | hosted::permission_state::tests::oversized_shapes_fail_without_spending_retention_capacity
pub(super) fn validate(options: &[PermissionOption]) -> Result<()> {
    hosted_permission_state::validate::<RetainedPermissionStorage>(options)
}

pub(super) fn reply_plan() -> Result<crate::ingress_budget::AllocationPlan> {
    // Selected answers use six map entries across three objects. Charge a
    // complete BTree node per entry (eleven pairs, header and twelve edges),
    // both bounded variable strings, and all fixed keys/literals (under 256).
    let node = 11 * size_of::<(String, serde_json::Value)>() + 14 * size_of::<usize>();
    crate::ingress_budget::AllocationPlan::new(
        "permission control reply",
        &[
            6 * node,
            256,
            MAX_OPTION_BYTES,
            256,
            crate::ingress_budget::sizing::shared_owner_bytes::<serde_json::Value>(),
        ],
    )
}

#[cfg(test)]
#[path = "permission_state_tests.rs"]
mod tests;
