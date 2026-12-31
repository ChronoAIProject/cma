verus! {

pub open spec fn owner_check_result<Failure>(answer: Result<(), Failure>, current: bool, end: OwnerCheck<Failure>) -> bool {
    &&& (end is Current <==> answer is Ok && current)
    &&& (end is Lost <==> answer is Ok && !current)
    &&& (answer matches Err(failure) ==> end == OwnerCheck::Refused(failure))
}

pub open spec fn named_receiver_result(armed: Option<&str>, receiver: &str, names: bool) -> bool {
    names <==> (armed matches Some(armed) && armed@ == receiver@)
}

pub open spec fn revocation_cause_result(failed: Option<OwnershipPhase>, cause: &'static str) -> bool {
    &&& (failed is None ==> cause@ == "confirmation_dropped"@)
    &&& (failed matches Some(phase) ==> cause@ == match phase {
        OwnershipPhase::Challenge => "receiver_challenge_failed"@,
        OwnershipPhase::Renew => "receiver_renew_failed"@,
        OwnershipPhase::Confirm => "receiver_confirm_failed"@,
        OwnershipPhase::Revoke => "receiver_revoke_failed"@,
    })
}

pub open spec fn settlement_refusal_result(failure: ReceiverSettlementFailure, refusal: SettlementRefusal) -> bool {
    &&& (refusal is Unsettled <==> failure is Deadline || failure is Unavailable)
    &&& (refusal is IncompatibleProtocol <==> failure is IncompatibleProtocol)
    &&& (refusal is Stale <==> failure is AuthorityLost)
}

pub open spec fn masked_failure_result(error: OwnershipError, may: bool) -> bool {
    may <==> error is Unavailable
}

pub open spec fn live_settlement_result(contained: bool, after_local_drain: bool, call: LiveSettlement) -> bool {
    &&& (call is Typed <==> contained)
    &&& (call is Settle <==> !contained && after_local_drain)
}

pub open spec fn recorded_reason_result(error: OwnershipError, reason: OwnershipFailureReason) -> bool {
    &&& (reason is Deadline <==> (error matches OwnershipError::Unavailable(detail) && detail@ == "ownership operation exceeded its deadline"@))
    &&& (error is Unavailable ==> reason is Deadline || reason is TransportUnavailable)
    &&& (error is IncompatibleProtocol ==> reason is ProtocolMismatch)
    &&& (error is Stale || error is Invalid ==> reason is AuthorityLost)
}

}
