//! The operation lease that an Agent row shares with its Sandbox.
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::{Bson, Document};

pub mod rules;
use rules::{
    agent_work_pending, child_admission, fence_only_envelope, first_child_fence,
    revive_admission_time, settled_child_lease, stored_operation_fence, ChildAdmission,
    ObservedLease,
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

// formal: core — Restore the fence of the row, and its lease unless that operation has settled. | sandbox_storage::agent_operation::rules::settled_child_lease
pub fn hydrate(row: &Document, agent: &mut Agent) -> Result<(), SandboxStoreError> {
    let Some(value) = row.get("op_lease").filter(|value| **value != Bson::Null) else {
        return Ok(());
    };
    let envelope = value
        .as_document()
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid Agent operation lease".into()))?;
    let fence = operation_fence(envelope)
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid Agent operation fence".into()))?;
    agent.hydrate_operation_fence(fence);
    // Settled writers retain the last allocated fence in the envelope.
    if fence_only_envelope(envelope.len()) {
        return Ok(());
    }
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(envelope.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let settled = row
        .get_document("agent_settled_operation")
        .is_ok_and(|settled| {
            settled_child_lease(
                settled.get_str("operation_id").ok(),
                operation_fence(settled),
                &lease.op_id,
                fence,
            )
        });
    if !settled {
        agent.hydrate_operation_lease(Some(lease));
    }
    Ok(())
}

// formal: core — Read a positive fence from either stored integer width. | sandbox_storage::agent_operation::rules::stored_operation_fence
fn operation_fence(document: &Document) -> Option<u64> {
    let value = document
        .get_i64("op_fence")
        .or_else(|_| document.get_i32("op_fence").map(i64::from))
        .ok();
    stored_operation_fence(value)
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
