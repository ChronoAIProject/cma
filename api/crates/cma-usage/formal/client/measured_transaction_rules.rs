use cma_usage::{allocated_project_rules::ProjectCommit, measured_transaction_rules::*};
use vstd::prelude::*;
verus! {
pub fn measured_commit_returns_the_body_value_only_after_commit() {
    let committed = measured_transaction_finish(ProjectCommit::<u16>::Committed, 41u64);
    let retry = measured_transaction_finish(ProjectCommit::<u16>::Retry, 41u64);
    let failure = measured_transaction_finish(ProjectCommit::Failed(19u16), 41u64);
    assert(committed == Some(Ok(41)) && retry.is_none() && failure == Some(Err(19))); // checks measured_transaction_finish_rule as measured_transaction_finish with measured_transaction_rules::measured_commit_returns_the_body_value_only_after_commit in measured_transaction_boundary::measured_commit_keeps_the_original_value_or_error
}

}
