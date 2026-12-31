//! Fail the first message that an older rollback left queued after its completed Purge.
use layer2_core::{
    sandbox::{
        agent_io::{CommandFailure, CommandFailureCode},
        Agent, AgentLogEntry, AgentLogKind, FirstMessageDelivery, SandboxEvent, SandboxEventKind,
    },
    DeterministicKeyTree,
};
use layer3_adapter::wire::v4::MutationProvenance;
use mongodb::bson::{deserialize_from_bson, Document};

use super::projection::WITNESS;
use crate::{
    agent_control_lineage::settled_startup_authority,
    agent_failure_pacing::ownership::SETTLED_OPERATION,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    message_waits, purge_confirmed, EndedAgent, ObservedPurge, OpenReceiver, PublishedEnd,
    PurgeEvidence, ReservedSlot, SettledStartup,
};

/// Older rollback writers committed the command failure and purge receipt but
/// left the embedded first input queued. Use only the completed receipt for
/// this Agent; a checkout refusal can still resume with its original input.
// formal: core — Look for a completed Purge only while the message of a failed Agent waits. | Layer 2 first message | A message that Layer 2 cannot fail stays as it is. | agent_log_segments::startup_failure::purged_message::rules::message_waits
pub fn hydrate_purged_first_message(row: &Document, agent: &mut Agent) {
    let Some(first) = agent.conversation.first_message.as_ref() else {
        return;
    };
    let queued = matches!(first.state, FirstMessageDelivery::Queued);
    if !message_waits(agent.status, queued) {
        return;
    }
    let mut first = first.clone();
    if let Some(at) = confirmed_purge_time(row, agent) {
        if first.fail_startup(at).is_ok() {
            agent.conversation.first_message = Some(first);
        }
    }
}

// formal: core — Return the time of the failure only from the receipt of a completed Purge. | BSON getters, Serde decoders and Kit effect keys | Read each field in its stored type; a missing or unreadable part proves nothing. | agent_log_segments::startup_failure::purged_message::rules::purge_confirmed
fn confirmed_purge_time(row: &Document, agent: &Agent) -> Option<String> {
    let receipt = row.get_document(WITNESS).ok()?;
    let settled = row.get_document(SETTLED_OPERATION).ok()?;
    let reservation = receipt.get_document("reservation").ok()?;
    let purge = receipt.get_document("purge_proof").ok()?;
    let observed = purge.get_document("authority").ok()?;
    let receiver = reservation.get("open_receiver")?.clone();
    let receiver: MutationProvenance = deserialize_from_bson(receiver).ok()?;
    let log = receipt.get("agent_log")?.clone();
    let log: AgentLogEntry = deserialize_from_bson(log).ok()?;
    let event = receipt.get("sandbox_event")?.clone();
    let event: SandboxEvent = deserialize_from_bson(event).ok()?;
    let failure = receipt.get("command_failure")?.clone();
    let failure: CommandFailure = deserialize_from_bson(failure).ok()?;
    let operation = settled.get_str("operation_id").ok()?;
    let origin = receiver.originating_fence;
    let keys = DeterministicKeyTree::new(agent.id.as_str(), operation, origin);
    let action = keys.supervisor_operation_key("rollback.fence_agent_slot");
    let fence = agent.operation_fence();
    let evidence = PurgeEvidence {
        agent: EndedAgent {
            id: agent.id.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            revision: agent.revision,
            fence,
            last_position: agent.conversation.last_seq,
        },
        settled: SettledStartup {
            operation: Some(operation),
            generation: settled.get_i64("observation_generation").ok(),
            handed_on: settled_startup_authority(row, fence).ok().flatten(),
        },
        receiver: OpenReceiver {
            origin,
            sandbox: &receiver.runtime.sandbox_id,
            workspace: receiver.workspace_id.as_deref(),
            home: &receiver.runtime.home_identity,
            boot: &receiver.runtime.boot_id,
            generation: receiver.runtime.generation,
        },
        reserved: ReservedSlot {
            origin: reservation.get_i64("originating_fence").ok(),
            runtime: reservation.get_str("runtime_id").ok(),
            epoch: reservation.get_i64("receiver_epoch").ok(),
            action: reservation.get_str("action_key").ok(),
            slot: reservation.get_str("slot").ok(),
        },
        purge: ObservedPurge {
            kind: purge.get_str("kind").ok(),
            runtime: purge.get_str("runtime_id").ok(),
            boot: purge.get_str("boot_id").ok(),
            slot: purge.get_str("slot").ok(),
            fence: purge.get_i64("authority_fence").ok(),
            survivors: purge.get_i64("surviving_processes").ok(),
            generation: observed.get_i64("runtime_generation").ok(),
            epoch: observed.get_i64("owner_epoch").ok(),
            member: observed.get_str("owner_member").ok(),
            action: observed.get_str("action_key").ok(),
        },
        action: action.as_str(),
        end: PublishedEnd {
            log_agent: log.agent_id.as_str(),
            log_position: log.seq,
            log_change: match &log.kind {
                AgentLogKind::StatusChanged { from, to } => Some((*from, *to)),
                _ => None,
            },
            log_at: &log.appended_at,
            event_sandbox: event.sandbox_id.as_str(),
            event_position: event.seq,
            event_change: match &event.kind {
                SandboxEventKind::AgentStatusChanged { agent_id, from, to } => {
                    Some((agent_id.as_str(), *from, *to))
                }
                _ => None,
            },
            event_at: &event.appended_at,
            command_unavailable: failure.code == CommandFailureCode::AgentUnavailable,
            failed_at: &failure.at,
        },
    };
    let recorded = receipt.get_document(SETTLED_OPERATION).ok();
    let confirmed = purge_confirmed(recorded, settled, &evidence, |own, row| own == row);
    confirmed.then(|| failure.at.clone())
}
