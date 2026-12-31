use super::*;

/// Older rollback writers committed the command failure and purge receipt but
/// left the embedded first input queued. Use only the completed receipt for
/// this Agent; a checkout refusal can still resume with its original input.
pub(in crate::store) fn hydrate_purged_first_message(row: &Document, agent: &mut Agent) {
    use layer2_core::sandbox::FirstMessageDelivery;
    let Some(mut first) = agent
        .conversation
        .first_message
        .as_ref()
        .filter(|first| {
            agent.status == AgentStatus::Failed && first.state == FirstMessageDelivery::Queued
        })
        .cloned()
    else {
        return;
    };
    if let Some(at) = confirmed_purge_time(row, agent) {
        if first.fail_startup(at).is_ok() {
            agent.conversation.first_message = Some(first);
        }
    }
}

fn confirmed_purge_time(row: &Document, agent: &Agent) -> Option<String> {
    use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, SandboxEventKind};
    use mongodb::bson::deserialize_from_bson;
    let receipt = row.get_document(WITNESS).ok()?;
    let settled = row.get_document(SETTLED_OPERATION).ok()?;
    let reservation = receipt.get_document("reservation").ok()?;
    let purge = receipt.get_document("purge_proof").ok()?;
    let observed = purge.get_document("authority").ok()?;
    let receiver: layer3_adapter::wire::v4::MutationProvenance =
        deserialize_from_bson(reservation.get("open_receiver")?.clone()).ok()?;
    let runtime_id = reservation.get_str("runtime_id").ok()?;
    let epoch = reservation.get_i64("receiver_epoch").ok()?;
    let operation_id = settled.get_str("operation_id").ok()?;
    let keys = layer2_core::DeterministicKeyTree::new(
        agent.id.as_str(),
        operation_id,
        receiver.originating_fence,
    );
    let action = keys.supervisor_operation_key("rollback.fence_agent_slot");
    let authority = crate::store::agent_control_lineage::settled_startup_authority(
        row,
        agent.operation_fence(),
    )
    .ok()??;
    let log: AgentLogEntry = deserialize_from_bson(receipt.get("agent_log")?.clone()).ok()?;
    let event: SandboxEvent = deserialize_from_bson(receipt.get("sandbox_event")?.clone()).ok()?;
    let failure: CommandFailure =
        deserialize_from_bson(receipt.get("command_failure")?.clone()).ok()?;
    let from = AgentStatus::Starting;
    let to = AgentStatus::Failed;
    let generation = u64::try_from(settled.get_i64("observation_generation").ok()?).ok()?;
    (receipt.get_document(SETTLED_OPERATION).ok()? == settled
        && !operation_id.is_empty()
        && generation > 0
        && generation <= agent.revision
        && authority == agent.operation_fence().checked_add(1)?
        && receiver.originating_fence > 0
        && receiver.originating_fence <= agent.operation_fence()
        && reservation.get_i64("originating_fence").ok()?
            == i64::try_from(receiver.originating_fence).ok()?
        && receiver.runtime.sandbox_id == agent.sandbox_id.as_str()
        && receiver.workspace_id.as_deref() == Some(agent.workspace_id.as_str())
        && !receiver.runtime.home_identity.is_empty()
        && !receiver.runtime.boot_id.is_empty()
        && purge.get_str("boot_id").ok()? == receiver.runtime.boot_id
        && !runtime_id.is_empty()
        && purge.get_str("runtime_id").ok()? == runtime_id
        && receiver.runtime.generation > 0
        && observed.get_i64("runtime_generation").ok()?
            == i64::try_from(receiver.runtime.generation).ok()?
        && epoch > 0
        && observed.get_i64("owner_epoch").ok()? == epoch
        && !observed.get_str("owner_member").ok()?.is_empty()
        && observed.get_str("action_key").ok()? == action.as_str()
        && reservation.get_str("action_key").ok()? == action.as_str()
        && purge.get_i64("authority_fence").ok()? == i64::try_from(authority).ok()?
        && purge.get_str("kind").ok()? == "agent_slot"
        && reservation.get_str("slot").ok()? == agent.id.as_str()
        && purge.get_str("slot").ok()? == agent.id.as_str()
        && purge.get_i64("surviving_processes").ok()? == 0
        && log.agent_id == agent.id
        && log.seq > 0
        && log.seq <= agent.conversation.last_seq
        && log.kind == (AgentLogKind::StatusChanged { from, to })
        && event.sandbox_id == agent.sandbox_id
        && event.seq > 0
        && event.kind
            == (SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from,
                to,
            })
        && failure.code == CommandFailureCode::AgentUnavailable
        && log.appended_at == failure.at
        && event.appended_at == failure.at)
        .then_some(failure.at)
}
