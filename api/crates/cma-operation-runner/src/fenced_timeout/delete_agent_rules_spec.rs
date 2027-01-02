verus! {

pub open spec fn delete_claim_path_result(
    parent: SandboxStatus,
    runtime_present: bool,
    undispatched: bool,
    result: DeleteClaimPath,
) -> bool {
    let offline = parent is Paused && !runtime_present;
    &&& (result is Offline <==> offline)
    &&& (result is Undispatched <==> undispatched && !offline)
    &&& (result is Receiver <==> !undispatched && !offline)
}

pub open spec fn delete_receiver_budget_result(
    now_ms: i64,
    lease_until_ms: i64,
    result: Option<u64>,
) -> bool {
    let remaining = lease_until_ms as int - now_ms as int;
    &&& (result is None <==> remaining <= 0)
    &&& (result matches Some(ms) ==> 0 < remaining && ms as int == super::bounded_timestamp(remaining))
}

pub open spec fn delete_receiver_action_result(
    target: DeleteReceiverTarget<'_>,
    observation: DeleteReceiverObservation<'_>,
    result: DeleteReceiverAction,
) -> bool {
    let checkout = observation.workspace@ == target.workspace@
        && observation.checkout@ == target.checkout@
        && (observation.slot matches Some(slot) && slot@ == target.slot@);
    let placement = observation.runtime matches Some(runtime)
        && runtime.id@ == target.runtime@
        && (runtime.boot matches Some(boot) && boot@ == target.boot@)
        && runtime.generation == Some(target.generation)
        && (observation.home matches Some(home) && home@ == target.home@);
    let current = checkout && placement;
    &&& (result is Superseded <==> !current)
    &&& (result is AwaitingQuiescence <==> current && !(observation.parent is Active))
    &&& (result is CheckCustody <==> current && observation.parent is Active)
}

pub open spec fn delete_claim_custody_result(
    store: DeleteClaimStore,
    incumbent: &LeaseObservation<'_>,
    member: &str,
    now_ms: i64,
    duration_ms: i64,
    result: DeleteCustodyAction,
) -> bool {
    let unclaimed = incumbent.owner@ == "unclaimed"@;
    let mongo = store is Mongo;
    let canonical = incumbent.until_ms == 0 && incumbent.origin == incumbent.fence
        && incumbent.phase is Executing;
    let expiry = now_ms as int + duration_ms as int;
    let assignable = (!mongo || canonical) && i64::MIN <= expiry <= i64::MAX;
    let owned = incumbent.owner@ == member@;
    let expired = now_ms >= incumbent.until_ms;
    &&& (result is Start <==> unclaimed && assignable)
    &&& (result matches DeleteCustodyAction::Start { expires_ms } ==> expires_ms as int == expiry)
    &&& (result is Invalid <==> unclaimed && !assignable)
    &&& (result is Renew <==> !unclaimed && !expired && owned && mongo)
    &&& (result is Reacquire <==> !unclaimed && expired && owned)
    &&& (result is TakeOver <==> !unclaimed && expired && !owned)
    &&& (result is Hold <==> !unclaimed && !expired && (!owned || !mongo))
}

pub open spec fn delete_purge_action_result<R, E>(
    reply: DeletePurgeReply<R, E>,
    result: DeletePurgeAction<R, E>,
) -> bool {
    &&& (result is Settle <==> reply is Acknowledged)
    &&& (result matches DeletePurgeAction::Settle(accepted) ==>
        reply matches DeletePurgeReply::Acknowledged(received) && accepted == received)
    &&& (result is StaleFence <==> reply is StaleFence)
    &&& (result is Superseded <==> reply is AccessRevoked)
    &&& (result is Retry <==> reply is Failed)
    &&& (result matches DeletePurgeAction::Retry(retry) ==>
        reply matches DeletePurgeReply::Failed(error) && retry == error)
    &&& (result is AwaitingQuiescence <==> reply is AttemptExpired)
}

}
