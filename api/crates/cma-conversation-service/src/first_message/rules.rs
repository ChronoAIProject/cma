//! Exact current worker and first-message dispatch fences.

pub use cma_sandbox_domain::{
    first_message_shape::FirstMessageDelivery, lease::MajorOpKind, OpExecPhase,
};
use cma_sandbox_domain::{agent_operation_delivery::AgentOperationDelivery, status::AgentStatus};
use cma_types::admission::CapacityKind;
use cma_usage::{admission::AdmissionRefusal, budget::BudgetError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Authorize recovery only for the exact requested Agent and its stored owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_owner_rule(agent, owner, observed, result)))]
pub fn recovery_owner(agent: &str, owner: &str, observed: Option<(&str, &str)>) -> bool {
    match observed {
        Some((stored_agent, stored_owner)) => agent == stored_agent && owner == stored_owner,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryTurn {
    ResetWorking(Option<u64>),
    ResetReady,
    Refuse,
}

// Rule — Only Working recovery interrupts the previous turn and transitions to Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_turn_rule(status, previous_turn, result)))]
pub fn recovery_turn(status: AgentStatus, previous_turn: Option<u64>) -> RecoveryTurn {
    match status {
        AgentStatus::Working => RecoveryTurn::ResetWorking(previous_turn),
        AgentStatus::Ready => RecoveryTurn::ResetReady,
        _ => RecoveryTurn::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMessageRefusal {
    Budget(BudgetError),
    SessionCapacity,
    Invalid,
}

// Rule — Keep the exact budget refusal or active-session limit when retaining a first-message failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_refusal_rule(refusal, result)))]
pub fn first_message_refusal(refusal: AdmissionRefusal) -> FirstMessageRefusal {
    match refusal {
        AdmissionRefusal::Budget(reason) => FirstMessageRefusal::Budget(reason),
        AdmissionRefusal::Capacity(CapacityKind::ActiveSessions) => FirstMessageRefusal::SessionCapacity,
        _ => FirstMessageRefusal::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Worker<'a> {
    pub holder: &'a str,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Lease<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub owner: &'a str,
    pub fence: u64,
}

// Rule — A current turn must be executing under the same worker and work fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_worker_rule(worker, lease, result)))]
pub fn first_message_worker(worker: Worker<'_>, lease: Option<Lease<'_>>) -> bool {
    let Some(current) = lease else {
        return false;
    };
    if current.owner != worker.holder {
        return false;
    }
    if !matches!(current.kind, MajorOpKind::Turn)
        || !matches!(current.phase, OpExecPhase::Executing)
    {
        return false;
    }
    if current.fence != worker.fence {
        return false;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Dispatch<'a> {
    pub state: FirstMessageDelivery,
    pub payload: &'a str,
    pub recovery_generation: u32,
    pub attempt: u32,
    pub fence_sequence: u64,
    pub dispatch_generation: u64,
    pub turn_sequence: Option<u64>,
}

// Rule — The stored dispatch must still be fenced and match the entire original attempt identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_fence_rule(current, expected, result)))]
pub fn first_message_fence(current: Option<Dispatch<'_>>, expected: Dispatch<'_>) -> bool {
    let Some(record) = current else {
        return false;
    };
    if record.payload != expected.payload {
        return false;
    }
    if !matches!(record.state, FirstMessageDelivery::DispatchFenced)
        || record.recovery_generation != expected.recovery_generation
    {
        return false;
    }
    if record.attempt != expected.attempt || record.fence_sequence != expected.fence_sequence {
        return false;
    }
    if record.dispatch_generation != expected.dispatch_generation {
        return false;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DispatchPlan {
    Fence,
    InProgress,
    FenceAbandoned,
    Recover,
    Accepted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMessageEntry<R, B> {
    NotConfigured,
    Common(R, B),
    Legacy(R),
}

// Rule — An existing common binding belongs to the original first message and goes through common admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_entry_rule(retained, result)))]
pub fn first_message_entry<R, B>(retained: Option<(R, Option<B>)>) -> FirstMessageEntry<R, B> {
    match retained {
        None => FirstMessageEntry::NotConfigured,
        Some((record, Some(binding))) => FirstMessageEntry::Common(record, binding),
        Some((record, None)) => FirstMessageEntry::Legacy(record),
    }
}

// Rule — A previous worker's outstanding send requires recovery before any fresh dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_route_rule(record, worker, result)))]
pub fn first_message_route(record: Dispatch<'_>, worker: Worker<'_>) -> DispatchPlan {
    match record.state {
        FirstMessageDelivery::Queued => DispatchPlan::Fence,
        FirstMessageDelivery::DispatchFenced if record.dispatch_generation == worker.fence => {
            DispatchPlan::InProgress
        }
        FirstMessageDelivery::DispatchFenced => DispatchPlan::FenceAbandoned,
        FirstMessageDelivery::RecoveryRequired => DispatchPlan::Recover,
        FirstMessageDelivery::WriteConfirmed
        | FirstMessageDelivery::ExecutionObserved
        | FirstMessageDelivery::Completed
        | FirstMessageDelivery::Failed => DispatchPlan::Accepted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMessageWriteAdmission {
    StatusConflict(AgentStatus),
    ActiveTurn,
    InProgress(u64),
    RecoveryRequired(u64),
    Ready,
}

// Rule — First-message dispatch requires an idle Ready Agent and no unfinished operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_write_admission_rule(status, turn, operation, result)))]
pub fn first_message_write_admission(
    status: AgentStatus,
    turn: Option<u64>,
    operation: Option<(u64, AgentOperationDelivery)>,
) -> FirstMessageWriteAdmission {
    if !matches!(status, AgentStatus::Ready) {
        return FirstMessageWriteAdmission::StatusConflict(status);
    }
    if turn.is_some() {
        return FirstMessageWriteAdmission::ActiveTurn;
    }
    match operation {
        Some((sequence, AgentOperationDelivery::DispatchFenced)) => {
            FirstMessageWriteAdmission::InProgress(sequence)
        }
        Some((sequence, AgentOperationDelivery::RecoveryRequired)) => {
            FirstMessageWriteAdmission::RecoveryRequired(sequence)
        }
        _ => FirstMessageWriteAdmission::Ready,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SequencePlan {
    SequenceOverflow,
    TurnOverflow,
    Reuse { fence: u64, turn: u64 },
    Start { fence: u64, turn: u64 },
}

// Rule — The fence and the next turn must both fit even when replay retains an earlier turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_sequence_rule(last, previous, result)))]
pub fn first_message_sequence(last: u64, previous: Option<u64>) -> SequencePlan {
    let Some(fence) = last.checked_add(1) else {
        return SequencePlan::SequenceOverflow;
    };
    let Some(next) = fence.checked_add(1) else {
        return SequencePlan::TurnOverflow;
    };
    match previous {
        Some(turn) => SequencePlan::Reuse { fence, turn },
        None => SequencePlan::Start { fence, turn: next },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SendResult<'a> {
    PreWrite,
    Confirmed,
    Ambiguous(&'a str),
}

// Rule — A first-message prompt uses the original runtime coordinates and requires an admitted turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_prompt_rule(conversation, generation, admitted_turn, result)))]
pub fn first_message_prompt(
    conversation: &str,
    generation: u64,
    admitted_turn: Option<u64>,
) -> Option<(&str, u64, u64)> {
    match admitted_turn {
        Some(turn) => Some((conversation, generation, turn)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Settlement<'a> {
    Missing,
    Changed,
    AlreadyAccepted,
    AlreadyRecovering,
    AlreadyQueued,
    ConfirmWrite,
    Retry { reset_turn: bool },
    Recover(&'a str),
}

// Rule — A reply settles only the same payload and recovery generation. A pre-write failure clears only its own active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_settlement_rule(current, expected, work, send, result)))]
pub fn first_message_settlement<'a>(
    current: Option<Dispatch<'_>>,
    expected: Dispatch<'_>,
    work: (AgentStatus, Option<u64>),
    send: SendResult<'a>,
) -> Settlement<'a> {
    let Some(record) = current else {
        return Settlement::Missing;
    };
    if record.payload != expected.payload
        || record.recovery_generation != expected.recovery_generation
    {
        return Settlement::Changed;
    }
    match record.state {
        FirstMessageDelivery::Queued => Settlement::AlreadyQueued,
        FirstMessageDelivery::RecoveryRequired => Settlement::AlreadyRecovering,
        FirstMessageDelivery::WriteConfirmed
        | FirstMessageDelivery::ExecutionObserved
        | FirstMessageDelivery::Completed
        | FirstMessageDelivery::Failed => Settlement::AlreadyAccepted,
        FirstMessageDelivery::DispatchFenced => match send {
            SendResult::Confirmed => Settlement::ConfirmWrite,
            SendResult::Ambiguous(detail) => Settlement::Recover(detail),
            SendResult::PreWrite => Settlement::Retry {
                reset_turn: matches!(work.0, AgentStatus::Working)
                    && work.1 == record.turn_sequence,
            },
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TriggerFence {
    pub state: FirstMessageDelivery,
    pub sequence: u64,
    pub turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TriggerOperation {
    pub delivery: AgentOperationDelivery,
    pub sequence: u64,
    pub turn: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerProjection {
    Ignore,
    Conflict,
    ConfirmWrite,
    ObserveExecution,
    FailBeforeWrite,
    Recover,
    FailRuntimeLost,
}

// Rule — Project delivery only onto the same admitted first-message fence and turn, preserving completed or observed input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_delivery_rule(sequence, binding, first, operation, result)))]
pub fn trigger_delivery<B>(sequence: u64, binding: Option<&B>, first: TriggerFence, operation: Option<TriggerOperation>) -> TriggerProjection {
    if binding.is_none() || first.sequence != sequence
        || matches!(first.state, FirstMessageDelivery::Completed | FirstMessageDelivery::Failed | FirstMessageDelivery::ExecutionObserved)
    {
        return TriggerProjection::Ignore;
    }
    let Some(operation) = operation else {
        return TriggerProjection::Conflict;
    };
    if operation.sequence != sequence || first.turn != Some(operation.turn) {
        return TriggerProjection::Conflict;
    }
    match operation.delivery {
        AgentOperationDelivery::WriteConfirmed => TriggerProjection::ConfirmWrite,
        AgentOperationDelivery::ExecutionObserved => TriggerProjection::ObserveExecution,
        AgentOperationDelivery::PreWriteFailed => TriggerProjection::FailBeforeWrite,
        AgentOperationDelivery::RecoveryRequired => TriggerProjection::Recover,
        AgentOperationDelivery::RuntimeLost => TriggerProjection::FailRuntimeLost,
        AgentOperationDelivery::DispatchFenced => TriggerProjection::Ignore,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerDispatchFence<T> {
    pub first: T,
    pub turn_sequence: u64,
    pub operation_sequence: u64,
    pub claim_fence: u64,
}

// Rule — A Trigger fence retains the same first message, operation coordinates
// and claim fence; an absent retained operation or message cannot dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_first_fence_rule(operation, first, claim_fence, result)))]
pub fn trigger_first_fence<T>(
    operation: Option<(u64, u64)>,
    first: Option<T>,
    claim_fence: u64,
) -> Option<TriggerDispatchFence<T>> {
    let (Some((turn_sequence, operation_sequence)), Some(first)) = (operation, first) else {
        return None;
    };
    Some(TriggerDispatchFence {
        first,
        turn_sequence,
        operation_sequence,
        claim_fence,
    })
}

// Rule — Recover the original first message, or report the exact corruption when it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures abandoned_first_message_record_rule(retained, result)))]
pub fn abandoned_first_message_record<R>(retained: Option<R>) -> Result<R, &'static str> {
    match retained {
        Some(record) => Ok(record),
        None => Err("first message disappeared"),
    }
}
