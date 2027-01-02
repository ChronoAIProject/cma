//! Keep receiver acquisition and guarded send choices at their observed boundaries.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_composition_rules_spec.rs");

/// Each observation in confirming the receiver for the admitted operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverConfirmationObservation<C, R, E> {
    Prepared(bool),
    Committed {
        prepared: bool,
        observed: Result<Option<C>, E>,
    },
    Initial {
        committed: C,
        observed: Result<Option<R>, E>,
    },
    Fresh {
        committed: C,
        observed: Result<Option<R>, E>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverConfirmationPlan<C, R, E> {
    ReadPrepared,
    ReadOrdinary,
    ReadInitial(C),
    ReadFresh(C),
    Confirmed(R, C),
    Absent,
    Failed(E),
}

/// Rule — A prepared acquisition rereads its special grant and bypasses the initial cache. An ordinary acquisition reads the cache once, then the fresh receiver only on absence. Retain the exact committed context and error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_confirmation_plan_result(observed, result)))]
pub fn receiver_confirmation_plan<C, R, E>(
    observed: ReceiverConfirmationObservation<C, R, E>,
) -> ReceiverConfirmationPlan<C, R, E> {
    use ReceiverConfirmationObservation as Observation;
    use ReceiverConfirmationPlan as Plan;
    match observed {
        Observation::Prepared(true) => Plan::ReadPrepared,
        Observation::Prepared(false) => Plan::ReadOrdinary,
        Observation::Committed {
            prepared,
            observed: Ok(Some(committed)),
        } => {
            if prepared {
                Plan::ReadFresh(committed)
            } else {
                Plan::ReadInitial(committed)
            }
        }
        Observation::Committed {
            observed: Err(error),
            ..
        }
        | Observation::Initial {
            observed: Err(error),
            ..
        }
        | Observation::Fresh {
            observed: Err(error),
            ..
        } => Plan::Failed(error),
        Observation::Committed {
            observed: Ok(None), ..
        }
        | Observation::Fresh {
            observed: Ok(None), ..
        } => Plan::Absent,
        Observation::Initial {
            committed,
            observed: Ok(None),
        } => Plan::ReadFresh(committed),
        Observation::Initial {
            committed,
            observed: Ok(Some(receiver)),
        }
        | Observation::Fresh {
            committed,
            observed: Ok(Some(receiver)),
        } => Plan::Confirmed(receiver, committed),
    }
}

/// The scope and confirmed receiver actually observed before the guarded effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ScopedReceiverObservation<S, R, E> {
    Scope(Option<S>),
    Prepared {
        scope: S,
        prepared: bool,
    },
    Confirmed {
        scope: S,
        prepared: bool,
        observed: Result<Option<R>, E>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ScopedReceiverPlan<S, R, E> {
    ReadPrepared(S),
    Confirm { scope: S, bind_placement: bool },
    Send { scope: S, receiver: R, arm: bool },
    Absent,
    Failed(E),
}

/// Rule — An absent scope never asks for authority. The prepared path binds placement before confirmation and arms its exact confirmed reply before the guarded send. Errors and absent replies never send.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_receiver_plan_result(observed, result)))]
pub fn scoped_receiver_plan<S, R, E>(
    observed: ScopedReceiverObservation<S, R, E>,
) -> ScopedReceiverPlan<S, R, E> {
    use ScopedReceiverObservation as Observation;
    use ScopedReceiverPlan as Plan;
    match observed {
        Observation::Scope(Some(scope)) => Plan::ReadPrepared(scope),
        Observation::Scope(None) => Plan::Absent,
        Observation::Prepared { scope, prepared } => Plan::Confirm {
            scope,
            bind_placement: prepared,
        },
        Observation::Confirmed {
            scope,
            prepared,
            observed: Ok(Some(receiver)),
        } => Plan::Send {
            scope,
            receiver,
            arm: prepared,
        },
        Observation::Confirmed {
            observed: Ok(None), ..
        } => Plan::Absent,
        Observation::Confirmed {
            observed: Err(error),
            ..
        } => Plan::Failed(error),
    }
}
