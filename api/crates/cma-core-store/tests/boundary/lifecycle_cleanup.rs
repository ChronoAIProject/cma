use cma_core_store::lifecycle_execution::cleanup_rules::{
    cleanup_aborts, cleanup_next, cleanup_parent_released, CleanupNext, CleanupResult,
};

#[test]
fn only_the_expected_parent_without_a_reuse_cleanup_is_released() {
    assert!(cleanup_parent_released(true, false));
    assert!(!cleanup_parent_released(false, false));
    assert!(!cleanup_parent_released(true, true));
    assert!(!cleanup_parent_released(false, true));
}

#[test]
fn every_result_has_one_continuation() {
    use CleanupNext::{Commit, Complete, Refuse, Retry};

    for (result, next, aborts) in [
        (CleanupResult::StartFailed { transient: true }, Retry, false),
        (
            CleanupResult::StartFailed { transient: false },
            Refuse,
            false,
        ),
        (CleanupResult::BodyApplied, Commit, false),
        (CleanupResult::BodyRefused, Refuse, true),
        (CleanupResult::BodyFailed { transient: true }, Retry, true),
        (CleanupResult::BodyFailed { transient: false }, Refuse, true),
        (CleanupResult::Committed, Complete, false),
        (CleanupResult::CommitAborted, Retry, false),
        (CleanupResult::CommitUnresolved, Refuse, false),
    ] {
        assert_eq!(cleanup_next(result), next, "{result:?}");
        assert_eq!(cleanup_aborts(result), aborts, "{result:?}");
    }
}
