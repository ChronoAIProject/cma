use cma_operation_runner::agent_ownership::OwnershipError;
use cma_operation_runner::manager_renewal::{
    membership_stream_action, receiver_housekeeping_ends, renewal_failure_effects,
    renewal_refresh_receipt, renewal_refresh_view, renewal_stop, MembershipStreamAction, MembershipStreamEvidence, RenewalRefreshReceipt,
};
use vstd::prelude::*;

verus! {

pub fn check_membership_stream_action<Stream, Event, Error>(
    evidence: MembershipStreamEvidence<Stream, Event, Error>,
) {
    let end = membership_stream_action(MembershipStreamEvidence::<u8, u8, u8>::Read(Ok(None)));
    let stopped = membership_stream_action(MembershipStreamEvidence::<u8, u8, u8>::Stopped);
    let changed = membership_stream_action(MembershipStreamEvidence::<u8, u8, u8>::Read(Ok(Some(2))));
    let opened = membership_stream_action(MembershipStreamEvidence::<u8, u8, u8>::Opened(Ok(7)));
    assert(end == MembershipStreamAction::RetryAfterMs(1_000) && stopped is Stop && changed is Refresh && opened == MembershipStreamAction::Poll(7)); // checks membership_stream_action_result with check_membership_stream_action in manager_renewal::membership_stream_routes_every_observation
    let ghost original = evidence;
    let actual = membership_stream_action(evidence);
    assert(actual matches MembershipStreamAction::Poll(stream) ==>
        original == MembershipStreamEvidence::Opened(Ok(stream)));
}

pub fn check_renewal_stop() {
    let drained = renewal_stop("membership_view", true);
    assert(drained is Ok); // checks renewal_stop_result with check_renewal_stop in manager_renewal::renewal_stop_rejects_stopped_serving_membership
    let serving = renewal_stop("lifecycle_renewal", false);
    assert(serving matches Err(failure) && failure.phase@ == "lifecycle_renewal"@
        && failure.error is Stale);
}

pub fn check_renewal_failure_effects() {
    let failure = renewal_failure_effects(&OwnershipError::Stale, false);
    assert(failure.1); // checks renewal_failure_effects_result with check_renewal_failure_effects in manager_renewal::renewal_failure_keeps_labels_and_suppresses_signal_during_drain
    assert(failure.0@ == "stale"@);
    let draining = renewal_failure_effects(&OwnershipError::IncompatibleProtocol, true);
    assert(!draining.1 && draining.0@ == "incompatible_protocol"@);
    let invalid = renewal_failure_effects(&OwnershipError::Invalid("invalid".to_string()), false);
    let unavailable = renewal_failure_effects(&OwnershipError::Unavailable("offline".to_string()), true);
    assert(invalid.0@ == "invalid"@ && unavailable.0@ == "unavailable"@);
}

pub fn check_renewal_refresh_receipt() {
    let stale = renewal_refresh_receipt(Err(OwnershipError::Stale));
    assert(stale is ObserveDrain); // checks renewal_refresh_receipt_result with check_renewal_refresh_receipt in manager_renewal::renewal_refresh_samples_only_the_selected_evidence
    let reached = renewal_refresh_receipt(Ok(()));
    let unavailable = renewal_refresh_receipt(Err(OwnershipError::Unavailable("offline".to_string())));
    let failed = renewal_refresh_receipt(Err(OwnershipError::Invalid("unexpected".to_string())));
    assert(reached is ObserveView && unavailable is Unavailable);
    assert(failed matches RenewalRefreshReceipt::Failed(OwnershipError::Invalid(detail))
        && detail@ == "unexpected"@);
}

pub fn check_renewal_refresh_view() {
    let confirmed = renewal_refresh_view(true);
    assert(confirmed is Confirmed); // checks renewal_refresh_view_result with check_renewal_refresh_view in manager_renewal::renewal_refresh_keeps_the_observed_view_state
    let unconfirmed = renewal_refresh_view(false);
    assert(unconfirmed is Unconfirmed);
}

pub fn check_receiver_housekeeping(open: bool, draining: bool) {
    let serving = receiver_housekeeping_ends(true, false);
    assert(!serving); // checks receiver_housekeeping_result with check_receiver_housekeeping in manager_renewal::receiver_housekeeping_ends_with_its_renewal_or_the_drain
    let closed = receiver_housekeeping_ends(false, false);
    let drained = receiver_housekeeping_ends(true, true);
    assert(closed && drained);
    let actual = receiver_housekeeping_ends(open, draining);
    assert(!actual ==> open && !draining);
}

}
