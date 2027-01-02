use cma_core_store::operation_rules::restart_observation_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_retry_start() {
    let retry = retry_start(true, 1, 2);
    let exhausted = retry_start(true, 2, 2);
    let permanent = retry_start(false, 1, 2);
    assert(retry && !exhausted && !permanent); // checks retry_start_rule with restart_observation_rules_client::check_retry_start in restart_observation_rules::restart_start_retries_only_with_an_attempt_left
}

pub fn check_teardown_revision() {
    let exact = teardown_revision(4, 5, 5);
    let advanced = teardown_revision(4, 5, 6);
    let ahead = teardown_revision(4, 5, 4);
    let skipped = teardown_revision(4, 6, 6);
    let overflow = teardown_revision(u64::MAX, -1, u64::MAX);
    assert(exact && advanced && !ahead && !skipped && !overflow); // checks teardown_revision_rule with restart_observation_rules_client::check_teardown_revision in restart_observation_rules::teardown_requires_a_nonnegative_successor_at_or_before_the_agent
}

} // verus!
