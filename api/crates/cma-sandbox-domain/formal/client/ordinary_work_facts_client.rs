use cma_sandbox_domain::agent_work::{last_allocated_work_fence, ordinary_work_owner_matches};
use vstd::prelude::*;

verus! {

pub fn check_ordinary_work_owner() {
    let exact = ordinary_work_owner_matches(Some(("owner", 7)), "owner", 7);
    let wrong_owner = ordinary_work_owner_matches(Some(("owner", 7)), "other", 7);
    let wrong_fence = ordinary_work_owner_matches(Some(("owner", 7)), "owner", 8);
    let missing = ordinary_work_owner_matches(None, "owner", 7);
    assert(exact && !wrong_owner && !wrong_fence && !missing); // checks ordinary_work_owner_rule with ordinary_work_facts_client::check_ordinary_work_owner in ordinary_work_facts::ordinary_work_uses_exact_owner_and_last_fence
}

pub fn check_last_work_fence() {
    let not_initialized = last_allocated_work_fence(0);
    let before_first = last_allocated_work_fence(1);
    let first = last_allocated_work_fence(2);
    let advanced = last_allocated_work_fence(9);
    assert(not_initialized is None && before_first is None && first == Some(1) && advanced == Some(8)); // checks last_work_fence_rule with ordinary_work_facts_client::check_last_work_fence in ordinary_work_facts::ordinary_work_uses_exact_owner_and_last_fence
}

} // verus!
