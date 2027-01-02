verus! {

/// The comparison was made, and both values are the same.
pub open spec fn compared_equal(answer: Option<bool>) -> bool {
    answer is Some && answer->Some_0
}

/// The comparison was made, and the values differ.
pub open spec fn compared_different(answer: Option<bool>) -> bool {
    answer is Some && !answer->Some_0
}

pub open spec fn control_lease_filter_rule<T>(input: LeaseFields<'_, T>, filter: Option<LeaseFilter<'_, T>>) -> bool {
    let complete = input.id is Some && input.kind is Some && input.fence is Some
        && input.owner is Some && input.deadline is Some && input.phase is Some;
    &&& (filter is Some <==> complete)
    &&& (filter matches Some(row) ==> {
        &&& row.held@[0].0@ == "op_lease.op_id"@ && input.id == Some(row.held@[0].1)
        &&& row.held@[1].0@ == "op_lease.op_kind"@ && input.kind == Some(row.held@[1].1)
        &&& row.held@[2].0@ == "op_lease.op_fence"@ && input.fence == Some(row.held@[2].1)
        &&& row.held@[3].0@ == "op_lease.owner_member"@ && input.owner == Some(row.held@[3].1)
        &&& row.held@[4].0@ == "op_lease.deadline_at_ms"@ && input.deadline == Some(row.held@[4].1)
        &&& row.held@[5].0@ == "op_lease.phase"@ && input.phase == Some(row.held@[5].1)
        &&& row.origin.0@ == "op_lease.admitted_fence"@
        &&& (row.origin.1 is Absent <==> input.admitted is None)
        &&& (row.origin.1 matches LeaseField::Equal(value) ==> input.admitted == Some(value))
        &&& row.minimum.0@ == "$gte"@ && row.minimum.1@ == "$op_lease.lease_until_ms"@
        &&& row.minimum.2 == input.expiry
    })
}

pub open spec fn control_summary_rule<T>(summary: Option<(&T, Option<bool>)>, step: LegacySummary<'_, T>) -> bool {
    &&& (step is Use <==> (summary matches Some((_, same)) && compared_equal(same)))
    &&& (step is Scan <==> !(summary matches Some((_, same)) && compared_equal(same)))
    &&& (step matches LegacySummary::Use(value) ==> (summary matches Some((stored, same)) && stored == value && compared_equal(same)))
}

pub open spec fn control_tail_rule<T>(
    integrity: bool, head: bool, observed: Option<Option<&T>>, expected: Option<&T>,
    same: bool, step: LegacyTail,
) -> bool {
    let visible = integrity && head;
    let equal = observed == Some(None) && expected is None
        || (observed matches Some(Some(_))) && expected is Some && same;
    &&& (step is ReadTail <==> visible && observed is None)
    &&& (step is Verified <==> visible && equal)
    &&& (step is NoMatch <==> !visible || observed is Some && !equal)
}

pub open spec fn control_legacy_write_rule(
    logs: bool, semantic: Option<bool>, prepared: bool, matched: Option<u64>,
    inserted: bool, step: LegacyWriteStep,
) -> bool {
    let eligible = !logs || compared_equal(semantic);
    let ready = eligible && prepared;
    let written = ready && matched == Some(1);
    &&& (step is LoadSummary <==> logs && semantic is None)
    &&& (step is Unsettled <==> logs && compared_different(semantic))
    &&& (step is CarryIntegrity <==> !logs && !prepared)
    &&& (step is PrepareHistory <==> logs && eligible && !prepared)
    &&& (step is WriteRow <==> ready && matched is None)
    &&& (step is Conflict <==> ready && (matched matches Some(count) && count != 1))
    &&& (step is RowOnly <==> written && !logs)
    &&& (step is InsertHistory <==> written && logs && !inserted)
    &&& (step is Published <==> written && logs && inserted)
}

pub open spec fn control_capture_source_rule<A>(observed: &A, source: &A) -> bool {
    source == observed
}

}
