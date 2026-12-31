verus! {

pub open spec fn prepared_ready_claim_step_rule<T>(
    proof: PreparedReadyAge, now: u64, lease_until: Option<u64>,
    receiver: PreparedReceiverObservation<T>, result: PreparedReadyClaimStep<T>,
) -> bool {
    let available = !(proof is Refuse) && (lease_until matches Some(until) && until <= now);
    &&& (result is RefuseProof) <==> proof is Refuse
    &&& (result is ReadLease) <==> !(proof is Refuse) && lease_until is None
    &&& (result is Busy) <==> !(proof is Refuse) && (lease_until matches Some(until) && until > now)
    &&& (result is ReadReceiver) <==> available && receiver is Unread
    &&& (result is RefuseReceiver) <==> available && receiver is Missing
    &&& (result is Refresh) <==> available && proof is Refresh && receiver is Held
    &&& (result is Claim) <==> available && proof is Fresh && receiver is Held
    &&& (result matches PreparedReadyClaimStep::Claim { fence, token } ==> receiver == (PreparedReceiverObservation::Held { fence, token }))
}

pub open spec fn first_prepared_refresh_rule<T>(previous: Option<T>, result: PreparedReadyRefresh<T>) -> bool {
    &&& (result is Record) <==> previous is None
    &&& (result matches PreparedReadyRefresh::Keep(request) ==> previous == Some(request))
}

pub open spec fn finish_prepared_ready_search_rule<T, R>(
    first_refresh: Option<T>, busy: bool, last_miss: R, result: PreparedReadySearch<T, R>,
) -> bool {
    &&& (result is Refresh) <==> first_refresh is Some
    &&& (result is Busy) <==> first_refresh is None && busy
    &&& (result is Miss) <==> first_refresh is None && !busy
    &&& (result matches PreparedReadySearch::Refresh(request) ==> first_refresh == Some(request))
    &&& (result matches PreparedReadySearch::Miss(reason) ==> reason == last_miss)
}

pub open spec fn prepared_ready_age_rule(
    now: u64,
    updated: u64,
    refresh_available: bool,
    result: PreparedReadyAge,
) -> bool {
    let age = (now as int) - (updated as int);
    &&& result is Fresh <==> 0 <= age <= 45
    &&& result is Refresh <==> 45 < age && refresh_available
    &&& result is Refuse <==> age < 0 || (45 < age && !refresh_available)
}

}
