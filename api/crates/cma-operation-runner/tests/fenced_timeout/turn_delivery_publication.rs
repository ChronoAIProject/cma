use cma_operation_runner::fenced_timeout::turn_delivery_publication::{
    turn_delivery_events, turn_trigger_log, turn_trigger_projection, TurnDeliveryEvent,
    TurnTriggerFirstMessage, TurnTriggerOperation, TurnTriggerProjection, TurnTriggerState,
};
use cma_operation_runner::fenced_timeout::turn_delivery_rules::{
    TurnDeliveryState, TurnPreWriteRollback,
};

#[test]
fn operation_and_rollback_precede_trigger_projection() {
    use TurnDeliveryEvent::{Operation, Rollback, Trigger};
    use TurnPreWriteRollback::{DeferredSource, Original, Skip};

    for (evidence, middle) in [
        (Skip, None),
        (Original, Some(Rollback(Original))),
        (DeferredSource, Some(Rollback(DeferredSource))),
    ] {
        assert_eq!(
            turn_delivery_events(evidence),
            [Some(Operation), middle, Some(Trigger)],
        );
    }
}

#[test]
fn trigger_projection_checks_the_retained_operation_and_turn() {
    let first = TurnTriggerFirstMessage {
        common_binding: true,
        fence: 7,
        state: TurnTriggerState::Fenced,
        turn: Some(10),
    };
    let operation = TurnTriggerOperation {
        sequence: 7,
        turn: 10,
        state: TurnDeliveryState::Confirmed,
    };
    use TurnTriggerProjection::{Conflict, Skip};

    assert_eq!(turn_trigger_projection(7, None, Some(operation)), Skip);
    for first in [
        TurnTriggerFirstMessage {
            common_binding: false,
            ..first
        },
        TurnTriggerFirstMessage { fence: 6, ..first },
        TurnTriggerFirstMessage {
            state: TurnTriggerState::Observed,
            ..first
        },
        TurnTriggerFirstMessage {
            state: TurnTriggerState::Completed,
            ..first
        },
        TurnTriggerFirstMessage {
            state: TurnTriggerState::Failed,
            ..first
        },
    ] {
        assert_eq!(turn_trigger_projection(7, Some(first), None), Skip);
    }
    assert_eq!(turn_trigger_projection(7, Some(first), None), Conflict);
    for operation in [
        TurnTriggerOperation {
            sequence: 6,
            ..operation
        },
        TurnTriggerOperation {
            turn: 11,
            ..operation
        },
    ] {
        assert_eq!(
            turn_trigger_projection(7, Some(first), Some(operation)),
            Conflict
        );
    }
    for (state, action) in [
        (TurnDeliveryState::Fenced, Skip),
        (
            TurnDeliveryState::Confirmed,
            TurnTriggerProjection::ConfirmWrite,
        ),
        (
            TurnDeliveryState::Observed,
            TurnTriggerProjection::ObserveExecution,
        ),
        (
            TurnDeliveryState::PreWriteFailed,
            TurnTriggerProjection::FailBeforeWrite,
        ),
        (
            TurnDeliveryState::RecoveryRequired,
            TurnTriggerProjection::Recover,
        ),
        (
            TurnDeliveryState::RuntimeLost,
            TurnTriggerProjection::FailRuntimeLost,
        ),
    ] {
        assert_eq!(
            turn_trigger_projection(
                7,
                Some(first),
                Some(TurnTriggerOperation { state, ..operation })
            ),
            action,
        );
    }
}

#[test]
fn trigger_logs_only_an_actual_delivery_change() {
    assert!(!turn_trigger_log(
        TurnTriggerState::Fenced,
        TurnTriggerState::Fenced
    ));
    assert!(turn_trigger_log(
        TurnTriggerState::Fenced,
        TurnTriggerState::Confirmed
    ));
    assert!(turn_trigger_log(
        TurnTriggerState::Confirmed,
        TurnTriggerState::RecoveryRequired
    ));
}
