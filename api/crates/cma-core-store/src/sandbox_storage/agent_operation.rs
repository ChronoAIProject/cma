//! The operation lease that an Agent row shares with its Sandbox.
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::{Bson, Document};

use crate::stored_value::{document, integer, readable, text, StoredNull, StoredValue};

pub mod rules;
use rules::{
    agent_work_pending, child_admission, fence_only_envelope, first_child_fence, known_fence,
    revive_admission_time, settled_child_lease, ChildAdmission, ObservedLease,
};

// formal: no decision — Borrow the four stored fields that identify one lease.
fn observed(lease: &ActiveOpLease) -> ObservedLease<'_> {
    ObservedLease {
        operation: &lease.op_id,
        kind: lease.op_kind,
        phase: lease.phase,
        fence: lease.op_fence,
    }
}

/// Admit one child fence, or reuse the lease already installed for this Revive.
/// Only rollback readmission may replace the abandoned Revive's live child lease.
// formal: core — Refuse, reuse or admit the child lease of one executing Revive. | sandbox_storage::agent_operation::rules::child_admission
pub fn revive_child_lease(
    agent: &Agent,
    revive: &ActiveOpLease,
    abandoned: Option<&ActiveOpLease>,
) -> Result<ActiveOpLease, SandboxStoreError> {
    let live = agent.operation_lease();
    match child_admission(
        observed(revive),
        live.map(observed),
        agent.operation_fence(),
        abandoned.map(observed),
    ) {
        ChildAdmission::Refuse => return Err(SandboxStoreError::Conflict),
        ChildAdmission::Reuse => return live.cloned().ok_or(SandboxStoreError::Conflict),
        ChildAdmission::Admit => {}
    }
    let admitted_at = revive_admission_time(
        revive.deadline_at_ms,
        revive.op_kind.hard_deadline().as_millis(),
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let mut child = ActiveOpLease::successor(
        live,
        revive.op_id.clone(),
        revive.op_kind,
        revive.owner_member.clone(),
        admitted_at,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    if live.is_none() {
        child.op_fence =
            first_child_fence(agent.operation_fence()).ok_or(SandboxStoreError::Conflict)?;
    }
    Ok(child)
}

// formal: core — Restore the fence of the row, and its lease unless that operation has settled. | BSON Document | A missing field is absent, a field that cannot be read is corrupt. Also decided by stored_value::rules::readable. | sandbox_storage::agent_operation::rules::settled_child_lease
pub fn hydrate(row: &Document, agent: &mut Agent) -> Result<(), SandboxStoreError> {
    let Some(value) = row.get("op_lease").filter(|value| **value != Bson::Null) else {
        return Ok(());
    };
    let envelope = value
        .as_document()
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid Agent operation lease".into()))?;
    let invalid = || SandboxStoreError::Corrupt("invalid Agent operation fence".into());
    let fence = readable(operation_fence(Some(envelope)), invalid())?.ok_or_else(invalid)?;
    agent.hydrate_operation_fence(fence);
    // Settled writers retain the last allocated fence in the envelope.
    if fence_only_envelope(envelope.len()) {
        return Ok(());
    }
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(envelope.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    // A settled operation that cannot be read must not bring its lease back.
    let invalid = || SandboxStoreError::Corrupt("invalid settled Agent operation".into());
    let settled = row.get("agent_settled_operation");
    let settled = readable(document(settled, StoredNull::IsMalformed), invalid())?;
    let operation = settled.and_then(|settled| settled.get("operation_id"));
    let operation = readable(text(operation, StoredNull::IsMalformed), invalid())?;
    let settled_fence = readable(operation_fence(settled), invalid())?;
    if !settled_child_lease(operation, settled_fence, &lease.op_id, fence) {
        agent.hydrate_operation_lease(Some(lease));
    }
    Ok(())
}

// formal: core — Read a positive fence from either stored integer width. | sandbox_storage::agent_operation::rules::known_fence
fn operation_fence(operation: Option<&Document>) -> StoredValue<u64> {
    let stored = operation.and_then(|operation| operation.get("op_fence"));
    known_fence(integer(stored, StoredNull::IsMalformed))
}

// formal: core — Keep the Agent on the work index while its status or its Skill has work. | sandbox_storage::agent_operation::rules::agent_work_pending
pub fn work_pending(agent: &Agent) -> bool {
    agent_work_pending(
        agent.status,
        agent
            .work
            .pending_skill()
            .is_some_and(|skill| skill.origin.is_some()),
    )
}
