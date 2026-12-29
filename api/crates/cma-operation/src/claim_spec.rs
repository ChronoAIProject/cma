verus! {

/// All three probe outcomes for a stored snapshot.
pub open spec fn probe_result(presence: Presence, result: Probe) -> bool {
    let start = !presence.operation_present && presence.first_claim
        && presence.binding_matches is None;
    let decode = presence.operation_present
        && (presence.binding_matches is None || presence.binding_matches == Some(true));
    (result is Start <==> start)
        && (result is Decode <==> decode)
        && (result is Decline <==> !start && !decode)
}

/// An expired lease admits either member; a live lease may only be resumed
/// under the same-holder policy. Unexpected operation kinds never claim.
pub open spec fn select_result(
    incumbent: Incumbent, now_ms: i64, policy: LivePolicy, result: Action,
) -> bool {
    let expired = incumbent.lease_until_ms <= now_ms;
    let resume = incumbent.expected_kind && !expired
        && incumbent.same_holder && policy is ResumeSame;
    let reacquire = incumbent.expected_kind && expired && incumbent.same_holder;
    let transfer = incumbent.expected_kind && expired && !incumbent.same_holder;
    (result is Resume <==> resume)
        && (result is Reacquire <==> reacquire)
        && (result is Transfer <==> transfer)
        && (result is Decline <==> !resume && !reacquire && !transfer)
}

}
