verus! {

pub open spec fn legacy_handoff_outcome_result<Error>(
    receipt: Result<(), Error>, receivers_settled: bool, outcome: LegacyHandoffOutcome<Error>,
) -> bool {
    &&& (outcome is Released <==> receipt is Ok && receivers_settled)
    &&& (outcome is AlreadyComplete <==> receipt is Ok && !receivers_settled)
    &&& (receipt matches Err(expected) ==> (outcome matches LegacyHandoffOutcome::Failed { phase, error }
        && error == expected && crate::receiver::drain_failure_phase_result(receivers_settled, phase)))
}

pub open spec fn lifecycle_drain_budget_result(remaining_ns: u128, result: u64) -> bool {
    &&& result as int <= remaining_ns as int
    &&& result <= 5_000_000_000
    &&& (result as int == remaining_ns as int || result == 5_000_000_000)
}

pub open spec fn legacy_drain_confirmation_result<Receiver, ReceiverError, CustodyError>(
    handoffs: Seq<Result<Receiver, ReceiverError>>, custody: &Result<(), CustodyError>,
    result: Result<(), &str>,
) -> bool {
    let all_confirmed = forall |i: int| 0 <= i < handoffs.len() ==> #[trigger] handoffs[i] is Ok;
    &&& (result is Ok <==> all_confirmed && custody is Ok)
    &&& (result matches Err(reason) ==> (
        (!all_confirmed && reason@ == "Agent Manager receiver drain was not confirmed"@)
        || (all_confirmed && custody is Err
            && reason@ == "Agent Manager lease operation drain was not confirmed"@)
    ))
}

}
