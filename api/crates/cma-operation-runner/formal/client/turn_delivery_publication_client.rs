use cma_operation_runner::fenced_timeout::turn_delivery_publication::*;
use cma_operation_runner::fenced_timeout::turn_delivery_rules::TurnPreWriteRollback;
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

} // verus!
