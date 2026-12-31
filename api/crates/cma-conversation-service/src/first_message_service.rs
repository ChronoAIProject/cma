use crate::first_message::rules::{
    abandoned_first_message_record, first_message_entry, first_message_route, first_message_sequence,
    first_message_worker, first_message_write_admission, recovery_owner, recovery_turn, Dispatch,
    DispatchPlan, FirstMessageEntry, FirstMessageWriteAdmission, Lease, RecoveryTurn, SequencePlan,
    Worker,
};
use crate::operation_outcome::rules::operation_failure_detail;
use cma_sandbox_domain::agent_work_authority::AgentWorkAuthority;

// formal: no decision — Borrow the original work holder and fence.
fn worker(authority: &AgentWorkAuthority) -> Worker<'_> {
    Worker {
        holder: &authority.holder,
        fence: authority.fence,
    }
}

// formal: no decision — Borrow the original retained dispatch identity and delivery state.
pub(super) fn observed_dispatch(record: &FirstMessageRecord) -> Dispatch<'_> {
    Dispatch {
        state: record.state,
        payload: &record.payload_sha256,
        recovery_generation: record.recovery_generation,
        attempt: record.attempt,
        fence_sequence: record.fence_sequence,
        dispatch_generation: record.dispatch_generation,
        turn_sequence: record.turn_sequence,
    }
}

use layer2_core::{now_rfc3339, AgentId, Caller, Capability, RuntimeCapability};

use super::agent_operation_dispatch::runtime_target;
use super::agent_operation_service::{operation_store_error, MAX_OPERATION_COMMIT_RETRIES};
use super::first_message_dispatch::PreparedFirstMessage;
use layer2_core::sandbox::store::AgentStore;
use super::{
    Agent, AgentLogKind, AgentOperationError, AgentOperationService,
    AgentStatus, FirstMessageFailure, FirstMessageRecord,
};

#[path = "first_message_budget.rs"]
mod budget;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstMessageDispatchOutcome {
    NotConfigured,
    CommonCommand(FirstMessageRecord),
    Accepted(FirstMessageRecord),
    Retryable(FirstMessageRecord),
    InProgress(FirstMessageRecord),
    RecoveryRequired(FirstMessageRecord),
}

impl AgentOperationService {
    // formal: core — Use the original common binding or dispatch the retained legacy record after its Store check. | first_message::rules::first_message_entry
    pub async fn dispatch_queued_first_message(
        &self,
        id: &AgentId,
        authority: AgentWorkAuthority,
    ) -> Result<FirstMessageDispatchOutcome, AgentOperationError> {
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let current = self.read_operation_agent(id).await?;
            require_work_authority(&current, &authority)?;
            current
                .capabilities
                .require([RuntimeCapability::Conversation])
                .map_err(|capability| AgentOperationError::CapabilityUnsupported { capability })?;
            let retained = current
                .conversation
                .first_message
                .as_ref()
                .map(|record| (record, record.common_binding.as_ref()));
            let record = match first_message_entry(retained) {
                FirstMessageEntry::NotConfigured => {
                    return Ok(FirstMessageDispatchOutcome::NotConfigured);
                }
                FirstMessageEntry::Common(record, binding) => {
                    binding
                        .require_agent(&current)
                        .map_err(|_| AgentOperationError::Conflict)?;
                    return Ok(FirstMessageDispatchOutcome::CommonCommand(record.clone()));
                }
                FirstMessageEntry::Legacy(record) => record,
            };
            self.store
                .require_legacy_first_message(&current)
                .await
                .map_err(operation_store_error)?;
            match first_message_route(observed_dispatch(record), worker(&authority)) {
                DispatchPlan::InProgress => {
                    return Ok(FirstMessageDispatchOutcome::InProgress(record.clone()))
                }
                DispatchPlan::FenceAbandoned => {
                    match self
                        .fence_abandoned_first_message(&current, &authority)
                        .await
                    {
                        Ok(record) => {
                            return Ok(FirstMessageDispatchOutcome::RecoveryRequired(record))
                        }
                        Err(AgentOperationError::Conflict) => continue,
                        Err(error) => return Err(error),
                    }
                }
                DispatchPlan::Recover => {
                    return Ok(FirstMessageDispatchOutcome::RecoveryRequired(
                        record.clone(),
                    ))
                }
                DispatchPlan::Accepted => {
                    return Ok(FirstMessageDispatchOutcome::Accepted(record.clone()))
                }
                DispatchPlan::Fence => {}
            }
            match self
                .fence_first_message(current.clone(), authority.clone())
                .await
            {
                Ok(prepared) => return self.send_first_message(prepared).await,
                Err(AgentOperationError::Conflict) => continue,
                Err(
                    error @ (AgentOperationError::Budget(_)
                    | AgentOperationError::SessionCapacityUnavailable),
                ) => {
                    let reason = match error {
                        AgentOperationError::Budget(reason) => {
                            cma_usage::admission::AdmissionRefusal::Budget(reason)
                        }
                        _ => cma_usage::admission::AdmissionRefusal::Capacity(
                            cma_types::admission::CapacityKind::ActiveSessions,
                        ),
                    };
                    match self
                        .refuse_first_message_admission(&current, &authority, reason)
                        .await
                    {
                        Err(AgentOperationError::Conflict) => continue,
                        result => return result,
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    // formal: core — Require the original Agent and owner before authorizing recovery and retiring its prior work. | first_message::rules::recovery_owner
    pub async fn authorize_first_message_recovery(
        &self,
        caller: &Caller,
        id: &AgentId,
        payload_sha256: &str,
        duplicate_execution_acknowledged: bool,
    ) -> Result<FirstMessageRecord, AgentOperationError> {
        if !caller.authorization.allows(Capability::UseOwnSandboxes) {
            return Err(AgentOperationError::Forbidden);
        }
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let observed = AgentStore::get_agent(self.store.as_ref(), id)
                .await
                .map_err(operation_store_error)?;
            let identity = observed
                .as_ref()
                .map(|agent| (agent.id.as_str(), agent.owner.as_str()));
            let authorized = recovery_owner(id.as_str(), caller.subject.as_str(), identity);
            let current = match observed {
                Some(agent) if authorized => agent,
                _ => return Err(AgentOperationError::NotFound),
            };
            self.require_model_credit()?;
            self.store
                .require_legacy_first_message(&current)
                .await
                .map_err(operation_store_error)?;
            let previous_turn = current
                .conversation
                .first_message
                .as_ref()
                .and_then(|record| record.turn_sequence);
            let (parent, _) = self.parent_admission(&current, None).await?;
            let mut next = current.clone();
            let record = next.conversation.first_message.as_mut().ok_or_else(|| {
                AgentOperationError::InvalidRequest("agent has no first message to recover".into())
            })?;
            record
                .authorize_recovery(
                    payload_sha256,
                    duplicate_execution_acknowledged,
                    now_rfc3339(),
                )
                .map_err(|error| AgentOperationError::InvalidRequest(error.to_string()))?;
            let recovered = record.clone();
            let at = now_rfc3339();
            let mut logs = vec![first_message_log(&recovered)];
            match recovery_turn(current.status, previous_turn) {
                RecoveryTurn::ResetWorking(turn) => {
                    next.conversation.active_turn = None;
                    next.transition(AgentStatus::Ready, at.clone(), None)
                        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
                    if let Some(turn_sequence) = turn {
                        logs.push(AgentLogKind::TurnInterrupted { turn_sequence });
                    }
                    logs.push(AgentLogKind::StatusChanged {
                        from: AgentStatus::Working,
                        to: AgentStatus::Ready,
                    });
                }
                RecoveryTurn::ResetReady => next.conversation.active_turn = None,
                RecoveryTurn::Refuse => {
                    return Err(AgentOperationError::StatusConflict { status: current.status });
                }
            }
            match self
                .commit_admission(&current, next, logs, at, parent)
                .await
            {
                Ok(_) => return Ok(recovered),
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    // formal: core — Admit the original Ready Agent and retain both sequence decisions before writing its first-message fence. | first_message::rules::first_message_write_admission
    async fn fence_first_message(
        &self,
        current: Agent,
        authority: AgentWorkAuthority,
    ) -> Result<PreparedFirstMessage, AgentOperationError> {
        self.require_model_credit()?;
        let operation = current
            .conversation
            .operation
            .as_ref()
            .map(|record| (record.sequence, record.state));
        match first_message_write_admission(
            current.status,
            current.conversation.active_turn,
            operation,
        ) {
            FirstMessageWriteAdmission::StatusConflict(status) => {
                return Err(AgentOperationError::StatusConflict { status });
            }
            FirstMessageWriteAdmission::ActiveTurn => {
                return Err(AgentOperationError::Corrupt(
                    "ready agent already has an active turn".into(),
                ));
            }
            FirstMessageWriteAdmission::InProgress(operation_sequence) => {
                return Err(AgentOperationError::DispatchInProgress { operation_sequence });
            }
            FirstMessageWriteAdmission::RecoveryRequired(operation_sequence) => {
                return Err(AgentOperationError::DispatchRecoveryRequired { operation_sequence });
            }
            FirstMessageWriteAdmission::Ready => {}
        }
        let target = runtime_target(&current)?;
        let (parent, _) = self.parent_admission(&current, None).await?;
        let connection = self
            .runtimes
            .resolve(&target)
            .await
            .map_err(|error| AgentOperationError::RuntimeUnavailable(error.to_string()))?;
        connection
            .capabilities
            .require([RuntimeCapability::Conversation])
            .map_err(|capability| AgentOperationError::CapabilityUnsupported { capability })?;

        let at = now_rfc3339();
        let previous = current
            .conversation
            .first_message
            .as_ref()
            .and_then(|record| record.turn_sequence);
        let (fence_sequence, turn_sequence, start_turn) =
            match first_message_sequence(current.conversation.last_seq, previous) {
                SequencePlan::SequenceOverflow => {
                    return Err(AgentOperationError::Corrupt(
                        "agent sequence overflow".into(),
                    ))
                }
                SequencePlan::TurnOverflow => {
                    return Err(AgentOperationError::Corrupt("agent turn overflow".into()))
                }
                SequencePlan::Reuse { fence, turn } => (fence, turn, false),
                SequencePlan::Start { fence, turn } => (fence, turn, true),
            };
        let mut next = current.clone();
        let first = next
            .conversation
            .first_message
            .as_mut()
            .ok_or_else(|| AgentOperationError::Corrupt("first message disappeared".into()))?;
        first
            .fence_dispatch_for(turn_sequence, fence_sequence, authority.fence, at.clone())
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let fenced = first.clone();
        next.conversation.active_turn = Some(turn_sequence);
        next.transition(AgentStatus::Working, at.clone(), None)
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let mut logs = vec![first_message_log(&fenced)];
        if start_turn {
            logs.push(AgentLogKind::TurnStarted {
                model: Some(current.settings().model),
                turn_sequence,
                origin_key: Some(fenced.origin_key.clone()),
            });
            logs.push(AgentLogKind::OwnerMessage {
                content: fenced.text.clone(),
            });
        }
        logs.push(AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Working,
        });
        if fenced.purpose == Some(super::FirstMessagePurpose::Task) {
            logs.extend(
                next.conversation
                    .observations
                    .metadata
                    .record_task_preview(&fenced.text),
            );
        }
        self.commit_admission(&current, next, logs, at, parent)
            .await?;
        Ok(PreparedFirstMessage {
            target,
            authority,
            record: fenced,
        })
    }

    // formal: core — Recover the original retained first message under the checked work authority. | first_message::rules::abandoned_first_message_record
    async fn fence_abandoned_first_message(
        &self,
        current: &Agent,
        authority: &AgentWorkAuthority,
    ) -> Result<FirstMessageRecord, AgentOperationError> {
        require_work_authority(current, authority)?;
        let at = now_rfc3339();
        let mut next = current.clone();
        let record = abandoned_first_message_record(next.conversation.first_message.as_mut())
            .map_err(|reason| AgentOperationError::Corrupt(reason.into()))?;
        record
            .require_recovery(first_message_failure(
                "first_message_dispatch_abandoned",
                "a prior dispatch ended without durable write evidence",
                false,
                &at,
            )?)
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let recovered = record.clone();
        let logs = vec![first_message_log(&recovered)];
        self.commit_change(current, next, logs, at).await?;
        Ok(recovered)
    }
}

// formal: core — Match the retained worker lease's kind, phase, holder and fence exactly. | first_message::rules::first_message_worker
pub(super) fn require_work_authority(
    agent: &Agent,
    authority: &AgentWorkAuthority,
) -> Result<(), AgentOperationError> {
    let lease = agent.operation_lease().map(|lease| Lease {
        kind: lease.op_kind,
        phase: lease.phase,
        owner: &lease.owner_member,
        fence: lease.op_fence,
    });
    if !first_message_worker(worker(authority), lease) {
        return Err(AgentOperationError::StaleWorkAuthority);
    }
    Ok(())
}

// formal: no decision — Carry the original state and recovery generation into the log entry.
pub(super) fn first_message_log(record: &FirstMessageRecord) -> AgentLogKind {
    AgentLogKind::FirstMessageChanged {
        state: record.state,
        recovery_generation: record.recovery_generation,
    }
}

// formal: core — Bound the original detail before constructing the existing first-message failure record. | operation_outcome::rules::operation_failure_detail
pub(super) fn first_message_failure(
    code: &str,
    detail: &str,
    retryable: bool,
    at: &str,
) -> Result<FirstMessageFailure, AgentOperationError> {
    FirstMessageFailure::new(code, operation_failure_detail(detail), retryable, at)
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))
}
