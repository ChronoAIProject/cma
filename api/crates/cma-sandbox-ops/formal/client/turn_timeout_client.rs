use cma_sandbox_ops::worker::turn_timeout_rules::turn_timeout_candidate;

verus! {
pub fn check_turn_timeout_candidate_rule(deadline: i64) {
    let policy = 44u64;
    let selected = turn_timeout_candidate(Some((&policy, true, deadline)), deadline);
    assert(selected == Some(&policy));
    let stale = turn_timeout_candidate(Some((&policy, true, 20)), 21);
    assert(stale.is_none()); // checks turn_timeout_candidate_rule with check_turn_timeout_candidate_rule in turn_timeout::turn_timeout_candidate_rule
    let dormant = turn_timeout_candidate(Some((&policy, false, deadline)), deadline);
    assert(dormant.is_none());
    let absent = turn_timeout_candidate(None::<(&u64, bool, i64)>, deadline);
    assert(absent.is_none());
}
}
