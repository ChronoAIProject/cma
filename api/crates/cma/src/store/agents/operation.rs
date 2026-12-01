use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentStatus};
use mongodb::bson::{Bson, Document};

pub(super) fn hydrate(row: &Document, agent: &mut Agent) -> Result<(), SandboxStoreError> {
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
    if envelope.len() == 1 {
        return Ok(());
    }
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(envelope.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let settled = row
        .get_document("agent_settled_operation")
        .is_ok_and(|settled| {
            settled.get_str("operation_id").ok() == Some(lease.op_id.as_str())
                && operation_fence(settled) == Some(fence)
        });
    if !settled {
        agent.hydrate_operation_lease(Some(lease));
    }
    Ok(())
}

fn operation_fence(document: &Document) -> Option<u64> {
    let value = document
        .get_i64("op_fence")
        .or_else(|_| document.get_i32("op_fence").map(i64::from))
        .ok()?;
    u64::try_from(value).ok().filter(|fence| *fence > 0)
}

pub(super) fn work_pending(agent: &Agent) -> bool {
    match agent.status {
        AgentStatus::Starting
        | AgentStatus::Stopping
        | AgentStatus::Restarting
        | AgentStatus::Deleting => true,
        AgentStatus::Ready => agent
            .work
            .pending_skill()
            .is_some_and(|skill| skill.origin.is_some()),
        _ => false,
    }
}
