use cma_runtime_wire::workspace::*;
use cma_runtime_wire::runtime_ledger_collection as collection;
use cma_runtime_wire::runtime_ledger_maintenance as maintenance;
verus! {

pub fn check_workspace_fields(operation_id: String, workspace_id: String, name: String, source: WorkspaceSource, depth: Option<u32>) {
    let ghost before_operation_id = operation_id;
    let ghost before_workspace_id = workspace_id;
    let ghost before_name = name;
    let ghost before_source = source;
    let ghost before_depth = depth;
    let value = workspace_fields(operation_id, workspace_id, name, source, depth);
    assert(workspace_fields_rule(before_operation_id, before_workspace_id, before_name, before_source, before_depth, value)); // checks workspace_fields_rule with check_workspace_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_seal_workspace(request: WorkspaceRequest, digest: String) {
    let ghost old = request;
    let ghost expected = digest;
    let result = seal_workspace(request, digest);
    assert(result.request_sha256@ == expected@ && workspace_same_fields(old, result)); // checks seal_workspace_rule with check_seal_workspace in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_matches_workspace(request: &WorkspaceRequest, digest: &str) {
    let result = matches_workspace(request, digest);
    assert(result == (request.request_sha256@ == digest@)); // checks matches_workspace_rule with check_matches_workspace in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_setup_fields(operation_id: String, workspace_id: String, name: String, commands: Vec<String>, limits: SetupLimits) {
    let ghost before_operation_id = operation_id;
    let ghost before_workspace_id = workspace_id;
    let ghost before_name = name;
    let ghost before_commands = commands;
    let ghost before_limits = limits;
    let value = setup_fields(operation_id, workspace_id, name, commands, limits);
    assert(setup_fields_rule(before_operation_id, before_workspace_id, before_name, before_commands, before_limits, value)); // checks setup_fields_rule with check_setup_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_seal_setup(request: WorkspaceSetupRequest, digest: String) {
    let ghost old = request;
    let ghost expected = digest;
    let result = seal_setup(request, digest);
    assert(result.request_sha256@ == expected@ && setup_same_fields(old, result)); // checks seal_setup_rule with check_seal_setup in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_matches_setup(request: &WorkspaceSetupRequest, digest: &str) {
    let result = matches_setup(request, digest);
    assert(result == (request.request_sha256@ == digest@)); // checks matches_setup_rule with check_matches_setup in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_remove_fields(operation_id: String, workspace_id: String, name: String) {
    let ghost before_operation_id = operation_id;
    let ghost before_workspace_id = workspace_id;
    let ghost before_name = name;
    let value = remove_fields(operation_id, workspace_id, name);
    assert(remove_fields_rule(before_operation_id, before_workspace_id, before_name, value)); // checks remove_fields_rule with check_remove_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_seal_remove(request: WorkspaceRemoveRequest, digest: String) {
    let ghost old = request;
    let ghost expected = digest;
    let result = seal_remove(request, digest);
    assert(result.request_sha256@ == expected@ && remove_same_fields(old, result)); // checks seal_remove_rule with check_seal_remove in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_matches_remove(request: &WorkspaceRemoveRequest, digest: &str) {
    let result = matches_remove(request, digest);
    assert(result == (request.request_sha256@ == digest@)); // checks matches_remove_rule with check_matches_remove in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_add_worktree_fields(operation_id: String, workspace: String, name: String, base: String) {
    let ghost before_operation_id = operation_id;
    let ghost before_workspace = workspace;
    let ghost before_name = name;
    let ghost before_base = base;
    let value = add_worktree_fields(operation_id, workspace, name, base);
    assert(add_worktree_fields_rule(before_operation_id, before_workspace, before_name, before_base, value)); // checks add_worktree_fields_rule with check_add_worktree_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_seal_add_worktree(request: WorktreeRequest, digest: String) {
    let ghost old = request;
    let ghost expected = digest;
    let result = seal_add_worktree(request, digest);
    assert(result.request_sha256@ == expected@ && add_worktree_same_fields(old, result)); // checks seal_add_worktree_rule with check_seal_add_worktree in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_matches_add_worktree(request: &WorktreeRequest, digest: &str) {
    let result = matches_add_worktree(request, digest);
    assert(result == (request.request_sha256@ == digest@)); // checks matches_add_worktree_rule with check_matches_add_worktree in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_remove_worktree_fields(operation_id: String, workspace: String, name: String) {
    let ghost before_operation_id = operation_id;
    let ghost before_workspace = workspace;
    let ghost before_name = name;
    let value = remove_worktree_fields(operation_id, workspace, name);
    assert(remove_worktree_fields_rule(before_operation_id, before_workspace, before_name, value)); // checks remove_worktree_fields_rule with check_remove_worktree_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_seal_remove_worktree(request: WorktreeRef, digest: String) {
    let ghost old = request;
    let ghost expected = digest;
    let result = seal_remove_worktree(request, digest);
    assert(result.request_sha256@ == expected@ && remove_worktree_same_fields(old, result)); // checks seal_remove_worktree_rule with check_seal_remove_worktree in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_matches_remove_worktree(request: &WorktreeRef, digest: &str) {
    let result = matches_remove_worktree(request, digest);
    assert(result == (request.request_sha256@ == digest@)); // checks matches_remove_worktree_rule with check_matches_remove_worktree in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_bind_connection(request: WorkspaceRequest, connection: Option<String>) {
    let ghost old = request;
    let ghost expected = connection;
    let result = bind_connection(request, connection);
    assert(bind_connection_rule(old, expected, result)); // checks bind_connection_rule with check_bind_connection in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_archive_separator(repository: &[u8], commit: &[u8]) {
    let result = archive_separator(repository, commit);
    assert(archive_locator_rule(repository@, commit@, result)); // checks archive_locator_rule with check_archive_separator in wire_workspace::archive_url_accepts_only_exact_component_and_commit_boundaries
    if let Some(separator) = result {
        assert(repository@[separator as int] == b'/' && separator >= 19);
        assert(valid_commit_rule(commit@));
    }
}
pub fn check_archive_component(part: &[u8]) {
    let accepted = valid_component(part);
    assert(accepted == archive_component_rule(part@)); // checks archive_component_rule with check_archive_component in wire_workspace::archive_url_accepts_only_exact_component_and_commit_boundaries
}
pub fn check_archive_commit(commit: &[u8]) {
    let accepted = valid_commit(commit);
    assert(accepted == valid_commit_rule(commit@)); // checks valid_commit_rule with check_archive_commit in wire_workspace::archive_url_accepts_only_exact_component_and_commit_boundaries
}

pub fn check_collection_group(group: &collection::CollectionGroup) {
    let actual = group.validate();
    assert(actual == collection::collection_group_rule(group)); // checks collection_group_rule with check_collection_group in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_page_fields(page: &collection::LedgerCandidatePageV1) {
    let actual = collection::page_fields_valid(page);
    assert(actual == collection::page_fields_rule(page)); // checks page_fields_rule with check_page_fields in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_request_fields(request: &collection::CollectionRequest) {
    let actual = collection::request_fields_valid(request);
    assert(actual == collection::request_fields_rule(request)); // checks request_fields_rule with check_request_fields in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_page_matches(request: &collection::CollectionRequest, page: &collection::LedgerCandidatePageV1, digest: &str) {
    let actual = collection::page_matches(request, page, digest);
    assert(actual == collection::page_matches_rule(request, page, digest@)); // checks page_matches_rule with check_page_matches in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_batch_fields(observation: &collection::CollectionObservation, request: &collection::CollectionRequest, hash: &str) {
    let actual = collection::batch_fields_valid(observation, request, hash);
    assert(actual == collection::batch_fields_rule(observation, request, hash@)); // checks batch_fields_rule with check_batch_fields in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_group_equal(left: &collection::CollectionGroup, right: &collection::CollectionGroup) {
    let actual = collection::group_equal(left,right);
    assert(actual == collection::groups_equal(left,right)); // checks groups_equal with check_group_equal in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_contains_group(groups: &[collection::CollectionGroup], group: &collection::CollectionGroup) {
    let actual=collection::contains_group(groups, group);
    assert(actual == collection::page_has_group(groups@, group)); // checks page_has_group with check_contains_group in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_same_revisions(left: &[collection::LedgerResourceRevisionV1], right: &[collection::LedgerResourceRevisionV1]) {
    let actual=collection::same_revisions(left,right);
    assert(actual == collection::revisions_equal(left@,right@)); // checks revisions_equal with check_same_revisions in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_group_shapes(groups: &[collection::CollectionGroup]) {
    let actual=collection::group_shapes_valid(groups);
    assert(actual == collection::group_shapes_rule(groups@)); // checks group_shapes_rule with check_group_shapes in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_ordered_keys(keys: &[String]) {
    let actual=collection::ordered_keys(keys);
    assert(actual == collection::ordered_keys_rule(keys@)); // checks ordered_keys_rule with check_ordered_keys in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_byte_order(left: &[u8], right: &[u8]) {
    let actual=collection::byte_order(left,right);
    assert(actual == collection::bytes_less(left@,right@)); // checks bytes_less with check_byte_order in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_revisions(revisions: &[collection::LedgerResourceRevisionV1]) {
    let actual=collection::revisions_valid(revisions);
    assert(actual == collection::revisions_rule(revisions@)); // checks revisions_rule with check_revisions in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_same_cursor(left: &Option<String>, right: &Option<String>) {
    let actual=collection::same_cursor(left,right);
    assert(actual == collection::same_cursor_rule(left,right)); // checks same_cursor_rule with check_same_cursor in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_evidence_fields(authority: &collection::LedgerGroupAuthorityV1, evidence: &collection::LedgerGroupEvidenceV1, request: &collection::CollectionRequest, group_key: &str, request_hash: &str, binding_hash: &str, hash: &str) {
    let actual=collection::evidence_fields_valid(authority,evidence,request,group_key,request_hash,binding_hash,hash);
    assert(actual == collection::evidence_fields_rule(authority,evidence,request,group_key@,request_hash@,binding_hash@,hash@)); // checks evidence_fields_rule with check_evidence_fields in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_candidate_wire_size() {
    let last=collection::candidate_wire_size(2097152);
    let first=collection::candidate_wire_size(2097153);
    assert(last && !first); // checks candidate_wire_size_rule with check_candidate_wire_size in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_request_wire_size() {
    let last=collection::request_wire_size(65536);
    let first=collection::request_wire_size(65537);
    assert(last && !first); // checks request_wire_size_rule with check_request_wire_size in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_observation_wire_size() {
    let last=collection::observation_wire_size(4194304);
    let first=collection::observation_wire_size(4194305);
    assert(last && !first); // checks observation_wire_size_rule with check_observation_wire_size in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_retain(value: u64, checked: bool) {
    let actual=collection::retain_if(value,checked);
    assert(actual == if checked { Some(value) } else { None }); // checks retain_checked_rule with check_retain in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_accept_page(page: collection::LedgerCandidatePageV1, accepted: &maintenance::LedgerBindingV1, checked: bool) {
    let ghost original=page; let actual=collection::accept_page(page,accepted,checked);
    assert(collection::accept_page_rule(original,accepted,checked,actual)); // checks accept_page_rule with check_accept_page in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_digest_reference(reference: &str, hash: &str) {
    let actual=collection::digest_reference_matches(reference,hash);
    assert(actual == (reference@ == "sha256:"@ + hash@)); // checks digest_reference_rule with check_digest_reference in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_artifact_size() {
    let last=maintenance::check_artifact_size(8192);
    let first=maintenance::check_artifact_size(8193);
    assert(last.is_ok() && first == Err(maintenance::LedgerBindingRefusal::Oversized)); // checks artifact_size_refusal_rule with check_artifact_size in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}
pub fn check_artifact_copy(bytes: &[u8], binding: maintenance::LedgerBindingV1, digest: String)
    requires maintenance::ledger_binding_rule(&binding).is_ok(),
{
    let ghost old = binding; let ghost hash = digest@;
    let artifact = maintenance::from_observed(bytes, binding, digest);
    assert(maintenance::artifact_facts(&artifact) == (bytes@, hash, old)); // checks artifact_copy_rule with check_artifact_copy in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}
pub fn check_artifact_accepted(parsed: Result<maintenance::LedgerBindingArtifactV1, maintenance::LedgerBindingRefusal>, accepted: &maintenance::LedgerBindingV1) {
    let ghost old=parsed;
    let actual=maintenance::require_accepted(parsed,accepted);
    assert(maintenance::artifact_accepted_rule(old,accepted,actual)); // checks artifact_accepted_rule with check_artifact_accepted in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}

}
