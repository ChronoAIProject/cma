verus! {

pub open spec fn renewal_reply_result<Clock, Lease, Token>(
    outcome: LeaseWriteOutcome<Clock, Lease, Token>,
    result: RenewalReply<Lease>,
) -> bool {
    &&& (result is Validate <==> outcome is Renewed)
    &&& (result matches RenewalReply::Validate(lease) ==> outcome == LeaseWriteOutcome::Renewed(lease))
    &&& (result is WrongOperation <==> outcome is Acquired || outcome is ReconciledAcquisition)
    &&& (result matches RenewalReply::Failed(error) ==>
        outcome == LeaseWriteOutcome::RenewalRefused(error)
        || outcome == LeaseWriteOutcome::NotIssued(error)
        || outcome == LeaseWriteOutcome::Uncertain(error))
}

pub open spec fn renewal_join_result<Clock, Lease, Token>(
    outcome: LeaseWriteOutcome<Clock, Lease, Token>,
    result: RenewalJoin<Lease>,
) -> bool {
    &&& (result is Settled <==>
        outcome == LeaseWriteOutcome::RenewalRefused(OwnershipError::Stale) || outcome is NotIssued)
    &&& (result is ReadOwner <==>
        outcome matches LeaseWriteOutcome::Uncertain(OwnershipError::Unavailable(_)))
    &&& (result matches RenewalJoin::ReadOwner(error) ==> outcome == LeaseWriteOutcome::Uncertain(error))
    &&& (result matches RenewalJoin::Reply(reply) ==> renewal_reply_result(outcome, reply))
}

pub open spec fn renewal_abort_result<Clock, Lease, Token>(
    outcome: Option<LeaseWriteOutcome<Clock, Lease, Token>>,
    result: Result<Option<Lease>, OwnershipError>,
) -> bool {
    let refusal = (outcome matches Some(LeaseWriteOutcome::RenewalRefused(error))
        && !(error is Stale || error is Unavailable))
        || (outcome matches Some(LeaseWriteOutcome::Uncertain(error))
        && !(error is Stale || error is Unavailable));
    &&& (result is Err <==> refusal)
    &&& (result matches Err(error) ==>
        outcome == Some(LeaseWriteOutcome::RenewalRefused(error))
        || outcome == Some(LeaseWriteOutcome::Uncertain(error)))
    &&& ((result matches Ok(Some(_))) <==> (outcome matches Some(LeaseWriteOutcome::Renewed(_))))
    &&& (result matches Ok(Some(lease)) ==> outcome == Some(LeaseWriteOutcome::Renewed(lease)))
}

pub open spec fn renewal_readback_result<Owner>(
    write_error: OwnershipError,
    readback: Option<Result<Option<Owner>, OwnershipError>>,
    result: Result<(), OwnershipError>,
) -> bool {
    &&& (result is Ok <==> (readback matches Some(Ok(None))))
    &&& (readback matches Some(Err(error)) ==> result == Err(error))
    &&& ((readback is None || (readback matches Some(Ok(Some(_))))) ==> result == Err(write_error))
}

}
