use cma_core_store::lifecycle_execution::cleanup_rules::{
    cleanup_aborts, cleanup_next, cleanup_parent_released, CleanupNext, CleanupResult,
};
use vstd::prelude::*;

verus! {
    pub fn only_the_expected_parent_is_released() {
        let expected = cleanup_parent_released(true, false);
        let changed = cleanup_parent_released(false, false);
        let cleaning = cleanup_parent_released(true, true);
        assert(expected && !changed && !cleaning); // checks cleanup_parent_released_rule with lifecycle_cleanup_client::only_the_expected_parent_is_released in lifecycle_cleanup::only_the_expected_parent_without_a_reuse_cleanup_is_released
    }

    pub fn only_a_known_abort_runs_again() {
        let again = cleanup_next(CleanupResult::BodyFailed { transient: true });
        let failed = cleanup_next(CleanupResult::BodyFailed { transient: false });
        let not_started = cleanup_next(CleanupResult::StartFailed { transient: false });
        let aborted = cleanup_next(CleanupResult::CommitAborted);
        let unresolved = cleanup_next(CleanupResult::CommitUnresolved);
        let committed = cleanup_next(CleanupResult::Committed);
        assert(again is Retry && failed is Refuse && not_started is Refuse && aborted is Retry && unresolved is Refuse && committed is Complete); // checks cleanup_next_rule with lifecycle_cleanup_client::only_a_known_abort_runs_again in lifecycle_cleanup::every_result_has_one_continuation
    }

    pub fn only_a_failed_body_is_aborted() {
        let refused = cleanup_aborts(CleanupResult::BodyRefused);
        let failed = cleanup_aborts(CleanupResult::BodyFailed { transient: true });
        let applied = cleanup_aborts(CleanupResult::BodyApplied);
        let unresolved = cleanup_aborts(CleanupResult::CommitUnresolved);
        assert(refused && failed && !applied && !unresolved); // checks cleanup_aborts_rule with lifecycle_cleanup_client::only_a_failed_body_is_aborted in lifecycle_cleanup::every_result_has_one_continuation
    }
}
