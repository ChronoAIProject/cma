use cma_access::store_inventory::{inventory_fence_count_allowed, sandbox_fence_shares_allowed};
use cma_access::store_snapshot::{
    active_shares_allowed, observation_shares_allowed, parent_inventory_rows_allowed,
    snapshot_fixed_rows_present, snapshot_query_rows_allowed, ParentInventoryRows,
};
use cma_access::{audit::AuditResource, binding::BindingLineage, revocations::{ExecutionError, FrozenRevocation}};
use cma_runtime_wire::resource_execution_protocol::{
    digest_text, number, opaque_id_text, BarrierRequestV1, Digest, EffectOutcome, ExecutionBasisV1,
    ExecutionKey, Generation, GrantFamilyKey, IndependentAuthorityV1, MemberKey, OpaqueId,
    ProtectedCapability, RevocationKeyV1,
};
use cma_sandbox_domain::share_change::ShareChange;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use vstd::string::StringSliceAdditionalSpecFns;

use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, AgentShareAudience, CredentialContext, CredentialSource,
        MembershipError, OrganizationRole, ResourceActor, ResourceAuthorityObservation,
        ResourceAuthorizationBasis, ResourceCapability, ResourceOwner, ResourceScope,
        ResourceSelector, ResourceShare, ResourceTarget, ShareMode, SharingIsolation,
    },
    AgentId, Capability, LaunchId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};

verus! {

pub fn check_activation_records(epoch: Generation) {
    use cma_access::execution_records::{activation_records, ActivationReceipt, ActivationStateV1};
    let missing = activation_records(None, ActivationReceipt::Missing);
    assert(missing == Ok(None));
    let stray = activation_records(None, ActivationReceipt::Matching);
    assert(stray == Err(ExecutionError::Corrupt));
    let inactive = activation_records(
        Some(ActivationStateV1::NeverActivated), ActivationReceipt::Missing,
    );
    assert(inactive == Ok(Some(ActivationStateV1::NeverActivated)));
    let active_without_receipt = activation_records(
        Some(ActivationStateV1::Activated { epoch }), ActivationReceipt::Missing,
    );
    assert(active_without_receipt == Err(ExecutionError::Corrupt)); // checks activation_records_result with check_activation_records in execution_records::activation_latch_requires_matching_retained_receipt
    let matched = activation_records(
        Some(ActivationStateV1::Activated { epoch }), ActivationReceipt::Matching,
    );
    assert(matched == Ok(Some(ActivationStateV1::Activated { epoch })));
    let conflicting = activation_records(
        Some(ActivationStateV1::Activated { epoch }), ActivationReceipt::Mismatched,
    );
    assert(conflicting == Err(ExecutionError::Corrupt));
}

pub fn check_agent_tool_conversation_id(value: &str) {
    proof {
        reveal_strlit("");
        reveal_strlit("A");
        assert("A"@ =~= seq!['A']);
        assert(vstd::utf8::encode_utf8(seq!['A']).len() == 1) by (compute);
        assert(!'A'.is_whitespace());
    }
    let empty = agent_tool_conversation_id("");
    assert(!empty);
    let simple = agent_tool_conversation_id("A");
    assert(simple); // checks agent_tool_conversation_id_result with check_agent_tool_conversation_id in agent_tool_authority::tool_conversation_ids_use_the_exact_utf8_and_whitespace_limits
    let valid = agent_tool_conversation_id(value);
    assert(valid ==> 1 <= value@.len() && value.spec_bytes().len() <= 512);
    assert(valid ==> !value@[0].is_whitespace() && !value@.last().is_whitespace());
}

pub fn check_agent_tool_worktree_access(status: WorktreeStatus) {
    let creating = agent_tool_worktree_access(WorktreeStatus::Creating);
    assert(creating is NeedsLiveStartFence); // checks agent_tool_worktree_access_result with check_agent_tool_worktree_access in agent_tool_authority::tool_lineage_requires_current_parents_and_attachment
    let ready = agent_tool_worktree_access(WorktreeStatus::Ready);
    assert(ready is Ready);
    let removed = agent_tool_worktree_access(WorktreeStatus::Removed);
    assert(removed is Unavailable);
    let action = agent_tool_worktree_access(status);
    assert(action is NeedsLiveStartFence <==> status is Creating);
    assert(action is Ready <==> status is Ready);
}

pub fn check_agent_tool_lineage_current(agent: &AgentId, lineage: AgentToolLineage<'_>) {
    let ghost supplied = lineage;
    let current = agent_tool_lineage_current(lineage);
    assert(current ==> supplied.sandbox_status is Active && supplied.workspace_status is Ready);
    assert(current ==> !supplied.stop_requested && supplied.stopped_at is None && supplied.deleted_at is None);
    assert(current && supplied.worktree is NeedsLiveStartFence ==> supplied.live_start_fence is Some);
    assert(current ==> supplied.attached_agent is Some
        && supplied.attached_agent->Some_0.0@ == supplied.agent.0@);
    let stopped = AgentToolLineage {
        agent, attached_agent: Some(agent), agent_status: AgentStatus::Stopping,
        stopped_at: None, deleted_at: None, stop_requested: false,
        sandbox_status: SandboxStatus::Active, workspace_status: WorkspaceStatus::Ready,
        worktree: AgentToolWorktree::Ready, live_start_fence: None,
    };
    let allowed = agent_tool_lineage_current(stopped);
    assert(!allowed); // checks agent_tool_lineage_current_result with check_agent_tool_lineage_current in agent_tool_authority::tool_lineage_requires_current_parents_and_attachment
    let restarting = AgentToolLineage {
        agent, attached_agent: Some(agent), agent_status: AgentStatus::Restarting,
        stopped_at: None, deleted_at: None, stop_requested: false,
        sandbox_status: SandboxStatus::Active, workspace_status: WorkspaceStatus::Ready,
        worktree: AgentToolWorktree::Ready, live_start_fence: None,
    };
    let allowed = agent_tool_lineage_current(restarting);
    assert(allowed);
}

pub fn check_agent_tool_initial_candidate(
    status: AgentStatus, ready_at: Option<&str>, conversation: Option<&str>,
) {
    let prior = agent_tool_initial_candidate(AgentStatus::Starting, None, Some("retained"));
    assert(!prior); // checks agent_tool_initial_candidate_result with check_agent_tool_initial_candidate in agent_tool_authority::initial_tool_enrollment_requires_unpublished_start_fence
    let initial = agent_tool_initial_candidate(AgentStatus::Starting, None, None);
    assert(initial);
    let restarting = agent_tool_initial_candidate(AgentStatus::Restarting, None, None);
    assert(!restarting);
    let candidate = agent_tool_initial_candidate(status, ready_at, conversation);
    assert(candidate ==> status is Starting && ready_at is None && conversation is None);
    assert(status is Starting && ready_at is None && conversation is None ==> candidate);
}

pub fn check_agent_tool_enrollment_fence(live_fence: Option<u64>) {
    let expired = agent_tool_enrollment_fence(None);
    assert(!expired); // checks agent_tool_enrollment_fence_result with check_agent_tool_enrollment_fence in agent_tool_authority::initial_tool_enrollment_requires_unpublished_start_fence
    let live = agent_tool_enrollment_fence(Some(2));
    assert(live);
    let usable = agent_tool_enrollment_fence(live_fence);
    assert(usable <==> live_fence is Some);
}

pub fn check_agent_tool_runtime_current(stored: &str, requested: &str, generation: Option<u64>) {
    proof {
        reveal_strlit("runtime");
        reveal_strlit("other");
    }
    let stale = agent_tool_runtime_current("runtime", "runtime", Some(0));
    assert(!stale); // checks agent_tool_runtime_current_result with check_agent_tool_runtime_current in agent_tool_authority::tool_attachment_requires_that_runtime_and_a_nonzero_generation
    let other = agent_tool_runtime_current("runtime", "other", Some(1));
    assert(!other);
    let exact = agent_tool_runtime_current("runtime", "runtime", Some(1));
    assert(exact);
    let checked = agent_tool_runtime_current(stored, requested, generation);
    assert(checked ==> stored@ == requested@ && generation is Some && generation->Some_0 > 0);
    assert(stored@ == requested@ && generation is Some && generation->Some_0 > 0 ==> checked);
}

pub fn check_artifact_page_bounds(cursor: Option<&str>, limit: u16) {
    let (first_cursor, first_limit) = artifact_page_bounds(None, 1);
    assert(first_cursor is None && first_limit == 2); // checks artifact_page_bounds_result with check_artifact_page_bounds in artifact_store::artifact_pages_preserve_metadata_and_lookahead
    let largest = artifact_page_bounds(Some("art_next"), 50);
    assert(largest == (Some("art_next"), 51));
    let requested = artifact_page_bounds(cursor, limit);
    assert(requested.0 == cursor && requested.1 as int == limit as int + 1);
}

pub fn check_policy_owner_index(subject: SubjectId) {
    let owner = ResourceOwner::Organization { subject };
    let (kind, selected) = policy_owner_index(&owner);
    assert(kind@ == "organization"@); // checks policy_owner_index_result with check_policy_owner_index in store_records::resource_indexes_preserve_authority_fields
    assert(match &owner {
        ResourceOwner::Organization { subject } => selected.0@ == subject.0@,
        ResourceOwner::Person { .. } => false,
    });
    let person = ResourceOwner::Person { subject: SubjectId("person_a".to_string()) };
    let (kind, _) = policy_owner_index(&person);
    assert(kind@ == "person"@);
}

pub fn check_share_index(share: &cma_types::resource_access::ResourceShare) {
    let index = share_index(share);
    assert(index.revoked <==> share.revoked_at is Some); // checks share_index_result with check_share_index in store_records::resource_indexes_preserve_authority_fields
    assert(index.selector_kind@ == "sandbox"@ <==> share.selector is Sandbox);
    assert(index.accepted_subjects is Some <==> share.link is Some);
}

pub fn check_index_projection(fields: &[(&str, bool)]) {
    use cma_access::index_projection_matches;
    let accepted = index_projection_matches(fields);
    let ghost mismatch = exists |i: int| 0 <= i < fields@.len()
        && (#[trigger] fields@[i]).0@ != "record"@ && !fields@[i].1;
    assert(accepted == !mismatch); // checks index_projection_result with check_index_projection in store_records::resource_indexes_preserve_authority_fields
}

pub fn index_projection_examples() {
    use cma_access::index_projection_matches;
    proof! {
        reveal_strlit("owner_subject");
        reveal_strlit("revision");
        reveal_strlit("record");
    }
    let empty = index_projection_matches(&[]);
    assert(empty);
    let one = index_projection_matches(&[("revision", true)]);
    assert(one);
    let complete = index_projection_matches(&[("owner_subject", true), ("revision", true), ("record", false)]);
    assert(complete);
    let wrong_tail = index_projection_matches(&[("owner_subject", true), ("revision", false)]);
    assert(!wrong_tail);
    let wrong_head = index_projection_matches(&[("owner_subject", false), ("revision", true)]);
    assert(!wrong_head);
}

pub fn check_projected_index_field() {
    let payload = projected_index_field("record");
    assert(!payload); // checks projected_index_field_result with check_projected_index_field in store_records::resource_indexes_preserve_authority_fields
    let owner = projected_index_field("owner_subject");
    assert(owner);
}

pub fn check_manual_startup_authority(owner: &ResourceOwner, actor: &ResourceActor) {
    let continued = StartupEnvelope {
        owner, actor, api_source: true, message: true, source_reference: "create_a",
        correlation: "create_a", continuation: true, grant_revision: None, replay_principal: None,
    };
    let authorized = manual_startup_authority(&continued, "create_a");
    assert(!authorized); // checks manual_startup_authority_result with check_manual_startup_authority in startup_authority::only_original_personal_startup_message_is_admitted
    let owner = ResourceOwner::Person { subject: SubjectId("person_a".to_string()) };
    let actor = ResourceActor::Human { subject: SubjectId("person_a".to_string()) };
    let original = StartupEnvelope {
        owner: &owner, actor: &actor, api_source: true, message: true, source_reference: "create_a",
        correlation: "create_a", continuation: false, grant_revision: None, replay_principal: None,
    };
    let authorized = manual_startup_authority(&original, "create_a");
    assert(authorized);
    let authorized = manual_startup_authority(&original, "create_b");
    assert(!authorized);
}

pub fn check_execution_envelope_tag() {
    let supported = execution_envelope_tag(Some(1i32));
    assert(supported is Ok); // checks execution_envelope_result with check_execution_envelope_tag in execution_records::retained_envelopes_preserve_wire_values_and_bounds
    let unknown = execution_envelope_tag(Some(2i32));
    assert(unknown is Err && unknown->Err_0 is Corrupt);
    let absent = execution_envelope_tag(None);
    assert(absent is Err && absent->Err_0 is Corrupt);
}

pub fn check_execution_record_size() {
    let last = execution_record_size(ExecutionRecordMode::Write, 65_536);
    assert(last is Ok); // checks execution_record_size_result with check_execution_record_size in execution_records::retained_envelopes_preserve_wire_values_and_bounds
    let excess = execution_record_size(ExecutionRecordMode::Write, 65_537);
    assert(excess is Err && excess->Err_0 is Capacity);
    let retained = execution_record_size(ExecutionRecordMode::Read, 65_537);
    assert(retained is Err && retained->Err_0 is Corrupt);
}

pub fn check_erasure_attribution(owner: SubjectId, actor: &SubjectId, share: &OpaqueId) {
    let personal = ResourceOwner::Person { subject: owner };
    let keys = erasure_attribution(&personal, Some(actor), Some(share));
    assert(keys.owner is Some); // checks erasure_attribution_result with check_erasure_attribution in execution_erasure::attribution_preserves_identity_and_optional_fields
    assert(keys.actor == Some(actor) && keys.share == Some(share));
    let organization = ResourceOwner::Organization { subject: SubjectId("org_a".to_string()) };
    let keys = erasure_attribution(&organization, None, None);
    assert(keys.owner is None && keys.actor is None && keys.share is None);
}

pub fn check_erasure_key_fields(count: usize) {
    use cma_access::execution_erasure::erasure_key_count_supported;
    let full = erasure_key_count_supported(4);
    assert(full);
    let excess = erasure_key_count_supported(5);
    let permitted = erasure_key_count_supported(count);
    assert(!excess && (permitted <==> count <= 4)); // checks erasure_key_count_result with check_erasure_key_fields in execution_erasure::erasure_key_envelopes_preserve_legacy_rows_and_typed_attribution
}

pub fn check_erasure_key_field(name: &str, value: &str) {
    use cma_access::execution_erasure::erasure_key_field_supported;
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
    }
    let field = erasure_key_field_supported("a", Some("a"));
    assert(field);
    let wrong_type = erasure_key_field_supported("a", None);
    assert(!wrong_type); // checks erasure_key_field_result with check_erasure_key_field in execution_erasure::erasure_key_envelopes_preserve_legacy_rows_and_typed_attribution
    let allowed = erasure_key_field_supported(name, Some(value));
    assert(allowed <==> name.spec_bytes().len() <= 13 && value.spec_bytes().len() <= 128);
}

pub fn check_retained_grant_keys(family: &GrantFamilyKey, foreign: &str)
    requires foreign@ != opaque_id_text(&family.share_id)
{
    use cma_access::execution_erasure::retained_grant_keys;
    let keys = RetainedErasureKeys {
        sandbox_id: "sandbox", owner_subject: Some("owner"),
        actor_subject: None, share_id: Some(family.share_id.as_str()),
    };
    let legacy = retained_grant_keys(None, family);
    let exact = retained_grant_keys(Some(RetainedErasureKeys { ..keys }), family);
    assert(legacy == Ok(()) && exact == Ok(()));
    let with_actor = retained_grant_keys(
        Some(RetainedErasureKeys { actor_subject: Some("actor"), ..keys }), family,
    );
    assert(with_actor == Err(ExecutionError::Corrupt)); // checks retained_grant_keys_result with check_retained_grant_keys in execution_erasure::retained_grant_rows_require_their_share_and_origin
    let wrong_share = retained_grant_keys(Some(RetainedErasureKeys { share_id: Some(foreign), ..keys }), family);
    assert(wrong_share == Err(ExecutionError::Corrupt));
}

pub fn check_retained_grant_pair() {
    use cma_access::execution_erasure::retained_grant_pair;
    let control = 1u8;
    let receipt = 2u8;
    let absent = retained_grant_pair::<u8>(None, None);
    let complete = retained_grant_pair(Some(&control), Some(&receipt));
    assert(absent == Ok(None));
    assert(complete == Ok(Some((&control, &receipt))));
    let control_only = retained_grant_pair(Some(&control), None);
    assert(control_only == Err(ExecutionError::Corrupt)); // checks retained_grant_pair_result with check_retained_grant_pair in execution_erasure::retained_grant_rows_require_their_share_and_origin
    let receipt_only = retained_grant_pair(None, Some(&receipt));
    assert(receipt_only == Err(ExecutionError::Corrupt));
}

pub fn check_retained_grant_origin(family: &GrantFamilyKey, foreign: &Digest)
    requires digest_text(foreign) != digest_text(&family.origin)
{
    use cma_access::execution_erasure::check_retained_grant_origin;
    let exact = check_retained_grant_origin(&family.origin, family);
    assert(exact == Ok(()));
    let mismatch = check_retained_grant_origin(foreign, family);
    assert(mismatch == Err(ExecutionError::Corrupt)); // checks retained_grant_origin_result with check_retained_grant_origin in execution_erasure::retained_grant_rows_require_their_share_and_origin
}

pub fn check_retained_member_target() {
    use cma_access::execution_erasure::check_retained_member_target;
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("foreign");
    }
    let keys = RetainedErasureKeys {
        sandbox_id: "sandbox", owner_subject: None, actor_subject: None, share_id: None,
    };
    let exact = ResourceTarget::Sandbox { sandbox_id: SandboxId("sandbox".to_string()) };
    let foreign = ResourceTarget::Sandbox { sandbox_id: SandboxId("foreign".to_string()) };
    let agent = ResourceTarget::Agent { agent_id: AgentId("agent".to_string()) };
    let admitted = check_retained_member_target(&keys, &exact);
    let narrower = check_retained_member_target(&keys, &agent);
    assert(admitted == Ok(()) && narrower == Ok(()));
    let mismatch = check_retained_member_target(&keys, &foreign);
    assert(mismatch == Err(ExecutionError::Corrupt)); // checks retained_member_target_result with check_retained_member_target in execution_erasure::retained_member_and_revocation_bind_attribution
}

pub fn check_retained_revocation_keys(operation: &RevocationKeyV1) {
    use cma_access::execution_erasure::check_retained_revocation_keys;
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("owner");
        reveal_strlit("actor");
        reveal_strlit("foreign");
        assert("actor"@ =~= seq!['a', 'c', 't', 'o', 'r']);
        assert(!'a'.is_whitespace());
        assert(cma_types::resource_access::has_non_whitespace("actor"@));
    }
    let sandbox = SandboxId("sandbox".to_string());
    let owner = ResourceOwner::Person { subject: SubjectId("owner".to_string()) };
    let actor = ResourceActor::Human { subject: SubjectId("actor".to_string()) };
    let keys = RetainedErasureKeys {
        sandbox_id: "sandbox", owner_subject: Some("owner"),
        actor_subject: Some("actor"), share_id: Some(operation.family.share_id.as_str()),
    };
    let accepted = check_retained_revocation_keys(&keys, operation, &sandbox, &owner, &actor);
    assert(accepted == Ok(()));
    let foreign = RetainedErasureKeys { actor_subject: Some("foreign"), ..keys };
    let refused = check_retained_revocation_keys(&foreign, operation, &sandbox, &owner, &actor);
    assert(refused == Err(ExecutionError::Corrupt)); // checks retained_revocation_keys_result with check_retained_revocation_keys in execution_erasure::retained_member_and_revocation_bind_attribution
}

pub fn check_retained_erasure_basis(owner: Digest, actor: Digest, ancestry: Digest) {
    use cma_access::execution_erasure::{retained_erasure_basis, RetainedErasureKeys};
    proof {
        reveal_strlit("owner");
        reveal_strlit("someone else");
    }
    let basis = ExecutionBasisV1::IndependentOwner {
        owner,
        actor,
        target_ancestry: ancestry,
        capability: ProtectedCapability::Prompt,
    };
    let keys = RetainedErasureKeys {
        sandbox_id: "sandbox",
        owner_subject: Some("owner"),
        actor_subject: Some("owner"),
        share_id: None,
    };
    let exact = retained_erasure_basis(&keys, &basis);
    assert(match &basis {
        ExecutionBasisV1::IndependentOwner { owner: expected_owner, .. } =>
            exact matches Ok(Some(check)) && check.subject@ == "owner"@
                && digest_text(check.expected) == digest_text(expected_owner),
        _ => false,
    });
    let foreign = RetainedErasureKeys { actor_subject: Some("someone else"), ..keys };
    let refused = retained_erasure_basis(&foreign, &basis);
    assert(refused == Err(ExecutionError::Corrupt)); // checks retained_erasure_basis_result with check_retained_erasure_basis in execution_erasure::retained_basis_checks_actor_share_and_owner_digest
}

pub fn check_erasure_owner_digest(expected: &Digest, foreign: &Digest)
    requires digest_text(expected) != digest_text(foreign)
{
    use cma_access::execution_erasure::{check_retained_erasure_owner, RetainedErasureOwner};
    let check = RetainedErasureOwner { subject: "owner", expected };
    let accepted = check_retained_erasure_owner(&check, expected);
    assert(accepted == Ok(()));
    let refused = check_retained_erasure_owner(&check, foreign);
    assert(refused == Err(ExecutionError::Corrupt)); // checks retained_erasure_owner_result with check_erasure_owner_digest in execution_erasure::retained_basis_checks_actor_share_and_owner_digest
}

pub fn check_share_lookup_id() {
    proof {
        reveal_strlit("proposed");
        reveal_strlit("retained");
    }
    let revoke = ShareChange::Revoke { share_id: "retained".to_string() };
    let selected = share_lookup_id(&revoke, "proposed");
    assert(selected@ == "retained"@); // checks share_lookup_id_result with check_share_lookup_id in share_mutation::share_changes_preserve_mutation_keys_and_recipient_fences
    let create = ShareChange::Create {
        target_org_id: SubjectId("org".to_string()),
        mode: ShareMode::View,
    };
    let selected = share_lookup_id(&create, "proposed");
    assert(selected@ == "proposed"@);
}

pub fn check_share_recipient_fence() {
    let redeem = ShareChange::RedeemLink {
        share_id: "retained".to_string(),
        token_sha256: "token".to_string(),
        subject: SubjectId("recipient".to_string()),
    };
    let fence = share_recipient_fence(&redeem);
    assert(match fence { // checks share_recipient_fence_result with check_share_recipient_fence in share_mutation::share_changes_preserve_mutation_keys_and_recipient_fences
        ShareRecipientFence::Redeemer(subject) => subject.0@ == "recipient"@,
        _ => false,
    });
    let mut users = Vec::new();
    users.push(SubjectId("second".to_string()));
    users.push(SubjectId("first".to_string()));
    let create = ShareChange::CreateLink {
        audience: AgentShareAudience::Users { subjects: users },
        mode: ShareMode::ViewWrite,
        token_sha256: "token".to_string(),
    };
    let fence = share_recipient_fence(&create);
    assert(match fence {
        ShareRecipientFence::Users(subjects) =>
            subjects@.len() == 2 && subjects@[0].0@ == "second"@ && subjects@[1].0@ == "first"@,
        _ => false,
    });
    let public = ShareChange::CreateLink {
        audience: AgentShareAudience::Public,
        mode: ShareMode::View,
        token_sha256: "token".to_string(),
    };
    let fence = share_recipient_fence(&public);
    assert(fence is None);
}

pub fn check_lineage_fence_rows() {
    let rows = lineage_fence_rows(("sandbox", 7), None, Some(("worktree", 11)), Some(("agent", 13)));
    assert(rows@[1] == (SnapshotRoot::Workspace, None)); // checks lineage_fence_rows_result with check_lineage_fence_rows in store_snapshot::lineage_fences_preserve_order_bounds_and_agent_schemas
    assert(rows@[0] == (SnapshotRoot::Sandbox, Some(("sandbox", 7u64))));
    assert(rows@[2] == (SnapshotRoot::Worktree, Some(("worktree", 11u64))));
    assert(rows@[3] == (SnapshotRoot::Agent, Some(("agent", 13u64))));
    let complete = lineage_fence_rows(("sandbox", 7), Some(("workspace", 9)), None, None);
    assert(complete@[1] == (SnapshotRoot::Workspace, Some(("workspace", 9u64))));
    assert(complete@[2] == (SnapshotRoot::Worktree, None));
    assert(complete@[3] == (SnapshotRoot::Agent, None));
}

pub fn check_lineage_fence_revision() {
    let agent = lineage_fence_revision(9_223_372_036_854_775_807, 7, true);
    assert(match agent { // checks lineage_fence_revision_result with check_lineage_fence_revision in store_snapshot::lineage_fences_preserve_order_bounds_and_agent_schemas
        Some(row) => match row.schema {
            LineageFenceSchema::Agent(versions) => versions@[1] == 2,
            LineageFenceSchema::Current(_) => false,
        },
        None => false,
    });
    assert(match agent {
        Some(row) => row.revision == 9_223_372_036_854_775_807i64
            && match row.schema {
                LineageFenceSchema::Agent(versions) => versions@[0] == 7,
                _ => false,
            },
        None => false,
    });
    let other = lineage_fence_revision(3, 7, false);
    assert(match other {
        Some(row) => row.revision == 3
            && match row.schema {
                LineageFenceSchema::Current(version) => version == 7,
                _ => false,
            },
        None => false,
    });
    let too_large = lineage_fence_revision(9_223_372_036_854_775_808, 7, true);
    assert(too_large is None);
}

pub fn check_erasure_member_generation(newer: &GrantFamilyKey, current: &GrantFamilyKey)
    requires
        digest_text(&newer.origin) == digest_text(&current.origin),
        opaque_id_text(&newer.share_id) == opaque_id_text(&current.share_id),
        number(newer.generation) == 4,
        number(current.generation) == 3,
{
    let invalid = erasure_member_generation(newer, current);
    assert(invalid is Foreign); // checks erasure_member_generation_result with check_erasure_member_generation in execution_erasure::family_evidence_checks_generation_and_required_operations
    let earlier = erasure_member_generation(current, newer);
    assert(earlier is Earlier);
    let same = erasure_member_generation(current, current);
    assert(same is Current);
}

pub fn check_erasure_operation_observed() {
    proof {
        reveal_strlit("done");
        reveal_strlit("last");
        reveal_strlit("missing");
    }
    let mut operations = Vec::new();
    operations.push("done".to_string());
    operations.push("last".to_string());
    assert(operations@.len() == 2 && operations@[0]@ == "done"@ && operations@[1]@ == "last"@);
    assert forall |i: int| 0 <= i < operations@.len() implies
        (#[trigger] operations@[i])@ != "missing"@ by {
        assert(i == 0 || i == 1);
    };
    assert(exists |i: int| 0 <= i < operations@.len() && (#[trigger] operations@[i])@ == "last"@);
    let missing = erasure_operation_observed(Some("missing"), operations.as_slice());
    assert(!missing); // checks erasure_operation_observed_result with check_erasure_operation_observed in execution_erasure::family_evidence_checks_generation_and_required_operations
    let observed = erasure_operation_observed(Some("last"), operations.as_slice());
    assert(observed);
    let optional = erasure_operation_observed(None, operations.as_slice());
    assert(optional);
}

pub fn check_member_erasure(family: &GrantFamilyKey) {
    let retained = member_erasure(false, None, true);
    assert(retained is Retained); // checks member_erasure_result with check_member_erasure in execution_erasure::member_removal_and_family_scans_keep_their_scope_and_bounds
    let owned = member_erasure(true, Some(family), true);
    assert(match owned {
        MemberErasure::Family(key) => key == family,
        _ => false,
    });
    let foreign = member_erasure(false, Some(family), true);
    assert(match foreign {
        MemberErasure::Individual { record_barrier } => record_barrier,
        _ => false,
    });
    let unissued = member_erasure(false, None, false);
    assert(match unissued {
        MemberErasure::Individual { record_barrier } => !record_barrier,
        _ => false,
    });
}

pub fn check_erasure_family_scan() {
    let full = erasure_family_scan(256);
    assert(!full.accepts_row); // checks erasure_family_scan_result with check_erasure_family_scan in execution_erasure::member_removal_and_family_scans_keep_their_scope_and_bounds
    assert(full.query_limit == 257);
    let last = erasure_family_scan(255);
    assert(last.accepts_row && last.query_limit == 257);
}

pub fn check_erasure_family_count() {
    let missing = erasure_family_count_matches(63, 64, true);
    assert(!missing); // checks erasure_family_count_result with check_erasure_family_count in execution_erasure::member_removal_and_family_scans_keep_their_scope_and_bounds
    let exact = erasure_family_count_matches(64, 64, true);
    assert(exact);
    let closed = erasure_family_count_matches(63, 64, false);
    assert(closed);
    let excess = erasure_family_count_matches(65, 64, false);
    assert(!excess);
}

pub fn check_erasure_effect(
    registration: &Digest, foreign: &Digest, basis: &ExecutionBasisV1,
    foreign_basis: &ExecutionBasisV1, key: &MemberKey, foreign_execution: &ExecutionKey,
)
    requires
        digest_text(registration) != digest_text(foreign),
        basis is Share,
        foreign_basis is IndependentOwner,
        match key {
            MemberKey::Execution { execution } =>
                opaque_id_text(&execution.command_id) != opaque_id_text(&foreign_execution.command_id),
            _ => false,
        },
{
    let MemberKey::Execution { execution } = key else { return; };
    let member = ErasureMemberIdentity { registration, basis, member: key, effect_count: 128 };
    let wrong_registration = ErasureEffectIdentity { registration: foreign, grant: basis, execution };
    let result = erasure_effect(wrong_registration, member, true, 128, 128, Some(EffectOutcome::Rejected));
    assert(result is Corrupt); // checks erasure_effect_result with check_erasure_effect in execution_erasure::erasure_checks_corruption_before_settlement_and_requires_the_full_count
    let wrong_basis = ErasureEffectIdentity { registration, grant: foreign_basis, execution };
    let result = erasure_effect(wrong_basis, member, true, 128, 128, Some(EffectOutcome::Rejected));
    assert(result is Corrupt);
    let wrong_command = ErasureEffectIdentity { registration, grant: basis, execution: foreign_execution };
    let result = erasure_effect(wrong_command, member, true, 128, 128, Some(EffectOutcome::Rejected));
    assert(result is Corrupt);
    let effect = ErasureEffectIdentity { registration, grant: basis, execution };
    let foreign_attribution = erasure_effect(effect, member, false, 128, 128, None);
    assert(foreign_attribution is Corrupt);
    let stale = erasure_effect(effect, member, true, 127, 128, Some(EffectOutcome::Rejected));
    assert(stale is Corrupt);
    let unsettled = erasure_effect(effect, member, true, 128, 128, Some(EffectOutcome::Submitted));
    assert(unsettled is Retained);
    let settled = erasure_effect(effect, member, true, 128, 128, Some(EffectOutcome::CommitConfirmed));
    assert(settled is Settled);
}

pub fn check_erasure_effects_complete() {
    let short = erasure_effects_complete(127, 128);
    assert(!short); // checks erasure_effects_complete_result with check_erasure_effects_complete in execution_erasure::erasure_checks_corruption_before_settlement_and_requires_the_full_count
    let complete = erasure_effects_complete(128, 128);
    assert(complete);
}

pub fn check_execution_page_limit(limit: u32) {
    let bounded = execution_page_limit(limit, None);
    assert(bounded is Ok ==> bounded->Ok_0 as int == limit as int);
    let stale = execution_page_limit(32, Some(129));
    assert(stale is Err && stale->Err_0 is Capacity); // checks execution_page_limit_result with check_execution_page_limit in revocations::execution_page_bounds_preserve_limits_cursors_and_refusals
    let full = execution_page_limit(32, Some(128));
    assert(full == Ok(32i64));
    let empty = execution_page_limit(0, None);
    assert(empty is Err && empty->Err_0 is Capacity);
    let beyond = execution_page_limit(33, None);
    assert(beyond is Err && beyond->Err_0 is Capacity);
}

pub fn check_pending_revocation_plan(key: &Digest) {
    let page = pending_revocation_plan(Some(key), 32).unwrap();
    assert(page.sort.1 == 1); // checks pending_revocation_plan_result with check_pending_revocation_plan in revocation_store::pending_queries_preserve_phase_cursor_and_limit
    assert(page.phase.0@ == "phase"@ && page.phase.1@ == "pending"@);
    assert(page.sort.0@ == "_id"@);
    assert(page.after is Some && page.after->Some_0.0@ == "_id"@
        && page.after->Some_0.1@ == "$gt"@ && page.after->Some_0.2 == key);
    assert(page.limit == 32);
    let initial = pending_revocation_plan(None, 1).unwrap();
    assert(initial.after is None && initial.limit == 1);
    let invalid = pending_revocation_plan(Some(key), 33);
    assert(invalid is Err && invalid->Err_0 is Capacity);
}

pub fn check_pending_revocation_bounds(key: &Digest, limit: u32) {
    let page = pending_revocation_bounds(Some(key), 32);
    assert(page == Ok((Some(key), 32i64))); // checks pending_revocation_bounds_result with check_pending_revocation_bounds in revocation_store::pending_queries_preserve_phase_cursor_and_limit
    let initial = pending_revocation_bounds(None, 1);
    assert(initial == Ok((None, 1i64)));
    let excessive = pending_revocation_bounds(Some(key), 33);
    assert(excessive is Err && excessive->Err_0 is Capacity);
    let request = pending_revocation_bounds(Some(key), limit);
    assert(request is Ok <==> 1 <= limit <= 32);
    assert(request is Ok ==> request->Ok_0.0 == Some(key) && request->Ok_0.1 as int == limit as int);
}

pub fn check_member_page_ordinal(expected: Option<u32>, observed: u32) {
    let skipped = require_member_page_ordinal(Some(2), 3);
    assert(skipped is Err && skipped->Err_0 is Corrupt); // checks member_page_ordinal_result with check_member_page_ordinal in revocation_store::member_pages_require_exact_ordinals_and_a_complete_tail
    let matching = require_member_page_ordinal(Some(3), 3);
    assert(matching is Ok);
    let surplus = require_member_page_ordinal(None, 1);
    assert(surplus is Err && surplus->Err_0 is Corrupt);
    let checked = require_member_page_ordinal(expected, observed);
    assert(checked is Ok <==> expected == Some(observed));
}

pub fn check_member_page_tail(rows: usize, limit: u32) {
    let short = member_page_check_tail(31, 32);
    assert(short); // checks member_page_check_tail_result with check_member_page_tail in revocation_store::member_pages_require_exact_ordinals_and_a_complete_tail
    let full = member_page_check_tail(32, 32);
    assert(!full);
    let needs_check = member_page_check_tail(rows, limit);
    assert(needs_check <==> rows < limit);
}

pub fn check_member_page_end(next: Option<u32>) {
    let incomplete = require_member_page_end(Some(33));
    assert(incomplete is Err && incomplete->Err_0 is Corrupt); // checks member_page_end_result with check_member_page_end in revocation_store::member_pages_require_exact_ordinals_and_a_complete_tail
    let exhausted = require_member_page_end(None);
    assert(exhausted is Ok);
    let checked = require_member_page_end(next);
    assert(checked is Err <==> next is Some);
}

pub fn check_frozen_member_ordinals(after: u32, frozen: u32) {
    let bounds = frozen_member_ordinals(after, frozen);
    assert(bounds is Ok ==> bounds->Ok_0.0 as int == after as int && bounds->Ok_0.1 as int == frozen as int);
    let beyond = frozen_member_ordinals(65, 64);
    assert(beyond is Err && beyond->Err_0 is EvidenceMismatch); // checks frozen_member_ordinals_result with check_frozen_member_ordinals in revocations::execution_page_bounds_preserve_limits_cursors_and_refusals
    let last = frozen_member_ordinals(64, 64);
    assert(last == Ok((64i64, 64i64)));
}

pub fn check_erasure_scope_membership() {
    proof {
        reveal_strlit("sbx_a");
        reveal_strlit("sbx_b");
    }
    let scope = ["sbx_b", "sbx_a"];
    let present = erasure_scope_has_sandbox("sbx_a", &scope);
    assert(present); // checks erasure_scope_membership_result with check_erasure_scope_membership in execution_erasure::retained_erasure_keys_enforce_personal_scope
    let foreign_only = ["sbx_b"];
    let absent = erasure_scope_has_sandbox("sbx_a", &foreign_only);
    assert(!absent);
}

pub fn check_erasure_owner() {
    proof {
        reveal_strlit("sbx_a");
        reveal_strlit("sbx_b");
    }
    let keys = RetainedErasureKeys {
        sandbox_id: "sbx_a", owner_subject: Some("owner_a"),
        actor_subject: Some("actor_b"), share_id: Some("grant_a"),
    };
    let owned = owns_erasure_sandbox(&keys, "owner_a", &["sbx_b", "sbx_a"]);
    assert(owned);
    let outside = owns_erasure_sandbox(&keys, "owner_a", &["sbx_b"]);
    assert(!outside); // checks erasure_owner_result with check_erasure_owner in execution_erasure::retained_erasure_keys_enforce_personal_scope
    let actor = owns_erasure_sandbox(&keys, "actor_b", &["sbx_a"]);
    assert(!actor);
}

pub fn check_erasure_actor() {
    proof {
        reveal_strlit("sbx_a");
        reveal_strlit("sbx_b");
    }
    let keys = RetainedErasureKeys {
        sandbox_id: "sbx_a", owner_subject: Some("owner_a"),
        actor_subject: Some("actor_b"), share_id: Some("grant_a"),
    };
    let organization = matches_erasure_actor(&keys, "actor_b", &["sbx_b", "sbx_a"]);
    assert(!organization); // checks erasure_actor_result with check_erasure_actor in execution_erasure::retained_erasure_keys_enforce_personal_scope
    let actor = matches_erasure_actor(&keys, "actor_b", &["sbx_b"]);
    assert(actor);
    let owner = matches_erasure_actor(&keys, "owner_a", &[]);
    assert(!owner);
}

pub fn check_erasure_operation_origin(
    operation: &RevocationKeyV1, control: &GrantFamilyKey, foreign: &GrantFamilyKey,
)
    requires
        digest_text(&operation.family.origin) == digest_text(&control.origin),
        digest_text(&operation.family.origin) != digest_text(&foreign.origin),
{
    let same = erasure_operation_has_origin(operation, control);
    assert(same);
    let other = erasure_operation_has_origin(operation, foreign);
    assert(!other); // checks erasure_operation_origin_result with check_erasure_operation_origin in execution_erasure::family_evidence_checks_generation_and_required_operations
}

pub fn check_erasure_barrier(
    current: Generation, stale: Generation, expected: &BarrierRequestV1, foreign: &BarrierRequestV1,
)
    requires
        number(current) == 7,
        number(stale) == 6,
        digest_text(&foreign.registration) != digest_text(&expected.registration),
{
    let old = erasure_barrier_matches(stale, current, Some(expected), expected, true);
    assert(!old); // checks erasure_barrier_result with check_erasure_barrier in execution_erasure::erasure_barrier_requires_completion_and_the_exact_request_and_epoch
    let matches = erasure_barrier_matches(current, current, Some(expected), expected, true);
    assert(matches);
    let wrong = erasure_barrier_matches(current, current, Some(foreign), expected, true);
    assert(!wrong);
    let absent = erasure_barrier_matches(current, current, None, expected, true);
    assert(!absent);
    let unfinished = erasure_barrier_matches(current, current, Some(expected), expected, false);
    assert(!unfinished);
}

pub fn check_erasure_barrier_update() {
    let changed = erasure_barrier_updated(1);
    assert(changed);
    let multiple = erasure_barrier_updated(2);
    assert(!multiple); // checks erasure_barrier_update_result with check_erasure_barrier_update in execution_erasure::erase_refuses_mismatched_write_and_delete_counts
    let missing = erasure_barrier_updated(0);
    assert(!missing);
}

pub fn check_erasure_effects_deleted(removed: u64, expected: u64) {
    let exact = erasure_effects_deleted(128, 128);
    assert(exact);
    let short = erasure_effects_deleted(127, 128);
    assert(!short); // checks erasure_effects_deleted_result with check_erasure_effects_deleted in execution_erasure::erase_refuses_mismatched_write_and_delete_counts
    let excess = erasure_effects_deleted(129, 128);
    assert(!excess);
    let agrees = erasure_effects_deleted(removed, expected);
    assert(agrees <==> removed == expected);
}

pub fn check_erasure_ids_deleted(removed: u64, count: usize) {
    let exact = erasure_ids_deleted(3, 3);
    assert(exact);
    let short = erasure_ids_deleted(2, 3);
    assert(!short); // checks erasure_ids_deleted_result with check_erasure_ids_deleted in execution_erasure::erase_refuses_mismatched_write_and_delete_counts
    let excess = erasure_ids_deleted(4, 3);
    assert(!excess);
    let agrees = erasure_ids_deleted(removed, count);
    assert(agrees <==> removed as int == count as int);
}

pub fn check_erasure_scope() {
    let selected = RetainedErasureKeys {
        sandbox_id: "sbx_a", owner_subject: Some("owner_a"),
        actor_subject: Some("actor_b"), share_id: Some("grant_a"),
    };
    let foreign_grant = RetainedErasureKeys {
        sandbox_id: "sbx_a", owner_subject: Some("owner_a"),
        actor_subject: Some("actor_b"), share_id: Some("grant_b"),
    };
    let different = same_erasure_scope(&selected, &foreign_grant);
    assert(!different); // checks erasure_scope_result with check_erasure_scope in execution_erasure::retained_erasure_keys_enforce_personal_scope
    let other_actor = RetainedErasureKeys {
        sandbox_id: "sbx_a", owner_subject: Some("owner_a"),
        actor_subject: None, share_id: Some("grant_a"),
    };
    let same = same_erasure_scope(&selected, &other_actor);
    assert(same);
}

pub fn check_sandbox_fence_bounds(count: usize) {
    let bounds = sandbox_fence_bounds(count);
    assert((bounds is None) <==> count > 201);
    let last = sandbox_fence_bounds(201);
    assert(last == Some((25_929usize, 25_930i64, 26_596u32))); // checks sandbox_fence_bounds_result with check_sandbox_fence_bounds in store_inventory::inventory_read_bounds_preserve_inclusive_and_exclusive_limits
    let beyond_page = sandbox_fence_bounds(202);
    assert(beyond_page is None);
}

pub fn check_inventory_fence_count(count: usize) {
    let edge = inventory_fence_count_allowed(201);
    assert(edge); // checks inventory_fence_count_result with check_inventory_fence_count in store_inventory::inventory_read_bounds_preserve_inclusive_and_exclusive_limits
    let excess = inventory_fence_count_allowed(202);
    assert(!excess);
    let current = inventory_fence_count_allowed(count);
    assert(current ==> count <= 201);
}

pub fn check_sandbox_fence_share_count(count: usize, rows: usize) {
    let edge = sandbox_fence_shares_allowed(2, 258);
    assert(edge); // checks sandbox_fence_share_count_result with check_sandbox_fence_share_count in store_inventory::inventory_read_bounds_preserve_inclusive_and_exclusive_limits
    let excess = sandbox_fence_shares_allowed(2, 259);
    assert(!excess);
    let current = sandbox_fence_shares_allowed(count, rows);
    assert(current ==> rows <= count as int * 129);
}

pub fn check_observation_share_count(count: usize, rows: usize) {
    let reaches_lookahead = observation_shares_allowed(2, 258);
    assert(!reaches_lookahead); // checks observation_share_count_result with check_observation_share_count in store_inventory::inventory_read_bounds_preserve_inclusive_and_exclusive_limits
    let last = observation_shares_allowed(2, 257);
    assert(last);
    let current = observation_shares_allowed(count, rows);
    assert(current ==> rows <= count as int * 129);
}

pub fn check_active_share_count(rows: usize) {
    let edge = active_shares_allowed(128);
    assert(edge); // checks active_share_count_result with check_active_share_count in store_inventory::inventory_read_bounds_preserve_inclusive_and_exclusive_limits
    let excess = active_shares_allowed(129);
    assert(!excess);
    let current = active_shares_allowed(rows);
    assert(current ==> rows <= 128);
}

pub fn check_parent_inventory_rows(rows: usize) {
    let ancestry = parent_inventory_rows_allowed(ParentInventoryRows::Ancestry, 6);
    let shares = parent_inventory_rows_allowed(ParentInventoryRows::Shares, 129);
    assert(ancestry && shares); // checks parent_inventory_rows_result with check_parent_inventory_rows in store_inventory::inventory_read_bounds_preserve_inclusive_and_exclusive_limits
    let excess_ancestry = parent_inventory_rows_allowed(ParentInventoryRows::Ancestry, 7);
    let excess_shares = parent_inventory_rows_allowed(ParentInventoryRows::Shares, 130);
    assert(!excess_ancestry && !excess_shares);
    let current = parent_inventory_rows_allowed(ParentInventoryRows::Shares, rows);
    assert(current ==> rows <= 129);
}

pub fn check_observation_cohort(count: usize) {
    let cohort = observation_cohort(count);
    assert(cohort is Empty <==> count == 0);
    let full = observation_cohort(100);
    assert(full is Read); // checks observation_cohort_result with check_observation_cohort in store_snapshot::observation_queries_keep_the_cohort_and_budgets
    let above = observation_cohort(101);
    assert(above is OverCapacity);
}

pub fn check_observation_budget(bytes: usize, row: usize) {
    let budget = observation_budget(bytes, row);
    assert(budget is Some ==> budget->Some_0 as int == bytes as int + row as int);
    let full = observation_budget(67_108_863, 1);
    assert(full == Some(67_108_864usize)); // checks observation_budget_result with check_observation_budget in store_snapshot::observation_queries_keep_the_cohort_and_budgets
    let stale = observation_budget(67_108_863, 2);
    assert(stale is None);
}

pub fn check_policy_sidecar(
    sandbox: &SandboxId, created: &str, owner: &ResourceOwner,
    evidence: Option<PolicyOrganizationEvidence<'_>>, revision: u64,
) {
    let evidence_organization = match &evidence {
        Some(proof) => Some(proof.organization),
        None => None,
    };
    let valid = policy_sidecar_valid(sandbox, created, owner, evidence, revision);
    let ghost owner_evidence_matches = match owner {
        ResourceOwner::Organization { subject } => evidence_organization is Some
            && evidence_organization->Some_0.0@ == subject.0@,
        ResourceOwner::Person { .. } => evidence_organization is None,
    };
    assert(valid && owner is Organization ==> owner_evidence_matches); // checks policy_sidecar_result with check_policy_sidecar in store_records::policy_authority_requires_matching_evidence_and_live_revision
    assert(valid ==> 1 <= revision <= i64::MAX as u64);
}

pub fn check_policy_sidecar_at_epoch(time: &str)
    requires time.spec_bytes() == seq![49u8,57,55,48,45,48,49,45,48,49,84,48,48,58,48,48,58,48,48,90],
{
    let subject = SubjectId("a".to_string());
    let sandbox = SandboxId("b".to_string());
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert(!'a'.is_whitespace() && !'b'.is_whitespace());
        assert(subject.0@[0] == 'a' && sandbox.0@[0] == 'b');
        assert(cma_types::resource_access::has_non_whitespace(subject.0@));
        assert(cma_types::resource_access::has_non_whitespace(sandbox.0@));
        assert(!cma_types::clock::utc_text_result(time, None));
    }
    let personal = ResourceOwner::Person { subject };
    let first = policy_sidecar_valid(&sandbox, time, &personal, None, 1);
    assert(first);
    let zero = policy_sidecar_valid(&sandbox, time, &personal, None, 0);
    assert(!zero);
}

pub fn check_policy_incarnation(sandbox: &SandboxId, owner: &SubjectId) {
    let person = ResourceOwner::Person { subject: SubjectId("person-a".to_string()) };
    let organization = ResourceOwner::Organization { subject: SubjectId("person-a".to_string()) };
    let ResourceOwner::Person { subject } = &person else { unreachable!() };
    proof { reveal_strlit("original"); reveal_strlit("later"); }
    let changed = policy_incarnation(PolicyIncarnation { sandbox, created_at: "original", owner: &person }, sandbox, "later", subject);
    assert(changed is None); // checks policy_incarnation_result with check_policy_incarnation in store_records::policy_incarnation_needs_the_same_sandbox_creation_and_owner
    let current = policy_incarnation(PolicyIncarnation { sandbox, created_at: "original", owner: &person }, sandbox, "original", subject);
    assert(current == Some(true));
    let organization = policy_incarnation(PolicyIncarnation { sandbox, created_at: "original", owner: &organization }, sandbox, "original", subject);
    assert(organization == Some(false));
    let supplied = policy_incarnation(PolicyIncarnation { sandbox, created_at: "original", owner: &person }, sandbox, "original", owner);
    assert(supplied is Some <==> owner.0@ == subject.0@);
}

pub fn check_retained_scope_shares(scope: &ResourceScope, shares: &[ResourceShare], index: usize) {
    let valid = retained_scope_shares_valid(scope, shares);
    assert(valid && index < shares@.len() ==> cma_types::resource_access::resource_share_validation(&shares@[index as int], true) && share_scope_result(&shares@[index as int].owner, Some(&shares@[index as int].selector), scope, true)); // checks retained_scope_shares_result with check_retained_scope_shares in store_records::retained_share_rows_must_match_the_exact_scope
    let empty = retained_scope_shares_valid(scope, &[]);
    assert(empty);
    if index < shares.len() {
        let share = &shares[index];
        if !share.validate() {
            assert(!valid);
        }
    }
}

pub fn check_personal_snapshot_root_only() {
    let child = 1u8;
    let root = personal_snapshot_root_only::<u8, u8, u8>(None, None, None);
    assert(root);
    let worktree_only = personal_snapshot_root_only::<u8, u8, u8>(None, Some(&child), None);
    assert(!worktree_only); // checks personal_snapshot_root_only_result with check_personal_snapshot_root_only in store_records::personal_snapshot_fence_refuses_every_attached_child
    let workspace = personal_snapshot_root_only::<u8, u8, u8>(Some(&child), None, None);
    let agent = personal_snapshot_root_only::<u8, u8, u8>(None, None, Some(&child));
    assert(!workspace && !agent);
}

pub fn check_personal_scope_root() {
    let sandbox = SandboxId("s".to_string());
    let owner = SubjectId("a".to_string());
    let target = ResourceTarget::Sandbox { sandbox_id: SandboxId("s".to_string()) };
    proof {
        reveal_strlit("s");
        reveal_strlit("a");
        assert(!'s'.is_whitespace() && !'a'.is_whitespace());
        assert(sandbox.0@[0] == 's' && owner.0@[0] == 'a');
        assert(cma_types::resource_access::has_non_whitespace(sandbox.0@));
        assert(cma_types::resource_access::has_non_whitespace(owner.0@));
    }
    let zero = personal_scope_root_valid(&target, &sandbox, &owner, 0);
    assert(!zero); // checks personal_scope_root_result with check_personal_scope_root in store_records::personal_scope_root_requires_the_exact_live_sandbox
    let live = personal_scope_root_valid(&target, &sandbox, &owner, 1);
    assert(live);
    let agent = ResourceTarget::Agent { agent_id: AgentId("a".to_string()) };
    let wrong_kind = personal_scope_root_valid(&agent, &sandbox, &owner, 1);
    assert(!wrong_kind);
}

pub fn check_scope_share_header(
    over_capacity: &[ResourceShare; 129], shares: &[ResourceShare],
    revision: u64, earlier: usize, later: usize,
) {
    let too_many = scope_share_header(over_capacity, None);
    assert(too_many is Capacity); // checks scope_share_header_result with check_scope_share_header in store_records::scope_header_checks_capacity_policy_revision_and_duplicate_ids
    let empty = scope_share_header(&[], None);
    assert(empty is Valid);
    let without_policy = scope_share_header(shares, None);
    if shares.len() <= 128 {
        assert(without_policy is Valid <==> shares@.len() == 0);
    }
    let out = scope_share_header(shares, Some(revision));
    assert(out is Capacity <==> shares@.len() > 128);
    if later < shares.len() {
        let newest = &shares[later];
        assert(out is Valid ==> newest.revision <= revision);
        if earlier < later {
            let previous = &shares[earlier];
            assert(out is Valid ==> previous.id@ != newest.id@);
        }
    }
}

pub fn check_discovery_sources(org: &SubjectId, recipient: &SubjectId) {
    let owned = DiscoveryScope::Organization(org);
    let sources = discovery_sources(DiscoveryKind::Agent, &owned);
    assert(sources@[0] is Owner); // checks discovery_sources_result with check_discovery_sources in store_discovery::discovery_preserves_owned_and_shared_queries
    assert(sources@.len() == 3 && sources@[1] is SandboxShare && sources@[2] is AgentShare);
    let shared = DiscoveryScope::Shared { recipient, organizations: &[] };
    let sources = discovery_sources(DiscoveryKind::Sandbox, &shared);
    assert(sources@.len() == 0);
    let sources = discovery_sources(DiscoveryKind::Agent, &shared);
    assert(sources@.len() == 2 && sources@[0] is SandboxShare && sources@[1] is AgentShare);
}

pub fn check_discovery_filter(org: &SubjectId, recipient: &SubjectId, organizations: &[SubjectId]) {
    let owned = DiscoveryScope::Organization(org);
    let owner = discovery_filter(DiscoveryKind::Sandbox, &owned, DiscoverySource::Owner);
    assert(owner == Some(DiscoveryFilter::Owner(org)));
    let org_share = discovery_filter(DiscoveryKind::Agent, &owned, DiscoverySource::AgentShare);
    assert(match org_share {
        Some(DiscoveryFilter::OrganizationShare { organization, selector, revoked }) =>
            organization == org && selector@ == "agent"@ && !revoked,
        _ => false,
    });
    let shared = DiscoveryScope::Shared { recipient, organizations };
    let links = discovery_filter(DiscoveryKind::Agent, &shared, DiscoverySource::SandboxShare);
    let ghost shared_agent_filter = match links {
        Some(DiscoveryFilter::SharedAgent { recipient: subject, organizations: members,
            selector, revoked, direct_audiences }) => subject == recipient && members@ == organizations@
            && selector@ == "sandbox"@ && !revoked && direct_audiences.0@ == "public"@
            && direct_audiences.1@ == "users"@,
        _ => false,
    };
    assert(shared_agent_filter); // checks discovery_filter_result with check_discovery_filter in store_discovery::discovery_preserves_owned_and_shared_queries
    let membership = discovery_filter(DiscoveryKind::Sandbox, &shared, DiscoverySource::SandboxShare);
    assert(match membership {
        Some(DiscoveryFilter::SharedSandbox { recipient: subject, organizations: members,
            selector, revoked }) => subject == recipient && members@ == organizations@
            && selector@ == "sandbox"@ && !revoked,
        _ => false,
    });
    let denied = discovery_filter(DiscoveryKind::Agent, &shared, DiscoverySource::Owner);
    assert(denied is None);
}

pub fn check_discovery_join() {
    let pair = discovery_join(DiscoveryKind::Agent, DiscoverySource::SandboxShare);
    assert(pair.1@ == "sandbox_id"@); // checks discovery_join_result with check_discovery_join in store_discovery::discovery_preserves_owned_and_shared_queries
    assert(pair.0@ == "selector_id"@ && pair.2@ == "agent"@);
    let pair = discovery_join(DiscoveryKind::Agent, DiscoverySource::AgentShare);
    assert(pair.1@ == "_id"@);
    let pair = discovery_join(DiscoveryKind::Sandbox, DiscoverySource::Owner);
    assert(pair.0@ == "_id"@ && pair.1@ == "_id"@ && pair.2@ == "sandbox"@);
}

pub fn check_discovery_lookahead(limit: u16) {
    let count = discovery_lookahead(limit);
    assert(count > limit as i64);
    let page = discovery_lookahead(200);
    assert(page == 201); // checks discovery_lookahead_result with check_discovery_lookahead in store_discovery::discovery_preserves_owned_and_shared_queries
    let full = discovery_lookahead(65_535);
    assert(full == 65_536);
}

pub fn check_inventory_share_scan_limit() {
    let one = inventory_share_scan_limit(1);
    assert(one == Some(129usize)); // checks inventory_share_scan_result with check_inventory_share_scan_limit in store_inventory::inventory_read_bounds_preserve_inclusive_and_exclusive_limits
    let page = inventory_share_scan_limit(201);
    assert(page == Some(25_929usize));
    let overflow = inventory_share_scan_limit(usize::MAX);
    assert(overflow is None);
}

pub fn check_snapshot_route(target: &ResourceTarget) {
    let route = snapshot_route(target);
    assert(route.join_workspace <==> target is Worktree || target is Agent);

    assert(!route.join_sandbox <==> target is Sandbox);

    let worktree = ResourceTarget::Worktree { worktree_id: WorktreeId("wkt_review".to_string()) };
    let route = snapshot_route(&worktree);
    assert(route.root is Worktree && route.id@ == "wkt_review"@ && route.join_assigned); // checks snapshot_route_result with check_snapshot_route in store_snapshot::lineage_plans_select_the_exact_root_and_joins
    let sandbox = ResourceTarget::Sandbox { sandbox_id: SandboxId("sbx_review".to_string()) };
    let route = snapshot_route(&sandbox);
    assert(!route.join_worktree && !route.join_workspace && !route.join_sandbox && !route.join_assigned);
}

pub fn check_snapshot_ancestry(target: &ResourceTarget, rows: &[u8]) {
    use cma_access::store_snapshot::{snapshot_ancestry, SnapshotAncestryError};
    let selected = snapshot_ancestry(target, rows);
    assert(selected matches Ok(value) ==> ((value.agent is Some) <==> (target is Agent)));
    assert(selected matches Ok(value) ==> ((value.workspace is None) <==> (target is Sandbox)));
    assert(selected matches Ok(value) ==> *value.sandbox == rows[3] && *value.policy == rows[5]);
    let agent = ResourceTarget::Agent { agent_id: AgentId("agt".to_string()) };
    let evidence = [11u8, 22, 33, 44, 55, 66];
    let complete = snapshot_ancestry(&agent, &evidence);
    assert(complete matches Ok(value) && *value.assigned == 55); // checks snapshot_ancestry_result with check_snapshot_ancestry in store_snapshot::ancestry_reads_only_the_requested_lineage
    assert(complete matches Ok(value) && value.agent == Some(&11u8)
        && value.worktree == Some(&22u8) && value.workspace == Some(&33u8));
    let empty: [u8; 0] = [];
    let missing = snapshot_ancestry(&agent, &empty);
    assert(missing == Err(SnapshotAncestryError::NotFound));
    let short = snapshot_ancestry(&agent, &[1u8, 2, 3, 4, 5]);
    assert(short == Err(SnapshotAncestryError::Corrupt));
}

pub fn check_snapshot_row_bounds(receipt: bool) {
    let (fixed, _) = snapshot_row_bounds(receipt);
    assert(fixed == if receipt { 7usize } else { 6usize });

    let includes_receipt = snapshot_row_bounds(true);
    assert(includes_receipt == (7usize, 136usize)); // checks snapshot_row_limits with check_snapshot_row_bounds in store_snapshot::share_and_receipt_plans_preserve_filters_limits_and_output_rows
    let no_receipt = snapshot_row_bounds(false);
    assert(no_receipt == (6usize, 135usize));
}

pub fn check_snapshot_row_layout() {
    use cma_access::store_snapshot::{snapshot_row_layout, SnapshotRowLayout};
    use cma_types::ids::AgentCommandId;

    let command = AgentCommandId("command".to_string());
    let empty = snapshot_row_layout(Some(&command), 0);
    assert(empty is NotFound);
    let truncated = snapshot_row_layout(Some(&command), 6);
    assert(truncated is Corrupt); // checks snapshot_row_layout_result with check_snapshot_row_layout in store_snapshot::snapshot_layout_keeps_ancestry_receipt_and_shares_distinct
    let root = snapshot_row_layout(None, 6);
    assert(root == SnapshotRowLayout::Rows { receipt_index: None, share_start: 6 });
    let with_receipt = snapshot_row_layout(Some(&command), 7);
    assert(with_receipt == SnapshotRowLayout::Rows { receipt_index: Some(6), share_start: 7 });
}

pub fn check_snapshot_query_rows(receipt: bool, rows: usize) {
    let edge = snapshot_query_rows_allowed(true, 136);
    assert(edge); // checks snapshot_query_rows_result with check_snapshot_query_rows in store_snapshot::snapshot_read_keeps_receipt_and_share_bounds
    let no_receipt = snapshot_query_rows_allowed(false, 136);
    assert(!no_receipt);
    let current = snapshot_query_rows_allowed(receipt, rows);
    assert(current ==> rows <= 136);
}

pub fn check_snapshot_fixed_rows(receipt: bool, rows: usize) {
    let partial = snapshot_fixed_rows_present(true, 6);
    assert(!partial); // checks snapshot_fixed_rows_result with check_snapshot_fixed_rows in store_snapshot::snapshot_read_keeps_receipt_and_share_bounds
    let complete = snapshot_fixed_rows_present(true, 7);
    assert(complete);
    let without_receipt = snapshot_fixed_rows_present(false, 6);
    assert(without_receipt);
    let current = snapshot_fixed_rows_present(receipt, rows);
    assert(current ==> rows >= 6);
}

pub fn check_opening_task_selection(task: u16) {
    let chosen = opening_task(Some(7u16));
    assert(chosen == OpeningTask::Pending(7u16)); // checks opening_task_selection with check_opening_task_selection in standing::dropping_the_deferred_scope_aborts_its_unclaimed_task
    let missing = opening_task::<u16>(None);
    assert(missing is Absent);
    let retained = opening_task(Some(task));
    assert(retained == OpeningTask::Pending(task));
}

pub fn check_provider_membership_result(credential: &CredentialContext, organization: &SubjectId) {
    let single: &[&SubjectId] = &[organization];
    let doubled: &[&SubjectId] = &[organization, organization];
    assert(single@ =~= seq![organization] && doubled@ =~= seq![organization, organization]);
    let duplicate = provider_membership(true, credential, credential, &credential.subject, &credential.subject, organization, doubled);
    assert(!duplicate); // checks provider_membership_result with check_provider_membership_result in membership_reads::stream_keeps_live_independent_authority_and_refuses_foreign_evidence
    let unavailable = provider_membership(false, credential, credential, &credential.subject, &credential.subject, organization, single);
    assert(!unavailable);
    let matching = provider_membership(true, credential, credential, &credential.subject, &credential.subject, organization, single);
    assert(matching);
}

pub fn check_stream_provider_result(value: u16) {
    let unused = |_: &u16| -> (allowed: bool) requires false ensures !allowed { false };
    let missing = stream_provider_evidence(Err(MembershipError::NotMember), unused);
    assert(missing == Ok(None)); // checks stream_provider_result with check_stream_provider_result in membership_reads::stream_keeps_live_independent_authority_and_refuses_foreign_evidence
    let unused = |_: &u16| -> (allowed: bool) requires false ensures !allowed { false };
    let failed = stream_provider_evidence(Err(MembershipError::InvalidEvidence), unused);
    assert(failed == Err(MembershipError::Unavailable));
    let accept = |_: &u16| -> (allowed: bool) ensures allowed { true };
    let retained = stream_provider_evidence(Ok(value), accept);
    assert(retained == Ok(Some(value)));
    let reject = |_: &u16| -> (allowed: bool) ensures !allowed { false };
    let refused = stream_provider_evidence(Ok(7u16), reject);
    assert(refused == Err(MembershipError::Unavailable));
}

proof fn stream_provider_evidence_has_one_answer<T, F: FnOnce(&T) -> bool>(
    evidence: Result<T, MembershipError>, qualify: F,
    one: Result<Option<T>, MembershipError>, other: Result<Option<T>, MembershipError>,
)
    requires
        stream_provider_answer(evidence, qualify),
        stream_provider_result(evidence, qualify, one),
        stream_provider_result(evidence, qualify, other),
    ensures
        one == other,
{
    if let Ok(context) = evidence {
        assert(forall |yes: bool, no: bool|
            #[trigger] qualify.ensures((&context,), yes) && #[trigger] qualify.ensures((&context,), no)
                ==> yes == no);
    }
}

pub fn check_refreshed_membership_result(refusal: u16) {
    let denied = refreshed_membership(Err(7u16), true);
    assert(denied == Err(RefreshRefusal::ProviderUnavailable)); // checks refreshed_membership_result with check_refreshed_membership_result in membership_reads::stream_keeps_live_independent_authority_and_refuses_foreign_evidence
    let allowed = refreshed_membership::<u16>(Ok(()), true);
    assert(allowed == Ok(()));
    let retained = refreshed_membership(Err(refusal), false);
    assert(retained == Err(RefreshRefusal::Access(refusal)));
}

pub fn check_inventory_fanout_result(count: usize) {
    let excess = inventory_fanout(129);
    assert(!excess); // checks inventory_fanout_result with check_inventory_fanout_result in membership_reads::inventory_bounds_discovery_and_keeps_explicit_refusals
    let capacity = inventory_fanout(128);
    assert(capacity);
    let allowed = inventory_fanout(count);
    assert(allowed ==> count <= 128);
}

pub fn check_inventory_subject_result(text: &str) {
    proof {
        reveal_strlit("");
        reveal_strlit(" x");
        reveal_strlit("x");
        assert("x"@ =~= seq!['x']);
        assert(vstd::utf8::encode_utf8(seq!['x']).len() == 1) by (compute);
        assert(!'x'.is_whitespace() && ' '.is_whitespace());
    }
    let padded = inventory_subject(" x");
    assert(!padded); // checks inventory_subject_result with check_inventory_subject_result in membership_reads::inventory_bounds_discovery_and_keeps_explicit_refusals
    let valid = inventory_subject("x");
    assert(valid);
    let blank = inventory_subject("");
    assert(!blank);
    let allowed = inventory_subject(text);
    assert(allowed ==> 1 <= text.spec_bytes().len() <= 128);
}

pub fn check_provider_grant(grants: &[Capability], capability: Capability) {
    let supplied: &[Capability] = &[Capability::UseOwnSandboxes];
    assert(supplied@ =~= seq![Capability::UseOwnSandboxes]);
    let accepted = provider_has_grant(supplied, Capability::UseOwnSandboxes);
    let refused = provider_has_grant(supplied, Capability::ReadAllSandboxes);
    assert(accepted && !refused); // checks provider_grant_result with check_provider_grant in membership_reads::inventory_exposes_only_the_intersection_of_fresh_authority
    let allowed = provider_has_grant(grants, capability);
    assert(allowed <==> grants@.contains(capability));
}

pub fn check_inventory_choice_result(value: u16, refusal: u8) {
    let explicit = inventory_choice::<u16, u8>(Err(13), false, true);
    assert(explicit == Err(13)); // checks inventory_choice_result with check_inventory_choice_result in membership_reads::inventory_bounds_discovery_and_keeps_explicit_refusals
    let disappeared = inventory_choice::<u16, u8>(Err(refusal), true, true);
    assert(disappeared == Ok(None));
    let outage = inventory_choice::<u16, u8>(Err(refusal), true, false);
    assert(outage == Err(refusal));
    let selected = inventory_choice::<u16, u8>(Ok(value), true, false);
    assert(selected == Ok(Some(value)));
}

pub fn check_retained_inventory_ids() {
    proof { reveal_strlit("first"); reveal_strlit("second"); }
    let supplied = [
        (SubjectId("first".to_string()), 9u16),
        (SubjectId("second".to_string()), 7u16),
    ];
    let ids = inventory_ids(&supplied);
    assert(ids@[0].0@ == "first"@); // checks retained_inventory_ids with check_retained_inventory_ids in membership_reads::inventory_exposes_only_the_intersection_of_fresh_authority
    assert(ids@[1].0@ == "second"@);
    assert(ids@.len() == 2);
    let empty = inventory_ids::<u16>(&[]);
    assert(empty@.len() == 0);
}

pub fn check_direct_link_lifetime() {
    let seconds = direct_link_seconds();
    assert(seconds == 30); // checks direct_link_lifetime with check_direct_link_lifetime in authorization::home_mutation_requires_owner_or_current_accepted_view_write_link
}

pub fn check_organization_share_profile(agent_id: AgentId, sandbox_id: SandboxId) {
    let agent = ResourceSelector::Agent { agent_id };
    let sandbox = ResourceSelector::Sandbox { sandbox_id };
    let narrow = organization_share_capabilities(&agent, OrganizationShareGrant::AgentInteraction);
    assert(!narrow.view_files); // checks organization_share_profile with check_organization_share_profile in authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    let whole = organization_share_capabilities(&sandbox, OrganizationShareGrant::SandboxManagement);
    assert(whole.view_files && whole.manage_sandbox);
}

pub fn check_guild_launch_target(agent: AgentId, sandbox: SandboxId, target: &ResourceTarget, capability: ResourceCapability) {
    let agent = ResourceTarget::Agent { agent_id: agent };
    let wake = guild_launch_target(&agent, ResourceCapability::ManageSandbox);
    assert(wake == Err(AccessError::NotFound)); // checks guild_launch_target_result with check_guild_launch_target in guild_launch::guild_grant_checks_scope_and_standing_before_authorizing
    let send = guild_launch_target(&agent, ResourceCapability::Interact);
    assert(send == Ok(ResourceCapability::Interact));
    let stop = guild_launch_target(&agent, ResourceCapability::OperateAgent);
    assert(stop == Ok(ResourceCapability::OperateAgent));
    let sandbox = ResourceTarget::Sandbox { sandbox_id: sandbox };
    let wake = guild_launch_target(&sandbox, ResourceCapability::ManageSandbox);
    assert(wake == Ok(ResourceCapability::ManageSandbox));
    let decision = guild_launch_target(target, capability);
    assert(decision is Ok ==> decision->Ok_0 == capability);
    assert(decision is Ok <==> (target is Agent && (capability is Interact || capability is OperateAgent))
        || (target is Sandbox && capability is ManageSandbox));
    assert(decision is Err ==> decision->Err_0 is NotFound);
}

pub fn check_guild_launch_owner(subject: SubjectId, actual: &ResourceOwner) {
    let organization = ResourceOwner::Organization { subject: subject.clone() };
    let refused = require_guild_launch_owner(&subject, &organization);
    assert(refused == Err(AccessError::NotFound)); // checks guild_launch_owner_result with check_guild_launch_owner in guild_launch::guild_grant_checks_scope_and_standing_before_authorizing
    let personal = ResourceOwner::Person { subject: subject.clone() };
    let accepted = require_guild_launch_owner(&subject, &personal);
    assert(accepted == Ok(()));
    let result = require_guild_launch_owner(&subject, actual);
    assert(match actual {
        ResourceOwner::Person { subject: owner } => result is Ok <==> subject.0@ == owner.0@,
        ResourceOwner::Organization { .. } => result == Err(AccessError::NotFound),
    });
}

pub fn check_guild_launch_authority(cap: ResourceCapability) {
    let (grant, launch) = guild_launch_grants(ResourceCapability::Interact);
    assert(grant@[0] == ResourceCapability::Interact); // checks guild_launch_authority with check_guild_launch_authority in authorization::capability_profiles_preserve_exact_grant_sets
    assert(launch);
    let (other, _) = guild_launch_grants(ResourceCapability::OperateAgent);
    assert(other@[0] != ResourceCapability::Interact);
    let (chosen, is_launch) = guild_launch_grants(cap);
    assert(chosen@ =~= seq![cap] && is_launch);
}

pub fn check_operation_membership_result() {
    let future = membership_in_operation(Some(9), 10, 8);
    assert(!future); // checks operation_membership_result with check_operation_membership_result in authorization::membership_has_a_fixed_expiry_and_mutations_need_new_evidence
    let before = membership_in_operation(Some(9), 8, 10);
    assert(!before);
    let current = membership_in_operation(Some(9), 9, 9);
    assert(current);
    let read = membership_in_operation(None, 1, 0);
    assert(read);
}

pub fn check_ordered_share_fold(first: &ResourceShare, second: &ResourceShare) {
    let read = view_grant(false);
    let interact = interaction_grant();
    let contributions: &[Option<ShareContribution<'_>>] = &[
        Some(ShareContribution { share: first, grant: read }),
        None,
        Some(ShareContribution { share: second, grant: interact }),
        Some(ShareContribution { share: first, grant: read }),
    ];
    proof! { reveal_with_fuel(share_revision_sequence, 6); reveal_with_fuel(combined_share_grants, 6); }
    assert(contributions@ =~= seq![
        Some(ShareContribution { share: first, grant: read }),
        None,
        Some(ShareContribution { share: second, grant: interact }),
        Some(ShareContribution { share: first, grant: read }),
    ]);
    let (grants, revisions) = fold_share_grants(view_grant(false), contributions);
    assert(revisions@.len() == 3);
    assert((revisions@[0].0@, revisions@[0].1) == (first.id@, first.revision)); // checks ordered_share_fold with check_ordered_share_fold in authorization::ordered_share_grants_publish_exact_revisions_including_duplicates
    assert((revisions@[1].0@, revisions@[1].1) == (second.id@, second.revision));
    assert((revisions@[2].0@, revisions@[2].1) == (first.id@, first.revision));
    assert(grants.view_history && grants.interact && !grants.view_files && !grants.manage_sharing);
    let denied: &[Option<ShareContribution<'_>>] = &[None];
    assert(denied@ =~= seq![None]);
    let (grants, revisions) = fold_share_grants(interaction_grant(), denied);
    assert(revisions@.len() == 0 && !grants.view_history && grants.interact);
}

pub fn check_observed_share_fields(share: &ResourceShare) {
    let observed = observe_share(share);
    assert(observed.revision == share.revision); // checks observed_share_fields with check_observed_share_fields in authorization::ordered_share_grants_publish_exact_revisions_including_duplicates
    assert(observed.id@ == share.id@ && observed.mode == share.mode);
    assert(match (observed.selector, share.selector) {
        (ResourceSelector::Agent { agent_id: actual }, ResourceSelector::Agent { agent_id: expected }) =>
            actual.0@ == expected.0@,
        (ResourceSelector::Sandbox { sandbox_id: actual }, ResourceSelector::Sandbox { sandbox_id: expected }) =>
            actual.0@ == expected.0@,
        _ => false,
    });
}

pub fn check_membership_audit_fields(
    credential: &CredentialContext, organization: &SubjectId, share: &ResourceShare,
) {
    proof { reveal_strlit("observed"); reveal_strlit("expiry"); }
    let observed = observe_provider_grant(
        credential, organization, OrganizationRole::Viewer, ("observed", "expiry"),
        Some(share), vec![ResourceCapability::ViewHistory],
    );
    match &observed.basis {
        ResourceAuthorizationBasis::Organization { issuer, organization: observed_org, role, observed_at, expires_at, share: observed_share } => {
            assert(issuer@ == credential.issuer@); // checks membership_audit_fields with check_membership_audit_fields in authorization::audit_observations_separate_operator_and_membership_capabilities
            assert(role is Viewer && observed_org.0@ == organization.0@);
            assert(observed_at@ == "observed"@ && expires_at@ == "expiry"@);
            assert(observed_share is Some && observed_share->Some_0.id@ == share.id@);
        },
        _ => assert(false),
    }
    assert(observed.capabilities@ =~= seq![ResourceCapability::ViewHistory]);
    let owner = observe_provider_grant(
        credential, organization, OrganizationRole::Admin, ("observed", "expiry"),
        None, Vec::new(),
    );
    assert(matches!(owner.basis, ResourceAuthorizationBasis::Organization {
        role: OrganizationRole::Admin, share: None, ..
    }));
}

pub fn check_direct_audit_fields(subject: &SubjectId, share: &ResourceShare) {
    let observation = observe_direct_grant(subject, share, vec![ResourceCapability::ViewFiles]);
    match &observation.basis {
        ResourceAuthorizationBasis::ShareRecipient { subject: actual, share: recorded } => {
            assert(actual.0@ == subject.0@); // checks direct_audit_fields with check_direct_audit_fields in authorization::ordered_share_grants_publish_exact_revisions_including_duplicates
            assert(recorded.id@ == share.id@ && recorded.revision == share.revision);
        },
        _ => assert(false),
    }
    assert(observation.capabilities@ =~= seq![ResourceCapability::ViewFiles]);
}

pub fn check_observation_recipients(
    owner: &ResourceOwner, caller: &SubjectId, share: ResourceShare,
) {
    let none: &[ResourceShare] = &[];
    assert(none@ =~= Seq::<ResourceShare>::empty());
    let owner_only = stream_recipients(none, owner, caller);
    assert(owner is Organization ==> owner_only@.len() == 1); // checks observation_recipients_result with check_observation_recipients in membership_reads::stream_keeps_live_independent_authority_and_refuses_foreign_evidence
    match owner {
        ResourceOwner::Organization { subject } => assert(owner_only@ =~= seq![subject]),
        ResourceOwner::Person { .. } => assert(owner_only@.len() == 0),
    }
    let ghost supplied = share;
    let shares: &[ResourceShare] = &[share];
    assert(shares@ =~= seq![supplied]);
    let recipients = stream_recipients(shares, owner, caller);
    proof! { reveal_with_fuel(share_recipient_organizations, 3); }
    assert(supplied.link is None ==> recipients@[0].0@ == supplied.target_org_id.0@);
}

pub fn check_share_recipient_fields(share: &ResourceShare, subject: &SubjectId) {
    let selected = recipient_for_share(share, subject);
    if let Some(link) = &share.link {
        let ghost accepted = exists |i: int| 0 <= i < link.accepted_subjects@.len()
            && (#[trigger] link.accepted_subjects@[i]).0@ == subject.0@;
        assert(selected is Unaccepted <==> !accepted); // checks share_recipient_fields with check_share_recipient_fields in authorization::organization_link_needs_explicit_consent_and_current_audience_membership
        if let ShareRecipient::Link { organization } = selected {
            match &link.audience {
                AgentShareAudience::Organization { organization_id } => {
                    assert(organization == Some(organization_id));
                }
                _ => assert(organization is None),
            }
        }
    } else {
        assert(selected == ShareRecipient::Organization(&share.target_org_id));
    }
}

pub fn check_policy_share_checks(
    shares: &[ResourceShare], scope: &ResourceScope, subject: &SubjectId,
) {
    let planned = check_policy_shares(shares, scope, subject);
    assert(planned@.len() == shares@.len()); // checks policy_share_checks with check_policy_share_checks in authorization::ordered_share_grants_publish_exact_revisions_including_duplicates
    assert forall |i: int| 0 <= i < shares@.len() implies {
        let checked = #[trigger] planned@[i];
        let share = &shares@[i];
        &&& (checked is Some ==> checked->Some_0.share == share)
        &&& (checked is Some && share.link is None ==>
            checked->Some_0.membership_organization == Some(&share.target_org_id))
        &&& (share.revoked_at is Some ==> checked is None)
    } by {
        let share = &shares@[i];
        let checked = planned@[i];
        assert(policy_share_check(share, scope, subject, checked));
        if share.revoked_at is Some {
            revoked_policy_share_is_ineligible(share, scope);
        }
    }
}

proof fn revoked_policy_share_is_ineligible(share: &ResourceShare, scope: &ResourceScope)
    requires share.revoked_at is Some,
    ensures !current_policy_share(share, scope),
{
}

pub fn check_current_policy_share(share: &ResourceShare, scope: &ResourceScope) {
    let eligible = eligible_policy_share(share, scope);
    assert(share.revoked_at is Some ==> !eligible); // checks current_policy_share with check_current_policy_share in authorization::ordered_share_grants_publish_exact_revisions_including_duplicates
    assert(eligible ==> share.owner is Person && scope.owner is Person);
    if let ResourceSelector::Sandbox { sandbox_id } = &share.selector {
        assert(eligible ==> sandbox_id.0@ == scope.sandbox_id.0@);
    }
}

pub fn check_compatible_policy_share(
    share: &ResourceShare, scope: &ResourceScope, organization: &SubjectId,
) {
    let compatible = compatible_policy_share_for(share, scope, organization);
    assert(compatible ==> share.target_org_id.0@ == organization.0@); // checks compatible_policy_share with check_compatible_policy_share in authorization::interactive_narrow_share_requires_current_isolation_or_whole_sandbox_grant
    assert(compatible ==> share.revoked_at is None && share.mode is OrgRoles && share.selector is Sandbox);
    if let ResourceSelector::Sandbox { sandbox_id } = &share.selector {
        assert(compatible ==> sandbox_id.0@ == scope.sandbox_id.0@);
    }
}

pub fn check_organization_share_contribution(
    share: &ResourceShare, scope: &ResourceScope, others: &[ResourceShare],
) {
    let organization = &share.target_org_id;
    let viewer = contribute_checked_share(
        CheckedPolicyShare { share, recipient: ShareRecipient::Organization(organization), membership_organization: Some(organization) },
        scope, others,
        Some(ShareMembership { organization, role: OrganizationRole::Viewer, evidence: 3u8 }),
    );
    assert(viewer is Some && viewer->Some_0.0.share == share); // checks organization_share_contribution with check_organization_share_contribution in authorization::interactive_narrow_share_requires_current_isolation_or_whole_sandbox_grant
    let (viewer, observed) = viewer.unwrap();
    assert(observed == Some(3u8));
    assert(viewer.grant.view_details && viewer.grant.view_history && viewer.grant.view_artifacts);
    let admin = contribute_checked_share(
        CheckedPolicyShare { share, recipient: ShareRecipient::Organization(organization), membership_organization: Some(organization) },
        scope, others,
        Some(ShareMembership { organization, role: OrganizationRole::Admin, evidence: 17u8 }),
    );
    let (admin, _) = admin.unwrap();
    assert(admin.grant.interact ==> share.mode is OrgRoles);
    assert(admin.grant.manage_sandbox ==> share.mode is OrgRoles && share.selector is Sandbox);
    assert(!admin.grant.manage_sharing);
}

pub fn check_link_share_contribution(share: &ResourceShare, scope: &ResourceScope) {
    let checked = CheckedPolicyShare { share, recipient: ShareRecipient::Link { organization: None }, membership_organization: None };
    let (contribution, observed) = contribute_checked_share::<u8>(checked, scope, &[], None).unwrap();
    assert(contribution.share == share); // checks link_share_contribution with check_link_share_contribution in authorization::ordered_share_grants_publish_exact_revisions_including_duplicates
    assert(observed is None && contribution.grant.view_files);
    assert(contribution.grant.interact <==> share.mode is ViewWrite);
    assert(!contribution.grant.manage_sandbox && !contribution.grant.manage_bridge);
}

pub fn check_legacy_recipient_contribution(share: &ResourceShare, scope: &ResourceScope) {
    let organization = &share.target_org_id;
    let checked = CheckedPolicyShare {
        share, recipient: ShareRecipient::Organization(organization),
        membership_organization: Some(organization),
    };
    let membership = ShareMembership { organization, role: OrganizationRole::Viewer, evidence: 4u8 };
    let (contribution, _) = contribute_checked_share(checked, scope, &[], Some(membership)).unwrap();
    assert(!contribution.grant.interact && (contribution.grant.view_files <==> share.selector is Sandbox)); // checks checked_share_contribution as legacy_recipient_contribution with check_legacy_recipient_contribution in authorization::interactive_narrow_share_requires_current_isolation_or_whole_sandbox_grant definition of rules::contribute_checked_share
}

pub fn check_link_recipient_contribution(
    share: &ResourceShare, scope: &ResourceScope, org: &SubjectId, observed_org: &SubjectId,
) {
    let unaccepted = CheckedPolicyShare { share, recipient: ShareRecipient::Unaccepted, membership_organization: None };
    let refused = contribute_checked_share(
        unaccepted, scope, &[],
        Some(ShareMembership { organization: org, role: OrganizationRole::Admin, evidence: 12u8 }),
    );
    assert(refused is None);
    let without_member = CheckedPolicyShare { share, recipient: ShareRecipient::Link { organization: Some(org) }, membership_organization: Some(org) };
    let missing = contribute_checked_share::<u8>(without_member, scope, &[], None);
    assert(missing is None);
    let with_member = CheckedPolicyShare { share, recipient: ShareRecipient::Link { organization: Some(org) }, membership_organization: Some(org) };
    let retained = contribute_checked_share(
        with_member, scope, &[],
        Some(ShareMembership { organization: observed_org, role: OrganizationRole::Viewer, evidence: 53u8 }),
    );
    assert(retained is Some <==> observed_org.0@ == org.0@);
    assert(retained is Some ==> retained->Some_0.1 == Some(53u8));
    assert(retained is Some ==> retained->Some_0.0.grant.view_files); // checks checked_share_contribution with check_link_recipient_contribution in authorization::organization_link_needs_explicit_consent_and_current_audience_membership
    let legacy_without_member = CheckedPolicyShare { share, recipient: ShareRecipient::Organization(org), membership_organization: Some(org) };
    let missing_legacy = contribute_checked_share::<u8>(legacy_without_member, scope, &[], None);
    assert(missing_legacy is None);
}

pub fn check_short_read_retention() {
    let read = short_read_grant();
    assert(read.view_details && read.view_history && !read.view_files); // checks short_read_retention with check_short_read_retention in request_read::short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime
    assert(!read.view_artifacts && !read.interact && !read.resolve_approval && !read.operate_agent);
    assert(!read.manage_sandbox && !read.manage_bridge && !read.manage_sharing);
}

pub fn check_short_read_projection() {
    let personal = owner_grant();
    let (restricted, independent) = retain_short_read(personal);
    assert(!independent.manage_sharing); // checks short_read_projection with check_short_read_projection in request_read::short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime
    assert(restricted.view_details && restricted.view_history && !restricted.view_files);
    assert(!restricted.manage_sharing && !restricted.interact && !independent.view_details);
    let management = binding_grant(true);
    let (hidden, independent) = retain_short_read(management);
    assert(!hidden.view_details && !hidden.view_history);
    assert(!hidden.manage_sandbox && !independent.manage_sandbox && !independent.view_details);
}

pub fn check_view_grant_result() {
    let narrow = view_grant(false);
    assert(narrow.view_details && narrow.view_history && narrow.view_artifacts && !narrow.view_files); // checks view_grant_result with check_view_grant_result in authorization::capability_profiles_preserve_exact_grant_sets
    let whole = view_grant(true);
    assert(whole.view_details && whole.view_history && whole.view_artifacts && whole.view_files);
    assert(!whole.interact && !whole.resolve_approval && !whole.operate_agent);
    assert(!whole.manage_sandbox && !whole.manage_bridge && !whole.manage_sharing);
}

pub fn check_interaction_grant_result() {
    let agent = interaction_grant();
    assert(agent.interact && agent.resolve_approval && agent.operate_agent); // checks interaction_grant_result with check_interaction_grant_result in authorization::capability_profiles_preserve_exact_grant_sets
    assert(!agent.view_details && !agent.view_history && !agent.view_artifacts && !agent.view_files);
    assert(!agent.manage_sandbox && !agent.manage_bridge && !agent.manage_sharing);
}

pub fn check_owner_grant_result() {
    let owner = owner_grant();
    assert(owner.manage_sandbox && owner.manage_bridge && owner.manage_sharing); // checks owner_grant_result with check_owner_grant_result in authorization::capability_profiles_preserve_exact_grant_sets
    assert(owner.view_details && owner.view_history && owner.view_artifacts && owner.view_files);
    assert(owner.interact && owner.resolve_approval && owner.operate_agent);
}

pub fn check_binding_grant_result() {
    let parent = binding_grant(true);
    assert(parent.manage_sandbox && !parent.interact); // checks binding_grant_result with check_binding_grant_result in authorization::capability_profiles_preserve_exact_grant_sets
    assert(!parent.view_details && !parent.view_history && !parent.view_artifacts && !parent.view_files);
    assert(!parent.resolve_approval && !parent.operate_agent && !parent.manage_bridge && !parent.manage_sharing);
    let agent = binding_grant(false);
    assert(agent.view_details && agent.view_history && agent.interact && agent.operate_agent);
    assert(!agent.view_artifacts && !agent.view_files && !agent.resolve_approval);
    assert(!agent.manage_sandbox && !agent.manage_bridge && !agent.manage_sharing);
}

pub fn check_operator_capabilities() {
    let control = operator_grant(false, true);
    assert(control.manage_sandbox && control.resolve_approval && !control.manage_sharing); // checks operator_capabilities with check_operator_capabilities in authorization::capability_profiles_preserve_exact_grant_sets
    let read = operator_grant(true, false);
    assert(read.view_files && !read.interact && !read.manage_sandbox);
    let denied = operator_grant(false, false);
    assert(!denied.view_details && !denied.view_files && !denied.operate_agent);
}

pub fn check_selected_grant_keys() {
    let granted = binding_grant(true);
    let selected = grant_keys(granted);
    assert(selected@[7] == Some(ResourceCapability::ManageSandbox)); // checks selected_grant_keys with check_selected_grant_keys in authorization::capability_profiles_preserve_exact_grant_sets
    assert(selected@[8] is None);
    let agent = binding_grant(false);
    let selected = grant_keys(agent);
    assert(selected@[4] == Some(ResourceCapability::Interact));
    assert(selected@[7] is None);
}

pub fn check_selected_key_rule() {
    let absent = selected_key(false, 31u16);
    assert(absent is None); // checks selected_key_rule with check_selected_key_rule in authorization::capability_profiles_preserve_exact_grant_sets
    let granted = selected_key(true, 17u16);
    assert(granted == Some(17u16));
}

pub fn check_grant_union() {
    let general_view = view_grant(true);
    let organization_owner = owner_grant();
    let mixed = extend_grant(general_view, organization_owner);
    assert(mixed.manage_bridge); // checks grant_union with check_grant_union in authorization::held_decisions_expire_without_removing_independent_operator_reads
    let agent = binding_grant(false);
    let parent = binding_grant(true);
    let either = extend_grant(agent, parent);
    assert(either.interact && either.manage_sandbox && !either.manage_sharing);
}

pub fn check_share_scope(
    owner: &ResourceOwner, foreign_owner: &ResourceOwner, scope: &ResourceScope, selector: &ResourceSelector,
) {
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); reveal_strlit("owner"); }
    let actual = ResourceScope {
        sandbox_id: SandboxId("sandbox".to_string()), agent_id: None,
        owner: ResourceOwner::Person { subject: SubjectId("owner".to_string()) },
        sharing_isolation: SharingIsolation::Unproved,
    };
    let target = ResourceSelector::Sandbox { sandbox_id: SandboxId("foreign".to_string()) };
    let hidden = share_scope_matches(&actual.owner, Some(&target), &actual);
    assert(!hidden); // checks share_scope_result with check_share_scope in authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    let named = share_scope_matches(&actual.owner, None, &actual);
    assert(named);
    let organization = ResourceOwner::Organization { subject: SubjectId("owner".to_string()) };
    let mismatched = share_scope_matches(&organization, None, &actual);
    assert(!mismatched);
    let current = share_scope_matches(owner, Some(selector), scope);
    let same_holder = share_scope_matches(foreign_owner, None, scope);
    if let ResourceSelector::Sandbox { sandbox_id } = selector {
        assert(current ==> sandbox_id.0@ == scope.sandbox_id.0@);
    }
    assert(same_holder ==> (foreign_owner is Person) == (scope.owner is Person));
}

pub fn check_selected_share_recipient() {
    let refused = share_recipient(Some((false, Some(7u8))), 5u8);
    assert(refused is Unaccepted); // checks selected_share_recipient with check_selected_share_recipient in authorization::organization_link_needs_explicit_consent_and_current_audience_membership
    let link = share_recipient(Some((true, Some(7u8))), 5u8);
    assert(link == ShareRecipient::Link { organization: Some(7u8) });
    let public = share_recipient(Some((true, None)), 5u8);
    assert(public == ShareRecipient::Link { organization: None });
    let legacy = share_recipient(None, 5u8);
    assert(legacy == ShareRecipient::Organization(5u8));
}

pub fn check_share_recipient_custody<T>(org: T, legacy: T, accepted: bool) {
    let ghost audience = org;
    let selected = share_recipient(Some((accepted, Some(org))), legacy);
    assert(accepted ==> selected == ShareRecipient::Link { organization: Some(audience) });
    assert(!accepted ==> selected is Unaccepted);
}

pub fn check_accumulated_membership_result() {
    let (evidence, stale) = accumulate_membership::<u8, u16>(Err(7), false);
    assert(evidence is None && stale); // checks accumulated_membership_result with check_accumulated_membership_result in authorization::organization_link_needs_explicit_consent_and_current_audience_membership
    let (evidence, stale) = accumulate_membership::<u8, u16>(Ok(None), stale);
    assert(evidence is None && stale);
    let (evidence, stale) = accumulate_membership::<u8, u16>(Ok(Some(5)), stale);
    assert(evidence == Some(5) && stale);
    let (_, stale) = accumulate_membership::<u8, u16>(Ok(None), false);
    assert(!stale);
}

pub fn check_membership_accumulation<T, E>(evidence: Option<T>, stale: bool, error: E) {
    let ghost supplied = evidence;
    let (accepted, kept_stale) = accumulate_membership::<T, E>(Ok(evidence), stale);
    assert(accepted == supplied && kept_stale == stale);
    let (refused, marked_stale) = accumulate_membership::<T, E>(Err(error), stale);
    assert(refused is None && marked_stale);
}

pub fn check_active_share_result() {
    let revoked = active_share(true, true, false, true);
    assert(!revoked); // checks active_share_result with check_active_share_result in authorization::revocation_and_expired_optional_grants_preserve_independent_access
    let wrong_owner = active_share(true, false, true, true);
    assert(!wrong_owner);
    let out_of_scope = active_share(true, true, true, false);
    assert(!out_of_scope);
    let active = active_share(true, true, true, true);
    assert(active);
}

pub fn check_sandbox_support_result() {
    proof { reveal_strlit("alpha"); reveal_strlit("beta"); reveal_strlit("sandbox"); }
    let sandbox = SandboxId("sandbox".to_string());
    let whole = ResourceSelector::Sandbox { sandbox_id: SandboxId("sandbox".to_string()) };
    let narrow = ResourceSelector::Agent { agent_id: AgentId("agent".to_string()) };
    let alpha = SubjectId("alpha".to_string());
    let beta = SubjectId("beta".to_string());
    let another_organization = supports_narrow_share(true, &whole, &sandbox, ShareMode::OrgRoles, &alpha, &beta);
    assert(!another_organization); // checks sandbox_support_result with check_sandbox_support_result in authorization::interactive_narrow_share_requires_current_isolation_or_whole_sandbox_grant
    let view = supports_narrow_share(true, &whole, &sandbox, ShareMode::View, &alpha, &alpha);
    assert(!view);
    let agent = supports_narrow_share(true, &narrow, &sandbox, ShareMode::OrgRoles, &alpha, &alpha);
    assert(!agent);
    let current = supports_narrow_share(true, &whole, &sandbox, ShareMode::OrgRoles, &alpha, &alpha);
    assert(current);
}

pub fn check_authority_opening_result() {
    let unavailable = || -> CapabilityGrant requires false { view_grant(false) };
    let owner = authority_opening(true, true, unavailable);
    let owner_can_share = match owner {
        AuthorityOpening::Personal(grant) => grant.manage_sharing,
        _ => false,
    };
    assert(owner_can_share); // checks authority_opening_result with check_authority_opening_result in authorization::legacy_identity_is_personal_even_when_its_subject_looks_like_an_org
    let operator = || -> (out: CapabilityGrant) ensures operator_capabilities(true, false, out)
    { operator_grant(true, false) };
    let outsider = authority_opening(false, true, operator);
    assert(match outsider {
        AuthorityOpening::Scoped { independent, read_grants } => {
            read_grants && independent.view_files && !independent.interact
        },
        _ => false,
    });
}

pub fn check_independent_observation() {
    let omitted = observe_independent(Vec::<u16>::new(), 51u8);
    assert(omitted is None); // checks independent_observation with check_independent_observation in authorization::audit_observations_separate_operator_and_membership_capabilities
    let mut grants = Vec::new();
    grants.push(7u16);
    grants.push(3u16);
    let observed = observe_independent(grants, 51u8);
    assert(observed is Some);
    let (rights, basis) = observed.unwrap();
    assert(rights@ == seq![7u16, 3u16] && basis == 51u8);
}

pub fn check_organization_owner_capabilities() {
    let member = organization_owner_grant(OrganizationRole::Member);
    assert(member.view_files && !member.manage_sharing); // checks organization_owner_capabilities with check_organization_owner_capabilities in authorization::capability_profiles_preserve_exact_grant_sets
    let admin = organization_owner_grant(OrganizationRole::Admin);
    assert(admin.view_files && admin.manage_sharing && admin.manage_bridge);
}

pub fn check_link_capabilities() {
    let write = link_grant(ShareMode::ViewWrite);
    assert(write.operate_agent && write.resolve_approval && !write.manage_sandbox); // checks link_capabilities with check_link_capabilities in authorization::capability_profiles_preserve_exact_grant_sets
    let read = link_grant(ShareMode::View);
    assert(read.view_files && !read.operate_agent && !read.resolve_approval);
}

pub fn check_shared_capabilities() {
    let narrow = shared_grant(false, OrganizationShareGrant::AgentInteraction);
    assert(narrow.operate_agent && !narrow.manage_sandbox && !narrow.view_files); // checks shared_capabilities with check_shared_capabilities in authorization::capability_profiles_preserve_exact_grant_sets
    let whole = shared_grant(true, OrganizationShareGrant::SandboxManagement);
    assert(whole.manage_sandbox && whole.view_files && !whole.manage_bridge);
    let view = shared_grant(false, OrganizationShareGrant::ViewOnly);
    assert(view.view_details && !view.interact && !view.manage_sandbox);
}

pub fn check_membership_identity(credential: &CredentialContext, org: &SubjectId) {
    proof { reveal_strlit("north"); reveal_strlit("south"); }
    let requested = SubjectId("north".to_string());
    let foreign = SubjectId("south".to_string());
    let wrong = matches_membership_identity((&foreign, credential), &requested, credential);
    assert(!wrong); // checks evidence_matches with check_membership_identity in authorization::identity_issuer_credential_and_org_evidence_cannot_cross_boundaries
    let right = matches_membership_identity((&requested, credential), &requested, credential);
    assert(right);
    let both = matches_membership_identity((org, credential), &requested, credential);
    assert(both <==> org.0@ == "north"@);
}

pub fn check_membership_match_result(credential: &CredentialContext) {
    proof { reveal_strlit("north"); reveal_strlit("south"); reveal_strlit("other-key"); }
    let requested = SubjectId("north".to_string());
    let foreign_org = SubjectId("south".to_string());
    let foreign_credential = CredentialContext {
        issuer: credential.issuer.as_str().to_string(),
        subject: SubjectId(credential.subject.as_str().to_string()),
        credential_id: "other-key".to_string(),
    };
    let foreign: &[(&SubjectId, &CredentialContext)] = &[(&foreign_org, credential)];
    assert(foreign@ =~= seq![(&foreign_org, credential)]);
    let absent = membership_match(foreign, &requested, credential);
    assert(absent is None);
    let mixed: &[(&SubjectId, &CredentialContext)] =
        &[(&foreign_org, credential), (&requested, credential), (&requested, credential)];
    assert(mixed@ =~= seq![(&foreign_org, credential), (&requested, credential), (&requested, credential)]);
    let duplicates = membership_match(mixed, &requested, credential);
    assert(duplicates == Some((1, false))); // checks membership_match_result with check_membership_match_result in authorization::identity_issuer_credential_and_org_evidence_cannot_cross_boundaries
    let single: &[(&SubjectId, &CredentialContext)] = &[(&requested, credential)];
    assert(single@ =~= seq![(&requested, credential)]);
    let unique = membership_match(single, &requested, credential);
    assert(unique == Some((0, true)));
    let different_credential: &[(&SubjectId, &CredentialContext)] = &[(&requested, &foreign_credential)];
    assert(different_credential@ =~= seq![(&requested, &foreign_credential)]);
    let wrong_credential = membership_match(different_credential, &requested, credential);
    assert(credential.credential_id@ != "other-key"@ ==> wrong_credential is None);
}

pub fn check_selected_membership_result() {
    let absent = resolve_membership::<u16, u8>(None, 19);
    assert(absent == Ok(None)); // checks selected_membership_result with check_selected_membership_result in authorization::identity_issuer_credential_and_org_evidence_cannot_cross_boundaries
    let current = MatchedMembership {
        evidence: 53u16, single: true, current: true, observed_in_operation: true,
    };
    let selected = resolve_membership(Some(current), 19u8);
    assert(selected == Ok(Some(53u16)));
    let duplicate = MatchedMembership {
        evidence: 53u16, single: false, current: true, observed_in_operation: true,
    };
    let refused = resolve_membership(Some(duplicate), 19u8);
    assert(refused == Err(19u8));
}

pub fn check_standing_claim_result() {
    proof { reveal_strlit("amy"); reveal_strlit("ben"); }
    let amy = SubjectId("amy".to_string());
    let ben = SubjectId("ben".to_string());
    let unavailable = || -> (old: bool) requires false ensures !old { false };
    let foreign = claim_standing(&amy, &ben, unavailable);
    assert(!foreign); // checks standing_claim_result with check_standing_claim_result in standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    let unclaimed = || -> (old: bool) ensures !old { false };
    let first = claim_standing(&amy, &amy, unclaimed);
    assert(first);
    let already_claimed = || -> (old: bool) ensures old { true };
    let repeated = claim_standing(&amy, &amy, already_claimed);
    assert(!repeated);
}

proof fn claim_standing_has_one_answer<F: FnOnce() -> bool>(
    retained: &SubjectId, requested: &SubjectId, swap: F, one: bool, other: bool,
)
    requires
        standing_claim_answer(retained, requested, swap),
        standing_claim_result(retained, requested, swap, one),
        standing_claim_result(retained, requested, swap, other),
    ensures
        one == other,
{
}

pub fn check_binding_session_result() {
    let authenticated = 19u16;
    let foreign = |caller: &u16| -> (same: bool) ensures same == (*caller == 23u16)
    { *caller == 23 };
    let refused = matching_binding_session(Some(&authenticated), foreign);
    assert(refused is None); // checks binding_session_result with check_binding_session_result in binding::binding_refuses_a_foreign_caller_before_resolution_and_checks_lineage_before_validation
    let same = |caller: &u16| -> (same: bool) ensures same == (*caller == 19u16)
    { *caller == 19 };
    let granted = matching_binding_session(Some(&authenticated), same);
    assert(granted == Some(&authenticated));
    let unavailable = |_: &u16| -> (same: bool) requires false ensures same { true };
    let missing = matching_binding_session(None, unavailable);
    assert(missing is None);
}

pub fn check_retained_after_recheck() {
    let unavailable = || -> (out: Result<(), u8>) requires false ensures out == Err(9u8) { Err(9) };
    let classification_refused = recheck_retained::<u16, u8>(Err(4), unavailable);
    assert(classification_refused == Err(4));
    let final_check = || -> (out: Result<(), u8>) ensures out == Err(9u8) { Err(9) };
    let final_refused = recheck_retained::<u16, u8>(Ok(42), final_check);
    assert(final_refused == Err(9)); // checks retained_after_recheck with check_retained_after_recheck in preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    let final_check = || -> (out: Result<(), u8>) ensures out == Ok(()) { Ok(()) };
    let returned = recheck_retained::<u16, u8>(Ok(42), final_check);
    assert(returned == Ok(42));
}

proof fn recheck_retained_has_one_answer<T, E, F: FnOnce() -> Result<(), E>>(
    retained: Result<T, E>, recheck: F, one: Result<T, E>, other: Result<T, E>,
)
    requires
        retained_recheck_answer(retained, recheck),
        retained_after_recheck(retained, recheck, one),
        retained_after_recheck(retained, recheck, other),
    ensures
        one == other,
{
    if let Ok(value) = retained {
        let first = choose |checked: Result<(), E>| #[trigger] recheck.ensures((), checked)
            && one == match checked { Ok(()) => Ok(value), Err(error) => Err(error) };
        let second = choose |checked: Result<(), E>| #[trigger] recheck.ensures((), checked)
            && other == match checked { Ok(()) => Ok(value), Err(error) => Err(error) };
        assert(first == second);
    }
}

pub fn check_authorization_audit_record() {
    let subject = SubjectId("owner".to_string());
    let scope = AuditResource {
        sandbox_id: SandboxId("sandbox".to_string()),
        sandbox_created_at: "creation",
        owner: ResourceOwner::Person { subject },
        policy_revision: 19,
    };
    let target = ResourceTarget::Agent { agent_id: AgentId("agent".to_string()) };
    let actor = ResourceActor::Human { subject: SubjectId("owner".to_string()) };
    let observation = ResourceAuthorityObservation {
        capabilities: vec![ResourceCapability::ViewHistory],
        basis: ResourceAuthorizationBasis::PersonalOwner,
    };
    let record = build_audit(scope, target, actor, ResourceCapability::ViewHistory, "capture".to_string(), vec![observation]);
    assert(record.policy_revision == 19); // checks authorization_audit_record with check_authorization_audit_record in audit::authorization_audit_fields_and_refusals
    assert(record.sandbox_created_at@ == "creation"@);
    assert(record.captured_at@ == "capture"@);
    assert(record.capability == ResourceCapability::ViewHistory);
    assert(record.observations@.len() == 1);
    assert(record.observations@[0].basis == ResourceAuthorizationBasis::PersonalOwner);
}

pub fn check_authorized_scope_result() {
    let denied = authorized_scope(Err(7u8), 23u16);
    assert(denied == Err(7u8)); // checks authorized_scope_result with check_authorized_scope_result in audit::authorization_audit_fields_and_refusals
    let accepted = authorized_scope::<u16, u8>(Ok(()), 23u16);
    assert(accepted == Ok(23u16));
}

pub fn check_authorized_scope_forwarding<T, E>(read: T, error: E) {
    let ghost saved_read = read;
    let ghost saved_error = error;
    let denied = authorized_scope::<(), E>(Err(error), ());
    assert(denied == Err(saved_error));
    let accepted = authorized_scope::<T, E>(Ok(()), read);
    assert(accepted == Ok(saved_read));
}

pub fn check_opening_authorization_rule() {
    let matching_binding = opening_authorization(&CredentialSource::<u32>::Binding, true);
    assert(matching_binding == OpeningAuthorization::Binding { require_local: false }); // checks opening_authorization_rule with check_opening_authorization_rule in standing::opening_uses_binding_without_snapshot_and_reuses_only_matching_standing
    let foreign_binding = opening_authorization(&CredentialSource::<u32>::Binding, false);
    assert(foreign_binding == OpeningAuthorization::Binding { require_local: true });
    let matching_read = opening_authorization(&CredentialSource::<u32>::Retained, true);
    assert(matching_read == OpeningAuthorization::Snapshot { require_local: false });
    let foreign_read = opening_authorization(&CredentialSource::<u32>::Retained, false);
    assert(foreign_read == OpeningAuthorization::Snapshot { require_local: true });
}

pub fn check_retained_member_rule(frozen_epoch: Generation, foreign_epoch: Generation)
    requires number(foreign_epoch) != number(frozen_epoch),
{
    let wrong_epoch = revocation_member(Some(1), 1, foreign_epoch, frozen_epoch);
    assert(!wrong_epoch); // checks retained_member_rule with check_retained_member_rule in revocations::status_refuses_a_missing_ordinal_or_foreign_epoch
    let skipped = revocation_member(Some(1), 2, frozen_epoch, frozen_epoch);
    assert(!skipped);
    let last = revocation_member(Some(2), 2, frozen_epoch, frozen_epoch);
    assert(last);
    let excess = revocation_member(None, 2, frozen_epoch, frozen_epoch);
    assert(!excess);
}

pub fn check_claimed_standing_result() {
    let absent = require_claimed_standing::<u8, u16>(None);
    assert(absent == Ok(())); // checks claimed_standing_result with check_claimed_standing_result in standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    let erasing = require_claimed_standing::<u8, u16>(Some(Ok(None)));
    assert(erasing == Err(DeferredStandingRefusal::Erasing));
    let failed = require_claimed_standing::<u8, u16>(Some(Err(17)));
    assert(failed == Err(DeferredStandingRefusal::Unavailable));
    let available = require_claimed_standing::<u8, u16>(Some(Ok(Some(7))));
    assert(available == Ok(()));
}

pub fn check_earliest_deadline_rule(retained: Option<(i128, u32)>, supplied: (i128, u32)) {
    let shortened = earliest_deadline(Some((60, 11u32)), (30, 22u32));
    let unchanged = earliest_deadline(Some((30, 11u32)), (60, 22u32));
    let tied = earliest_deadline(Some((30, 11u32)), (30, 22u32));
    let first = earliest_deadline(None, (60, 22u32));
    assert(shortened == 22 && unchanged == 11 && tied == 22 && first == 22); // checks earliest_deadline_rule with check_earliest_deadline_rule in authorization::tightening_membership_deadline_never_extends_it
    let before_epoch = earliest_deadline(Some((-1, 11u32)), (0, 22u32));
    assert(before_epoch == 11);
    let result = earliest_deadline(retained, supplied);
    assert(retained is Some && retained->Some_0.0 < supplied.0 ==> result == retained->Some_0.1);
    assert(retained is Some && supplied.0 <= retained->Some_0.0 ==> result == supplied.1);
}

pub fn check_request_bound_expiration_result() {
    let short = CredentialSource::RequestBoundRead { expires_at: 12u32 };
    let expiry = request_bound_expiration(&short);
    assert(expiry == Some(12u32)); // checks request_bound_expiration_result with check_request_bound_expiration_result in request_read::short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime
    let ordinary = CredentialSource::Independent { expires_at: Some(19u32) };
    let expiry = request_bound_expiration(&ordinary);
    assert(expiry.is_none());
}

pub fn check_credential_expiry_fields() {
    let request = CredentialSource::RequestBoundRead { expires_at: 21u32 };
    let expiry = credential_expiration(&request);
    assert(expiry == Some(21u32)); // checks credential_expiry_fields with check_credential_expiry_fields in request_read::credential_deadline_retains_only_expiring_custody_and_falls_back_at_expiry
    let independent = CredentialSource::Independent { expires_at: Some(19u32) };
    let expiry = credential_expiration(&independent);
    assert(expiry == Some(19u32));
    let binding = credential_expiration(&CredentialSource::<u32>::Binding);
    assert(binding.is_none());
    let retained = credential_expiration(&CredentialSource::<u32>::Retained);
    assert(retained.is_none());
}

pub fn check_credential_deadline_result() {
    let live = projected_credential_deadline(41u16, Some(45u16));
    assert(live == 45); // checks credential_deadline_result with check_credential_deadline_result in request_read::credential_deadline_retains_only_expiring_custody_and_falls_back_at_expiry
    let expired_or_overflow = projected_credential_deadline(41u16, None);
    assert(expired_or_overflow == 41);
}

pub fn check_membership_age_seconds() {
    let seconds = membership_age_seconds();
    assert(seconds == 60); // checks membership_age_seconds_result with check_membership_age_seconds in authorization::membership_constructor_caps_lifetime_and_refuses_empty_windows
}

pub fn check_membership_expiry_rule(
    organization: &SubjectId, observed: i128, limit: Option<(i128, u32)>, credential: (i128, u32),
) {
    proof {
        reveal_strlit("a");
        reveal_strlit(" ");
        assert(!'a'.is_whitespace());
        assert(' '.is_whitespace());
    }
    let named = SubjectId("a".to_string());
    let blank = SubjectId(" ".to_string());
    proof {
        assert(named.0@ =~= seq!['a']);
        assert(blank.0@ =~= seq![' ']);
        assert(named.0@[0] == 'a');
        assert(exists |i: int| 0 <= i < named.0@.len()
            && !(#[trigger] named.0@[i]).is_whitespace()) by { let i = 0int; }
        assert forall |i: int| 0 <= i < blank.0@.len()
            implies (#[trigger] blank.0@[i]).is_whitespace() by { assert(i == 0); }
    }
    let credential_cap = membership_expiry(&named, 0, Some((60_000_000_000, 11u32)), (30_000_000_000, 22u32));
    let observation_cap = membership_expiry(&named, 0, Some((60_000_000_000, 11u32)), (80_000_000_000, 22u32));
    let tied = membership_expiry(&named, 0, Some((60_000_000_000, 11u32)), (60_000_000_000, 22u32));
    let at_expiry = membership_expiry(&named, 0, Some((60_000_000_000, 11u32)), (0, 22u32));
    assert(credential_cap == Some(22u32) && observation_cap == Some(11u32) && tied == Some(11u32) && at_expiry is None);
    let widened = membership_expiry(&named, 0, Some((120_000_000_000, 11u32)), (180_000_000_000, 22u32));
    assert(widened is None); // checks membership_expiry_rule with check_membership_expiry_rule in authorization::membership_constructor_caps_lifetime_and_refuses_empty_windows
    let overflow = membership_expiry(&named, 0, None, (30_000_000_000, 22u32));
    assert(overflow is None);
    let unnamed = membership_expiry(&blank, 0, Some((60_000_000_000, 11u32)), (30_000_000_000, 22u32));
    assert(unnamed is None);
    let expiry = membership_expiry(organization, observed, limit, credential);
    assert(expiry is Some <==> limit is Some
        && limit->Some_0.0 as int == observed as int + 60_000_000_000
        && observed < credential.0
        && (exists |i: int| 0 <= i < organization.0@.len()
            && !(#[trigger] organization.0@[i]).is_whitespace()));
    assert(expiry is Some && limit->Some_0.0 <= credential.0 ==> expiry == Some(limit->Some_0.1));
    assert(expiry is Some && credential.0 < limit->Some_0.0 ==> expiry == Some(credential.1));
}

pub fn check_opening_availability(source: u16, subject: u32) {
    let opened = opening_available::<_, u8>(Ok(false), (11u16, 17u32));
    assert(opened == Ok(Some((11u16, 17u32)))); // checks opening_availability with check_opening_availability in standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    let erasing = opening_available::<_, u8>(Ok(true), (11u16, 17u32));
    assert(erasing == Ok(None));
    let failed = opening_available(Err(13u8), (11u16, 17u32));
    assert(failed == Err(13u8));
    let opened = opening_available::<_, u8>(Ok(false), (source, subject));
    assert(opened == Ok(Some((source, subject))));
}

pub fn check_joined_opening_result() {
    let refused = joined_opening::<u8, u8, u8>(Ok(Err(17)), 31);
    assert(refused == Err(17)); // checks joined_opening_result with check_joined_opening_result in standing::deferred_scope_keeps_joined_refusals_and_maps_cancelled_tasks
    let cancelled = joined_opening::<u8, u8, u8>(Err(23), 31);
    assert(cancelled == Err(31));
    let completed = joined_opening::<u8, u8, u8>(Ok(Ok(7)), 31);
    assert(completed == Ok(7));
}

pub fn check_opening_publication_result() {
    let outcome = Ok::<Option<u8>, u16>(Some(7));
    let published = opening_to_publish(&outcome);
    assert(published is Some && *(published->Some_0) == 7); // checks opening_publication_result with check_opening_publication_result in standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    let absent = Ok::<Option<u8>, u16>(None);
    let no_opening = opening_to_publish(&absent);
    assert(no_opening is None);
    let failed = Err::<Option<u8>, u16>(17);
    let unpublished = opening_to_publish(&failed);
    assert(unpublished is None);
}

pub fn check_capability_revalidation_deadline() {
    let independent = revalidation_deadline(true, Some(60_u64));
    assert(independent == None); // checks capability_revalidation_deadline with check_capability_revalidation_deadline in authorization::held_decisions_expire_without_removing_independent_operator_reads
    let dependent = revalidation_deadline(false, Some(60_u64));
    assert(dependent == Some(60));
    let absent = revalidation_deadline::<u64>(false, None);
    assert(absent == None);
}

pub fn check_observation_order() {
    let mut stored: Vec<u8> = Vec::new();
    stored.push(9);
    stored.push(4);
    let borrowed = ordered_observations(&stored);
    assert(borrowed@ =~= seq![9_u8, 4_u8]); // checks observation_order with check_observation_order in authorization::audit_observations_separate_operator_and_membership_capabilities
}

pub fn check_capacity_preflight_target() {
    let (target, capability, purpose) = preflight_target::<u64>(AgentId("agt_requested".to_string()));
    assert(capability == ResourceCapability::OperateAgent); // checks capacity_preflight_target with check_capacity_preflight_target in preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    assert(capability != ResourceCapability::ViewDetails);
    assert(purpose is Read);
    assert(match target {
        ResourceTarget::Agent { agent_id } => agent_id.0@ == "agt_requested"@,
        _ => false,
    });
}

pub fn check_binding_lineage_result() {
    let hidden = || -> (out: u8) ensures out == 7u8 { 7u8 };
    let wrong_lineage = confirm_binding_lineage(Ok(false), 5u16, 25u32, hidden);
    assert(wrong_lineage == Err(7u8)); // checks binding_lineage_result with check_binding_lineage_result in binding::binding_refuses_a_foreign_caller_before_resolution_and_checks_lineage_before_validation
    let refused = confirm_binding_lineage(Err(9u8), 5u16, 25u32, || 7u8);
    assert(refused == Err(9u8));
    let matched = confirm_binding_lineage(Ok(true), 5u16, 25u32, || 7u8);
    assert(matched == Ok((5u16, 25u32)));
}

pub fn check_binding_lineage_retains_evidence<S, P>(snapshot: S, binding: P) {
    let ghost original_snapshot = snapshot;
    let ghost original_proof = binding;
    let approved = confirm_binding_lineage(Ok(true), snapshot, binding, || 7u8);
    assert(approved == Ok((original_snapshot, original_proof)));
}

pub fn check_binding_opening_result() {
    let foreign = binding_opening::<u8, u16>(false, Some(7), None);
    assert(foreign == Err(BindingOpeningRefusal::Hidden)); // checks binding_opening_result with check_binding_opening_result in binding::binding_hides_invalid_custody_or_target_before_port_unavailability
    let parent = binding_opening::<u8, u16>(true, None, None);
    assert(parent == Err(BindingOpeningRefusal::Hidden));
    let unavailable = binding_opening::<u8, u16>(true, Some(7), None);
    assert(unavailable == Err(BindingOpeningRefusal::Unavailable));
    let ready = binding_opening(true, Some(7_u8), Some(11_u16));
    assert(ready == Ok((7, 11)));
}

pub fn check_membership_credential() {
    proof {
        reveal_strlit("credential");
        reveal_strlit("foreign");
    }
    let retained = CredentialContext {
        issuer: "issuer".to_string(),
        subject: SubjectId("member".to_string()),
        credential_id: "credential".to_string(),
    };
    let foreign = CredentialContext {
        issuer: "issuer".to_string(),
        subject: SubjectId("member".to_string()),
        credential_id: "foreign".to_string(),
    };
    let matches = same_membership_credential(&retained, &retained);
    let different = same_membership_credential(&retained, &foreign);
    assert(matches && !different); // checks membership_credential_result with check_membership_credential in authorization::identity_issuer_credential_and_org_evidence_cannot_cross_boundaries
}

pub fn check_current_membership(credential: &CredentialContext)
    requires cma_types::resource_access::credential_validation(credential, Ok(())),
{
    proof {
        reveal_strlit("a");
        assert(!'a'.is_whitespace());
    }
    let organization = &SubjectId("a".to_string());
    let facts = MembershipFreshness {
        monotonic_remaining: 1i128, retained: credential, requested: credential, organization,
        observed: -1i128, expires: 59_999_999_999i128, now: 59_999_999_998i128,
    };
    proof {
        assert(membership_credential_result(facts.retained, facts.requested, true));
        assert(cma_types::resource_access::credential_validation(facts.retained, Ok(())));
        assert(facts.organization == organization);
        assert(facts.organization.0@ =~= seq!['a']);
        assert(facts.organization.0@[0] == 'a');
        assert(0 <= 0int < facts.organization.0@.len());
        assert(!facts.organization.0@[0].is_whitespace());
        assert(exists |i: int| 0 <= i < facts.organization.0@.len()
            && !#[trigger] facts.organization.0@[i].is_whitespace()) by {
            let i = 0int;
            assert(0 <= i < facts.organization.0@.len()
                && !facts.organization.0@[i].is_whitespace());
        }
        assert(facts.monotonic_remaining > 0 && facts.observed <= facts.now < facts.expires);
        assert(facts.expires as int - facts.observed as int == 60_000_000_000);
    }
    let at_cap = membership_current(facts);
    assert(at_cap);
    let over_cap = membership_current(MembershipFreshness {
        monotonic_remaining: 1, retained: credential, requested: credential, organization,
        observed: -1, expires: 60_000_000_000, now: 59_999_999_998,
    });
    assert(!over_cap);
    let clock_expired = membership_current(MembershipFreshness {
        monotonic_remaining: 0, retained: credential, requested: credential, organization,
        observed: -1, expires: 59_999_999_999, now: 59_999_999_998,
    });
    assert(!clock_expired); // checks current_membership with check_current_membership in authorization::membership_has_a_fixed_expiry_and_mutations_need_new_evidence
    let at_expiry = membership_current(MembershipFreshness {
        monotonic_remaining: 1, retained: credential, requested: credential, organization,
        observed: -1, expires: 59_999_999_999, now: 59_999_999_999,
    });
    assert(!at_expiry);
}


pub fn check_revocation_member_bound(count: u32) {
    let excessive = revocation_members_supported(65);
    assert(!excessive); // checks revocation_member_bound with check_revocation_member_bound in revocations::revocation_bounds_accept_the_last_member_and_effect_and_refuse_the_next
    let last = revocation_members_supported(64);
    assert(last);
    let accepted = revocation_members_supported(count);
    assert(accepted ==> count <= 64);
}

pub fn check_revocation_effect_bound(count: u32) {
    let excessive = revocation_effects_supported(129);
    assert(!excessive); // checks revocation_effect_bound with check_revocation_effect_bound in revocations::revocation_bounds_accept_the_last_member_and_effect_and_refuse_the_next
    let last = revocation_effects_supported(128);
    assert(last);
    let accepted = revocation_effects_supported(count);
    assert(accepted ==> count <= 128);
}

pub fn check_revocation_terminal_outcome() {
    let submitted = revocation_effect_terminal(Some(EffectOutcome::Submitted));
    assert(!submitted); // checks revocation_terminal_outcome with check_revocation_terminal_outcome in revocations::status_counts_only_retained_effects_without_a_terminal_outcome
    let committed = revocation_effect_terminal(Some(EffectOutcome::CommitConfirmed));
    assert(committed);
    let rejected = revocation_effect_terminal(Some(EffectOutcome::Rejected));
    assert(rejected);
    let missing = revocation_effect_terminal(None);
    assert(!missing);
}

pub fn check_revocation_decoded_id(input: u64) {
    let malformed = decoded_revocation_id::<u64, u8>(Err(3));
    assert(malformed == Err(ExecutionError::AuthorityChanged)); // checks revocation_decoded_id with check_revocation_decoded_id in revocations::status_refuses_malformed_and_mismatched_operation_ids
    let decoded = decoded_revocation_id::<u64, u8>(Ok(input));
    assert(decoded == Ok(input));
}

pub fn check_revocation_matching_id() {
    proof { reveal_strlit("request"); reveal_strlit("other"); }
    let mismatch = require_revocation_id("request", "other");
    assert(mismatch == Err(ExecutionError::EvidenceMismatch)); // checks revocation_matching_id with check_revocation_matching_id in revocations::status_refuses_malformed_and_mismatched_operation_ids
    let same = require_revocation_id("request", "request");
    assert(same == Ok(()));
}

pub fn check_retained_effect(
    registration: &Digest, foreign: &Digest, basis: &ExecutionBasisV1,
    foreign_basis: &ExecutionBasisV1, key: &MemberKey, foreign_execution: &ExecutionKey,
)
    requires
        digest_text(registration) != digest_text(foreign),
        basis is Share,
        foreign_basis is IndependentOwner,
        match key {
            MemberKey::Execution { execution } =>
                opaque_id_text(&execution.command_id) != opaque_id_text(&foreign_execution.command_id),
            _ => false,
        },
{
    let MemberKey::Execution { execution } = key else { return; };
    let member = RevocationMemberIdentity { registration, basis, member: key, effect_count: 2 };
    let effect = RevocationEffectIdentity { registration, grant: basis, execution };
    let terminal = revocation_effect(effect, member, 2, 1, Some(EffectOutcome::CommitConfirmed), 1);
    assert(terminal == Some((2, 1))); // checks retained_effect as retained_effect with check_retained_effect in revocations::status_counts_only_retained_effects_without_a_terminal_outcome
    let pending = revocation_effect(effect, member, 1, 0, None, 0);
    assert(pending == Some((1, 1)));
    let foreign_registration = RevocationEffectIdentity { registration: foreign, grant: basis, execution };
    let result = revocation_effect(foreign_registration, member, 1, 0, None, 0);
    assert(result.is_none());
    let foreign_grant = RevocationEffectIdentity { registration, grant: foreign_basis, execution };
    let result = revocation_effect(foreign_grant, member, 1, 0, None, 0);
    assert(result.is_none());
    let foreign_key = RevocationEffectIdentity { registration, grant: basis, execution: foreign_execution };
    let result = revocation_effect(foreign_key, member, 1, 0, None, 0);
    assert(result.is_none());
    let skipped = revocation_effect(effect, member, 2, 0, None, 0);
    assert(skipped.is_none());
    let full = RevocationMemberIdentity { registration, basis, member: key, effect_count: u32::MAX };
    let last = revocation_effect(effect, full, 4_294_967_295, u32::MAX - 1, None, u32::MAX - 1);
    assert(last == Some((u32::MAX, u32::MAX)));
    let over = revocation_effect(effect, full, 4_294_967_296, u32::MAX, None, u32::MAX);
    assert(over.is_none());
}

pub fn check_capability_refusal() {
    let expired = require_capability(false, true, 3);
    assert(expired == Err(AccessError::RevalidationRequired)); // checks required_capability with check_capability_refusal in authorization::held_decisions_expire_without_removing_independent_operator_reads
    let hidden = require_capability(false, false, 0);
    assert(hidden == Err(AccessError::NotFound));
    let forbidden = require_capability(false, false, 1);
    assert(forbidden == Err(AccessError::Forbidden));
    let independent = require_capability(true, true, 2);
    assert(independent == Ok(()));
}

pub fn check_live_capability() {
    let expired = allows_capability(false, true, Some(false));
    assert(!expired); // checks live_capability with check_live_capability in authorization::held_decisions_expire_without_removing_independent_operator_reads
    let independent = allows_capability(true, true, Some(false));
    assert(independent);
    let perpetual = allows_capability(false, true, None);
    assert(perpetual);
    let absent = allows_capability(false, false, Some(true));
    assert(!absent);
}

pub fn check_personal_custody() {
    let caller = SubjectId("owner".to_string());
    let organization = ResourceOwner::Organization { subject: SubjectId("owner".to_string()) };
    let refused = matches_personal_owner(&caller, &organization);
    assert(!refused); // checks personal_custody with check_personal_custody in authorization::legacy_identity_is_personal_even_when_its_subject_looks_like_an_org
    let person = ResourceOwner::Person { subject: SubjectId("owner".to_string()) };
    let allowed = matches_personal_owner(&caller, &person);
    assert(allowed);
}

pub fn check_exact_subject() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let holder = SubjectId("owner".to_string());
    let other = SubjectId("other".to_string());
    let refused = same_subject(&holder, &other);
    assert(!refused); // checks exact_subject with check_exact_subject in authorization::legacy_identity_is_personal_even_when_its_subject_looks_like_an_org
    let exact = same_subject(&holder, &holder);
    assert(exact);
}

pub fn check_personal_owner_admission(caller: &SubjectId, owner: &SubjectId, capabilities: &[Capability]) {
    let admitted = personal_owner_admitted(caller, owner, capabilities);
    assert(admitted ==> caller.0@ == owner.0@ && capabilities@.contains(Capability::UseOwnSandboxes)); // checks personal_owner_admission with check_personal_owner_admission in authorization::personal_admission_requires_the_exact_owner_and_own_use_grant
    let owner_without_grant = personal_owner_admitted(owner, owner, &[Capability::ControlAnySandbox]);
    assert(!owner_without_grant);
    let owner_with_grant = personal_owner_admitted(owner, owner, &[Capability::UseOwnSandboxes]);
    assert(owner_with_grant);
    let identified_owner = personal_owner_admitted(caller, owner, &[Capability::UseOwnSandboxes]);
    assert(identified_owner <==> caller.0@ == owner.0@);
}

pub fn check_personal_owner() {
    let other = grants_personal_owner(false, true);
    assert(!other); // checks owner_capability with check_personal_owner in authorization::legacy_identity_is_personal_even_when_its_subject_looks_like_an_org
    let same = grants_personal_owner(true, true);
    assert(same);
    let unauthorized = grants_personal_owner(true, false);
    assert(!unauthorized);
}

pub fn check_opening_scope(same_source: bool, retained: &SubjectId, requested: &SubjectId) {
    proof { reveal_strlit("amy"); reveal_strlit("ben"); }
    let amy = SubjectId("amy".to_string());
    let ben = SubjectId("ben".to_string());
    let other_subject = opening_covers(true, &amy, &ben);
    assert(!other_subject); // checks current_opening with check_opening_scope in standing::opening_reuses_only_the_same_source_and_subject
    let other_source = opening_covers(false, &amy, &amy);
    assert(!other_source);
    let valid = opening_covers(true, &amy, &amy);
    assert(valid);
    let covered = opening_covers(same_source, retained, requested);
    assert(covered <==> same_source && retained.0@ == requested.0@);
}

pub fn check_revocation_stage() {
    let incomplete = revocation_stage(3, 2, true);
    assert(incomplete.is_none()); // checks status_stage with check_revocation_stage in revocations::status_requires_a_complete_cohort_before_publishing_receipt
    let pending = revocation_stage(3, 2, false);
    assert(pending == Some(RevocationStage::Pending));
    let ready = revocation_stage(3, 3, false);
    assert(ready == Some(RevocationStage::EvidenceReceived));
    let completed = revocation_stage(3, 3, true);
    assert(completed == Some(RevocationStage::Effective));
}

pub fn check_erased_member_count(count: usize) {
    let last = erased_member_count(u32::MAX as usize);
    assert(last == Ok(u32::MAX)); // checks erased_member_count_result with check_erased_member_count in revocations::status_walks_retained_ordinals_through_an_erased_tail
    let observed = erased_member_count(count);
    assert(observed is Ok <==> count <= u32::MAX);
    assert(observed is Ok ==> observed->Ok_0 as int == count as int);
    if usize::MAX > u32::MAX as usize {
        let overflow = erased_member_count(u32::MAX as usize + 1);
        assert(overflow == Err(ExecutionError::Corrupt));
    }
}

pub fn check_next_retained_ordinal(erased: &[u32], after: u32, frozen: u32) {
    let fixture: &[u32] = &[1u32];
    assert(fixture@ =~= seq![1u32]);
    assert(fixture@.contains(1u32));
    assert(!fixture@.contains(2u32));
    let first = next_retained_ordinal(0, 3, fixture);
    assert(first == Some(2u32)); // checks next_retained_ordinal_result with check_next_retained_ordinal in revocations::status_walks_retained_ordinals_through_an_erased_tail
    let fully_erased = next_retained_ordinal(0, 1, fixture);
    assert(fully_erased is None);
    let exhausted = next_retained_ordinal(u32::MAX, u32::MAX, erased);
    assert(exhausted is None);
    let selected = next_retained_ordinal(after, frozen, erased);
    assert(selected is Some ==> after < selected->Some_0 <= frozen
        && !erased@.contains(selected->Some_0));
}

pub fn check_frozen_revocation_metadata_matches(
    key: &RevocationKeyV1, epoch: Generation,
    previous: &FrozenRevocation<'_, u64>, current: &FrozenRevocation<'_, u64>,
) {
    let previous_freeze = FrozenRevocation {
        intent: 17u64, key, epoch, members: 7,
        frozen_at_unix_ms: 40, deadline_unix_ms: 100,
    };
    let changed_deadline = FrozenRevocation {
        intent: 17u64, key, epoch, members: 7,
        frozen_at_unix_ms: 40, deadline_unix_ms: 101,
    };
    let same = same_frozen_revocation(&previous_freeze, &previous_freeze);
    let changed = same_frozen_revocation(&previous_freeze, &changed_deadline);
    assert(same && !changed); // checks frozen_revocation_metadata_matches with check_frozen_revocation_metadata_matches in revocations::status_refuses_changes_to_frozen_bounds
    let agree = same_frozen_revocation(previous, current);
    assert(agree ==> number(previous.key.watermark) == number(current.key.watermark));
    assert(agree ==> previous.members == current.members && number(previous.epoch) == number(current.epoch));
    assert(agree ==> previous.frozen_at_unix_ms == current.frozen_at_unix_ms
        && previous.deadline_unix_ms == current.deadline_unix_ms);
}

pub fn check_preserves_erased_ordinals(previous: &[u32], current: &[u32]) {
    let first: &[u32] = &[1u32];
    let second: &[u32] = &[2u32];
    assert(first@ =~= seq![1u32] && second@ =~= seq![2u32]);
    let kept = preserves_erased_ordinals(first, first);
    let lost = preserves_erased_ordinals(first, second);
    assert(kept && !lost); // checks erased_ordinals_preserved with check_preserves_erased_ordinals in revocations::status_retries_only_monotone_erasure_of_the_same_operation
    let preserved = preserves_erased_ordinals(previous, current);
    assert(preserved ==> forall |i: int| 0 <= i < previous.len()
        ==> current@.contains(#[trigger] previous@[i]));
}

pub fn check_revocation_page() {
    let over = revocation_page(33, true);
    assert(over == PageAction::Corrupt); // checks page_action with check_revocation_page in revocations::status_rechecks_owner_even_when_the_evidence_page_is_invalid
    let full = revocation_page(32, true);
    assert(full == PageAction::Read);
    let missing = revocation_page(0, true);
    assert(missing == PageAction::Corrupt);
    let end = revocation_page(0, false);
    assert(end == PageAction::End);
}

pub fn check_revocation_refresh(previous: &[u32], current: &[u32]) {
    let first: &[u32] = &[1u32];
    let second: &[u32] = &[2u32];
    let both: &[u32] = &[1u32, 2u32];
    assert(first@ =~= seq![1u32] && second@ =~= seq![2u32] && both@ =~= seq![1u32, 2u32]);
    let changed = revocation_refresh(first, second);
    let advanced = revocation_refresh(first, both);
    let removed = revocation_refresh(both, first);
    let same = revocation_refresh(first, first);
    assert(changed is Mismatch && advanced is Retry && removed is Mismatch && same is Reuse); // checks refresh_action with check_revocation_refresh in revocations::status_retries_only_monotone_erasure_of_the_same_operation
    let outcome = revocation_refresh(previous, current);
    assert(outcome is Retry ==> exists |i: int| 0 <= i < current.len()
        && !previous@.contains(#[trigger] current@[i]));
    assert(outcome is Reuse ==> forall |i: int| 0 <= i < previous.len()
        ==> current@.contains(#[trigger] previous@[i]));
}

pub fn check_revocation_read_result() {
    let changed = revocation_read::<u16, u32, u8>(Err(8), Err(7), 6);
    assert(changed is Err && changed->Err_0 == 7); // checks revocation_read_result with check_revocation_read_result in revocations::status_rechecks_owner_even_when_the_evidence_page_is_invalid
    let replaced = revocation_read(Ok(9u16), Ok((42u32, RevocationRefresh::Mismatch)), 6u8);
    assert(matches!(replaced, Err(6)));
    let retried = revocation_read::<u16, _, _>(Err(8u8), Ok((42u32, RevocationRefresh::Retry)), 6u8);
    assert(matches!(retried, Ok(RevocationRead::Retry(42u32))));
    let reused = revocation_read(Ok(9u16), Ok((42u32, RevocationRefresh::Reuse)), 6u8);
    assert(matches!(reused, Ok(RevocationRead::Reuse(9u16))));
}

pub fn check_revocation_totals_result() {
    let filled = revocation_totals(63, 8_064, true, 128);
    assert(filled == (64, 8_192)); // checks revocation_totals_result with check_revocation_totals_result in revocations::status_counts_only_retained_effects_without_a_terminal_outcome
    let pending = revocation_totals(63, 8_064, false, 0);
    assert(pending == (63, 8_064));
}

pub fn check_revocation_totals_bounds(
    stopped: u32, unresolved: u32, completed: bool, pending: u32,
)
    requires stopped <= 63, unresolved <= 8_064, pending <= 128
{
    let (next_stopped, next_unresolved) = revocation_totals(stopped, unresolved, completed, pending);
    assert(next_stopped <= 64 && next_unresolved <= 8_192);
    assert(next_stopped >= stopped && next_unresolved >= unresolved);
    assert(next_stopped == stopped <==> !completed);
    assert(next_unresolved == unresolved <==> pending == 0);
}

pub fn check_persisted_millis() {
    let upper = persisted_unix_millis(9_223_372_036_854_775_807);
    assert(upper == Some(9_223_372_036_854_775_807)); // checks persisted_millis with check_persisted_millis in revocations::clock_uses_the_signed_millisecond_storage_range
    let over = persisted_unix_millis(9_223_372_036_854_775_808);
    assert(over.is_none());
}

pub fn check_retained_home_revision() {
    proof { reveal_strlit("link"); reveal_strlit("other"); }
    let retained = [("other".to_string(), 7u64), ("link".to_string(), 8u64)];
    let stale = retains_share_revision(&retained, "link", 7);
    assert(!stale); // checks retained_home_revision with check_retained_home_revision in authorization::home_mutation_requires_owner_or_current_accepted_view_write_link
    let current = retains_share_revision(&retained, "link", 8);
    assert(current);
}

pub fn check_accepted_home_subject_result() {
    proof { reveal_strlit("recipient"); reveal_strlit("other"); }
    let list = [SubjectId("other".to_string())];
    let subject = SubjectId("recipient".to_string());
    let refused = accepted_home_subject(Some(&list), &subject);
    assert(!refused); // checks accepted_home_subject_result with check_accepted_home_subject_result in authorization::home_mutation_requires_owner_or_current_accepted_view_write_link
    let accepted = [SubjectId("recipient".to_string())];
    let granted = accepted_home_subject(Some(&accepted), &subject);
    assert(granted);
    let missing = accepted_home_subject(None, &subject);
    assert(!missing);
}

pub fn check_home_link_evidence() {
    let changed = home_link(ShareMode::ViewWrite, true, false, true);
    assert(!changed); // checks home_link_evidence with check_home_link_evidence in authorization::home_mutation_requires_owner_or_current_accepted_view_write_link
    let view_only = home_link(ShareMode::View, true, true, true);
    assert(!view_only);
    let revoked = home_link(ShareMode::ViewWrite, false, true, true);
    assert(!revoked);
    let unaccepted = home_link(ShareMode::ViewWrite, true, true, false);
    assert(!unaccepted);
    let current = home_link(ShareMode::ViewWrite, true, true, true);
    assert(current);
}

pub fn check_share_witness() {
    let later = |index: usize| -> (out: bool)
        ensures out == (index == 2)
    { index == 2 };
    assert(later.ensures((2usize,), true));
    let absent = has_share_evidence(2, later);
    assert(!absent); // checks share_witness with check_share_witness in authorization::home_mutation_requires_owner_or_current_accepted_view_write_link
    let found = has_share_evidence(3, later);
    assert(found);
}

pub fn check_home_edit() {
    let owner = home_edit(true, false);
    assert(owner == Ok(()));
    let linked = home_edit(false, true);
    assert(linked == Ok(()));
    let denied = home_edit(false, false);
    assert(denied == Err(AccessError::Forbidden)); // checks eligible_home_edit with check_home_edit in authorization::home_mutation_requires_owner_or_current_accepted_view_write_link
}

pub fn check_home_owner_grant() {
    let required = home_owner_capability();
    assert(required == ResourceCapability::ManageSharing); // checks home_owner_grant with check_home_owner_grant in authorization::home_mutation_requires_owner_or_current_accepted_view_write_link
    assert(required != ResourceCapability::ViewFiles);
}

pub fn check_binding_credential() {
    proof {
        reveal_strlit("binding:local");
        reveal_strlit("binding:other");
        reveal_strlit("alice");
        reveal_strlit("bob");
    }
    let subject = SubjectId("alice".to_string());
    let actor = ResourceActor::Api { subject, delegation_id: None };
    let grant = Some(Capability::UseBindingConversations);
    let wrong_issuer = binding_credential(&CredentialSource::<u64>::Binding, "binding:other", grant, None, &actor, "alice");
    assert(!wrong_issuer); // checks accepted_binding_credential with check_binding_credential in binding::binding_credential_requires_exact_source_issuer_capability_and_actor
    let valid = binding_credential(&CredentialSource::<u64>::Binding, "binding:local", grant, None, &actor, "alice");
    assert(valid);
    let delegated = ResourceActor::Api {
        subject: SubjectId("alice".to_string()),
        delegation_id: Some("grant".to_string()),
    };
    let delegated = binding_credential(&CredentialSource::<u64>::Binding, "binding:local", grant, None, &delegated, "alice");
    assert(!delegated);
    let foreign = binding_credential(&CredentialSource::<u64>::Binding, "binding:local", grant, None, &actor, "bob");
    assert(!foreign);
    let extra = Some(Capability::UseOwnSandboxes);
    let expanded = binding_credential(&CredentialSource::<u64>::Binding, "binding:local", grant, extra, &actor, "alice");
    assert(!expanded);
}

pub fn check_ordinary_binding_target(agent_id: AgentId, sandbox_id: SandboxId) {
    let target = ResourceTarget::Agent { agent_id };
    let matched = binding_target(&target);
    assert(matched is Some && !matched->Some_0.1); // checks ordinary_binding_target with check_ordinary_binding_target in binding::binding_refuses_a_foreign_caller_before_resolution_and_checks_lineage_before_validation
    assert(match &target {
        ResourceTarget::Agent { agent_id } => matched->Some_0.0 == agent_id,
        _ => false,
    });
    let parent = ResourceTarget::Sandbox { sandbox_id };
    let hidden = binding_target(&parent);
    assert(hidden.is_none());
}

pub fn check_binding_lineage(
    owner: &ResourceOwner, sandbox: &SandboxId, workspace: &WorkspaceId,
    worktree: &WorktreeId, agent: &AgentId,
) {
    let first = SubjectId("owner-a".to_string());
    let second = SubjectId("owner-b".to_string());
    proof { reveal_strlit("owner-a"); reveal_strlit("owner-b"); }
    let actual = BindingLineage { owner, sandbox, workspace, worktree, agent, agent_owner: &first };
    let foreign = BindingLineage { owner, sandbox, workspace, worktree, agent, agent_owner: &second };
    let wrong_agent_owner = binding_lineage(&actual, &foreign);
    assert(!wrong_agent_owner); // checks exact_binding_lineage with check_binding_lineage in binding::binding_lineage_checks_every_parent_and_both_owner_identities
    let valid = binding_lineage(&actual, &actual);
    assert(valid);
}

pub fn check_exact_binding_caller(subject: &SubjectId, observed: &SubjectId) {
    let required: &[Capability] = &[Capability::UseBindingConversations];
    let foreign: &[Capability] = &[Capability::UseOwnSandboxes];
    assert(required@ =~= seq![Capability::UseBindingConversations]);
    assert(foreign@ =~= seq![Capability::UseOwnSandboxes]);
    let accepted = same_binding_caller(subject, subject, required, required);
    let wrong_grants = same_binding_caller(subject, subject, required, foreign);
    assert(accepted && !wrong_grants); // checks exact_binding_caller with check_exact_binding_caller in binding::binding_refuses_a_session_with_different_grants
    let same = same_binding_caller(subject, observed, required, required);
    assert(same <==> subject.0@ == observed.0@);
}

pub fn check_deferred_standing() {
    let unavailable = require_standing::<u8, u8>(Err(3));
    assert(unavailable == Err(DeferredStandingRefusal::Unavailable)); // checks deferred_standing_result with check_deferred_standing in standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    let erasing = require_standing::<u8, u8>(Ok(None));
    assert(erasing == Err(DeferredStandingRefusal::Erasing));
    let open = require_standing::<u8, u8>(Ok(Some(8)));
    assert(open == Ok(()));
}

pub fn check_principal_actor_identity() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let actor = ResourceActor::Trigger {
        subject: SubjectId("owner".to_string()),
        launch_id: LaunchId("launch".to_string()),
    };
    let own = principal_actor_matches(&actor, &SubjectId("owner".to_string()));
    assert(own); // checks principal_actor_identity with check_principal_actor_identity in authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    let foreign = principal_actor_matches(&actor, &SubjectId("other".to_string()));
    assert(!foreign);
}

pub fn check_actor_delegation_identity() {
    let delegated = ResourceActor::Api {
        subject: SubjectId("owner".to_string()),
        delegation_id: Some("grant".to_string()),
    };
    let grant = actor_delegation(&delegated);
    assert(grant is Some && grant->Some_0@ == "grant"@); // checks actor_delegation_identity with check_actor_delegation_identity in authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    let human = ResourceActor::Human { subject: SubjectId("owner".to_string()) };
    let absent = actor_delegation(&human);
    assert(absent.is_none());
}

pub fn check_principal_identity(
    caller: &SubjectId, credential: &CredentialContext, actor: &ResourceActor,
    foreign_actor: &ResourceActor,
)
    requires
        cma_types::resource_access::credential_validation(credential, Ok(())),
        caller.0@ == credential.subject.0@,
        match actor {
            ResourceActor::Trigger { subject, .. } => subject.0@ == caller.0@,
            _ => false,
        },
        match foreign_actor {
            ResourceActor::Trigger { subject, .. } => subject.0@ != caller.0@,
            _ => false,
        },
{
    let mismatch = principal_identity(None, credential, caller, foreign_actor);
    assert(!mismatch); // checks retained_principal with check_principal_identity in authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    let retained = principal_identity(None, credential, caller, actor);
    assert(retained);
    let expired = principal_identity(Some((40, 40)), credential, caller, actor);
    assert(!expired);
    let live = principal_identity(Some((39, 40)), credential, caller, actor);
    assert(live);
}

pub fn check_delegation() {
    let mismatched = delegation_allowed(true, false, true);
    assert(!mismatched); // checks delegated_principal with check_delegation in authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    let matching = delegation_allowed(true, true, true);
    assert(matching);
    let unclaimed = delegation_allowed(false, false, true);
    assert(!unclaimed);
}

pub fn check_actor_grant_custody() {
    let admitted = [3u8; 32];
    let mut different = admitted;
    different[0] = 4;
    assert(admitted@[0] != different@[0]);
    let recorded = CredentialSource::<u32>::Delegated { grant_digest: admitted };
    let mismatched = CredentialSource::<u32>::Delegated { grant_digest: different };
    let differs = delegation_custody(&recorded, Some(&mismatched));
    assert(!differs.matching_custody); // checks actor_grant_custody with check_actor_grant_custody in authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    assert(differs.actor_grant && differs.delegated_custody);
    let same = delegation_custody(&recorded, Some(&recorded));
    assert(same.actor_grant && same.matching_custody && same.delegated_custody);
    let retained = delegation_custody(&CredentialSource::<u32>::Retained, Some(&recorded));
    assert(retained.actor_grant && !retained.matching_custody && !retained.delegated_custody);
}

pub fn check_principal_custody() {
    let unavailable = || -> (facts: DelegationCustody) requires false {
        DelegationCustody { actor_grant: true, matching_custody: true, delegated_custody: true }
    };
    let unauthorized = authorize_principal(false, unavailable);
    assert(!unauthorized); // checks principal_custody with check_principal_custody in authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    let wrong_grant = || -> (facts: DelegationCustody)
        ensures facts.actor_grant && !facts.matching_custody && facts.delegated_custody
    {
        DelegationCustody { actor_grant: true, matching_custody: false, delegated_custody: true }
    };
    let refused = authorize_principal(true, wrong_grant);
    assert(!refused);
    let exact_grant = || -> (facts: DelegationCustody)
        ensures facts.actor_grant && facts.matching_custody && facts.delegated_custody
    {
        DelegationCustody { actor_grant: true, matching_custody: true, delegated_custody: true }
    };
    let permitted = authorize_principal(true, exact_grant);
    assert(permitted);
}

pub fn check_short_read(purpose: AccessPurpose<u32>, now: i128, expires_at: i128) {
    let expired = short_read_allowed(AccessPurpose::<u32>::Read, 12, 12);
    assert(!expired); // checks request_bound_authority with check_short_read in request_read::short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime
    let live = short_read_allowed(AccessPurpose::<u32>::Read, 11, 12);
    assert(live);
    let mutation = short_read_allowed(AccessPurpose::Mutation { started_at: 7u32 }, 11, 12);
    assert(!mutation);
    let accepted = short_read_allowed(purpose, now, expires_at);
    assert(accepted <==> purpose is Read && now < expires_at);
}

}

verus! {

pub fn check_organization_share() {
    let unsafe_narrow = organization_share(true, true, false, false, false);
    assert(unsafe_narrow == OrganizationShareGrant::ViewOnly); // checks organization_share_grant with check_organization_share in authorization::interactive_narrow_share_requires_current_isolation_or_whole_sandbox_grant
    let safe_narrow = organization_share(true, true, false, false, true);
    assert(safe_narrow == OrganizationShareGrant::AgentInteraction);
    let whole = organization_share(true, true, true, false, false);
    assert(whole == OrganizationShareGrant::SandboxManagement);
    let member = organization_share(true, false, true, true, true);
    assert(member == OrganizationShareGrant::ViewOnly);
}

pub fn check_revalidation_refusal() {
    let independent = needs_revalidation(true, true);
    assert(!independent); // checks revalidation_refusal with check_revalidation_refusal in authorization::revocation_and_expired_optional_grants_preserve_independent_access
    let expired_only = needs_revalidation(false, true);
    assert(expired_only);
    let no_candidate = needs_revalidation(false, false);
    assert(!no_candidate);
}

pub fn check_membership_freshness() {
    let outside_operation = membership_usable(true, true, false);
    assert(!outside_operation); // checks fresh_membership with check_membership_freshness in authorization::membership_has_a_fixed_expiry_and_mutations_need_new_evidence
    let ambiguous = membership_usable(false, true, true);
    assert(!ambiguous);
    let fresh = membership_usable(true, true, true);
    assert(fresh);
}

pub fn check_release_capability_match() {
    let mismatch = same_release_capability(ProtectedCapability::ReadDetails, ProtectedCapability::ReadHistory);
    assert(!mismatch); // checks release_capability_match with check_release_capability_match in release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    let exact = same_release_capability(ProtectedCapability::ReadDetails, ProtectedCapability::ReadDetails);
    assert(exact);
}

pub fn check_release_independent_match(issuer: Digest, organization: Digest, role: Digest) {
    let operator = IndependentAuthorityV1::GlobalOperator;
    let org = IndependentAuthorityV1::OwningOrganization { issuer, organization, role };
    let different = same_release_authority(&operator, &org);
    assert(!different); // checks release_independent_match with check_release_independent_match in release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    let matching = same_release_authority(&operator, &operator);
    assert(matching);
}

pub fn check_release_basis(
    owner: Digest, actor: Digest, target_ancestry: Digest,
    other_owner: Digest, other_actor: Digest, other_ancestry: Digest,
) {
    let requested = ExecutionBasisV1::IndependentOwner {
        owner,
        actor,
        target_ancestry,
        capability: ProtectedCapability::ReadDetails,
    };
    let changed = ExecutionBasisV1::IndependentOwner {
        owner: other_owner,
        actor: other_actor,
        target_ancestry: other_ancestry,
        capability: ProtectedCapability::ReadHistory,
    };
    let refused = matching_release_basis(&requested, &changed);
    assert(refused == Err(ExecutionError::AuthorityChanged)); // checks release_basis_match with check_release_basis in release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    let matching = matching_release_basis(&requested, &requested);
    assert(matching == Ok(()));
}

}

verus! {

pub fn check_opening_precedence() {
    let refused = opening_result::<u8, u8>(Err(3), Err(4), Err(5));
    assert(refused == Err(3)); // checks ordered_opening_result with check_opening_precedence in standing::deferred_authorization_prefers_deferred_then_local_standing_before_snapshot
    let local = opening_result::<u8, u8>(Ok(()), Err(4), Err(5));
    assert(local == Err(4));
    let snapshot = opening_result::<u8, u8>(Ok(()), Ok(()), Err(5));
    assert(snapshot == Err(5));
    let accepted = opening_result::<u8, u8>(Ok(()), Ok(()), Ok(6));
    assert(accepted == Ok(6));
}

}

verus! {

pub fn check_erasure_key_field_list(name: &str, value: &str, long: &str)
    requires name.spec_bytes().len() <= 13, value.spec_bytes().len() <= 128, long.spec_bytes().len() > 128,
{
    use cma_access::execution_erasure::erasure_key_fields_supported;
    let field = (name, Some(value));
    let all = erasure_key_fields_supported(&[field, field]);
    let many = erasure_key_fields_supported(&[field, field, field, field, field]);
    let first: [(&str, Option<&str>); 2] = [(name, None), field];
    let last: [(&str, Option<&str>); 2] = [field, (name, Some(long))];
    let missing = erasure_key_fields_supported(&first);
    let over = erasure_key_fields_supported(&last);
    proof {
        assert(first@[0].1 is None);
        assert(last@[1].1 == Some(long));
    }
    assert(all && !many && !missing && !over); // checks erasure_key_fields_result with check_erasure_key_field_list in execution_erasure::every_attribution_field_must_be_supported
}

pub fn check_erasure_member_removable(operations: &[String])
    requires operations@.len() == 1, operations@[0]@ == "closed"@,
{
    use cma_access::execution_erasure::erasure_member_removable;
    proof { reveal_strlit("sbx_a"); reveal_strlit("sbx_b"); reveal_strlit("closed"); reveal_strlit("missing"); }
    let family = RetainedErasureKeys {
        sandbox_id: "sbx_a", owner_subject: Some("owner_a"), actor_subject: None, share_id: Some("grant_a"),
    };
    let opposite = RetainedErasureKeys {
        sandbox_id: "sbx_b", owner_subject: Some("owner_a"), actor_subject: None, share_id: Some("grant_a"),
    };
    proof {
        assert("sbx_a"@[4] != "sbx_b"@[4]);
        assert("closed"@.len() != "missing"@.len());
        assert(operations@[0]@ == "closed"@);
    }
    let both = erasure_member_removable(&family, &family, Some("closed"), operations);
    let scope = erasure_member_removable(&opposite, &family, Some("closed"), operations);
    let barrier = erasure_member_removable(&family, &family, Some("missing"), operations);
    assert(both && !scope && !barrier); // checks erasure_member_removable_result with check_erasure_member_removable in execution_erasure::a_scanned_row_needs_its_scope_and_its_operation
}

pub fn check_erasure_operation_removable(
    operation: &RevocationKeyV1, control: &GrantFamilyKey, foreign: &GrantFamilyKey,
)
    requires
        digest_text(&operation.family.origin) == digest_text(&control.origin),
        digest_text(&operation.family.origin) != digest_text(&foreign.origin),
{
    use cma_access::execution_erasure::erasure_operation_removable;
    let both = erasure_operation_removable(operation, control, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) });
    let scope = erasure_operation_removable(operation, control, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) });
    let unread = erasure_operation_removable(operation, control, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) });
    let origin = erasure_operation_removable(operation, foreign, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) });
    let no = Ok::<bool, u8>(false);
    assert(both == Ok::<bool, u8>(true) && scope == no && unread == Err::<bool, u8>(3) && origin == no); // checks erasure_operation_removable_result with check_erasure_operation_removable in execution_erasure::a_scanned_row_needs_its_scope_and_its_operation
    let vague = || -> (r: Result<bool, u8>) ensures r is Ok || r is Err { Ok(true) };
    assert(vague.ensures((), Ok::<bool, u8>(true)) && vague.ensures((), Ok::<bool, u8>(false)));
    assert(!cma_access::single_scope_answer(vague));
    let unasked = erasure_operation_removable(operation, foreign, vague);
    assert(unasked == no);
}

pub fn check_rollback_receipt_plan() {
    use cma_access::store_snapshot::rollback_receipt_plan;
    let plan = rollback_receipt_plan();
    assert(plan.conditions@[0].1@ == "$record.lifecycle.runtime_update.request.failure"@ && plan.conditions@[1].1@ == "$record.lifecycle.runtime_update.request.failed_at"@);
    assert(plan.conditions@[2].1@ == "$record.lifecycle.runtime_update.request.completed_at"@ && plan.conditions@[3].1@ == "$record.lifecycle.runtime_update.request.cancelled_at"@);
    assert(plan.retained@[0]@ == "op_terminal_result"@ && plan.retained@[1]@ == "op_image_update_result"@);
    assert(plan.retained@[2]@ == "op_image_update_target"@ && plan.retained@[3]@ == "op_committed_phase"@);
    assert(plan.conditions@[0].0@ == "$ne"@ && plan.conditions@[1].0@ == "$eq"@ && plan.conditions@[2].0@ == "$eq"@ && plan.conditions@[3].0@ == "$eq"@); // checks rollback_receipt_plan_result with check_rollback_receipt_plan in store_snapshot::a_sandbox_row_keeps_its_rollback_receipt_only_under_the_exact_condition
}

pub fn check_stored_selector_plan(field: &str, expected: &str) {
    use cma_access::store_snapshot::stored_selector_plan;
    let plan = stored_selector_plan(field, expected);
    assert(plan.list_test.1@ == field@ && plan.single.1@[0]@ == field@ && plan.single.1@[1]@ == expected@);
    assert(plan.in_list.1@[0]@ == expected@ && plan.in_list.1@[1]@ == field@);
    assert(plan.list_test.0@ == "$isArray"@ && plan.in_list.0@ == "$in"@ && plan.single.0@ == "$eq"@); // checks stored_selector_plan_result with check_stored_selector_plan in store_snapshot::share_and_receipt_plans_preserve_filters_limits_and_output_rows
}

pub fn check_single_membership_current() {
    use cma_access::single_membership_current;
    let unique = true;
    let duplicate = false;
    let live = single_membership_current(unique, || -> (r: bool) ensures r { true });
    let stale = single_membership_current(unique, || -> (r: bool) ensures !r { false });
    let unread = single_membership_current(duplicate, || -> (r: bool) requires duplicate ensures r { true });
    assert(live && !stale && !unread); // checks single_membership_current_result with check_single_membership_current in authorization::identity_issuer_credential_and_org_evidence_cannot_cross_boundaries
    let once = || -> (r: bool) ensures r { true };
    assert(cma_access::single_current_answer(once));
    let loose = || -> (r: bool) ensures r || !r { true };
    assert(!cma_access::single_current_answer(loose));
    let unasked = single_membership_current(duplicate, loose);
    assert(!unasked);
}

/// The same operation with the same scope has one answer, an error included.
proof fn an_erasure_row_has_one_answer<E, S: FnOnce() -> Result<bool, E>>(
    operation: &RevocationKeyV1, control: &GrantFamilyKey, scope: S, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        cma_access::erasure_operation_scope_asked(operation, control) ==> cma_access::single_scope_answer(scope),
        cma_access::erasure_operation_removable_result(operation, control, scope, one),
        cma_access::erasure_operation_removable_result(operation, control, scope, other),
    ensures
        one == other,
{
}

/// The same membership has one answer.
proof fn a_membership_has_one_answer<F: FnOnce() -> bool>(
    single: bool, current: F, one: bool, other: bool,
)
    requires
        single ==> cma_access::single_current_answer(current),
        cma_access::single_membership_current_result(single, current, one),
        cma_access::single_membership_current_result(single, current, other),
    ensures
        one == other,
{
}


proof fn has_share_evidence_has_one_answer<F: Fn(usize) -> bool>(
    count: usize, accepts: F, first: bool, second: bool,
)
    requires
        share_observations(count, accepts),
        first == share_witness(count, accepts),
        second == share_witness(count, accepts),
    ensures first == second,
{
}

proof fn confirm_binding_lineage_has_one_answer<S, P, E, F: FnOnce() -> E>(
    evidence: Result<bool, E>, snapshot: S, binding: P, hidden: F,
    first: Result<(S, P), E>, second: Result<(S, P), E>,
)
    requires
        evidence is Ok && !evidence->Ok_0 ==> one_access_answer(hidden),
        binding_lineage_result(evidence, snapshot, binding, hidden, first),
        binding_lineage_result(evidence, snapshot, binding, hidden, second),
    ensures first == second,
{
}

proof fn matching_binding_session_has_one_answer<'a, T, F: FnOnce(&'a T) -> bool>(
    candidate: Option<&'a T>, caller_matches: F, first: Option<&'a T>, second: Option<&'a T>,
)
    requires
        binding_session_answer(candidate, caller_matches),
        binding_session_result(candidate, caller_matches, first),
        binding_session_result(candidate, caller_matches, second),
    ensures first == second,
{
}

proof fn authorize_principal_has_one_answer<F: FnOnce() -> DelegationCustody>(
    identity: bool, observe_delegation: F, first: bool, second: bool,
)
    requires
        identity ==> one_access_answer(observe_delegation),
        principal_custody(identity, observe_delegation, first),
        principal_custody(identity, observe_delegation, second),
    ensures first == second,
{
    if identity {
        let left = choose |custody: DelegationCustody| {
            &&& observe_delegation.ensures((), custody)
            &&& delegated_principal(custody.actor_grant, custody.matching_custody, custody.delegated_custody, first)
        };
        let right = choose |custody: DelegationCustody| {
            &&& observe_delegation.ensures((), custody)
            &&& delegated_principal(custody.actor_grant, custody.matching_custody, custody.delegated_custody, second)
        };
        assert(left == right);
    }
}

proof fn authority_opening_has_one_answer<F: FnOnce() -> CapabilityGrant>(
    same_owner: bool, use_own: bool, operator: F, first: AuthorityOpening, second: AuthorityOpening,
)
    requires
        !(same_owner && use_own) ==> one_access_answer(operator),
        authority_opening_result(same_owner, use_own, operator, first),
        authority_opening_result(same_owner, use_own, operator, second),
    ensures first == second,
{
}
}
