verus! {

pub open spec fn membership_stream_action_result<Stream, Event, Error>(
    evidence: MembershipStreamEvidence<Stream, Event, Error>,
    result: MembershipStreamAction<Stream>,
) -> bool {
    let retry = evidence matches MembershipStreamEvidence::Opened(Err(_))
        || evidence matches MembershipStreamEvidence::Read(Err(_) | Ok(None));
    &&& (result is Stop <==> evidence is Stopped)
    &&& (result is Refresh <==> evidence matches MembershipStreamEvidence::Read(Ok(Some(_))))
    &&& (result matches MembershipStreamAction::Poll(stream) ==>
        evidence == MembershipStreamEvidence::Opened(Ok(stream)))
    &&& (result is RetryAfterMs <==> retry)
    &&& (result matches MembershipStreamAction::RetryAfterMs(delay) ==> delay == 1_000)
}

pub open spec fn renewal_stop_result(
    phase: &str, draining: bool, result: Result<(), RenewalFailure>,
) -> bool {
    &&& (result is Ok <==> draining)
    &&& (result matches Err(failure) ==> failure.phase@ == phase@ && failure.error is Stale)
}

pub open spec fn renewal_failure_effects_result(
    error: &OwnershipError, during_drain: bool, result: (&str, bool),
) -> bool {
    let (label, signal) = result;
    &&& (signal <==> !during_drain)
    &&& ((error is Stale && label@ == "stale"@)
        || (error is IncompatibleProtocol && label@ == "incompatible_protocol"@)
        || (error is Invalid && label@ == "invalid"@)
        || (error is Unavailable && label@ == "unavailable"@))
}

pub open spec fn renewal_refresh_receipt_result(
    refresh: Result<(), OwnershipError>, result: RenewalRefreshReceipt,
) -> bool {
    &&& (result is ObserveView <==> refresh is Ok)
    &&& (result is ObserveDrain <==> (refresh matches Err(error) && error is Stale))
    &&& (result is Unavailable <==> (refresh matches Err(error) && error is Unavailable))
    &&& (result matches RenewalRefreshReceipt::Failed(error) ==> refresh == Err(error))
}

pub open spec fn renewal_refresh_view_result(
    confirmed: bool, result: MembershipRefresh<OwnershipError>,
) -> bool {
    (confirmed && result is Confirmed) || (!confirmed && result is Unconfirmed)
}

pub open spec fn receiver_housekeeping_result(open: bool, draining: bool, result: bool) -> bool {
    result <==> (!open || draining)
}

}
