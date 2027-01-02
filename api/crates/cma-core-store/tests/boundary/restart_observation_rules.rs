use cma_core_store::operation_rules::restart_observation_rules::*;

#[test]
fn restart_start_retries_only_with_an_attempt_left() {
    assert!(retry_start(true, 1, 2));
    assert!(!retry_start(true, 2, 2));
    assert!(!retry_start(false, 1, 2));
}

#[test]
fn teardown_requires_a_nonnegative_successor_at_or_before_the_agent() {
    assert!(teardown_revision(4, 5, 5));
    assert!(teardown_revision(4, 5, 6));
    assert!(!teardown_revision(4, 5, 4));
    assert!(!teardown_revision(4, 6, 6));
    assert!(!teardown_revision(u64::MAX, -1, u64::MAX));
}
