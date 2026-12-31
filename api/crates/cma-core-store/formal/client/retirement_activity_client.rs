use cma_core_store::retirement_archive::activity_rules::{activity_probe, activity_selection};
use vstd::prelude::*;

verus! {

pub fn activity_probe_only_reads_encoded_resource_paths() {
    let probe = activity_probe();
    assert(probe.collection@ == "activity"@ && probe.kind_field@ == "record.target.kind"@ && probe.kind@ == "resource"@ && probe.target_field@ == "record.target.id"@ && probe.encoded_path@ == "^/.*%"@ && probe.timeout_seconds == 30); // checks archive_activity_probe_rule with activity_probe_only_reads_encoded_resource_paths in archive_census_and_ambiguous_commit_agree_with_snapshot_readback
}

pub fn activity_ownership_uses_the_original_ids(resources: &[u64], sandboxes: &[u64]) {
    let refused = activity_selection(true, resources, sandboxes);
    let allowed = activity_selection(false, resources, sandboxes);
    assert(refused is None && (allowed matches Some(plan) && plan.resources@ == resources@ && plan.sandboxes@ == sandboxes@ && plan.sandbox_prefix@ == "sandbox:"@ && plan.api_path@ == "^/api/v1/"@ && plan.target_expression@ == "$record.target.id"@ && plan.empty_target@ == ""@ && plan.segment_separator@ == "/"@ && plan.matches_greater_than == 0)); // checks archive_activity_selection_rule with activity_ownership_uses_the_original_ids in archive_census_and_ambiguous_commit_agree_with_snapshot_readback
    let literal = activity_selection(false, &[42u64], &[13u64]);
    assert(literal matches Some(plan) && plan.resources@ == seq![42u64] && plan.sandboxes@ == seq![13u64]);
}

}
