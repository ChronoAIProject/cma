use cma_runtime_wire::workspace::*;
use cma_runtime_wire::byte_sink as bs;
use cma_runtime_wire::runtime_ledger_retirement as retirement;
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
    assert(value.operation_id@ == before_operation_id@); // checks workspace_fields_rule with check_workspace_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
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
    assert(value.commands@ == before_commands@); // checks setup_fields_rule with check_setup_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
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
    assert(value.name@ == before_name@); // checks remove_fields_rule with check_remove_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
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
    assert(value.base@ == before_base@); // checks add_worktree_fields_rule with check_add_worktree_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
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
    assert(value.workspace@ == before_workspace@); // checks remove_worktree_fields_rule with check_remove_worktree_fields in wire_workspace::workspace_legacy_digest_frames_are_literal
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
    assert(result.repository_connection_id == expected); // checks bind_connection_rule with check_bind_connection in wire_workspace::workspace_legacy_digest_frames_are_literal
}

pub fn check_archive_separator(repository: &[u8], commit: &[u8]) {
    let result = archive_separator(repository, commit);
    assert(match result { Some(separator) => valid_commit_rule(commit@) && archive_parts_rule(repository@, separator as int), None => !valid_commit_rule(commit@) || !(exists |i: int| archive_parts_rule(repository@,i)) }); // checks archive_locator_rule with check_archive_separator in wire_workspace::archive_url_accepts_only_exact_component_and_commit_boundaries
    if let Some(separator) = result {
        assert(repository@[separator as int] == b'/' && separator >= 19);
        assert(valid_commit_rule(commit@));
    }
}
pub fn check_archive_component(part: &[u8]) {
    let accepted = valid_component(part);
    assert(accepted ==> 1 <= part.len() <= 100); // checks archive_component_rule with check_archive_component in wire_workspace::archive_url_accepts_only_exact_component_and_commit_boundaries
}
pub fn check_archive_commit(commit: &[u8]) {
    let accepted = valid_commit(commit);
    assert(accepted ==> commit.len() == 40); // checks valid_commit_rule with check_archive_commit in wire_workspace::archive_url_accepts_only_exact_component_and_commit_boundaries
}

pub fn check_collection_group(group: &collection::CollectionGroup) {
    let actual = group.validate();
    assert(actual ==> match group { collection::CollectionGroup::Agent { agent_id } => vstd::utf8::encode_utf8(agent_id@).len() <= 256, collection::CollectionGroup::Worktree { workspace, name } => vstd::utf8::encode_utf8(workspace@).len() <= 256 && vstd::utf8::encode_utf8(name@).len() <= 256 }); // checks collection_group_rule with check_collection_group in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_page_fields(page: &collection::LedgerCandidatePageV1) {
    let actual = collection::collection_decision_proofs::page_fields_valid(page);
    assert(actual ==> page.active_revision > 0); // checks page_fields_rule with check_page_fields in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_request_fields(request: &collection::CollectionRequest) {
    let actual = collection::collection_decision_proofs::request_fields_valid(request);
    assert(actual ==> request.active_revision > 0); // checks request_fields_rule with check_request_fields in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_page_matches(request: &collection::CollectionRequest, page: &collection::LedgerCandidatePageV1, digest: &str) {
    let actual = collection::collection_decision_proofs::page_matches(request, page, digest);
    assert(actual ==> request.active_revision == page.active_revision); // checks page_matches_rule with check_page_matches in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_batch_fields(observation: &collection::CollectionObservation, request: &collection::CollectionRequest, hash: &str) {
    let actual = collection::collection_decision_proofs::batch_fields_valid(observation, request, hash);
    assert(actual ==> observation.dependencies_read <= 256); // checks batch_fields_rule with check_batch_fields in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_group_equal(left: &collection::CollectionGroup, right: &collection::CollectionGroup) {
    let actual = collection::collection_decision_proofs::group_equal(left,right);
    assert(actual == match (left,right) { (collection::CollectionGroup::Agent { agent_id: a }, collection::CollectionGroup::Agent { agent_id: b }) => a@==b@, (collection::CollectionGroup::Worktree {workspace:a,name:n},collection::CollectionGroup::Worktree {workspace:b,name:m}) => a@==b@ && n@==m@, _=>false }); // checks groups_equal with check_group_equal in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_contains_group(groups: &[collection::CollectionGroup], group: &collection::CollectionGroup) {
    let actual=collection::collection_decision_proofs::contains_group(groups, group);
    assert(groups@.len() > 0 && collection::groups_equal(&groups@[0], group) ==> actual); // checks page_has_group with check_contains_group in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_same_revisions(left: &[collection::LedgerResourceRevisionV1], right: &[collection::LedgerResourceRevisionV1]) {
    let actual=collection::collection_decision_proofs::same_revisions(left,right);
    assert(actual ==> left.len() == right.len()); // checks revisions_equal with check_same_revisions in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_group_shapes(groups: &[collection::CollectionGroup]) {
    let actual=collection::collection_decision_proofs::group_shapes_valid(groups);
    assert(actual ==> groups.len() <= 64); // checks group_shapes_rule with check_group_shapes in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_ordered_keys(keys: &[String]) {
    let actual=collection::collection_decision_proofs::ordered_keys(keys);
    assert(actual && keys@.len() > 1 ==> collection::bytes_less(vstd::utf8::encode_utf8(keys@[0]@), vstd::utf8::encode_utf8(keys@[1]@))); // checks ordered_keys_rule with check_ordered_keys in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_byte_order(left: &[u8], right: &[u8]) {
    let actual=collection::collection_decision_proofs::byte_order(left,right);
    assert(actual ==> left@ != right@); // checks bytes_less with check_byte_order in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_revisions(revisions: &[collection::LedgerResourceRevisionV1]) {
    let actual=collection::collection_decision_proofs::revisions_valid(revisions);
    assert(actual ==> revisions.len() <= 256); // checks revisions_rule with check_revisions in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_same_cursor(left: &Option<String>, right: &Option<String>) {
    let actual=collection::collection_decision_proofs::same_cursor(left,right);
    assert(left is None && right is None ==> actual); // checks same_cursor_rule with check_same_cursor in wire_workspace::ledger_length_prefixed_identities_are_literal
}

pub fn check_evidence_fields(authority: &collection::LedgerGroupAuthorityV1, evidence: &collection::LedgerGroupEvidenceV1, request: &collection::CollectionRequest, group_key: &str, request_hash: &str, binding_hash: &str, hash: &str) {
    let actual=collection::collection_decision_proofs::evidence_fields_valid(authority,evidence,request,group_key,request_hash,binding_hash,hash);
    assert(actual ==> authority.decision == evidence.decision); // checks evidence_fields_rule with check_evidence_fields in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_candidate_wire_size() {
    let last=collection::collection_decision_proofs::candidate_wire_size(2097152);
    let first=collection::collection_decision_proofs::candidate_wire_size(2097153);
    assert(last && !first); // checks candidate_wire_size_rule with check_candidate_wire_size in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_request_wire_size() {
    let last=collection::collection_decision_proofs::request_wire_size(65536);
    let first=collection::collection_decision_proofs::request_wire_size(65537);
    assert(last && !first); // checks request_wire_size_rule with check_request_wire_size in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_observation_wire_size() {
    let last=collection::collection_decision_proofs::observation_wire_size(4194304);
    let first=collection::collection_decision_proofs::observation_wire_size(4194305);
    assert(last && !first); // checks observation_wire_size_rule with check_observation_wire_size in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_retain(value: u64, checked: bool) {
    let actual=collection::collection_decision_proofs::retain_if(value,checked);
    assert(actual == if checked { Some(value) } else { None }); // checks retain_checked_rule with check_retain in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_accept_page(page: collection::LedgerCandidatePageV1, accepted: &maintenance::LedgerBindingV1, checked: bool) {
    let ghost original=page; let actual=collection::collection_decision_proofs::accept_page(page,accepted,checked);
    assert(actual.is_some() ==> checked); // checks accept_page_rule with check_accept_page in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_digest_reference(reference: &str, hash: &str) {
    let actual=collection::collection_decision_proofs::digest_reference_matches(reference,hash);
    assert(actual == (reference@ == "sha256:"@ + hash@)); // checks digest_reference_rule with check_digest_reference in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn check_artifact_size() {
    let last=maintenance::artifact_proofs::check_artifact_size(8192);
    let first=maintenance::artifact_proofs::check_artifact_size(8193);
    assert(last.is_ok() && first == Err(maintenance::LedgerBindingRefusal::Oversized)); // checks artifact_size_refusal_rule with check_artifact_size in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}
pub fn check_artifact_original_bytes(artifact: &maintenance::LedgerBindingArtifactV1) {
    let bytes = artifact.original_bytes();
    assert(bytes@ =~= maintenance::artifact_facts(artifact).0); // checks artifact_original_bytes with check_artifact_original_bytes in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}

pub fn check_artifact_digest_text(artifact: &maintenance::LedgerBindingArtifactV1) {
    let digest = artifact.bytes_sha256();
    assert(digest@ =~= maintenance::artifact_facts(artifact).1); // checks artifact_digest_text with check_artifact_digest_text in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}

pub fn check_artifact_copy(bytes: Vec<u8>, binding: maintenance::LedgerBindingV1, digest: String)
    requires maintenance::ledger_binding_rule(&binding).is_ok(),
{
    let ghost old = binding; let ghost hash = digest@; let ghost original_bytes = bytes@;
    let artifact = maintenance::artifact_proofs::from_observed(bytes, binding, digest);
    assert(maintenance::artifact_facts(&artifact) == (original_bytes, hash, old)); // checks artifact_copy_rule with check_artifact_copy in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}
pub fn check_artifact_accepted(parsed: Result<maintenance::LedgerBindingArtifactV1, maintenance::LedgerBindingRefusal>, accepted: &maintenance::LedgerBindingV1) {
    let ghost old=parsed;
    let actual=maintenance::artifact_proofs::require_accepted(parsed,accepted);
    assert(old.is_err() ==> actual == old); // checks artifact_accepted_rule with check_artifact_accepted in wire_workspace::binding_decoder_and_refusal_precedence_are_stable
}

pub fn check_encode_prepare(sink: &mut impl bs::ByteSink, request: &WorkspaceRequest) {
    let ghost before = sink.written();
    encode_prepare(request,sink);
    assert(sink.written() =~= before + prepare_bytes(request)); // checks encode_prepare_rule with check_encode_prepare in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_source(sink: &mut impl bs::ByteSink, request: &WorkspaceSource) {
    let ghost before = sink.written();
    encode_source(request,sink);
    assert(sink.written() =~= before + source_bytes(request)); // checks encode_source_rule with check_encode_source in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_reference(sink: &mut impl bs::ByteSink, request: &Option<String>) {
    let ghost before = sink.written();
    encode_reference(request,sink);
    assert(sink.written() =~= before + reference_bytes(request)); // checks encode_reference_rule with check_encode_reference in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_setup(sink: &mut impl bs::ByteSink, request: &WorkspaceSetupRequest) {
    let ghost before = sink.written();
    encode_setup(request,sink);
    assert(sink.written() =~= before + setup_bytes(request)); // checks encode_setup_rule with check_encode_setup in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_remove(sink: &mut impl bs::ByteSink, request: &WorkspaceRemoveRequest) {
    let ghost before = sink.written();
    encode_remove(request,sink);
    assert(sink.written() =~= before + remove_bytes(request)); // checks encode_remove_rule with check_encode_remove in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_add_worktree(sink: &mut impl bs::ByteSink, request: &WorktreeRequest) {
    let ghost before = sink.written();
    encode_add_worktree(request,sink);
    assert(sink.written() =~= before + add_worktree_bytes(request)); // checks encode_add_worktree_rule with check_encode_add_worktree in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_remove_worktree(sink: &mut impl bs::ByteSink, request: &WorktreeRef) {
    let ghost before = sink.written();
    encode_remove_worktree(request,sink);
    assert(sink.written() =~= before + remove_worktree_bytes(request)); // checks encode_remove_worktree_rule with check_encode_remove_worktree in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_commands(sink: &mut impl bs::ByteSink, commands: &[String]) {
    let ghost before = sink.written();
    encode_commands(commands,sink);
    assert(sink.written() =~= before + bs::be_u32(command_count(commands@))+command_frame_prefix(commands@,commands@.len())); // checks encode_commands_rule with check_encode_commands in wire_workspace::workspace_legacy_digest_frames_are_literal
}
pub fn check_encode_retired_agent(sink: &mut impl bs::ByteSink, agent: &str) {
    let ghost before = sink.written();
    retirement::retirement_proofs::encode_retired_agent(agent,sink);
    assert(sink.written() =~= before + retirement::retired_agent_bytes(agent@)); // checks encode_retired_agent_rule with check_encode_retired_agent in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_retired_worktree(sink: &mut impl bs::ByteSink, workspace: &str, name: &str) {
    let ghost before = sink.written();
    retirement::retirement_proofs::encode_retired_worktree(workspace,name,sink);
    assert(sink.written() =~= before + retirement::retired_worktree_bytes(workspace@,name@)); // checks encode_retired_worktree_rule with check_encode_retired_worktree in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_binding(sink: &mut impl bs::ByteSink, binding: &maintenance::LedgerBindingV1) {
    let ghost before = sink.written();
    maintenance::binding_encoding_proofs::encode_binding(binding,sink);
    assert(sink.written() =~= before + maintenance::binding_bytes(binding)); // checks encode_binding_rule with check_encode_binding in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_binding_header(sink: &mut impl bs::ByteSink, binding: &maintenance::LedgerBindingV1) {
    let ghost before = sink.written();
    maintenance::binding_encoding_proofs::encode_binding_header(binding,sink);
    assert(sink.written() =~= before + maintenance::binding_header_bytes(binding)); // checks encode_binding_header_rule with check_encode_binding_header in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_binding_scope(sink: &mut impl bs::ByteSink, binding: &maintenance::LedgerBindingV1) {
    let ghost before = sink.written();
    maintenance::binding_encoding_proofs::encode_binding_scope(binding,sink);
    assert(sink.written() =~= before + maintenance::binding_scope_bytes(binding)); // checks encode_binding_scope_rule with check_encode_binding_scope in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_binding_evidence(sink: &mut impl bs::ByteSink, binding: &maintenance::LedgerBindingV1) {
    let ghost before = sink.written();
    maintenance::binding_encoding_proofs::encode_binding_evidence(binding,sink);
    assert(sink.written() =~= before + maintenance::binding_evidence_bytes(binding)); // checks encode_binding_evidence_rule with check_encode_binding_evidence in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_binding_number(sink: &mut impl bs::ByteSink, number: u64) {
    let ghost before = sink.written();
    maintenance::binding_encoding_proofs::binding_number(number,sink);
    assert(sink.written() =~= before + bs::be_u64(8)+bs::be_u64(number)); // checks binding_number_rule with check_binding_number in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_group_key(sink: &mut impl bs::ByteSink, group: &collection::CollectionGroup) {
    let ghost before = sink.written();
    collection::collection_decision_proofs::encode_group_key(group,sink);
    assert(sink.written() =~= before + collection::group_bytes(group)); // checks encode_group_rule with check_encode_group_key in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_collection(sink: &mut impl bs::ByteSink, request: &collection::CollectionRequest, binding_hash: &str, keys: &[String]) {
    let ghost before = sink.written();
    collection::collection_decision_proofs::encode_collection(request,binding_hash,keys,sink);
    assert(sink.written() =~= before + collection::collection_bytes(request,binding_hash@,keys@)); // checks encode_collection_rule with check_encode_collection in wire_workspace::ledger_length_prefixed_identities_are_literal
}
pub fn check_encode_group_hashes(sink: &mut impl bs::ByteSink, keys: &[String]) {
    let ghost before = sink.written();
    collection::collection_decision_proofs::encode_group_hashes(keys,sink);
    assert(sink.written() =~= before + collection::group_hash_prefix(keys@,keys@.len())); // checks encode_group_hashes_rule with check_encode_group_hashes in wire_workspace::ledger_length_prefixed_identities_are_literal
}
proof fn distinct_framed_u32(before: Seq<u8>, after: Seq<u8>, left: Seq<u8>, right: Seq<u8>)
    requires left != right, left.len() <= u32::MAX, right.len() <= u32::MAX,
    ensures before + bs::framed_u32(left) + after != before + bs::framed_u32(right) + after,
{
    if before + bs::framed_u32(left) + after == before + bs::framed_u32(right) + after {
        assert(bs::framed_u32(left).len() == left.len()+4);
        assert(bs::framed_u32(right).len() == right.len()+4);
        let l = before + bs::framed_u32(left) + after;
        let r = before + bs::framed_u32(right) + after;
        assert(l.len() == before.len() + left.len() + 4 + after.len());
        assert(r.len() == before.len() + right.len() + 4 + after.len());
        assert(l.len() == r.len());
        assert(left.len() == right.len());
        assert forall |i: int| 0 <= i < left.len() implies #[trigger] left[i] == right[i] by {
            let offset = before.len() as int + 4;
            assert((before + bs::framed_u32(left) + after)[offset+i] == left[i]);
            assert((before + bs::framed_u32(right) + after)[offset+i] == right[i]);
        }
        assert(left =~= right);
    }
}
proof fn distinct_framed_u64(before: Seq<u8>, after: Seq<u8>, left: Seq<u8>, right: Seq<u8>)
    requires left != right,
    ensures before + bs::framed_u64(left) + after != before + bs::framed_u64(right) + after,
{
    if before + bs::framed_u64(left) + after == before + bs::framed_u64(right) + after {
        assert(bs::framed_u64(left).len() == left.len()+8);
        assert(bs::framed_u64(right).len() == right.len()+8);
        let l = before + bs::framed_u64(left) + after;
        let r = before + bs::framed_u64(right) + after;
        assert(l.len() == before.len() + left.len() + 8 + after.len());
        assert(r.len() == before.len() + right.len() + 8 + after.len());
        assert(l.len() == r.len());
        assert(left.len() == right.len());
        assert forall |i: int| 0 <= i < left.len() implies #[trigger] left[i] == right[i] by {
            let offset = before.len() as int + 8;
            assert((before + bs::framed_u64(left) + after)[offset+i] == left[i]);
            assert((before + bs::framed_u64(right) + after)[offset+i] == right[i]);
        }
        assert(left =~= right);
    }
}
// One covered field differs; all other covered inputs are fixed. This is a
// byte framing assertion, without any claim about SHA-256 collisions.
pub proof fn workspace_prepare_name_distinct(a: &WorkspaceRequest, b: &WorkspaceRequest)
    requires a.clone_depth==b.clone_depth, a.workspace_id@==b.workspace_id@, a.source==b.source,
        a.repository_connection_id==b.repository_connection_id,
        vstd::utf8::encode_utf8(a.name@)!=vstd::utf8::encode_utf8(b.name@), vstd::utf8::encode_utf8(a.name@).len()<=u32::MAX, vstd::utf8::encode_utf8(b.name@).len()<=u32::MAX,
    ensures prepare_bytes(a)!=prepare_bytes(b),
{
    let before=b"chrono.workspace.prepare.v2\0"@ + bs::be_u32(a.clone_depth) + bs::framed_u32(vstd::utf8::encode_utf8(a.workspace_id@));
    let after=source_bytes(&a.source)+connection_bytes(&a.repository_connection_id);
    distinct_framed_u32(before,after,vstd::utf8::encode_utf8(a.name@),vstd::utf8::encode_utf8(b.name@));
    assert(prepare_bytes(a) =~= before + bs::framed_u32(vstd::utf8::encode_utf8(a.name@)) + after);
    assert(prepare_bytes(b) =~= before + bs::framed_u32(vstd::utf8::encode_utf8(b.name@)) + after);
}
pub proof fn workspace_setup_name_distinct(a: &WorkspaceSetupRequest, b: &WorkspaceSetupRequest)
    requires a.workspace_id@==b.workspace_id@, a.timeout_seconds==b.timeout_seconds, a.total_timeout_seconds==b.total_timeout_seconds,
        a.output_limit_bytes==b.output_limit_bytes, a.commands@==b.commands@,
        vstd::utf8::encode_utf8(a.name@)!=vstd::utf8::encode_utf8(b.name@), vstd::utf8::encode_utf8(a.name@).len()<=u32::MAX, vstd::utf8::encode_utf8(b.name@).len()<=u32::MAX,
    ensures setup_bytes(a)!=setup_bytes(b),
{
    let before=b"chrono.workspace.setup.v2\0"@ + bs::framed_u32(vstd::utf8::encode_utf8(a.workspace_id@));
    let after=bs::be_u64(a.timeout_seconds)+bs::be_u64(a.total_timeout_seconds)+bs::be_u32(a.output_limit_bytes)+bs::be_u32(command_count(a.commands@))+command_frame_prefix(a.commands@,a.commands@.len());
    distinct_framed_u32(before,after,vstd::utf8::encode_utf8(a.name@),vstd::utf8::encode_utf8(b.name@));
    assert(setup_bytes(a) =~= before+bs::framed_u32(vstd::utf8::encode_utf8(a.name@))+after);
    assert(setup_bytes(b) =~= before+bs::framed_u32(vstd::utf8::encode_utf8(b.name@))+after);
}
pub proof fn workspace_remove_name_distinct(a: &WorkspaceRemoveRequest, b: &WorkspaceRemoveRequest)
    requires a.workspace_id@==b.workspace_id@, vstd::utf8::encode_utf8(a.name@)!=vstd::utf8::encode_utf8(b.name@), vstd::utf8::encode_utf8(a.name@).len()<=u32::MAX, vstd::utf8::encode_utf8(b.name@).len()<=u32::MAX,
    ensures remove_bytes(a)!=remove_bytes(b),
{
    distinct_framed_u32(b"chrono.workspace.remove.v1\0"@+bs::framed_u32(vstd::utf8::encode_utf8(a.workspace_id@)),Seq::empty(),vstd::utf8::encode_utf8(a.name@),vstd::utf8::encode_utf8(b.name@));
}
pub proof fn worktree_add_name_distinct(a: &WorktreeRequest,b: &WorktreeRequest)
    requires a.workspace@==b.workspace@, a.base@==b.base@, vstd::utf8::encode_utf8(a.name@)!=vstd::utf8::encode_utf8(b.name@), vstd::utf8::encode_utf8(a.name@).len()<=u32::MAX, vstd::utf8::encode_utf8(b.name@).len()<=u32::MAX,
    ensures add_worktree_bytes(a)!=add_worktree_bytes(b),
{
    distinct_framed_u32(b"chrono.worktree.add.v1\0"@+bs::framed_u32(vstd::utf8::encode_utf8(a.workspace@)),bs::framed_u32(vstd::utf8::encode_utf8(a.base@)),vstd::utf8::encode_utf8(a.name@),vstd::utf8::encode_utf8(b.name@));
}
pub proof fn worktree_remove_name_distinct(a: &WorktreeRef,b: &WorktreeRef)
    requires a.workspace@==b.workspace@, vstd::utf8::encode_utf8(a.name@)!=vstd::utf8::encode_utf8(b.name@), vstd::utf8::encode_utf8(a.name@).len()<=u32::MAX, vstd::utf8::encode_utf8(b.name@).len()<=u32::MAX,
    ensures remove_worktree_bytes(a)!=remove_worktree_bytes(b),
{
    distinct_framed_u32(b"chrono.worktree.remove.v1\0"@+bs::framed_u32(vstd::utf8::encode_utf8(a.workspace@)),Seq::empty(),vstd::utf8::encode_utf8(a.name@),vstd::utf8::encode_utf8(b.name@));
}
pub proof fn retired_agent_id_distinct(a: Seq<char>, b: Seq<char>)
    requires vstd::utf8::encode_utf8(a)!=vstd::utf8::encode_utf8(b),
    ensures retirement::retired_agent_bytes(a)!=retirement::retired_agent_bytes(b),
{
    distinct_framed_u64(b"chrono.runtime.ledger.retirement.v1\0"@+bs::framed_u64(vstd::utf8::encode_utf8("agent"@)),Seq::empty(),vstd::utf8::encode_utf8(a),vstd::utf8::encode_utf8(b));
}
pub proof fn retired_worktree_name_distinct(workspace:Seq<char>,a:Seq<char>,b:Seq<char>)
    requires vstd::utf8::encode_utf8(a)!=vstd::utf8::encode_utf8(b),
    ensures retirement::retired_worktree_bytes(workspace,a)!=retirement::retired_worktree_bytes(workspace,b),
{
    distinct_framed_u64(b"chrono.runtime.ledger.retirement.v1\0"@+bs::framed_u64(vstd::utf8::encode_utf8("worktree"@))+bs::framed_u64(vstd::utf8::encode_utf8(workspace)),Seq::empty(),vstd::utf8::encode_utf8(a),vstd::utf8::encode_utf8(b));
}
spec fn binding_exclusion_prefix(binding: &maintenance::LedgerBindingV1) -> Seq<u8> {
    maintenance::binding_header_bytes(binding) + maintenance::binding_scope_bytes(binding)
        + bs::framed_u64(vstd::utf8::encode_utf8(binding.candidate_sha256@))
        + bs::framed_u64(vstd::utf8::encode_utf8(binding.recovery_sha256@))
}

proof fn binding_exclusion_frame(binding: &maintenance::LedgerBindingV1)
    ensures maintenance::binding_bytes(binding) =~= binding_exclusion_prefix(binding)
        + bs::framed_u64(vstd::utf8::encode_utf8(binding.exclusion_receipt_sha256@))
        + bs::framed_u64(vstd::utf8::encode_utf8("length-prefixed-be-v1"@)),
{
}

pub proof fn binding_exclusion_digest_distinct(a: &maintenance::LedgerBindingV1,b: &maintenance::LedgerBindingV1)
    requires maintenance::binding_header_bytes(a)==maintenance::binding_header_bytes(b), maintenance::binding_scope_bytes(a)==maintenance::binding_scope_bytes(b),
        a.candidate_sha256@==b.candidate_sha256@,a.recovery_sha256@==b.recovery_sha256@,
        vstd::utf8::encode_utf8(a.exclusion_receipt_sha256@)!=vstd::utf8::encode_utf8(b.exclusion_receipt_sha256@),
    ensures maintenance::binding_bytes(a)!=maintenance::binding_bytes(b),
{
    let before = binding_exclusion_prefix(a);
    let after = bs::framed_u64(vstd::utf8::encode_utf8("length-prefixed-be-v1"@));
    let left = vstd::utf8::encode_utf8(a.exclusion_receipt_sha256@);
    let right = vstd::utf8::encode_utf8(b.exclusion_receipt_sha256@);
    assert(binding_exclusion_prefix(b) == before);
    binding_exclusion_frame(a);
    binding_exclusion_frame(b);
    distinct_framed_u64(before, after, left, right);
}
pub proof fn collection_operation_distinct(a: &collection::CollectionRequest,b: &collection::CollectionRequest,binding_hash:Seq<char>,keys:Seq<String>)
    requires a.format@==b.format@, a.page_sha256@==b.page_sha256@,a.active_revision==b.active_revision,
        a.binding==b.binding,a.groups@==b.groups@,vstd::utf8::encode_utf8(a.operation_id@)!=vstd::utf8::encode_utf8(b.operation_id@),
    ensures collection::collection_bytes(a,binding_hash,keys)!=collection::collection_bytes(b,binding_hash,keys),
{
    let before=b"chrono.runtime.ledger.collection.request.v1\0"@+bs::framed_u64(vstd::utf8::encode_utf8(a.format@));
    let after=bs::framed_u64(vstd::utf8::encode_utf8(a.page_sha256@))+bs::framed_u64(vstd::utf8::encode_utf8(binding_hash))+bs::be_u64(a.active_revision)+collection::group_hash_prefix(keys,keys.len());
    distinct_framed_u64(before,after,vstd::utf8::encode_utf8(a.operation_id@),vstd::utf8::encode_utf8(b.operation_id@));
    assert(collection::collection_bytes(a,binding_hash,keys) =~= before+bs::framed_u64(vstd::utf8::encode_utf8(a.operation_id@))+after);
    assert(collection::collection_bytes(b,binding_hash,keys) =~= before+bs::framed_u64(vstd::utf8::encode_utf8(b.operation_id@))+after);
}
pub fn check_revision_pair_at(left: &[collection::LedgerResourceRevisionV1], right: &[collection::LedgerResourceRevisionV1], index: usize)
    requires index < left.len(), index < right.len(),
{
    let actual = collection::collection_decision_proofs::same_revision_pair_at(left,right,index);
    assert(actual == (left@[index as int].revision == right@[index as int].revision && left@[index as int].resource_sha256@ == right@[index as int].resource_sha256@)); // checks revision_pair_equal with check_revision_pair_at in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}
pub fn check_ascending_revision_pair(revisions: &[collection::LedgerResourceRevisionV1], index: usize)
    requires 0 < index < revisions.len(),
{
    let actual=collection::collection_decision_proofs::ascending_revision_pair(revisions,index);
    assert(actual == collection::revision_order(revisions@[index as int - 1], revisions@[index as int])); // checks revisions_ascending_at with check_ascending_revision_pair in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}
}
// Whole retirement digest sequences use the same exact order as collection keys.
verus! {
pub fn check_retirement_digest_order(values: &[String]) {
    use cma_runtime_wire::runtime_ledger_retirement::{
        ordered, retirement_digest_less, retirement_digest_valid,
    };
    let accepted = ordered(values);
    let ghost malformed = exists |i: int| 0 <= i < values@.len()
        && !retirement_digest_valid(#[trigger] values@[i]);
    let ghost out_of_order = exists |i: int| 0 < i < values@.len()
        && !retirement_digest_less(values@[i - 1], #[trigger] values@[i]);
    assert(accepted == (values@.len() <= 16_384 && !malformed && !out_of_order)); // checks retirement_digest_order with check_retirement_digest_order in wire_workspace::retirement_digest_list_checks_every_entry
}

pub fn retirement_digest_examples(first: String, second: String, bad: String)
    requires
        cma_runtime_wire::runtime_ledger_retirement::retirement_digest_valid(first),
        cma_runtime_wire::runtime_ledger_retirement::retirement_digest_valid(second),
        cma_runtime_wire::runtime_ledger_retirement::retirement_digest_less(first, second),
        !cma_runtime_wire::runtime_ledger_retirement::retirement_digest_valid(bad),
{
    use cma_runtime_wire::runtime_ledger_retirement::ordered;
    let empty = ordered(&[]);
    let one = ordered(&[first.clone()]);
    let valid = ordered(&[first.clone(), second.clone()]);
    let bad_tail = ordered(&[first.clone(), second.clone(), bad.clone()]);
    let bad_head = ordered(&[bad, first.clone(), second.clone()]);
    let reversed = ordered(&[second, first]);
    assert(empty && one && valid && !bad_tail && !bad_head && !reversed);
}
}
