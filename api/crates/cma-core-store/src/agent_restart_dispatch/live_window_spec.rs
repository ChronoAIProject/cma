use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn restart_live_window_rule(plan: &RestartLiveWindow) -> bool {
    &&& plan.conjunction@ == "$and"@
    &&& plan.comparison@ == "$gt"@
    &&& plan.fields@[0]@ == "$op_lease.lease_until_ms"@
    &&& plan.fields@[1]@ == "$op_lease.deadline_at_ms"@
}

}
