//! Admission and receipts for whole-Sandbox retirement.

use std::time::{Duration, UNIX_EPOCH};

pub(crate) use cma_operation_runner::fenced_timeout::retire_sandbox_rules::RetirementPublication;

use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
#[cfg(test)]
use layer2_core::sandbox::AgentStatus;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationFailure, FirstMessageDelivery,
    FirstMessageFailure,
};
use layer2_core::{SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

pub(crate) use super::home::{
    mark_home_released, original_home_targets, original_native_runtime_id, retirement_home_intent,
    retirement_home_payload_covers,
};

/// The caller must authenticate the request and resolve the actual Sandbox owner.
/// Reviewed admin and erasure callers still pass the owner of the sealed Sandbox.
#[derive(Debug)]
pub(crate) struct RetireRequest<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub member: &'a str,
    pub now_ms: i64,
}

#[derive(Debug)]
pub(crate) struct RetireTarget<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub write_fence: u64,
}

/// The immutable accepted result. Keep this receipt after terminal publication
/// so the original acceptance can still be replayed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetirementReceipt {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub op_id: String,
    pub op_fence: u64,
    pub accepted_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RetirementOutcome {
    Sealed(RetirementReceipt),
    Replayed(RetirementReceipt),
    Retired {
        receipt: RetirementReceipt,
        purge_after: String,
    },
}

impl RetirementOutcome {
    pub(crate) fn receipt(&self) -> &RetirementReceipt {
        match self {
            Self::Sealed(receipt) | Self::Replayed(receipt) | Self::Retired { receipt, .. } => {
                receipt
            }
        }
    }
}

pub(crate) enum RetireAdmission {
    Seal(ActiveOpLease),
    Replay,
}

impl RetireRequest<'_> {
    pub(crate) fn admit(
        &self,
        status: SandboxStatus,
        previous: Option<&ActiveOpLease>,
    ) -> Result<RetireAdmission, SandboxStoreError> {
        if self.now_ms < 0
            || [
                self.sandbox_id.as_str(),
                self.owner.as_str(),
                self.op_id,
                self.member,
            ]
            .into_iter()
            .any(|value| {
                value.is_empty()
                    || value.len() > 512
                    || value.trim() != value
                    || value.chars().any(char::is_control)
            })
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "retirement request identity or time is invalid",
            ));
        }
        match admit(AdmissionState::new(status), AdmissionRequest::Retire) {
            AdmissionDecision::Admit | AdmissionDecision::Preempt => ActiveOpLease::successor(
                previous,
                self.op_id.to_owned(),
                MajorOpKind::RetireSandbox,
                self.member.to_owned(),
                self.now_ms,
            )
            .map(RetireAdmission::Seal)
            .ok_or(SandboxStoreError::Conflict),
            AdmissionDecision::Idempotent => Ok(RetireAdmission::Replay),
            AdmissionDecision::Conflict409 | AdmissionDecision::Gone410 => {
                Err(SandboxStoreError::Conflict)
            }
        }
    }
}

// formal: open — Feed the original two checked SystemTime additions to cma_core_store::retirement_parent_row::retirement_clock, then render the exact time or existing refusal.
pub(crate) fn retirement_time(now_ms: i64, elapsed: Duration) -> Result<String, SandboxStoreError> {
    use cma_core_store::retirement_parent_row::{retirement_clock, RetirementTimeRefusal};

    let instant = retirement_clock(
        now_ms,
        elapsed,
        |millis| UNIX_EPOCH.checked_add(Duration::from_millis(millis)),
        |time, elapsed| time.checked_add(elapsed),
    )
    .map_err(|refusal| {
        SandboxStoreError::InvalidTransaction(match refusal {
            RetirementTimeRefusal::BeforeEpoch => "retirement time precedes the epoch",
            RetirementTimeRefusal::Overflow => "retirement timestamp overflow",
        })
    })?;
    Ok(layer2_core::rfc3339_at(instant))
}

/// Keep the preimage for command ledger settlement. Its active turn must have
/// a terminal event at a strictly later cursor in the same transaction.
// formal: open — Apply the ordered history and fence plan with the existing Layer 2 conversation validators and status mutations. | cma_operation_runner::fenced_timeout::retire_children_rules::retire_terminal_agent
pub(crate) fn terminal_agent(
    current: &Agent,
    at: &str,
) -> Result<(Agent, Vec<AgentLogEntry>), SandboxStoreError> {
    use cma_operation_runner::fenced_timeout::retire_children_rules::{
        retire_terminal_agent, AgentRetirementEvent, AgentRetirementPreimage,
        AgentRetirementRefusal,
    };

    let mut next = current.clone();
    let before = AgentRetirementPreimage {
        status: current.status,
        turn: current.conversation.active_turn,
        last_sequence: current.conversation.last_seq,
        work_fence: current.work.next_fence,
        held_fence: current.work.lease.as_ref().map(|lease| lease.fence),
        operation_fence: current.operation_fence(),
        revision: current.revision,
        at,
    };
    let operation = &mut next.conversation.operation;
    let first_message = &mut next.conversation.first_message;
    let plan = retire_terminal_agent(
        before,
        || {
            let Some(operation) = operation.as_mut().filter(|record| record.blocks_dispatch())
            else {
                return Ok(None);
            };
            let failure = AgentOperationFailure::new(
                "runtime_lost",
                "The Sandbox was retired before the command completed.",
                at,
            )?;
            operation.retire_lost_runtime(failure)?;
            Ok(Some(AgentLogKind::OperationDeliveryChanged {
                operation_sequence: operation.sequence,
                operation: operation.intent.kind(),
                state: operation.state,
            }))
        },
        || {
            let Some(first) = first_message
                .as_mut()
                .filter(|record| !record.is_terminal())
            else {
                return Ok(None);
            };
            first.validate()?;
            first.failure = Some(FirstMessageFailure::new(
                "runtime_lost",
                "The Sandbox was retired before the first message completed.",
                false,
                at,
            )?);
            first.state = FirstMessageDelivery::Failed;
            first.failed_at = Some(at.into());
            first.validate()?;
            Ok::<_, layer2_core::sandbox::SandboxModelError>(Some(
                AgentLogKind::FirstMessageChanged {
                    state: first.state,
                    recovery_generation: first.recovery_generation,
                },
            ))
        },
    )
    .map_err(|error| match error {
        AgentRetirementRefusal::Conflict => SandboxStoreError::Conflict,
        AgentRetirementRefusal::SequenceConflict => SandboxStoreError::SequenceConflict,
        AgentRetirementRefusal::Conversation(error) => {
            SandboxStoreError::Corrupt(error.to_string())
        }
    })?;
    let logs = (plan.first_sequence..=plan.last_sequence)
        .zip(plan.events)
        .map(|(seq, event)| AgentLogEntry {
            agent_id: current.id.clone(),
            seq,
            appended_at: plan.at.into(),
            kind: match event {
                AgentRetirementEvent::TurnInterrupted(turn_sequence) => {
                    AgentLogKind::TurnInterrupted { turn_sequence }
                }
                AgentRetirementEvent::Operation(kind)
                | AgentRetirementEvent::FirstMessage(kind) => kind,
                AgentRetirementEvent::StatusChanged { from, to } => {
                    AgentLogKind::StatusChanged { from, to }
                }
                AgentRetirementEvent::Deleted => AgentLogKind::Deleted,
            },
        })
        .collect();
    next.status = plan.status;
    next.updated_at = plan.at.into();
    next.deleted_at = Some(plan.at.into());
    next.failure = None;
    next.requested_stop_reason = None;
    next.work.next_fence = plan.work_fence;
    next.work.settle(plan.at.into());
    next.hydrate_operation_fence(plan.operation_fence);
    next.conversation.active_turn = None;
    next.conversation.turn_timeout = None;
    next.conversation.queued_messages.clear();
    next.conversation.last_seq = plan.last_sequence;
    next.revision = plan.revision;
    Ok((next, logs))
}

#[cfg(test)]
pub(crate) fn first_message_retirement_cases(
    first: layer2_core::sandbox::FirstMessageRecord,
    dispatch_at: &str,
) -> [layer2_core::sandbox::FirstMessageRecord; 6] {
    let mut dispatched = first;
    dispatched
        .fence_dispatch_for(10, 3, 5, dispatch_at.into())
        .unwrap();
    let mut written = dispatched.clone();
    written.mark_write_confirmed(dispatch_at.into()).unwrap();
    let mut executing = written.clone();
    executing
        .mark_execution_observed(dispatch_at.into())
        .unwrap();
    let mut recovery = written.clone();
    recovery
        .require_recovery(
            FirstMessageFailure::new("test_write", "Write outcome unknown", false, dispatch_at)
                .unwrap(),
        )
        .unwrap();
    let mut pre_write_retry = dispatched.clone();
    pre_write_retry.retry_after_pre_write_failure().unwrap();
    let mut recovered_retry = recovery.clone();
    let digest = recovered_retry.payload_sha256.clone();
    recovered_retry
        .authorize_recovery(&digest, true, dispatch_at.into())
        .unwrap();

    [
        dispatched,
        written,
        executing,
        recovery,
        pre_write_retry,
        recovered_retry,
    ]
}

#[cfg(test)]
mod tests;
