use cma_operation_runner::fenced_timeout::image_update_rules::{original_stop, start_target, OriginalStop, StartTarget};
use vstd::prelude::*;

verus! {

pub fn replay_binds_the_original_permit<P, E>(read: Result<Option<P>, E>) {
    let ghost supplied = read;
    let plan = start_target(read);
    let ghost exact = match &plan {
        Ok(StartTarget::Replay(permit)) => supplied == Ok(Some(*permit)),
        Ok(StartTarget::ReadOriginalStop) => supplied == Ok(None),
        Err(error) => supplied == Err(*error),
    };
    let retained = start_target::<u64, u64>(Ok(Some(73)));
    let missing = start_target::<u64, u64>(Ok(None));
    let refused = start_target::<u64, u64>(Err(19));
    assert(retained matches Ok(StartTarget::Replay(73)));
    assert(exact && missing matches Ok(StartTarget::ReadOriginalStop)); // checks start_target_result with image_update_client::replay_binds_the_original_permit in fenced_timeout::image_update::boot_uses_the_retained_permit_or_confirms_original_stop
    assert(refused == Err(19));
}

pub fn an_unconfirmed_stop_has_no_direct_reservation<S, E>(read: Result<Option<S>, E>) {
    let ghost observed = read;
    let plan = original_stop(read);
    let ghost exact = match &plan {
        Ok(OriginalStop::ReserveTarget) => observed matches Ok(Some(_)),
        Ok(OriginalStop::SuspendThenReserve) => observed == Ok(None),
        Err(error) => observed == Err(*error),
    };
    let stopped = original_stop::<u64, u64>(Ok(Some(41)));
    let unconfirmed = original_stop::<u64, u64>(Ok(None));
    let refused = original_stop::<u64, u64>(Err(37));
    assert(stopped matches Ok(OriginalStop::ReserveTarget));
    assert(exact && unconfirmed matches Ok(OriginalStop::SuspendThenReserve)); // checks original_stop_result with image_update_client::an_unconfirmed_stop_has_no_direct_reservation in fenced_timeout::image_update::boot_uses_the_retained_permit_or_confirms_original_stop
    assert(refused == Err(37));
}

}
