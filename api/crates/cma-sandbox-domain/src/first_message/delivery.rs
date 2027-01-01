//! Decide each delivery step of the first message from its stored position.

use crate::first_message_shape::FirstMessageDelivery;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delivery_spec.rs");

/// What the stored first message shows before its next step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeliveryPosition {
    pub state: FirstMessageDelivery,
    /// An accepted Trigger command owns this message.
    pub command_bound: bool,
    pub attempt: u32,
    pub recovery_generation: u32,
    pub turn_sequence: Option<u64>,
}

/// The turn and the two fences that one dispatch records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DispatchFence {
    pub turn_sequence: u64,
    pub fence_sequence: u64,
    pub dispatch_generation: u64,
}

/// What a confirmed write does to an earlier recorded failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureEvidence {
    Keep,
    Clear,
}

/// A step that depends only on the stored delivery state.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryStep {
    ObserveExecution,
    Complete,
    Fail,
    RequireRecovery,
}

// Rule — Only a queued message gets its next attempt, for its own turn and with positive fences. A Trigger command dispatches its message once.
#[cfg_attr(verus_keep_ghost, verus_spec(attempt => ensures dispatch_attempt_rule(position, fence, attempt)))]
pub fn dispatch_attempt(
    position: DeliveryPosition,
    fence: DispatchFence,
) -> Result<u32, SandboxModelError> {
    let same_turn = match position.turn_sequence {
        Some(turn) => turn == fence.turn_sequence,
        None => true,
    };
    if !matches!(position.state, FirstMessageDelivery::Queued)
        || (position.command_bound && (position.attempt != 0 || position.recovery_generation != 0))
        || fence.turn_sequence == 0
        || fence.fence_sequence == 0
        || fence.dispatch_generation == 0
        || !same_turn
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation.first_message.dispatch_fence",
        });
    }
    match position.attempt.checked_add(1) {
        Some(attempt) => Ok(attempt),
        None => Err(SandboxModelError::InvalidValue {
            field: "first_message.attempt",
        }),
    }
}

// Rule — A write is confirmed after its dispatch. Only a Trigger command can also confirm it during recovery, which clears the recorded failure.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures write_confirmation_rule(state, command_bound, evidence)))]
pub fn write_confirmation(
    state: FirstMessageDelivery,
    command_bound: bool,
) -> Result<FailureEvidence, SandboxModelError> {
    match state {
        FirstMessageDelivery::DispatchFenced => Ok(FailureEvidence::Keep),
        FirstMessageDelivery::RecoveryRequired if command_bound => Ok(FailureEvidence::Clear),
        _ => Err(SandboxModelError::InvalidValue {
            field: "agent.conversation.first_message.state",
        }),
    }
}

// Rule — Execution, completion, failure and recovery follow only from a dispatched message that has not ended.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures delivery_progress_rule(state, step, next)))]
pub fn delivery_progress(
    state: FirstMessageDelivery,
    step: DeliveryStep,
) -> Result<FirstMessageDelivery, SandboxModelError> {
    use FirstMessageDelivery::{
        Completed, DispatchFenced, ExecutionObserved, Failed, RecoveryRequired, WriteConfirmed,
    };

    let (allowed, next, field) = match step {
        DeliveryStep::ObserveExecution => (
            matches!(state, DispatchFenced | WriteConfirmed | RecoveryRequired),
            ExecutionObserved,
            "agent.conversation.first_message.execution",
        ),
        DeliveryStep::Complete => (
            matches!(
                state,
                DispatchFenced | WriteConfirmed | ExecutionObserved | RecoveryRequired
            ),
            Completed,
            "agent.conversation.first_message.completion",
        ),
        DeliveryStep::Fail => (
            matches!(
                state,
                DispatchFenced | WriteConfirmed | ExecutionObserved | RecoveryRequired
            ),
            Failed,
            "agent.conversation.first_message.failure",
        ),
        DeliveryStep::RequireRecovery => (
            matches!(state, DispatchFenced | WriteConfirmed),
            RecoveryRequired,
            "agent.conversation.first_message.recovery",
        ),
    };
    if allowed {
        Ok(next)
    } else {
        Err(SandboxModelError::InvalidValue { field })
    }
}

// Rule — Only a dispatched message without a Trigger command returns to the queue when its write never happened.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures pre_write_retry_rule(state, command_bound, retry)))]
pub fn pre_write_retry(
    state: FirstMessageDelivery,
    command_bound: bool,
) -> Result<(), SandboxModelError> {
    if command_bound {
        return Err(SandboxModelError::InvalidValue {
            field: "first_message.common_retry",
        });
    }
    if !matches!(state, FirstMessageDelivery::DispatchFenced) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation.first_message.state",
        });
    }
    Ok(())
}

// Rule — The owner requeues a message in recovery only for its exact payload and after accepting a possible second execution. Each approval gets the next generation.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures recovery_authorization_rule(position, stored_payload, named_payload, duplicate_acknowledged, generation)))]
pub fn recovery_authorization(
    position: DeliveryPosition,
    stored_payload: &str,
    named_payload: &str,
    duplicate_acknowledged: bool,
) -> Result<u32, SandboxModelError> {
    if !matches!(position.state, FirstMessageDelivery::RecoveryRequired)
        || position.command_bound
        || named_payload != stored_payload
        || !duplicate_acknowledged
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation.first_message.recovery_authorization",
        });
    }
    match position.recovery_generation.checked_add(1) {
        Some(generation) => Ok(generation),
        None => Err(SandboxModelError::InvalidValue {
            field: "first_message.recovery_generation",
        }),
    }
}

// Rule — A completed or failed message has ended. Every other message can still change.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures delivery_ended_rule(state, ended)))]
pub const fn delivery_ended(state: FirstMessageDelivery) -> bool {
    matches!(
        state,
        FirstMessageDelivery::Completed | FirstMessageDelivery::Failed
    )
}

// Rule — An ended Trigger command fails its message only while that message is queued and was never attempted.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures undispatched_failure_rule(position, admitted)))]
pub fn undispatched_failure(position: DeliveryPosition) -> Result<(), SandboxModelError> {
    if !position.command_bound
        || !matches!(position.state, FirstMessageDelivery::Queued)
        || position.attempt != 0
    {
        return Err(SandboxModelError::InvalidValue {
            field: "first_message.common_failure",
        });
    }
    Ok(())
}
