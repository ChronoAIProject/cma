use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentStatus};
use mongodb::bson::{Bson, Document};

pub mod rules;
use rules::{
    admitted_at, attach_operation_lease, lease_payload_required, pending_agent_work,
    positive_operation_fence, revive_admission, AgentWork, LiveRevive, ReviveAdmission,
};

/// Admit one child fence, or reuse the lease already installed for this Revive.
/// Only rollback readmission may replace the abandoned Revive's live child lease.
// formal: core — Reuse an exact live child lease or admit a fresh fence under Revive custody. | Layer 2 Agent and lease constructor | Project the current custody and use the original lease constructor for timing and owner fields. | agent_operation::rules::revive_admission
pub fn revive_child_lease(
    agent: &Agent,
    revive: &ActiveOpLease,
    abandoned: Option<&ActiveOpLease>,
) -> Result<ActiveOpLease, SandboxStoreError> {
    let live = agent.operation_lease();
    let live_identity = live.map(|lease| LiveRevive {
        is_revive: lease.op_kind == MajorOpKind::ReviveSandbox,
        is_executing: lease.phase == OpExecPhase::Executing,
        fence: lease.op_fence,
        operation: &lease.op_id,
    });
    let abandoned_operation = abandoned
        .filter(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
        .map(|lease| lease.op_id.as_str());
    let fence = match revive_admission(
        revive.op_kind == MajorOpKind::ReviveSandbox,
        revive.phase == OpExecPhase::Executing,
        agent.operation_fence(),
        live_identity,
        &revive.op_id,
        abandoned_operation,
    )
    .ok_or(SandboxStoreError::Conflict)?
    {
        ReviveAdmission::Reuse => return live.cloned().ok_or(SandboxStoreError::Conflict),
        ReviveAdmission::Install(fence) => fence,
    };
    let duration = i64::try_from(revive.op_kind.hard_deadline().as_millis())
        .map_err(|_| SandboxStoreError::Conflict)?;
    let admitted_at =
        admitted_at(revive.deadline_at_ms, duration).ok_or(SandboxStoreError::Conflict)?;
    let mut child = ActiveOpLease::successor(
        live,
        revive.op_id.clone(),
        revive.op_kind,
        revive.owner_member.clone(),
        admitted_at,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    child.op_fence = fence;
    Ok(child)
}

// formal: core — Rehydrate the retained fence and attach only unsettled lease custody. | BSON and Layer 2 Agent | Decode the original stored envelope and forward the selected fence and lease through the Agent methods. | agent_operation::rules::attach_operation_lease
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
    if !lease_payload_required(envelope.len()) {
        return Ok(());
    }
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(envelope.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let settled = row.get_document("agent_settled_operation").ok();
    if attach_operation_lease(
        settled.and_then(|record| record.get_str("operation_id").ok()),
        settled.and_then(operation_fence),
        &lease.op_id,
        fence,
    ) {
        agent.hydrate_operation_lease(Some(lease));
    }
    Ok(())
}

// formal: core — Read a positive signed BSON fence from either supported BSON integer type. | BSON | Project the typed field without coercing other values. | agent_operation::rules::positive_operation_fence
fn operation_fence(document: &Document) -> Option<u64> {
    let value = document
        .get_i64("op_fence")
        .or_else(|_| document.get_i32("op_fence").map(i64::from))
        .ok();
    positive_operation_fence(value)
}

// formal: core — Project whether this Agent exposes pending store work. | Layer 2 Agent state | Observe the domain status and the pending skill's durable origin. | agent_operation::rules::pending_agent_work
pub fn work_pending(agent: &Agent) -> bool {
    let work = match agent.status {
        AgentStatus::Starting
        | AgentStatus::Stopping
        | AgentStatus::Restarting
        | AgentStatus::Deleting => AgentWork::Transitioning,
        AgentStatus::Ready => AgentWork::Ready,
        _ => AgentWork::Other,
    };
    pending_agent_work(
        work,
        agent
            .work
            .pending_skill()
            .is_some_and(|skill| skill.origin.is_some()),
    )
}
