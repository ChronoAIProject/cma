verus! {

pub open spec fn contained_membership_route_result(
    membership: DrainMembership, result: (DrainCause, bool),
) -> bool {
    &&& (result.1 <==> membership is Live)
    &&& (membership matches DrainMembership::Live(cause) ==> result.0 == cause)
    &&& (membership is Expired ==> result.0 == DrainCause::OwnershipFailure)
}

pub open spec fn supervisor_expiry_sample_result(
    receipt: Result<Result<(), ()>, bool>, accepts_expiry: bool, result: bool,
) -> bool {
    result <==> accepts_expiry && (receipt matches Ok(Err(_)))
}

pub open spec fn supervisor_exit_result(
    receipt: Result<Result<(), ()>, bool>, confirmed_expiry: bool, result: Result<(), &str>,
) -> bool {
    let exact = {
        &&& (result is Ok <==> (receipt matches Ok(Ok(_))) || receipt == Err(true)
            || (confirmed_expiry && (receipt matches Ok(Err(_)))))
        &&& (result matches Err(reason) ==> (
            ((receipt matches Ok(Err(_))) && reason@ == "Agent Manager supervisor reported an ownership failure"@)
            || (receipt == Err(false) && reason@ == "Agent Manager supervisor terminated unexpectedly"@)
        ))
    };
    exact
}

pub open spec fn contained_drain_confirmation_result<Receiver, ReceiverError, CustodyError>(
    supervisor: &Result<(), String>, custody: &Result<(), CustodyError>,
    handoffs: Seq<Result<Receiver, ReceiverError>>, result: Result<(), &str>,
) -> bool {
    let all_confirmed = forall |i: int| 0 <= i < handoffs.len() ==> #[trigger] handoffs[i] is Ok;
    &&& (result is Ok <==> supervisor is Ok && custody is Ok && all_confirmed)
    &&& (result matches Err(reason) ==> (
        (supervisor matches Err(original) && reason@ == original@)
        || (supervisor is Ok && custody is Err
            && reason@ == "Agent Manager lease operation drain was not confirmed"@)
        || (supervisor is Ok && custody is Ok && !all_confirmed
            && reason@ == "Agent Manager receiver drain was not confirmed"@)
    ))
}

pub open spec fn contained_receiver_label_result<Error>(
    settlement: &Result<Settlement, Error>, label: &str,
) -> bool {
    (settlement matches Ok(Settlement::Released) && label@ == "released"@)
    || (settlement matches Ok(Settlement::Superseded { .. }) && label@ == "superseded"@)
    || (settlement is Err && label@ == "incomplete"@)
}

}
