//! Admission and receipts for whole-Sandbox retirement.

use std::time::{Duration, UNIX_EPOCH};

pub(crate) use cma_operation_runner::fenced_timeout::retire_sandbox_rules::RetirementPublication;

use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationFailure, AgentStatus, FirstMessageDelivery,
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
pub(crate) fn terminal_agent(
    current: &Agent,
    at: &str,
) -> Result<(Agent, Vec<AgentLogEntry>), SandboxStoreError> {
    if current.status == AgentStatus::Deleted {
        return Err(SandboxStoreError::Conflict);
    }
    let mut next = current.clone();
    let mut events = Vec::new();
    if let Some(turn_sequence) = next.conversation.active_turn.take() {
        events.push(AgentLogKind::TurnInterrupted { turn_sequence });
    }
    let corrupt = |error: layer2_core::sandbox::SandboxModelError| {
        SandboxStoreError::Corrupt(error.to_string())
    };
    if let Some(operation) = next
        .conversation
        .operation
        .as_mut()
        .filter(|operation| operation.blocks_dispatch())
    {
        let failure = AgentOperationFailure::new(
            "runtime_lost",
            "The Sandbox was retired before the command completed.",
            at,
        )
        .map_err(corrupt)?;
        operation.retire_lost_runtime(failure).map_err(corrupt)?;
        events.push(AgentLogKind::OperationDeliveryChanged {
            operation_sequence: operation.sequence,
            operation: operation.intent.kind(),
            state: operation.state,
        });
    }
    if let Some(first) = next
        .conversation
        .first_message
        .as_mut()
        .filter(|first| !first.is_terminal())
    {
        first.validate().map_err(corrupt)?;
        // The existing runtime_lost disposition also covers a queued retry
        // whose prior attempt is recorded and whose dispatch fence was cleared.
        first.failure = Some(
            FirstMessageFailure::new(
                "runtime_lost",
                "The Sandbox was retired before the first message completed.",
                false,
                at,
            )
            .map_err(corrupt)?,
        );
        first.state = FirstMessageDelivery::Failed;
        first.failed_at = Some(at.into());
        first.validate().map_err(corrupt)?;
        events.push(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        });
    }
    events.push(AgentLogKind::StatusChanged {
        from: current.status,
        to: AgentStatus::Deleted,
    });
    events.push(AgentLogKind::Deleted);
    let logs: Vec<AgentLogEntry> = events
        .into_iter()
        .enumerate()
        .map(|(offset, kind)| {
            let seq = current
                .conversation
                .last_seq
                .checked_add(offset as u64 + 1)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            Ok(AgentLogEntry {
                agent_id: current.id.clone(),
                seq,
                appended_at: at.into(),
                kind,
            })
        })
        .collect::<Result<_, SandboxStoreError>>()?;
    next.status = AgentStatus::Deleted;
    next.updated_at = at.into();
    next.deleted_at = Some(at.into());
    next.failure = None;
    next.requested_stop_reason = None;
    let held_fence = next.work.lease.as_ref().map_or(0, |lease| lease.fence);
    next.work.next_fence = next
        .work
        .next_fence
        .max(held_fence)
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    next.work.settle(at.into());
    next.hydrate_operation_fence(
        current
            .operation_fence()
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?,
    );
    next.conversation.turn_timeout = None;
    next.conversation.queued_messages.clear();
    next.conversation.last_seq = logs.last().ok_or(SandboxStoreError::SequenceConflict)?.seq;
    next.revision = current
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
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
