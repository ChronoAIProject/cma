use cma_core_store::agent_log_segments::capture_point_context::PointFormat;
use cma_core_store::agent_log_segments::writer_bootstrap::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn a_changed_source_is_not_published() {
    let own = staged_source_current(PointFormat::Legacy, &1u8, &1, same);
    let changed = staged_source_current(PointFormat::Legacy, &1u8, &2, same);
    let adopted = staged_source_current(PointFormat::Segmented, &1u8, &1, same);
    assert(own && !changed && !adopted); // checks staged_publication_source_rule with writer_bootstrap_client::a_changed_source_is_not_published in agent_log_writer_commit::a_staged_generation_belongs_to_one_lease
}

pub fn a_generation_needs_a_positive_fence() {
    let first = staged_generation(1);
    let none = staged_generation(0);
    let negative = staged_generation(-1);
    assert(first == Some(1u64) && none is None && negative is None); // checks staged_generation_rule with writer_bootstrap_client::a_generation_needs_a_positive_fence in agent_log_writer_commit::a_staged_generation_belongs_to_one_lease
}

pub fn a_lease_is_renewed_after_64_rows() {
    let before = renews_lease(63);
    let full = renews_lease(64);
    let after = renews_lease(65);
    assert(full && !before && !after); // checks staged_renewal_rule with writer_bootstrap_client::a_lease_is_renewed_after_64_rows in agent_log_writer_commit::a_staged_generation_belongs_to_one_lease
}

pub fn an_unknown_commit_is_not_aborted() {
    let committed = staged_commit::<u8>(&CommitResolution::Committed);
    let unknown = staged_commit(&CommitResolution::Unknown(1u8));
    let failed = staged_commit(&CommitResolution::Failed(1u8));
    assert(committed is Renewed && unknown is Unresolved && failed is Abort); // checks staged_commit_rule with writer_bootstrap_client::an_unknown_commit_is_not_aborted in agent_log_writer_commit::a_staged_generation_belongs_to_one_lease
}

}
