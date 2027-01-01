use cma::store::resource_access::execution::erasure::removal_rules::{abort_removal, confirmed_removal};
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn a_staging_error_takes_the_abort_path() {
    let refused = abort_removal(&Err::<(u64, u64), _>(17u8));
    let staged = abort_removal(&Ok::<_, u8>((4u64, 7u64)));
    assert(refused && !staged); // checks erasure_abort_removal_rule with a_staging_error_takes_the_abort_path in store::resource_access::execution::erasure::removal_rules_tests::execution_removal_preserves_the_staging_and_commit_results
}

fn only_an_acknowledged_delete_releases_the_exact_count() {
    let committed = confirmed_removal::<(), _>(CommitResolution::Committed, 9u64);
    let empty = confirmed_removal::<(), _>(CommitResolution::Committed, 0u64);
    let unknown = confirmed_removal(CommitResolution::Unknown(()), 9);
    let retry = confirmed_removal(CommitResolution::Retry(()), 9);
    let failed = confirmed_removal(CommitResolution::Failed(()), 9);
    let counts = (4u64, 7u64);
    let execution = confirmed_removal::<(), _>(CommitResolution::Committed, counts);
    let uncertain = confirmed_removal(CommitResolution::Unknown(()), counts);
    assert(committed == Some(9) && empty == Some(0) && unknown is None && retry is None && failed is None && execution == Some((4, 7)) && uncertain is None); // checks erasure_companion_commit_rule with only_an_acknowledged_delete_releases_the_exact_count in store::resource_access::execution::erasure::removal_rules_tests::companion_erasure_publishes_only_the_acknowledged_delete_count
}

}
