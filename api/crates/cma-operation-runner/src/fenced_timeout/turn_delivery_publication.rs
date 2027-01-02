//! Order the existing delivery events before the guarded conversation commit.

use super::turn_delivery_rules::{TurnDeliveryState, TurnPreWriteRollback};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_delivery_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDeliveryEvent {
    Operation,
    Rollback(TurnPreWriteRollback),
    Trigger,
}

// Rule — The operation event precedes rollback, if selected, and the Trigger projection always comes last.
#[cfg_attr(verus_keep_ghost, verus_spec(events =>
    ensures turn_delivery_events_result(rollback, events),
))]
pub fn turn_delivery_events(rollback: TurnPreWriteRollback) -> [Option<TurnDeliveryEvent>; 3] {
    let restore = match rollback {
        TurnPreWriteRollback::Skip => None,
        TurnPreWriteRollback::Original | TurnPreWriteRollback::DeferredSource => {
            Some(TurnDeliveryEvent::Rollback(rollback))
        }
    };
    [
        Some(TurnDeliveryEvent::Operation),
        restore,
        Some(TurnDeliveryEvent::Trigger),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnTriggerState {
    Queued,
    Fenced,
    Confirmed,
    Observed,
    Completed,
    Failed,
    RecoveryRequired,
}

/// The actual first-message fields that decide whether Trigger delivery can advance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnTriggerFirstMessage {
    pub common_binding: bool,
    pub fence: u64,
    pub state: TurnTriggerState,
    pub turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnTriggerOperation {
    pub sequence: u64,
    pub turn: u64,
    pub state: TurnDeliveryState,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnTriggerProjection {
    Skip,
    Conflict,
    ConfirmWrite,
    ObserveExecution,
    FailBeforeWrite,
    Recover,
    FailRuntimeLost,
}

// Rule — Skip an ineligible first message before checking the exact operation and turn. Only matching evidence selects a Trigger transition.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures turn_trigger_projection_result(sequence, first, operation, action),
))]
pub fn turn_trigger_projection(
    sequence: u64,
    first: Option<TurnTriggerFirstMessage>,
    operation: Option<TurnTriggerOperation>,
) -> TurnTriggerProjection {
    let Some(first) = first else {
        return TurnTriggerProjection::Skip;
    };
    if !first.common_binding
        || first.fence != sequence
        || matches!(first.state, TurnTriggerState::Completed | TurnTriggerState::Failed | TurnTriggerState::Observed)
    {
        return TurnTriggerProjection::Skip;
    }
    let Some(operation) = operation else {
        return TurnTriggerProjection::Conflict;
    };
    if operation.sequence != sequence || first.turn != Some(operation.turn) {
        return TurnTriggerProjection::Conflict;
    }
    match operation.state {
        TurnDeliveryState::Fenced => TurnTriggerProjection::Skip,
        TurnDeliveryState::Confirmed => TurnTriggerProjection::ConfirmWrite,
        TurnDeliveryState::Observed => TurnTriggerProjection::ObserveExecution,
        TurnDeliveryState::PreWriteFailed => TurnTriggerProjection::FailBeforeWrite,
        TurnDeliveryState::RecoveryRequired => TurnTriggerProjection::Recover,
        TurnDeliveryState::RuntimeLost => TurnTriggerProjection::FailRuntimeLost,
    }
}

// Rule — Append a Trigger change event precisely when a successful transition changes the delivery state.
#[cfg_attr(verus_keep_ghost, verus_spec(append =>
    ensures turn_trigger_log_result(previous, current, append),
))]
pub fn turn_trigger_log(previous: TurnTriggerState, current: TurnTriggerState) -> bool {
    use TurnTriggerState::*;
    !matches!(
        (previous, current),
        (Queued, Queued)
            | (Fenced, Fenced)
            | (Confirmed, Confirmed)
            | (Observed, Observed)
            | (Completed, Completed)
            | (Failed, Failed)
            | (RecoveryRequired, RecoveryRequired),
    )
}
