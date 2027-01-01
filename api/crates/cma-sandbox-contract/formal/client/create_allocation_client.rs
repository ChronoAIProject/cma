use cma_sandbox_contract::create_allocation::create_dispatch_matches;
use vstd::prelude::*;

verus! {

pub fn check_create_dispatch_identity(
    admitted_sandbox_id: &str,
    admitted_generation: u64,
    sandbox_id: &str,
    runtime_generation: u64,
) {
    let actual = create_dispatch_matches(
        admitted_sandbox_id, admitted_generation, sandbox_id, runtime_generation,
    );
    let ghost either_changed = admitted_sandbox_id@ != sandbox_id@
        || admitted_generation != runtime_generation;
    assert(actual == !either_changed); // checks create_dispatch_identity_rule with check_create_dispatch_identity in boundary::decisions::create_dispatch_requires_both_original_identity_fields
}

}
