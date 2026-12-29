use cma_sandbox_domain::removal::*;

verus! {

pub fn check_removal_identity(input: RemovalLease<'_>)
    requires input.originating_fence > input.authority_fence,
{
    let valid = valid_removal_lease(input);
    assert(!valid); // checks removal_lease_result with check_removal_identity in removal_identity::removal_requires_its_custody_and_accepts_the_deadline_boundary
}

pub fn check_removal_restart_deadline(input: RemovalLease<'_>)
    requires removal_lease_result(input, true),
        input.originating_fence <= input.authority_fence,
{
    let before = removal_restart_due(input, 60, 59);
    assert(!before); // checks removal_restart_result with check_removal_restart_deadline in removal_identity::removal_requires_its_custody_and_accepts_the_deadline_boundary
    let on_time = removal_restart_due(input, 60, 60);
    assert(on_time);
}

}
