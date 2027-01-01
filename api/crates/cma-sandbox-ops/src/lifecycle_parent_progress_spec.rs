verus! {

pub open spec fn lifecycle_claim_wait_rule(remaining_ns: u128, result: u128) -> bool {
    &&& result <= remaining_ns
    &&& result <= 180_000_000_000
    &&& result == remaining_ns || result == 180_000_000_000
}

pub open spec fn lifecycle_parent_progress_rule(
    reported: ParentProgress,
    status: SandboxStatus,
    runtime_observed: bool,
    delivered: bool,
    result: ParentProgress,
) -> bool {
    &&& (result.sandbox <==> !reported.sandbox && (status is Active || runtime_observed))
    &&& (result.credential <==> !reported.credential && (status is Active || delivered))
}

}
