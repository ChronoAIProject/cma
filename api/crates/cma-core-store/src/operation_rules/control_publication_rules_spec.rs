verus! {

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
    &&& (step is Use <==> summary matches Some((_, Some(true))))
    &&& (step is Scan <==> !(summary matches Some((_, Some(true)))))
    &&& (step matches LegacySummary::Use(value) ==> summary == Some((value, Some(true))))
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

}
