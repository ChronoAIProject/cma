verus! {

pub open spec fn rejected_heartbeat_result<Deadline>(
    error: OwnershipError, outcome: HeartbeatOutcome<Deadline>,
) -> bool {
    &&& (outcome is Stale <==> error is Stale)
    &&& (outcome is Unavailable <==> error is Unavailable)
    &&& (outcome is Invalid <==> error is Invalid || error is IncompatibleProtocol)
}

pub open spec fn heartbeat_refusal_result<Deadline>(
    error: HeartbeatError, outcome: HeartbeatOutcome<Deadline>,
) -> bool {
    &&& (outcome is Timeout <==> error is Deadline)
    &&& (error matches HeartbeatError::Store(error) ==> rejected_heartbeat_result(error, outcome))
}

pub open spec fn legacy_heartbeat_outcome_result<Deadline>(
    accepted: Result<Option<Deadline>, &OwnershipError>,
    refusal: Option<HeartbeatOutcome<Deadline>>,
    remaining_ns: i128,
    outcome: HeartbeatOutcome<Deadline>,
) -> bool {
    let unavailable = accepted is Err && accepted->Err_0 is Unavailable;
    &&& (accepted matches Ok(Some(until)) ==> outcome == HeartbeatOutcome::Confirmed(until))
    &&& (accepted matches Ok(None) ==> outcome == if refusal is Some { refusal->Some_0 } else { HeartbeatOutcome::Cancelled })
    &&& (unavailable && remaining_ns <= 0 ==> outcome is Stale)
    &&& (unavailable && remaining_ns > 0 ==> outcome == if refusal is Some { refusal->Some_0 } else { HeartbeatOutcome::Unavailable })
    &&& (accepted is Err && !unavailable ==> rejected_heartbeat_result(*accepted->Err_0, outcome))
}

pub open spec fn heartbeat_record_result<Deadline>(
    outcome: HeartbeatOutcome<Deadline>, record: (&'static str, Option<Deadline>),
) -> bool {
    &&& (outcome matches HeartbeatOutcome::Confirmed(until) ==> record.0@ == "confirmed"@ && record.1 == Some(until))
    &&& (!(outcome is Confirmed) ==> record.1 is None)
    &&& (outcome is Timeout ==> record.0@ == "timeout"@)
    &&& (outcome is Unavailable ==> record.0@ == "unavailable"@)
    &&& (outcome is Stale ==> record.0@ == "stale"@)
    &&& (outcome is Invalid ==> record.0@ == "invalid"@)
    &&& (outcome is Cancelled ==> record.0@ == "cancelled"@)
}

pub open spec fn next_count(count: u64) -> int {
    if count == u64::MAX { 0 } else { count + 1 }
}

pub open spec fn withdrawn_view_result(
    confirmed: Option<(u64, u64)>, withdrawn: Option<(u64, u64)>,
) -> bool {
    &&& (withdrawn is Some <==> confirmed is Some)
    &&& (withdrawn is Some ==> withdrawn->Some_0.0 == next_count(confirmed->Some_0.0))
    &&& (withdrawn is Some ==> withdrawn->Some_0.1 == next_count(confirmed->Some_0.1))
}

pub open spec fn serving_member_result(remaining_ns: i128, draining: bool, failed: bool, serves: bool) -> bool {
    serves <==> remaining_ns > 0 && !draining && !failed
}

pub open spec fn planned_stop_result(draining: bool, failed: bool, planned: bool) -> bool {
    planned <==> draining && !failed
}

pub open spec fn obsolete_renewal_result(retiring: bool, receiver_cancelled: bool, obsolete: bool) -> bool {
    obsolete <==> retiring || receiver_cancelled
}

pub open spec fn owner_renewal_end_result<Lease>(
    reply: Option<Result<Lease, OwnershipError>>, obsolete: bool, end: OwnerRenewalEnd<Lease>,
) -> bool {
    &&& (reply is None ==> (end matches OwnerRenewalEnd::Contain(cause) && cause@ == "renewal_call_timeout"@))
    &&& (reply matches Some(Ok(lease)) ==> end == OwnerRenewalEnd::Publish(lease))
    &&& (reply matches Some(Err(OwnershipError::Unavailable(_))) ==> (end matches OwnerRenewalEnd::Contain(cause) && cause@ == "renewal_store_unavailable"@))
    &&& (end is Skip <==> obsolete && reply == Some(Err::<Lease, OwnershipError>(OwnershipError::Stale)))
    &&& (reply matches Some(Err(error)) ==> error is Unavailable || end is Skip || end == OwnerRenewalEnd::<Lease>::Refuse(error))
}

pub open spec fn refused_extension_result(member_remaining_ns: i128, obsolete: bool, settled: bool) -> bool {
    settled <==> member_remaining_ns > 0 && obsolete
}

pub open spec fn containment_result(end: ReceiverCancellation, retiring: bool, contained: Containment) -> bool {
    &&& (contained is Cancelled <==> end is CancelledWhileLive)
    &&& (contained is OwnerLost <==> end is NotLive && !retiring)
}

pub open spec fn observation_result(
    contained: bool, retrying: bool, overrun_ns: i128, supported: bool, has_room: bool, enough: bool,
) -> bool {
    enough <==> contained && !retrying && overrun_ns <= 0 && supported && has_room
}

pub open spec fn write_readback_result(contained: bool, supported: bool, remaining_ns: i128, read: bool) -> bool {
    read <==> contained && supported && remaining_ns > 0
}

pub open spec fn error_reason_result(error: OwnershipError, reason: &'static str) -> bool {
    &&& (error is Stale ==> reason@ == "stale"@)
    &&& (error is IncompatibleProtocol ==> reason@ == "incompatible_protocol"@)
    &&& (error is Invalid ==> reason@ == "invalid"@)
    &&& (error is Unavailable ==> reason@ == "unavailable"@)
}

pub open spec fn retry_expiry_asked_result(contained: bool, serving: bool, holds: bool) -> bool {
    holds <==> contained && serving
}

pub open spec fn retired_owner_result(
    contained: bool, current: bool, retired: bool, holds: bool,
) -> bool {
    holds <==> contained && !current && retired
}

pub open spec fn revoked_renewal_result(obsolete: bool, retired: bool, holds: bool) -> bool {
    holds <==> obsolete || retired
}

}
