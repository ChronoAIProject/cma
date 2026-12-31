use cma_core_store::workspace_worker_store::scoped_evidence::rules::{
    claim_error, claim_input, claim_path, cursor_filter, decoded_victims, origin_field,
    origin_present, parent_lock, parent_read, preparing_probe_input, victim_fields, ClaimPath,
};
use cma_operation_runner::claim::{workspace_probe, ProbeCustody};
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;

verus! {

pub fn only_the_two_named_victim_fields_are_allowed() {
    let fields = victim_fields(Some(2));
    let extra = victim_fields(Some(3));
    let missing = victim_fields(None);
    let ghost selected = fields;
    let ghost exact = (selected matches Some(keys) && keys.agents@ == "agents"@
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

pub fn parent_read_requires_matching_owner_without_maintenance(id: &str, owner: &str) {
    let read = parent_read(id, 7, owner);
    let ghost exact = read.id.0@ == "_id"@ && read.id.1@ == id@
        && read.shard.0@ == "shard_id"@ && read.shard.1 == 7
        && read.owner.0@ == "owner"@ && read.owner.1@ == owner@
        && read.maintenance.0@ == "ledger_maintenance"@
        && read.maintenance.1@ == "$exists"@ && !read.maintenance.2;
    assert(exact); // checks workspace_parent_read with scoped_evidence_client::parent_read_requires_matching_owner_without_maintenance in workspace_scoped_evidence::numbered_claim_keeps_exact_parent_and_decline_boundaries
}

pub fn parent_lock_reuses_the_same_read_and_exact_shard(id: &str, owner: &str) {
    let read = parent_read(id, 7, owner);
    let ghost original = read;
    let plan = parent_lock(read, 17);
    let ghost exact = plan.read == original && plan.revision.0@ == "revision"@ && plan.revision.1 == 17
        && plan.shard_expression@ == "$expr"@ && plan.exact@ == "$eq"@
        && plan.stored_shard@ == "$shard_id"@ && plan.conjunction@ == "$and"@
        && plan.update@ == "$inc"@ && plan.fence.0@ == "runtime_writer_claim_fence"@ && plan.fence.1 == 1;
    assert(exact); // checks workspace_parent_lock with scoped_evidence_client::parent_lock_reuses_the_same_read_and_exact_shard in workspace_scoped_evidence::numbered_claim_keeps_exact_parent_and_decline_boundaries
}

pub fn only_transient_driver_errors_decline() {
    let transient = claim_error(true, 7u64);
    let permanent = claim_error(false, 8u64);
    assert(transient == Ok(()) && permanent == Err(8u64)); // checks workspace_claim_error with scoped_evidence_client::only_transient_driver_errors_decline in workspace_scoped_evidence::numbered_claim_keeps_exact_parent_and_decline_boundaries
}

pub fn creation_is_chosen_only_for_preparing_workspace() {
    let create = claim_path(WorkspaceStatus::Preparing);
    let remove = claim_path(WorkspaceStatus::Removing);
    let stale = claim_path(WorkspaceStatus::Ready);
    assert(create is Creation && remove is Removal && stale is Removal); // checks workspace_claim_path with scoped_evidence_client::creation_is_chosen_only_for_preparing_workspace in workspace_scoped_evidence::numbered_claim_keeps_exact_parent_and_decline_boundaries
}

pub fn creation_probe_keeps_the_selected_preparing_route_and_custody() {
    let creation = claim_path(WorkspaceStatus::Preparing);
    match creation {
        ClaimPath::Creation(preparing) => {
            let input = preparing_probe_input(preparing, false, false, false, 0, 1, None);
            let exact = input.preparing && !input.operation_present
                && !input.resolved_commit_present && !input.prepare_recovery_present
                && input.attempts == 0 && (input.custody matches ProbeCustody::Mongo {
                    staged_work_fence, binding_matches,
                } && staged_work_fence == 1 && binding_matches.is_none());
            assert(exact); // checks workspace_preparing_probe_input with scoped_evidence_client::creation_probe_keeps_the_selected_preparing_route_and_custody in workspace_scoped_evidence::first_workspace_creation_probe_uses_the_selected_preparing_route
            let first = workspace_probe(input);
            let recovery = workspace_probe(preparing_probe_input(
                preparing, false, false, true, 0, 1, None,
            ));
            let existing = workspace_probe(preparing_probe_input(
                preparing, true, false, false, 0, 2, Some(true),
            ));
            assert(first is Start && recovery is Decline && existing is Decode);
        },
        ClaimPath::Removal => { assert(false); },
    }
}

pub fn numbered_claim_requires_the_actual_work_and_row() {
    let missing = claim_input(None::<u64>);
    let exact = claim_input(Some(17u64));
    assert(missing == Err(()) && exact == Ok(17u64)); // checks workspace_claim_input with scoped_evidence_client::numbered_claim_requires_the_actual_work_and_row in workspace_scoped_evidence::numbered_claim_keeps_exact_parent_and_decline_boundaries
}

}
