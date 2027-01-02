//! Order the existing delivery events before the guarded conversation commit.

use super::turn_delivery_rules::TurnPreWriteRollback;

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
