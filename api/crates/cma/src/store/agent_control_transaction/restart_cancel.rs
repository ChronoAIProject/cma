//! Persisted marker retained for historical Restart teardown readback.

use super::{restart::ROLLBACK_STOP_FINALITY, restart_publication, ApplyError, ControlSnapshot};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::agent_control_receipt::RESTART_PREDECESSOR_FIELD;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{
        AgentControlStoreError, AgentRestartAcceptance, AgentRuntimeLineage, AgentStopReceipt,
        SandboxStoreError,
    },
    Agent, AgentStatus, AgentStopReason,
};
use mongodb::bson::Document;
use serde::Deserialize;

pub(in crate::store) const TEARDOWN: &str = "control_restart_teardown_v1";

/// Delete retains the verified closure that preceded an unfinished Restart.
pub(super) fn preserve_closed_stop(
    current: &ControlSnapshot,
    previous: Option<&ActiveOpLease>,
    next: &mut Agent,
) -> Result<(), ApplyError> {
    if current.agent.status != AgentStatus::Restarting || next.status != AgentStatus::Deleting {
        return Ok(());
    }
    let conflict = || ApplyError::Domain(AgentControlStoreError::Conflict);
    let lease = previous.ok_or_else(conflict)?;
    let acceptance: AgentRestartAcceptance = mongodb::bson::deserialize_from_document(
        current
            .row
            .get_document(super::restart::ACTIVE_RESTART_FIELD)
            .map_err(|_| conflict())?
            .clone(),
    )
    .map_err(|_| conflict())?;
    let source =
        super::restart::qualified_restart_source(&current.row, &current.agent, lease, &acceptance)
            .ok_or_else(conflict)?;
    let predecessor = current
        .row
        .get_document(RESTART_PREDECESSOR_FIELD)
        .map_err(|_| conflict())?;
    let stopped_at = predecessor.get_str("stopped_at").map_err(|_| conflict())?;
    if stopped_at != source.stop.completed_at.as_str() {
        return Err(conflict());
    }
    next.stopped_at = Some(stopped_at.to_owned());
    next.stop_reason = Some(AgentStopReason::Owner);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackReservation {
    operation_id: String,
    originating_fence: u64,
    write_fence: u64,
    authority_fence: u64,
    action_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackStopFinality {
    reservation: RollbackReservation,
    receipt: DurableAgentControlReceipt,
    conversation_id: String,
    completed_at: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettledRestart {
    operation_id: String,
    op_fence: u64,
    observation_generation: u64,
}

/// Qualify the zero-process receipt issued at the higher rollback authority.
pub(in crate::store) fn read_rollback_stop_evidence(
    row: &Document,
    agent: &Agent,
) -> Result<Option<(AgentStopReceipt, DurableAgentControlReceipt)>, SandboxStoreError> {
    let Some(value) = row.get(ROLLBACK_STOP_FINALITY) else {
        return Ok(None);
    };
    let conflict = || SandboxStoreError::Conflict;
    let witness: RollbackStopFinality = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(row.get("op_lease").ok_or_else(conflict)?.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let settled: SettledRestart = mongodb::bson::deserialize_from_bson(
        row.get("agent_settled_operation")
            .ok_or_else(conflict)?
            .clone(),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let DurableAgentControlReceipt::Stop {
        provenance,
        response,
    } = &witness.receipt
    else {
        return Err(conflict());
    };
    let reservation = &witness.reservation;
    let runtime = &provenance.runtime;
    let action = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key(restart_publication::RESTART_ROLLBACK_STOP);
    if agent.status != AgentStatus::Stopped
        || agent.stop_reason != Some(AgentStopReason::Owner)
        || agent.requested_stop_reason.is_some()
        || agent.operation_lease().is_some()
        || agent.operation_fence() != lease.op_fence
        || agent.stopped_at.as_deref() != Some(witness.completed_at.as_str())
        || layer2_core::seconds_from_rfc3339(&witness.completed_at).is_none()
        || witness.conversation_id.trim().is_empty()
        || agent.conversation.conversation_id.as_deref() != Some(witness.conversation_id.as_str())
        || lease.op_kind != MajorOpKind::RestartAgent
        || lease.phase != OpExecPhase::FencingRollback
        || lease.op_id.is_empty()
        || lease.originating_fence() == 0
        || reservation.operation_id != lease.op_id
        || reservation.originating_fence != lease.originating_fence()
        || reservation.write_fence < reservation.originating_fence
        || reservation.write_fence.checked_add(1) != Some(reservation.authority_fence)
        || reservation.authority_fence != lease.op_fence
        || reservation.action_key != action.as_str()
        || settled.operation_id != lease.op_id
        || settled.op_fence != lease.op_fence
        || settled.observation_generation == 0
        || settled.observation_generation > agent.revision
        || response.authority_fence != reservation.authority_fence
        || response.receipt.rt_op_id != action.as_str()
        || response.receipt.slot.as_str() != agent.id.as_str()
        || response.receipt.live_processes != 0
        || provenance.originating_fence != reservation.originating_fence
        || provenance.workspace_id.as_deref() != Some(agent.workspace_id.as_str())
        || runtime.sandbox_id != agent.sandbox_id.as_str()
        || runtime.generation == 0
        || runtime.boot_id.is_empty()
        || runtime.home_identity.is_empty()
    {
        return Err(conflict());
    }
    Ok(Some((
        AgentStopReceipt {
            agent_id: agent.id.clone(),
            workspace_id: agent.workspace_id.clone(),
            runtime: AgentRuntimeLineage {
                sandbox_id: agent.sandbox_id.clone(),
                generation: runtime.generation,
                boot_id: runtime.boot_id.clone(),
                home_identity: runtime.home_identity.clone(),
            },
            operation_id: lease.op_id,
            originating_fence: reservation.originating_fence,
            completed_at: witness.completed_at,
        },
        witness.receipt,
    )))
}
