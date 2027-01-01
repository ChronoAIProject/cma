use cma_sandbox_ops::agent_worker::retained_retry_outcome_rules::{
    retained_retry_outcome, RetainedRetryFailure, RetainedRetryOutcome,
};
use vstd::prelude::*;

verus! {

pub fn check_retained_retry_outcome_rule() {
    let conflict = retained_retry_outcome::<u64>(RetainedRetryFailure::StoreConflict);
    let retry = retained_retry_outcome(RetainedRetryFailure::AttachmentRetry { current: true, error: 41u64 });
    let lost = retained_retry_outcome(RetainedRetryFailure::AttachmentRetry { current: false, error: 53u64 });
    let other = retained_retry_outcome(RetainedRetryFailure::Other(67u64));
    let ghost keeps_the_original_result = conflict is Skip && retry is RecordRuntimeUnavailable
        && lost == RetainedRetryOutcome::Propagate(53u64)
        && other == RetainedRetryOutcome::Propagate(67u64);
    assert(keeps_the_original_result); // checks retained_retry_outcome_rule with check_retained_retry_outcome_rule in retained_connection::retained_retry_outcome_preserves_conflict_and_original_failures
}

}
