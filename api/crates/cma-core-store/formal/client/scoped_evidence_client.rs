use cma_core_store::workspace_worker_store::scoped_evidence::rules::{
    cursor_filter, decoded_victims, origin_field, origin_present, victim_fields,
};
use vstd::prelude::*;

verus! {

pub fn only_the_two_named_victim_fields_are_allowed() {
    let fields = victim_fields(Some(2));
    let extra = victim_fields(Some(3));
    let missing = victim_fields(None);
    let ghost exact = (fields matches Some(keys) && keys.agents@ == "agents"@
        && keys.worktrees@ == "worktrees"@) && extra.is_none() && missing.is_none();
    assert(exact); // checks workspace_victim_fields with scoped_evidence_client::only_the_two_named_victim_fields_are_allowed in workspace_scoped_evidence::victim_document_requires_exact_decodable_arrays
}

pub fn both_victim_arrays_must_decode() {
    let exact = decoded_victims(Some(17u32), Some(23u16));
    let missing_agents = decoded_victims(None::<u32>, Some(23u16));
    let missing_trees = decoded_victims(Some(17u32), None::<u16>);
    assert(exact == Some((17u32, 23u16)) && missing_agents.is_none() && missing_trees.is_none()); // checks workspace_victim_decoding with scoped_evidence_client::both_victim_arrays_must_decode in workspace_scoped_evidence::victim_document_requires_exact_decodable_arrays
}

pub fn document_uses_the_exact_origin_key() {
    let field = origin_field();
    assert(field@ == "admitted_fence"@); // checks workspace_origin_field with scoped_evidence_client::document_uses_the_exact_origin_key in workspace_scoped_evidence::origin_is_conservative_for_wrong_document_shape_and_null
}

pub fn missing_document_is_conservatively_present() {
    let malformed = origin_present(None);
    let absent = origin_present(Some(false));
    let stored = origin_present(Some(true));
    assert(malformed && !absent && stored); // checks workspace_origin_presence with scoped_evidence_client::missing_document_is_conservatively_present in workspace_scoped_evidence::origin_is_conservative_for_wrong_document_shape_and_null
}

pub fn workspace_continuation_uses_exact_sort_keys(ready: &str, id: &str) {
    let query = cursor_filter(ready, id);
    let ghost exact = query.conjunction@ == "$and"@ && query.alternatives@ == "$or"@
        && query.ready_field@ == "work_ready_at"@ && query.id_field@ == "_id"@
        && query.later@ == "$gt"@ && query.ready_at@ == ready@ && query.workspace@ == id@;
    assert(exact); // checks workspace_cursor_filter with scoped_evidence_client::workspace_continuation_uses_exact_sort_keys in workspace_scoped_evidence::discovery_preserves_cursor_identity_and_protocol
}

}
