//! Admission and receipts for whole-Sandbox retirement.

use std::time::{Duration, UNIX_EPOCH};

use cma_sandbox_domain::admission::{
    classify_request, AdmissionDecision, AdmissionRequest, AdmissionState,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationFailure, AgentStatus, FirstMessageDelivery,
    FirstMessageFailure,
};
use layer2_core::{SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

use crate::retirement_rules::{
    retirement_identity_field, retirement_request_allowed, terminal_work_fence,
};
use crate::worker::{
    credential_rules::credential_revision, lifecycle::reopen_publication::reopen_sequence,
};

/// The caller must authenticate the request and resolve the actual Sandbox owner.
/// Reviewed admin and erasure callers still pass the owner of the sealed Sandbox.
#[derive(Debug)]
pub struct RetireRequest<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub member: &'a str,
    pub now_ms: i64,
}

#[derive(Debug)]
pub struct RetireTarget<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub write_fence: u64,
}

/// The immutable accepted result. Keep this receipt after terminal publication
/// so the original acceptance can still be replayed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementReceipt {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub op_id: String,
    pub op_fence: u64,
    pub accepted_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementOutcome {
    Sealed(RetirementReceipt),
    Replayed(RetirementReceipt),
    Retired {
        receipt: RetirementReceipt,
        purge_after: String,
    },
}

impl RetirementOutcome {
    // formal: blocked — Project the same stored receipt from every branch of the native Serde record | retirement::outcomes_keep_the_original_receipt
    pub fn receipt(&self) -> &RetirementReceipt {
        match self {
            Self::Sealed(receipt) | Self::Replayed(receipt) | Self::Retired { receipt, .. } => {
                receipt
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementPublication {
    Pending,
    Retired { purge_after: String },
    StaleFence,
    Superseded,
}

pub enum RetireAdmission {
    Seal(ActiveOpLease),
    Replay,
}

impl RetireRequest<'_> {
    // formal: blocked — Validate the request before applying the existing Sandbox admission state machine and lease constructor | retirement::admission_qualifies_every_request_field
    pub fn classify_admission(
        &self,
        status: SandboxStatus,
        previous: Option<&ActiveOpLease>,
    ) -> Result<RetireAdmission, SandboxStoreError> {
        if !retirement_request_allowed(
            self.now_ms,
            retirement_identity(self.sandbox_id.as_str()),
            retirement_identity(self.owner.as_str()),
            retirement_identity(self.op_id),
            retirement_identity(self.member),
        ) {
            return Err(SandboxStoreError::InvalidTransaction(
                "retirement request identity or time is invalid",
            ));
        }
        match classify_request(AdmissionState::new(status), AdmissionRequest::Retire) {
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

// formal: core — Project the exact UTF-8 length, trimmed equality and Unicode control evidence | retirement_rules::retirement_identity_field
fn retirement_identity(value: &str) -> bool {
    retirement_identity_field(
        value.len(),
        value.trim() == value,
        value.chars().any(char::is_control),
    )
}

// formal: blocked — Sample no clock; apply the supplied instant and retention via SystemTime and the original formatter | retirement::retirement_time_keeps_the_exact_retention_offset
pub fn retirement_time(now_ms: i64, elapsed: Duration) -> Result<String, SandboxStoreError> {
    let millis = u64::try_from(now_ms)
        .map_err(|_| SandboxStoreError::InvalidTransaction("retirement time precedes the epoch"))?;
    let instant = UNIX_EPOCH
        .checked_add(Duration::from_millis(millis))
        .and_then(|time| time.checked_add(elapsed))
        .ok_or(SandboxStoreError::InvalidTransaction(
            "retirement timestamp overflow",
        ))?;
    Ok(layer2_core::rfc3339_at(instant))
}

/// Keep the preimage for command ledger settlement. Its active turn must have
/// a terminal event at a strictly later cursor in the same transaction.
// formal: blocked — Apply legacy Agent transitions and preserve their log order; checked sequence, revision and claim-fence arithmetic use proved rules | retirement::terminal_agent_keeps_sequence_and_fence
pub fn terminal_agent(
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
            let seq = reopen_sequence(current.conversation.last_seq, offset as u64 + 1)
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
    next.work.next_fence =
        terminal_work_fence(next.work.next_fence, held_fence).ok_or(SandboxStoreError::Conflict)?;
    next.work.settle(at.into());
    next.hydrate_operation_fence(
        credential_revision(current.operation_fence()).ok_or(SandboxStoreError::Conflict)?,
    );
    next.conversation.turn_timeout = None;
    next.conversation.queued_messages.clear();
    next.conversation.last_seq = logs.last().ok_or(SandboxStoreError::SequenceConflict)?.seq;
    next.revision = credential_revision(current.revision).ok_or(SandboxStoreError::Conflict)?;
    Ok((next, logs))
}
