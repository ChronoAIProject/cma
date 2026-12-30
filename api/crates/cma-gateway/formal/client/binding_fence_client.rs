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

pub fn check_recovery_observation(matches_prior: Option<bool>) {
    let actual = recovery_observation(matches_prior);
    let first = recovery_observation(None);
    let equal = recovery_observation(Some(true));
    let changed = recovery_observation(Some(false));
    let ghost exact = (actual is Capture) == (matches_prior is None)
        && (actual is Refuse) == (matches_prior == Some(false));
    assert(exact && (first is Capture) && (equal is Keep) && (changed is Refuse)); // checks recovery_observation_rule with binding_fence_cases::check_recovery_observation in legacy_finalization::binding_recovery_keeps_the_first_sandbox_authority
}

pub fn check_binding_index_observation(mut previous: BindingSafety, name: Option<&str>) {
    let ghost before = binding_safety_flags(previous);
    let mut none = previous;
    none.observe(None);
    let mut keys = previous;
    keys.observe(Some("record.key_sha256_1"));
    let mut associations = previous;
    associations.observe(Some("binding_generation_agent"));
    let mut preparations = previous;
    preparations.observe(Some("binding_id_1_generation_1"));
    let mut unrelated = previous;
    unrelated.observe(Some("binding_id_1_generation_10"));
    previous.observe(name);
    proof {
        reveal_strlit("record.key_sha256_1");
        reveal_strlit("binding_generation_agent");
        reveal_strlit("binding_id_1_generation_1");
        reveal_strlit("binding_id_1_generation_10");
    }
    let ghost (keys_now, associations_now, preparations_now) = binding_safety_flags(previous);
    assert((keys_now || !before.0) && (associations_now || !before.1) && (preparations_now || !before.2) && binding_safety_flags(none) == before && binding_safety_flags(unrelated) == before && binding_safety_flags(keys) == (true, before.1, before.2) && binding_safety_flags(associations) == (before.0, true, before.2) && binding_safety_flags(preparations) == (before.0, before.1, true)); // checks binding_index_observation_rule with binding_fence_cases::check_binding_index_observation in binding_documents::binding_safety_observes_only_exact_index_names
}

}
