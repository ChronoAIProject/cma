verus! {

pub open spec fn contained_failures_result(policy: MaintenancePolicy, contained: bool) -> bool {
    contained <==> policy is ContainFailures
}

pub open spec fn maintenance_point_result(serving: bool, planned_stop: bool, point: MaintenancePoint) -> bool {
    &&& (point is Continue <==> serving)
    &&& (point is Stop <==> !serving && planned_stop)
}

pub open spec fn deferred_acquisition_result(write_runs: Option<bool>, skipped: u32, deferred: bool) -> bool {
    &&& (write_runs matches Some(running) ==> deferred == running)
    &&& (write_runs is None ==> (deferred <==> skipped > 0))
}

pub open spec fn traced_acquisition_result(request_length: usize, same_agent: bool, enabled: bool, traced: bool) -> bool {
    traced <==> request_length > 0 && same_agent && enabled
}

pub open spec fn local_authority_result(serving: bool, current: bool, counts: bool) -> bool {
    counts <==> serving && current
}

pub open spec fn rotation_index_result(start: usize, offset: usize, count: usize, index: Option<usize>) -> bool {
    &&& (index is Some <==> start < count && offset < count)
    &&& (index matches Some(index) ==> index == if start + offset < count { start + offset } else { start + offset - count })
}

pub open spec fn considered_handoff_result(current: bool, retiring: bool, considered: bool) -> bool {
    considered <==> current && !retiring
}

pub open spec fn preferred_elsewhere_result(preferred: Option<(&str, bool)>, own: &str, other: bool) -> bool {
    other <==> (preferred matches Some(member) && member.0@ != own@ && member.1)
}

pub open spec fn cleanup_due_result(contained: bool, retirement_pending: bool, receiver_cancelled: bool, due: bool) -> bool {
    due <==> (contained && retirement_pending) || (!contained && receiver_cancelled)
}

pub open spec fn retirement_source_result<Deadline>(state: Validity<Deadline>, source: Option<&'static str>) -> bool {
    &&& (state is Live <==> source is None)
    &&& (state matches Validity::ReceiverCancelled { source: cause, .. } ==> source == Some(cause))
    &&& (state matches Validity::Revoked(cause) ==> source == Some(cause))
    &&& (state is Expired || state is RetryExpired ==> source is Some && source->Some_0@ == "lease_expired"@)
    &&& (state matches Validity::Retiring { intent } ==> source is Some && source->Some_0@ == if intent is Inactive { "inactive"@ } else { "cooperative"@ })
    &&& (state is Unpublished ==> source is Some && source->Some_0@ == "unpublished"@)
}


pub open spec fn waits_for_agent_turn_result(dispatched: bool, followup: bool, first: bool, interrupt: bool, result: bool) -> bool {
    result <==> !dispatched && (followup || first || interrupt)
}


pub open spec fn defer_idle_prompt_result(live: bool, turn: Option<u64>, unowned: bool, preferred: Option<bool>, result: bool) -> bool {
    result <==> live && turn is None && unowned && preferred == Some(true)
}

pub open spec fn preference_parent_result<P>(
    live: bool,
    turn: Option<u64>,
    unowned: bool,
    parent: Option<&P>,
    read: Option<&P>,
) -> bool {
    read == if live && turn is None && unowned { parent } else { None }
}

}
