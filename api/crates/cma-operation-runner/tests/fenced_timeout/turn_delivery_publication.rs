use cma_operation_runner::fenced_timeout::turn_delivery_publication::{
    turn_delivery_events, TurnDeliveryEvent,
};
use cma_operation_runner::fenced_timeout::turn_delivery_rules::TurnPreWriteRollback;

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
