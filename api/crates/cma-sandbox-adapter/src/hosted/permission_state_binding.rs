//! Bind the original reservation receipts to the lower permission owner.
use super::permission_state::{self, PermissionRetentionAdmission};
use agent_client_protocol_schema::v1::PermissionOption;
use cma_sandbox_contract::error::{AdapterError, Result};
use cma_sandbox_contract::ingress_budget::{
    diagnostic::text, sizing, AllocationPlan, IngressBudget, IngressClass, IngressOwnershipPolicy,
    IngressReservation, SharedOwned,
};
use std::sync::Arc;
use tokio::sync::Semaphore;

#[cfg(test)]
use agent_client_protocol_schema::v1::PermissionOptionKind;
#[cfg(test)]
use cma_sandbox_contract::conversation::PermissionDecision;
#[cfg(any(test, feature = "test-support"))]
pub use permission_state::MAX_ENTRIES;
pub use permission_state::MAX_OPTION_BYTES;
#[cfg(test)]
use permission_state::{MAX_OPTIONS, PROCESS_BYTES};

pub type PermissionState = permission_state::PermissionState<RetainedPermissionStorage>;
pub type Entry = permission_state::Entry<RetainedPermissionStorage>;

#[repr(transparent)]
pub struct RetainedPermissionStorage {
    _reservation: IngressReservation,
}

impl PermissionRetentionAdmission for RetainedPermissionStorage {
    type Aggregate = IngressBudget;
    type Policy = IngressOwnershipPolicy;
    type Answer = SharedOwned<serde_json::Value>;
    type Error = AdapterError;

    // formal: blocked — Preserve the complete original component and aggregate admission. | Tokio and ingress owner | Request the exact bytes and propagate refusal without publishing an entry. | hosted::permission_state_binding::tests::permission_refusal_and_last_replay_owner_preserve_aggregate_accounting
    fn reserve(
        budget: &Arc<Semaphore>,
        aggregate: Option<&IngressBudget>,
        bytes: usize,
    ) -> Result<Self> {
        IngressReservation::try_acquire(budget, aggregate, bytes)
            .map(|reservation| Self {
                _reservation: reservation,
            })
            .ok_or_else(Self::capacity)
    }

    // formal: blocked — Admit the original control answer before JSON materialization. | Ingress control reservation | Retain the complete plan and original initialization order. | hosted::permission_state_binding::tests::reply_admission_precedes_materialization
    fn reserve_answer(
        policy: &IngressOwnershipPolicy,
        answer: impl FnOnce() -> serde_json::Value,
    ) -> Result<Self::Answer> {
        let storage = policy.reserve(IngressClass::Control, reply_plan()?)?;
        Ok(storage.initialize(answer))
    }

    // formal: no decision — Preserve the original capacity refusal text.
    fn capacity() -> AdapterError {
        AdapterError::Unavailable(text("runtime permission retention capacity exhausted"))
    }

    // formal: no decision — Preserve the original shape refusal text.
    fn invalid() -> AdapterError {
        AdapterError::Rejected(text(
            "runtime permission retention shape exceeds its bounds",
        ))
    }
}

// formal: blocked — Call the existing Wire validator with the exact original option roster. | ACP schema and Wire validation | Preserve the original Adapter error. | hosted::permission_state_binding::tests::oversized_shapes_fail_without_spending_retention_capacity
pub fn validate(options: &[PermissionOption]) -> Result<()> {
    permission_state::validate::<RetainedPermissionStorage>(options)
}

// formal: blocked — Admit the complete fixed permission reply manifest. | Sandbox Contract AllocationPlan and platform layout | Preserve the six original map nodes, bounded strings, fixed text allowances and shared owner receipt. | hosted::permission_state_binding::tests::reply_plan_preserves_the_original_allocation_manifest
pub fn reply_plan() -> Result<AllocationPlan> {
    // Selected answers use six map entries across three objects. Charge a
    // complete BTree node per entry (eleven pairs, header and twelve edges),
    // both bounded variable strings, and all fixed keys/literals (under 256).
    const NODE: usize = 11 * size_of::<(String, serde_json::Value)>() + 14 * size_of::<usize>();
    AllocationPlan::new(
        "permission control reply",
        &[
            6 * NODE,
            256,
            MAX_OPTION_BYTES,
            256,
            sizing::shared_owner_bytes::<serde_json::Value>(),
        ],
    )
}

#[cfg(test)]
#[path = "permission_state_tests.rs"]
mod tests;
