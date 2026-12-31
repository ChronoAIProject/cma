verus! {

pub open spec fn parent_renewal_rule(
    parent_owner: &str, claimed_owner: &str, retirement_pending: bool, capture_pending: bool,
    rotating: bool, lifecycle_deferred: bool, result: bool,
) -> bool {
    result <==> (
        parent_owner@ == claimed_owner@ && !retirement_pending && !capture_pending
            && !rotating && !lifecycle_deferred
    )
}

}
