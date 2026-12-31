verus! {

pub open spec fn captured_owner_result(serving: bool, same_owner: bool, current: bool, captured: bool) -> bool {
    captured <==> serving && same_owner && current
}

pub open spec fn captured_owner_holds_result(same_authority: bool, current: bool, holds: bool) -> bool {
    holds <==> same_authority && current
}

pub open spec fn readable_receivers_result(contained: bool, current: bool, readable: bool) -> bool {
    readable <==> contained && current
}

pub open spec fn sole_receiver_result<Receiver>(
    first: Option<Receiver>, more: bool, sole: Option<Receiver>,
) -> bool {
    &&& (more ==> sole is None)
    &&& (!more ==> sole == first)
}

pub open spec fn armed_fault_result(current: bool, held: bool, arm: bool) -> bool {
    arm <==> current && !held
}

pub open spec fn activation_start_result(
    draining: bool, failed: bool, registered: bool, serving: bool, start: ActivationStart,
) -> bool {
    &&& (start is Register <==> !draining && !failed && !registered)
    &&& (start is AlreadyActive <==> !draining && !failed && registered && serving)
}

pub open spec fn shutdown_settlement_result(draining: bool, may: bool) -> bool {
    may <==> draining
}

pub open spec fn retirement_end_result<Settled>(
    result: Result<Settled, OwnershipError>, end: RetirementEnd<Settled>,
) -> bool {
    &&& (result matches Ok(settled) ==> end == RetirementEnd::Settled(settled))
    &&& (result matches Err(error) ==> end == if error is Unavailable { RetirementEnd::<Settled>::Pending(error) } else { RetirementEnd::<Settled>::Refused(error) })
}

pub open spec fn quarantine_result(receiver_failed: bool, error: OwnershipError, quarantined: bool) -> bool {
    quarantined <==> receiver_failed || !(error is Unavailable)
}

pub open spec fn batch_maintenance_result(requested: bool, supported: bool, runs: bool) -> bool {
    runs <==> requested && supported
}

}
