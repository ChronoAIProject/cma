use cma_core_store::channel_storage_retention::rules::{allocation_lookup, root_fields};
use vstd::prelude::*;

verus! {

pub fn root_allocation_uses_the_three_stored_alternatives() {
    let fields = root_fields();
    assert(fields.alternatives@ == "$or"@ && fields.creates_sandbox.0@ == "creates_sandbox"@ && fields.creates_sandbox.1); // checks channel_root_fields_rule with root_allocation_uses_the_three_stored_alternatives in channel_storage_retention::contract_tests::retained_root_filter_preserves_stored_field_names
    assert(fields.placement_kind@ == "record.placement.kind"@ && fields.excluded@ == "$nin"@);
    assert(fields.reuse_parent@ == "reuse_parent"@ && fields.existing_agent@ == "existing_agent"@);
    assert(fields.sandbox_admission@ == "sandbox_admission"@ && fields.present.0@ == "$exists"@ && fields.present.1);
}

pub fn a_marker_wins_and_either_lookup_uses_the_original_sandbox(sandbox_id: &str) {
    let marked = allocation_lookup(true, sandbox_id);
    let unmarked = allocation_lookup(false, sandbox_id);
    assert(marked is None && (unmarked matches Some(lookup) && lookup.alternatives@ == "$or"@ && lookup.admission_id@ == "sandbox_admission.sandbox_id"@ && lookup.placement_id@ == "record.placement.target.sandbox_id"@ && lookup.sandbox_id@ == sandbox_id@)); // checks channel_retained_allocation_rule with a_marker_wins_and_either_lookup_uses_the_original_sandbox in channel_storage_retention::contract_tests::retained_root_filter_preserves_stored_field_names
    let concrete = allocation_lookup(false, "sbx_channel");
    assert(concrete matches Some(lookup) && lookup.sandbox_id@ == "sbx_channel"@);
}

}
