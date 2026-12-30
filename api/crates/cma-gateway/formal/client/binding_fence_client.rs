use cma_gateway::binding_fence_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_binding_page_limit(limit: u16) {
    let actual = binding_page_limit(limit);
    let first = binding_page_limit(1);
    let last = binding_page_limit(200);
    let refused = binding_page_limit(201);
    let ghost exact = match refused {
        Err(reason) => reason@ == "binding page limit must be between 1 and 200"@,
        _ => false,
    };
    assert((actual is Ok) == (0 < limit <= 200) && first == Ok(1i64) && last == Ok(200i64) && exact); // checks binding_page_limit_rule with binding_fence_cases::check_binding_page_limit in binding_documents::binding_conversation_reads_refuse_invalid_limits_before_generation
}

pub fn check_binding_fence_match(matched: u64) {
    let actual = binding_fence_matched(matched);
    let none = binding_fence_matched(0);
    let one = binding_fence_matched(1);
    let two = binding_fence_matched(2);
    assert((actual == (matched == 1)) && !none && one && !two); // checks binding_fence_match_rule with binding_fence_cases::check_binding_fence_match in binding_documents::binding_fence_requires_one_matched_parent
}

}
