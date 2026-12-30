use cma_operation_runner::fenced_timeout::PhaseBError;
use cma_operation_runner::fenced_timeout::image_update_rules::{anchor_after_attempt, anchor_budget_ms, anchor_park_source, park_decision, AnchorNext, AnchorPark, ParkDecision, original_stop, start_target, target_stop, OriginalStop, StartTarget, TargetStop};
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


pub fn only_the_closed_launch_can_stop_the_target<P, E>(
    closed: Option<P>,
    original: Result<(), E>,
) {
    let ghost observed = original;
    let ghost permit = closed;
    let plan = target_stop(closed, original);
    let ghost exact = match &plan {
        TargetStop::StopTarget { closed_launch } => observed is Err && permit == Some(*closed_launch),
        TargetStop::OriginalAlreadyStopped { closed_launch } => observed is Ok && permit == *closed_launch,
        TargetStop::StopOriginal => observed is Err && permit is None,
    };
    let closed_target = target_stop(Some(73u64), Err(19u64));
    let unknown_target = target_stop(None::<u64>, Err(19u64));
    let still_keep_the_closed_launch = target_stop(Some(73u64), Ok::<(), u64>(()));
    assert(exact && closed_target matches TargetStop::StopTarget { closed_launch: 73 }); // checks target_stop_result with image_update_client::only_the_closed_launch_can_stop_the_target in fenced_timeout::image_update::target_finality_follows_the_launch_closure_and_source_stop
    assert(unknown_target is StopOriginal);
    assert(still_keep_the_closed_launch matches TargetStop::OriginalAlreadyStopped { closed_launch: Some(73) });
}


pub fn only_a_representable_positive_interval_opens_the_anchor(deadline: i64, now: i64) {
    let remaining = anchor_budget_ms(deadline, now);
    let maximum = anchor_budget_ms(i64::MAX, 0);
    let overflow = anchor_budget_ms(i64::MAX, -1);
    let equal = anchor_budget_ms(7, 7);
    let before = anchor_budget_ms(7, 6);
    assert((remaining is Some <==> (0 < deadline as int - now as int && deadline as int - now as int <= i64::MAX as int)) && maximum == Some(i64::MAX as u64) && overflow is None); // checks anchor_budget_result with image_update_client::only_a_representable_positive_interval_opens_the_anchor in fenced_timeout::image_update::anchor_budget_matches_the_existing_signed_subtraction
    assert(equal is None && before == Some(1));
    assert(remaining matches Some(ms) ==> ms as int == deadline as int - now as int);
}

pub fn custody_and_unverified_receipts_do_not_consult_the_clock<R, Delay, Wake>(
    attempt: Option<Result<R, PhaseBError<Delay, Wake>>>,
) {
    let ghost supplied = attempt;
    let next = anchor_after_attempt(attempt);
    let ghost exact = match &next {
        AnchorNext::PublishReopen(receipt) => supplied == Some(Ok(*receipt)),
        AnchorNext::Yield => supplied matches Some(Err(PhaseBError::CustodyLost)),
        AnchorNext::RetainedRuntimeUnverified =>
            supplied matches Some(Err(PhaseBError::RetainedRuntimeUnverified)),
        AnchorNext::ReadServerTime => match supplied {
            None => true,
            Some(Err(error)) => !(error is CustodyLost || error is RetainedRuntimeUnverified),
            _ => false,
        },
    };
    let lost = anchor_after_attempt::<u64, u64, u64>(Some(Err(PhaseBError::CustodyLost)));
    let timed_out = anchor_after_attempt::<u64, u64, u64>(None);
    let failed = anchor_after_attempt::<u64, u64, u64>(Some(Err(PhaseBError::RetainedRuntimeUnverified)));
    let success = anchor_after_attempt::<u64, u64, u64>(Some(Ok(73)));
    assert(exact && lost is Yield && timed_out is ReadServerTime); // checks anchor_attempt_result with image_update_client::custody_and_unverified_receipts_do_not_consult_the_clock in fenced_timeout::image_update::custody_loss_and_unverified_runtime_skip_the_clock
    assert(failed is RetainedRuntimeUnverified && success matches AnchorNext::PublishReopen(73));
}


pub fn closed_launch_never_overrides_custody<P, Delay, Wake>(
    observed: Result<(), PhaseBError<Delay, Wake>>,
    original: Option<u64>,
    source: u64,
    closed: Option<P>,
) {
    let ghost reply = observed;
    let ghost launch = closed;
    let plan = anchor_park_source(observed, original, source, closed);
    let stale = anchor_park_source::<u64, u64, u64>(Err(PhaseBError::CustodyLost), Some(2), 2, Some(47));
    let other = anchor_park_source::<u64, u64, u64>(Err(PhaseBError::Fatal), Some(2), 2, Some(47));
    let unavailable = anchor_park_source::<u64, u64, u64>(Err(PhaseBError::RetryAfter(19)), Some(2), 2, None);
    let original_stopped = anchor_park_source::<u64, u64, u64>(Ok(()), Some(2), 2, None);
    let successor_stopped = anchor_park_source::<u64, u64, u64>(Ok(()), Some(2), 3, None);
    let missing_original_generation = anchor_park_source::<u64, u64, u64>(Ok(()), None, 2, None);
    assert((plan is SuspendAnchor ==> ((reply matches Err(error) && !(error is CustodyLost)) && launch is Some)) && (stale matches AnchorPark::Refuse(PhaseBError::CustodyLost))); // checks anchor_park_result with image_update_client::closed_launch_never_overrides_custody in fenced_timeout::image_update::closed_anchor_launch_never_authorizes_a_stale_writer
    assert(other is SuspendAnchor && unavailable matches AnchorPark::Refuse(PhaseBError::RetryAfter(19)));
    assert((plan is KeepOriginal <==> reply is Ok && original == Some(source)) && original_stopped is KeepOriginal);
    assert(successor_stopped is ParkSource && missing_original_generation is ParkSource);
}


pub fn displaced_reservation_cannot_reach_park<P, E>(observed: P, result: Result<bool, E>) {
    let ghost predecessor = observed;
    let ghost reread = result;
    let decision = park_decision(observed, result);
    let ghost exact = match &decision {
        ParkDecision::Park(retained) => reread == Ok(true) && *retained == predecessor,
        ParkDecision::Yield => reread == Ok(false),
        ParkDecision::Refuse(error) => reread == Err(*error),
    };
    let displaced = park_decision::<u64, u64>(17, Ok(false));
    let current = park_decision::<u64, u64>(17, Ok(true));
    let failed = park_decision(17u64, Err(41u64));
    assert(exact && displaced is Yield); // checks park_decision_result with image_update_client::displaced_reservation_cannot_reach_park in fenced_timeout::image_update::park_rechecks_reservation_before_mutating_the_provider
    assert(current matches ParkDecision::Park(17) && failed matches ParkDecision::Refuse(41));
}

}
