use cma_core_store::snapshot_batched_children::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_the_original_large_row_tag_requests_fallback() {
        let workspace = child_envelope("workspace");
        let large = child_envelope("oversized");
        let other = child_envelope("oversized-agent");
        assert(workspace is Workspace && large is Oversized && other is Unknown); // checks child_envelope_rule as snapshot-batched-child-envelope with snapshot_batched_children_client::only_the_original_large_row_tag_requests_fallback in snapshot_batched_children::agent_projection_precedes_the_envelope_size_check
    }

    pub fn agent_projection_sits_between_match_and_size_check() {
        let slot = agent_projection_index();
        assert(slot > 0 && slot < 2); // checks agent_projection_index_rule as snapshot-batched-projection-slot with snapshot_batched_children_client::agent_projection_sits_between_match_and_size_check in snapshot_batched_children::agent_projection_precedes_the_envelope_size_check
    }
}
