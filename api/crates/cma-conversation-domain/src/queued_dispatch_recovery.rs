//! Recovery of a queued message whose dispatch was never settled.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_dispatch_recovery_spec.rs");

/// The first queued message with the requested sequence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueuedDispatch<'a> {
    /// Every earlier message in the queue is delivered.
    pub first_unsettled: bool,
    pub fenced: bool,
    pub payload_sha256: &'a str,
    pub fenced_at: Option<&'a str>,
}

/// The Agent operation that may have dispatched the message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DispatchOperation<'a> {
    /// The operation is fenced and its turn is the Agent's active turn.
    pub fenced: bool,
    pub in_active_turn: bool,
    /// The payload of a sent message, and nothing for any other intent.
    pub payload_sha256: Option<&'a str>,
    pub fenced_at: &'a str,
    /// The fence time in seconds, when the stored time is valid.
    pub fenced_seconds: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuedDispatchRecovery {
    Absent,
    Conflict,
    InvalidFence,
    InvalidObservation,
    Recover,
}

// Rule — Recover only the first unsettled message that this fenced operation of the active turn dispatched, with the same payload and fence time, once the grace has passed.
#[cfg_attr(verus_keep_ghost, verus_spec(recovery => ensures queued_dispatch_recovery_rule(working, message, operation, observed_seconds, grace_seconds, recovery)))]
pub fn queued_dispatch_recovery(
    working: bool,
    message: Option<QueuedDispatch<'_>>,
    operation: Option<DispatchOperation<'_>>,
    observed_seconds: Option<u64>,
    grace_seconds: u64,
) -> QueuedDispatchRecovery {
    let Some(message) = message else {
        return QueuedDispatchRecovery::Absent;
    };
    let Some(operation) = operation else {
        return QueuedDispatchRecovery::Conflict;
    };
    let Some(fenced) = operation.fenced_seconds else {
        return QueuedDispatchRecovery::InvalidFence;
    };
    let Some(observed) = observed_seconds else {
        return QueuedDispatchRecovery::InvalidObservation;
    };
    let (Some(stamp), Some(payload)) = (message.fenced_at, operation.payload_sha256) else {
        return QueuedDispatchRecovery::Conflict;
    };
    if working
        && operation.in_active_turn
        && operation.fenced
        && message.fenced
        && message.first_unsettled
        && stamp == operation.fenced_at
        && payload == message.payload_sha256
        && observed >= fenced
        && observed - fenced >= grace_seconds
    {
        QueuedDispatchRecovery::Recover
    } else {
        QueuedDispatchRecovery::Conflict
    }
}
