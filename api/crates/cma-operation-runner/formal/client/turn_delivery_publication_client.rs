use cma_operation_runner::fenced_timeout::turn_delivery_publication::*;
use cma_operation_runner::fenced_timeout::turn_delivery_rules::{TurnDeliveryState, TurnPreWriteRollback};
use vstd::prelude::*;

verus! {

pub fn check_turn_delivery_events() {
    let success = turn_delivery_events(TurnPreWriteRollback::Skip);
    let refusal = turn_delivery_events(TurnPreWriteRollback::Original);
    let deferred = turn_delivery_events(TurnPreWriteRollback::DeferredSource);
    let ghost exact = success@[0] == Some(TurnDeliveryEvent::Operation)
        && success@[1] is None && success@[2] == Some(TurnDeliveryEvent::Trigger)
        && refusal@[0] == Some(TurnDeliveryEvent::Operation)
        && refusal@[1] == Some(TurnDeliveryEvent::Rollback(TurnPreWriteRollback::Original))
        && refusal@[2] == Some(TurnDeliveryEvent::Trigger)
        && deferred@[0] == Some(TurnDeliveryEvent::Operation)
        && deferred@[1] == Some(TurnDeliveryEvent::Rollback(TurnPreWriteRollback::DeferredSource))
        && deferred@[2] == Some(TurnDeliveryEvent::Trigger);
    assert(exact); // checks turn_delivery_events_result with turn_delivery_publication_client::check_turn_delivery_events in fenced_timeout::turn_delivery_publication::operation_and_rollback_precede_trigger_projection
}

pub fn check_turn_trigger_projection() {
    let first = TurnTriggerFirstMessage {
        common_binding: true, fence: 7, state: TurnTriggerState::Fenced, turn: Some(10),
    };
    let operation = TurnTriggerOperation { sequence: 7, turn: 10, state: TurnDeliveryState::Confirmed };
    let absent = turn_trigger_projection(7, None, Some(operation));
    let terminal = turn_trigger_projection(7, Some(TurnTriggerFirstMessage { state: TurnTriggerState::Observed, ..first }), None);
    let missing = turn_trigger_projection(7, Some(first), None);
    let different = turn_trigger_projection(7, Some(first), Some(TurnTriggerOperation { turn: 11, ..operation }));
    let confirmed = turn_trigger_projection(7, Some(first), Some(operation));
    let ready = turn_trigger_projection(7, Some(first), Some(TurnTriggerOperation { state: TurnDeliveryState::Fenced, ..operation }));
    let failed = turn_trigger_projection(7, Some(first), Some(TurnTriggerOperation { state: TurnDeliveryState::RuntimeLost, ..operation }));
    let ghost exact = absent is Skip && terminal is Skip && missing is Conflict && different is Conflict
        && confirmed is ConfirmWrite && ready is Skip && failed is FailRuntimeLost;
    assert(exact); // checks turn_trigger_projection_result with turn_delivery_publication_client::check_turn_trigger_projection in fenced_timeout::turn_delivery_publication::trigger_projection_checks_the_retained_operation_and_turn
}

pub fn check_turn_trigger_log() {
    let unchanged = turn_trigger_log(TurnTriggerState::Fenced, TurnTriggerState::Fenced);
    let changed = turn_trigger_log(TurnTriggerState::Fenced, TurnTriggerState::Confirmed);
    assert(!unchanged && changed); // checks turn_trigger_log_result with turn_delivery_publication_client::check_turn_trigger_log in fenced_timeout::turn_delivery_publication::trigger_logs_only_an_actual_delivery_change
}

} // verus!
