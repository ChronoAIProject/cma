verus! {

pub open spec fn serving_acquisition_result(ready: bool, admitted: Result<(), OwnershipError>) -> bool {
    &&& (admitted is Ok <==> ready)
    &&& (admitted matches Err(error) ==> error is Stale)
}

pub open spec fn agent_turn_result(free: bool, may_wait: bool, turn: AgentTurn) -> bool {
    &&& (turn is Taken <==> free)
    &&& (turn is Wait <==> !free && may_wait)
}

pub open spec fn waited_turn_result(ready: Option<bool>, goes_on: bool) -> bool {
    goes_on <==> ready != Some(false)
}

pub open spec fn retained_owner_result(current: bool, retiring: Option<bool>, owner: RetainedOwner) -> bool {
    &&& (owner is Reuse <==> current)
    &&& (owner is Replace <==> !current && retiring == Some(true))
}

pub open spec fn fresh_acquisition_result(
    waited: bool, skipped: u32, quiescent: bool, deferred: Option<bool>, fresh: FreshAcquisition,
) -> bool {
    &&& (fresh is Leave <==> waited)
    &&& (fresh is Start <==> !waited && skipped == 0 && quiescent && deferred == Some(false))
    &&& (fresh is AskDeferral <==> !waited && skipped == 0 && quiescent && deferred is None)
    &&& (fresh matches FreshAcquisition::Refuse(reason) ==> reason@ == (if skipped > 0 { "heartbeat_skipped"@ } else if !quiescent { "receiver_not_quiescent"@ } else { "receiver_cleanup_deferred"@ }))
}

pub open spec fn start_refusal_result(
    member_ns: i128, draining: bool, failed: bool, held: bool, skipped: u32, refusal: Option<&str>,
) -> bool {
    &&& (refusal is None <==> member_ns > 0 && !draining && !failed && !held && skipped == 0)
    &&& (refusal matches Some(reason) ==> reason@ == (if member_ns <= 0 { "member_deadline"@ } else if draining { "coordinator_draining"@ } else if failed { "coordinator_failed"@ } else if held { "dependency_hold"@ } else { "heartbeat_skipped"@ }))
}

pub open spec fn slot_refusal_result(
    holds_old: Option<bool>, known: bool, slots: usize, capacity: usize, refusal: Option<&str>,
) -> bool {
    &&& (refusal is None <==> holds_old == Some(true) || (holds_old is None && (known || slots < capacity)))
    &&& (refusal matches Some(reason) ==> reason@ == (if holds_old is Some { "retained_slot_changed"@ } else { "owner_capacity"@ }))
}

pub open spec fn acquisition_wait_result<Outcome>(
    joined: Result<Outcome, OwnershipError>, contained: bool, wait: AcquisitionWait<Outcome>,
) -> bool {
    &&& (joined matches Ok(outcome) ==> wait == AcquisitionWait::Settled(outcome))
    &&& (joined matches Err(error) ==> wait == if contained && error is Unavailable { AcquisitionWait::<Outcome>::Keep } else { AcquisitionWait::<Outcome>::Refuse(error) })
}

pub open spec fn marked_wait_result(first: bool, receiver_held: bool, marked: bool) -> bool {
    marked <==> first && !receiver_held
}

pub open spec fn grant_publication_result(
    first: bool, named: Option<OwnerIdentity<'_>>, granted: Option<OwnerIdentity<'_>>, receiver_held: bool,
    publication: GrantPublication,
) -> bool {
    &&& (publication is Publish <==> first || (named matches Some(named) && granted matches Some(granted) && crate::ownership::owner_identity_result(granted, named, true)))
    &&& (publication is ReadBack <==> !first && named is None && !receiver_held)
}

pub open spec fn late_grant_result(
    polling: bool, held: bool, confirmed: bool, holds: bool,
) -> bool {
    holds <==> polling && !held && confirmed
}

}
