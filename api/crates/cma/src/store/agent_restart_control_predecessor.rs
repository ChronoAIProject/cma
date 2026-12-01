//! Keep the Stop consumed by Agent restart separate from current control work.
use super::{
    corrupt, receipt_belongs_to_agent, validate_receipt, Agent, AgentControlStoreError,
    AgentStatus, ControlReceipt, ControlRequest, ControlSnapshot, Document,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AgentRestartAcceptance, AgentStopReceipt};
use layer2_core::sandbox::AgentStopReason;
use layer2_core::seconds_from_rfc3339;
use layer3_adapter::{AgentCloseRequest, AgentProcessAction, AgentSlot};

pub(in crate::store) const FIELD: &str = "control_restart_predecessor_v1";

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct RestartPredecessor {
    restart_revision: i64,
    conversation_id: String,
    provision_generation: u64,
    closed_incarnation: u64,
    restart_incarnation: u64,
    // Existing records carry the numbered Close and its request digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    close_operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    close_request_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop_evidence: Option<AgentStopReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped_at: Option<String>,
    // Keep the original owner command when the Stop had a control receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop: Option<ControlReceipt>,
}

pub(super) fn encode_predecessor(
    stop: &ControlReceipt,
    stopped_at: &str,
    acceptance: &AgentRestartAcceptance,
) -> Result<Document, AgentControlStoreError> {
    encode(Some(stop), stopped_at, acceptance)
}

impl ControlSnapshot {
    pub(in crate::store) fn restart_predecessor_fields(
        &self,
        acceptance: &AgentRestartAcceptance,
    ) -> Result<Document, AgentControlStoreError> {
        let stopped_at = self
            .agent
            .stopped_at
            .as_deref()
            .ok_or(AgentControlStoreError::Conflict)?;
        if self.receipts.delete.is_some() {
            return Err(AgentControlStoreError::Conflict);
        }
        encode(self.receipts.stop.as_ref(), stopped_at, acceptance)
    }
}

fn encode(
    stop: Option<&ControlReceipt>,
    stopped_at: &str,
    acceptance: &AgentRestartAcceptance,
) -> Result<Document, AgentControlStoreError> {
    let source = acceptance
        .source
        .as_ref()
        .ok_or(AgentControlStoreError::Conflict)?;
    if source.stop.agent_id != acceptance.agent_id
        || source.stop.operation_id != acceptance.predecessor_stop_operation
        || stop.is_some_and(|receipt| {
            !matches!(&receipt.request, ControlRequest::Stop(request)
                if request.reason == AgentStopReason::Owner
                    && request.target.agent_id == source.stop.agent_id
                    && request.target.workspace_id == source.stop.workspace_id
                    && request.target.sandbox_id == source.stop.runtime.sandbox_id
                    && request.target.worktree_id == acceptance.worktree_id
                    && seconds_from_rfc3339(&request.requested_at)
                        .zip(seconds_from_rfc3339(&source.stop.completed_at))
                        .is_some_and(|(requested, closed)| requested <= closed))
                || receipt.operation_id != source.stop.operation_id
        })
        || !ordered_stop(
            stopped_at,
            &source.stop.completed_at,
            &acceptance.accepted_at,
        )
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let predecessor = RestartPredecessor {
        restart_revision: i64::try_from(acceptance.revision)
            .map_err(|_| AgentControlStoreError::Conflict)?,
        conversation_id: source.conversation_id.clone(),
        provision_generation: source.stop.runtime.generation,
        closed_incarnation: acceptance
            .next_incarnation
            .checked_sub(1)
            .filter(|incarnation| *incarnation > 0)
            .ok_or(AgentControlStoreError::Conflict)?,
        restart_incarnation: acceptance.next_incarnation,
        close_operation_id: None,
        close_request_sha256: None,
        stop_evidence: Some(source.stop.clone()),
        stopped_at: Some(stopped_at.to_owned()),
        stop: stop.cloned(),
    };
    Ok(mongodb::bson::doc! {
        (FIELD): super::record_bson(&predecessor)
            .map_err(|error| AgentControlStoreError::Corrupt(error.to_string()))?,
    })
}

pub(super) fn matches_acceptance(row: &Document, acceptance: &AgentRestartAcceptance) -> bool {
    let Some(source) = &acceptance.source else {
        return false;
    };
    let Some(predecessor) = row.get(FIELD).and_then(|value| {
        mongodb::bson::deserialize_from_bson::<RestartPredecessor>(value.clone()).ok()
    }) else {
        return false;
    };
    u64::try_from(predecessor.restart_revision) == Ok(acceptance.revision)
        && predecessor.conversation_id == source.conversation_id
        && predecessor.provision_generation == source.stop.runtime.generation
        && predecessor.closed_incarnation.checked_add(1) == Some(acceptance.next_incarnation)
        && predecessor.restart_incarnation == acceptance.next_incarnation
        && predecessor.close_operation_id.is_none()
        && predecessor.close_request_sha256.is_none()
        && predecessor.stop_evidence.as_ref() == Some(&source.stop)
        && source.stop.agent_id == acceptance.agent_id
        && source.stop.operation_id == acceptance.predecessor_stop_operation
        && predecessor
            .stop
            .as_ref()
            .is_none_or(|receipt| receipt.operation_id == acceptance.predecessor_stop_operation)
        && predecessor
            .stopped_at
            .as_deref()
            .is_some_and(|at| ordered_stop(at, &source.stop.completed_at, &acceptance.accepted_at))
}

fn ordered_stop(stopped_at: &str, completed_at: &str, accepted_at: &str) -> bool {
    seconds_from_rfc3339(stopped_at)
        .zip(seconds_from_rfc3339(completed_at))
        .zip(seconds_from_rfc3339(accepted_at))
        .is_some_and(|((stopped, completed), accepted)| completed <= stopped && stopped <= accepted)
}

pub(in crate::store) fn restore_owner_stop(
    row: &Document,
) -> Result<(String, mongodb::bson::Bson), AgentControlStoreError> {
    let invalid = || corrupt("stored Agent restart predecessor cannot restore the owner Stop");
    let predecessor = row.get_document(FIELD).map_err(|_| invalid())?;
    let stopped_at = predecessor.get_str("stopped_at").map_err(|_| invalid())?;
    let receipt = predecessor.get_document("stop").map_err(|_| invalid())?;
    Ok((stopped_at.to_owned(), receipt.clone().into()))
}

pub(super) fn validate_predecessor(
    row: &Document,
    agent: &Agent,
    stop: Option<&ControlReceipt>,
    delete: Option<&ControlReceipt>,
) -> Result<(), AgentControlStoreError> {
    let Some(value) = row.get(FIELD) else {
        return Ok(());
    };
    let invalid = || corrupt("stored Agent restart predecessor is inconsistent");
    let predecessor: RestartPredecessor =
        mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| invalid())?;
    let restart_revision = u64::try_from(predecessor.restart_revision).map_err(|_| invalid())?;
    if let Some(receipt) = &predecessor.stop {
        validate_receipt(receipt, FIELD, true)?;
        if !matches!(&receipt.request, ControlRequest::Stop(request) if request.reason == AgentStopReason::Owner)
            || !receipt_belongs_to_agent(receipt, agent)
            || predecessor.restart_revision <= receipt.scheduled_revision
        {
            return Err(invalid());
        }
    }
    let operation_id = match &predecessor.stop_evidence {
        Some(evidence) => {
            if predecessor.close_operation_id.is_some()
                || predecessor.close_request_sha256.is_some()
                || evidence.agent_id != agent.id
                || evidence.workspace_id != agent.workspace_id
                || evidence.runtime.sandbox_id != agent.sandbox_id
                || evidence.runtime.generation != predecessor.provision_generation
                || evidence.runtime.home_identity.is_empty()
                || evidence.runtime.boot_id.is_empty()
                || evidence.originating_fence == 0
                || evidence.operation_id.is_empty()
                || predecessor
                    .stop
                    .as_ref()
                    .is_some_and(|receipt| receipt.operation_id != evidence.operation_id)
                || !predecessor
                    .stopped_at
                    .as_deref()
                    .and_then(seconds_from_rfc3339)
                    .zip(seconds_from_rfc3339(&evidence.completed_at))
                    .is_some_and(|(stopped, completed)| completed <= stopped)
            {
                return Err(invalid());
            }
            &evidence.operation_id
        }
        None => {
            let stop = predecessor.stop.as_ref().ok_or_else(invalid)?;
            let close = AgentCloseRequest::new(
                AgentProcessAction::Close
                    .operation_id(agent.id.as_str(), predecessor.closed_incarnation),
                AgentSlot::new(agent.id.as_str()),
            );
            if predecessor.close_operation_id.as_deref() != Some(close.operation_id.as_str())
                || predecessor.close_request_sha256.as_deref()
                    != Some(close.request_sha256.as_str())
            {
                return Err(invalid());
            }
            &stop.operation_id
        }
    };
    if restart_revision == agent.revision {
        if let Some(evidence) = &predecessor.stop_evidence {
            use crate::store::agent_control_transaction::restart::ACTIVE_RESTART_FIELD;

            let accepted: AgentRestartAcceptance = row
                .get(ACTIVE_RESTART_FIELD)
                .cloned()
                .and_then(|value| mongodb::bson::deserialize_from_bson(value).ok())
                .ok_or_else(invalid)?;
            let lease: ActiveOpLease = row
                .get("op_lease")
                .cloned()
                .and_then(|value| mongodb::bson::deserialize_from_bson(value).ok())
                .ok_or_else(invalid)?;
            if agent.status != AgentStatus::Restarting
                || accepted.worktree_id != agent.worktree_id
                || !matches_acceptance(row, &accepted)
                || lease.op_kind != MajorOpKind::RestartAgent
                || lease.op_id != accepted.operation_id
                || lease.op_fence < lease.originating_fence()
                || lease.originating_fence() <= evidence.originating_fence
            {
                return Err(invalid());
            }
        } else if agent.status != AgentStatus::Starting {
            return Err(invalid());
        }
    }
    if restart_revision > agent.revision
        || agent.conversation.conversation_id.as_ref() != Some(&predecessor.conversation_id)
        || predecessor.conversation_id.trim().is_empty()
        || predecessor.provision_generation == 0
        || predecessor.closed_incarnation == 0
        || predecessor.closed_incarnation.checked_add(1) != Some(predecessor.restart_incarnation)
        || stop.into_iter().chain(delete).any(|receipt| {
            receipt.scheduled_revision <= predecessor.restart_revision
                || &receipt.operation_id == operation_id
        })
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::store::{AgentRestartSource, AgentRuntimeLineage};
    use layer2_core::{AgentId, SandboxId, WorkspaceId, WorktreeId};

    const STOPPED: &str = "2026-01-01T00:00:00Z";

    fn acceptance() -> AgentRestartAcceptance {
        let agent_id = AgentId::new("agent-fixture");
        AgentRestartAcceptance {
            operation_id: "restart-fixture".into(),
            agent_id: agent_id.clone(),
            worktree_id: WorktreeId::new("worktree-fixture"),
            revision: 7,
            accepted_at: "2026-01-01T00:01:00Z".into(),
            source: Some(AgentRestartSource {
                conversation_id: "conversation-fixture".into(),
                stop: AgentStopReceipt {
                    agent_id,
                    workspace_id: WorkspaceId::new("workspace-fixture"),
                    runtime: AgentRuntimeLineage {
                        sandbox_id: SandboxId::new("sandbox-fixture"),
                        generation: 2,
                        home_identity: "a".repeat(43),
                        boot_id: "b".repeat(32),
                    },
                    operation_id: "stop-fixture".into(),
                    originating_fence: 3,
                    completed_at: STOPPED.into(),
                },
                worktree_revision: 1,
                workspace_revision: 2,
                sandbox_revision: 3,
            }),
            next_incarnation: 4,
            predecessor_stop_operation: "stop-fixture".into(),
        }
    }

    #[test]
    fn restart_predecessor_matches_the_exact_typed_stop() {
        let mut accepted = acceptance();
        let row = encode(None, STOPPED, &accepted).unwrap();
        assert!(matches_acceptance(&row, &accepted));

        let stop = &mut accepted.source.as_mut().unwrap().stop;
        stop.runtime.boot_id = "c".repeat(32);
        assert!(!matches_acceptance(&row, &accepted));

        accepted.source = None;
        assert!(!matches_acceptance(&row, &accepted));
        assert!(matches!(
            encode(None, STOPPED, &accepted),
            Err(AgentControlStoreError::Conflict)
        ));
    }
}
