use cma_documents::document_artifacts::DocumentError;
use cma_documents::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_artifact_publication_actor(actor: &cma_types::resource_access::ResourceActor) {
    use cma_documents::agent_artifact_authority::{artifact_publication_actor, ArtifactPublicationActor};
    let observed = artifact_publication_actor(actor);
    assert(match actor { // checks artifact_publication_actor_result with deliverable_service_client::check_artifact_publication_actor in agent_artifact_authority_boundary::artifact_publication_keeps_the_raw_actor_and_delegation
        cma_types::resource_access::ResourceActor::Human { subject } => match observed {
            ArtifactPublicationActor::Human(text) => text@ == subject.0@,
            _ => false,
        },
        cma_types::resource_access::ResourceActor::Api { subject, delegation_id } =>
            match observed {
                ArtifactPublicationActor::Api { subject: text, delegated } =>
                    text@ == subject.0@ && delegated == delegation_id.is_some(),
                _ => false,
            },
        _ => observed is Other,
    });
}

pub fn check_observed_artifact_scope(scope: &cma_types::resource_access::ResourceScope) {
    use cma_documents::agent_artifact_authority::observed_artifact_scope;
    let observed = observed_artifact_scope(scope);
    assert(observed.independently_isolated == (scope.sharing_isolation is IndependentlyIsolated) // checks observed_artifact_scope_result with deliverable_service_client::check_observed_artifact_scope in agent_artifact_authority_boundary::artifact_scope_keeps_the_raw_owner_and_isolation
        && observed.sandbox@ == scope.sandbox_id.0@
        && observed.owner.0 == (scope.owner is Organization)
        && match &scope.agent_id {
            Some(id) => observed.agent is Some && observed.agent->Some_0@ == id.0@,
            None => observed.agent is None,
        });
}

pub fn check_artifact_owner_variant(owner: &cma_types::resource_access::ResourceOwner) {
    use cma_documents::agent_artifact_policy::artifact_owner_view;
    use cma_types::resource_access::ResourceOwner;
    let observed = artifact_owner_view(owner);
    assert(match owner { // checks artifact_owner_view_result with deliverable_service_client::check_artifact_owner_variant in agent_artifact_authority_boundary::artifact_scope_keeps_the_raw_owner_and_isolation
        ResourceOwner::Person { subject } => !observed.0 && observed.1@ == subject.0@,
        ResourceOwner::Organization { subject } => observed.0 && observed.1@ == subject.0@,
    });
}

pub fn check_artifact_actor_variant(actor: &cma_types::resource_access::ResourceActor) {
    use cma_documents::agent_artifact_policy::{artifact_actor_view, ArtifactActorView};
    use cma_types::resource_access::ResourceActor;
    let observed = artifact_actor_view(actor);
    assert(match actor { // checks artifact_actor_view_result with deliverable_service_client::check_artifact_actor_variant in agent_artifact_policy_boundary::artifact_replay_observes_all_original_actor_fields
        ResourceActor::Channel { bridge_id, grant_id, platform, chat_id, sender_id } => match observed {
            ArtifactActorView::Channel(fields) => fields@[0]@ == bridge_id@
                && fields@[1]@ == grant_id@ && fields@[2]@ == platform@
                && fields@[3]@ == chat_id@ && fields@[4]@ == sender_id@,
            _ => false,
        },
        ResourceActor::Trigger { subject, launch_id } => match observed {
            ArtifactActorView::Trigger(text, launch) => text@ == subject.0@ && launch@ == launch_id.0@,
            _ => false,
        },
        ResourceActor::Human { subject } => match observed {
            ArtifactActorView::Human(text) => text@ == subject.0@,
            _ => false,
        },
        ResourceActor::Api { subject, delegation_id } => match observed {
            ArtifactActorView::Api(text, delegation) => text@ == subject.0@ && match delegation_id {
                Some(id) => delegation is Some && delegation->Some_0@ == id@,
                None => delegation is None,
            },
            _ => false,
        },
    });
}

pub fn check_artifact_audit_target(target: &cma_types::resource_access::ResourceTarget) {
    use cma_documents::agent_artifact_policy::artifact_audit_target;
    use cma_types::resource_access::ResourceTarget;
    let observed = artifact_audit_target(target);
    assert(match target { // checks artifact_audit_target_result with deliverable_service_client::check_artifact_audit_target in agent_artifact_policy_boundary::artifact_audit_observes_only_the_original_agent_target
        ResourceTarget::Agent { agent_id } => observed is Some && observed->Some_0@ == agent_id.0@,
        _ => observed is None,
    });
}

pub fn check_original_runtime_resource(resource: cma_conversation_types::sandbox::answer_deliverables::DeliverableResource) {
    use cma_conversation_types::sandbox::answer_deliverables::DeliverableResource;
    use cma_documents::deliverable_runtime_authority::{observed_runtime_deliverable, RuntimeDeliverableRoute};
    let ghost original = resource;
    let observed = observed_runtime_deliverable(resource);
    assert(match original { // checks observed_runtime_deliverable_result with deliverable_service_client::check_original_runtime_resource in deliverable_runtime_authority_boundary::runtime_deliverable_routes_the_raw_resource_before_authentication
        DeliverableResource::LiveFile { path } => match observed {
            Some(RuntimeDeliverableRoute::File(actual)) => actual@ == path@,
            _ => false,
        },
        DeliverableResource::AgentArtifact { id } => match observed {
            Some(RuntimeDeliverableRoute::Artifact(actual)) => actual@ == id@,
            _ => false,
        },
        DeliverableResource::Document { .. } => observed is None,
    });
}

pub fn check_project_artifact_metadata(value: u8, error: u8) {
    use cma_documents::agent_artifact_records::project_artifact_metadata;
    let project = |record: u8| -> (out: u8) ensures out == record { record };
    let present = project_artifact_metadata::<u8, u8, u8, _>(Ok(Some(value)), project);
    let absent = project_artifact_metadata::<u8, u8, u8, _>(Ok(None), |record: u8| record);
    let failed = project_artifact_metadata::<u8, u8, u8, _>(Err(error), |record: u8| record);
    assert(present == Ok(Some(value)) && absent == Ok(None) && failed == Err(error)); // checks project_artifact_metadata_result with deliverable_service_client::check_project_artifact_metadata in agent_artifact_records_boundary::artifact_metadata_preserves_absence_and_store_errors
}

pub fn check_deliverable_read_port() {
    use cma_documents::answer_deliverables::{status::deliverable_read_port, DeliverableError};
    let available = deliverable_read_port::<_, u8, u8, u8>(Some(17u8));
    let missing = deliverable_read_port::<u8, u8, u8, u8>(None);
    assert(available == Ok(17u8) && missing == Err(DeliverableError::Unavailable)); // checks deliverable_read_port_result with deliverable_service_client::check_deliverable_read_port in deliverable_service_status_boundary::deliverable_reads_require_the_original_port_and_path
}

pub fn check_deliverable_file_target(requested: &str, received: &str) {
    use cma_documents::answer_deliverables::{status::deliverable_file_target, DeliverableError};
    let result = deliverable_file_target::<u8, u8, u8>(requested, received);
    assert(result == if requested@ == received@ { Ok(()) } else { Err(DeliverableError::Invalid) }); // checks deliverable_file_target_result with deliverable_service_client::check_deliverable_file_target in deliverable_service_status_boundary::deliverable_reads_require_the_original_port_and_path
}
pub fn check_deliverable_runtime_refusal(refusal: cma_documents::answer_deliverables::DeliverableRuntimeRefusal) {
    use cma_documents::answer_deliverables::{status::deliverable_runtime_refusal, DeliverableError, DeliverableRuntimeRefusal};
    let result = deliverable_runtime_refusal::<u8, u8, u8>(refusal);
    assert(result == match refusal { DeliverableRuntimeRefusal::NotFound => DeliverableError::NotFound, DeliverableRuntimeRefusal::Unavailable => DeliverableError::Unavailable }); // checks deliverable_runtime_refusal_result with deliverable_service_client::check_deliverable_runtime_refusal in deliverable_service_status_boundary::deliverable_runtime_refusals_keep_their_public_result
}

pub fn check_artifact_binding_matches(
    actual: cma_documents::agent_artifact_policy::ArtifactBindingView<'_>,
    expected: cma_documents::agent_artifact_policy::ArtifactBindingView<'_>,
) {
    use cma_documents::agent_artifact_policy::{artifact_binding_matches, ArtifactBindingView};
    let same = artifact_binding_matches(actual, expected);
    assert(same ==> actual.owner.0 == expected.owner.0 // checks artifact_binding_matches_result with deliverable_service_client::check_artifact_binding_matches in agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
        && actual.owner.1@ == expected.owner.1@
        && actual.sandbox.0@ == expected.sandbox.0@
        && actual.sandbox.1@ == expected.sandbox.1@
        && actual.workspace.0@ == expected.workspace.0@
        && actual.workspace.1@ == expected.workspace.1@
        && actual.worktree.0@ == expected.worktree.0@
        && actual.worktree.1@ == expected.worktree.1@
        && actual.agent.0@ == expected.agent.0@
        && actual.agent.1@ == expected.agent.1@);
    let person = ArtifactBindingView {
        owner: (false, "subject"),
        sandbox: ("sandbox", "sandbox-created"),
        workspace: ("workspace", "workspace-created"),
        worktree: ("worktree", "commit"),
        agent: ("agent", "agent-created"),
    };
    let organization = ArtifactBindingView { owner: (true, "subject"), ..person };
    let original = artifact_binding_matches(person, person);
    let transferred = artifact_binding_matches(person, organization);
    assert(original && !transferred);
}

pub fn check_deliverable_task_save_action(attempt: u8) {
    use cma_documents::deliverable_receipt::{
        deliverable_task_save_action, DeliverableTaskSave as Save,
    };
    let conflict = deliverable_task_save_action(attempt, Save::Conflict);
    let next = deliverable_task_save_action(2, Save::Conflict);
    let exhausted = deliverable_task_save_action(3, Save::Conflict);
    assert((conflict is Retry) == (attempt < 3) && next is Retry && exhausted is Exhausted); // checks deliverable_task_save_action_result with deliverable_service_client::check_deliverable_task_save_action in deliverable_receipt_boundary::task_receipt_saves_only_retry_conflicts_before_attempt_three
    let saved = deliverable_task_save_action(3, Save::Saved);
    let missing = deliverable_task_save_action(2, Save::NotFound);
    let unavailable = deliverable_task_save_action(1, Save::Unavailable);
    assert(saved is ReadBack && missing is NotFound && unavailable is Unavailable);
}

pub fn check_artifact_actor_matches(subject: &str, first: &str, second: &str)
    requires first@ != second@,
{
    use cma_documents::agent_artifact_policy::{artifact_actor_matches, ArtifactActorView::*};
    let direct = artifact_actor_matches(Api(subject, None), Api(subject, None));
    let delegated = artifact_actor_matches(Api(subject, None), Api(subject, Some(first)));
    let crossed = artifact_actor_matches(Api(subject, Some(first)), Api(subject, Some(second)));
    let wrong_kind = artifact_actor_matches(Human(subject), Api(subject, None));
    let launch_changed = artifact_actor_matches(Trigger(subject, first), Trigger(subject, second));
    assert(direct && !delegated && !crossed && !wrong_kind && !launch_changed); // checks artifact_actor_matches_result with deliverable_service_client::check_artifact_actor_matches in agent_artifact_policy_boundary::artifact_replay_retains_the_exact_historical_actor
    proof { reveal_strlit("made-by"); }
    let exact = artifact_actor_matches(Human("made-by"), Human("made-by"));
    let different = artifact_actor_matches(Human("made-by"), Api("made-by", None));
    assert(exact && !different);
}

pub fn check_observe_artifact_audit(timestamp: &str, different: &str)
    requires timestamp@ != different@,
{
    use cma_documents::agent_artifact_policy::ArtifactBindingView;
    use cma_documents::agent_artifact_records::{observe_artifact_audit, ArtifactAuditView};
    let binding = ArtifactBindingView {
        owner: (false, "owner"),
        sandbox: ("sandbox", timestamp),
        workspace: ("workspace", timestamp),
        worktree: ("worktree", "commit"),
        agent: ("agent", timestamp),
    };
    let original = ArtifactAuditView {
        owner: (false, "owner"),
        target_agent: Some("agent"),
        sandbox: ("sandbox", timestamp),
        captured_at: timestamp,
        capability: 9,
    };
    let matched = observe_artifact_audit(original, binding, timestamp);
    let transferred = observe_artifact_audit(
        ArtifactAuditView { owner: (true, "owner"), ..original },
        binding,
        timestamp,
    );
    let old = observe_artifact_audit(original, binding, different);
    let wrong_capability = observe_artifact_audit(
        ArtifactAuditView { capability: 8, ..original },
        binding,
        timestamp,
    );
    assert(matched.owner_matches && !transferred.owner_matches && !old.captured_at_matches && matched.manages_sharing && !wrong_capability.manages_sharing); // checks observe_artifact_audit_result with deliverable_service_client::check_observe_artifact_audit in agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
    assert(matched.agent_matches && matched.sandbox_matches
        && matched.sandbox_created_at_matches && matched.manages_sharing && matched.captured_at_matches);
}

pub fn check_bound_artifact_custody() {
    use cma_documents::agent_artifact_policy::{
        advance_bound_artifact_page, lookup_bound_artifact, replay_observed_artifact,
        ArtifactActorView, ArtifactBindingView, ArtifactReplayFields, ArtifactReplayObservation,
    };
    let binding = ArtifactBindingView {
        owner: (false, "owner"),
        sandbox: ("sandbox", "sandbox-created"),
        workspace: ("workspace", "workspace-created"),
        worktree: ("worktree", "worktree-digest"),
        agent: ("agent", "agent-created"),
    };
    let transferred = ArtifactBindingView { owner: (true, "owner"), ..binding };
    let publication = ArtifactReplayObservation {
        fields: ArtifactReplayFields {
            id: "art_b", name: "answer.txt", media_type: "text/plain", content_base64: "eA==",
        },
        binding,
        actor: ArtifactActorView::Api("owner", Some("original")),
    };
    let redelegated = ArtifactReplayObservation {
        actor: ArtifactActorView::Api("owner", Some("new")), ..publication
    };
    proof {
        reveal_strlit("original");
        reveal_strlit("new");
        reveal_strlit("art_a");
        reveal_strlit("art_b");
    }
    let same = replay_observed_artifact(publication, publication);
    let other_actor = replay_observed_artifact(publication, redelegated);
    let other_owner = replay_observed_artifact(publication, ArtifactReplayObservation { binding: transferred, ..publication });
    assert(same == Ok(()) && other_actor == Err(DocumentError::IdempotencyConflict) && other_owner == Err(DocumentError::IdempotencyConflict)); // checks artifact_replay_observation_result with deliverable_service_client::check_bound_artifact_custody in agent_artifact_policy_boundary::artifact_replay_binds_every_retained_request_field

    let same = lookup_bound_artifact("art_b", "art_b", binding, binding);
    let other_owner = lookup_bound_artifact("art_b", "art_b", transferred, binding);
    let wrong_id = lookup_bound_artifact("art_a", "art_b", binding, binding);
    assert(same == Ok(()) && other_owner == Err(DocumentError::Corrupt) && wrong_id == Err(DocumentError::Corrupt)); // checks bound_artifact_lookup_result with deliverable_service_client::check_bound_artifact_custody in agent_artifact_policy_boundary::artifact_point_lookup_and_lookahead_stay_in_scope

    let first = advance_bound_artifact_page("art_b", None, binding, binding);
    let repeated = advance_bound_artifact_page("art_b", Some("art_b"), binding, binding);
    let other_owner = advance_bound_artifact_page("art_b", None, transferred, binding);
    assert(first is Ok && first->Ok_0@ == "art_b"@ && repeated == Err(DocumentError::Corrupt) && other_owner == Err(DocumentError::Corrupt)); // checks bound_artifact_page_row_result with deliverable_service_client::check_bound_artifact_custody in agent_artifact_policy_boundary::artifact_point_lookup_and_lookahead_stay_in_scope
}

pub fn check_artifact_audit_binding(observed: cma_documents::agent_artifact_records::ArtifactAuditBinding) {
    use cma_documents::agent_artifact_records::{artifact_audit_binding, ArtifactAuditBinding};
    let complete = artifact_audit_binding(observed);
    assert(complete <==> observed.agent_matches && observed.owner_matches // checks artifact_audit_binding_result with deliverable_service_client::check_artifact_audit_binding in agent_artifact_records_boundary::retained_pages_require_every_audit_dimension
        && observed.sandbox_matches && observed.sandbox_created_at_matches
        && observed.manages_sharing && observed.captured_at_matches);
    let audit = ArtifactAuditBinding {
        agent_matches: true,
        owner_matches: true,
        sandbox_matches: true,
        sandbox_created_at_matches: true,
        manages_sharing: true,
        captured_at_matches: true,
    };
    let valid = artifact_audit_binding(audit);
    let wrong_owner = artifact_audit_binding(ArtifactAuditBinding {
        owner_matches: false,
        ..audit
    });
    let read_capability = artifact_audit_binding(ArtifactAuditBinding {
        manages_sharing: false,
        ..audit
    });
    assert(valid && !wrong_owner && !read_capability);
}

pub fn check_artifact_metadata_integrity(id: &str, sha256: &str)
    requires
        cma_documents::deliverable_reference_rules::artifact_id_result(id, true),
        digest_bytes_result(vstd::utf8::encode_utf8(sha256@), true),
{
    use cma_documents::agent_artifact_records::{artifact_metadata_integrity, ArtifactAuditBinding, ArtifactIdentity};
    proof { reveal_strlit("agent"); reveal_strlit("other"); }
    let identity = ArtifactIdentity {
        id, agent_id: "agent", bound_agent_id: "agent", size_bytes: 1, sha256,
    };
    let audit = ArtifactAuditBinding {
        agent_matches: true, owner_matches: true, sandbox_matches: true,
        sandbox_created_at_matches: true, manages_sharing: true, captured_at_matches: true,
    };
    let accepted = artifact_metadata_integrity(identity, true, true, true, audit);
    let oversized = artifact_metadata_integrity(
        ArtifactIdentity { size_bytes: 1048577, ..identity }, true, true, true, audit,
    );
    let wrong_bound_agent = artifact_metadata_integrity(
        ArtifactIdentity { bound_agent_id: "other", ..identity }, true, true, true, audit,
    );
    assert(accepted == Ok(()) && oversized == Err(DocumentError::Corrupt) // checks artifact_metadata_integrity_result with deliverable_service_client::check_artifact_metadata_integrity in agent_artifact_records_boundary::retained_pages_require_every_audit_dimension
        && wrong_bound_agent == Err(DocumentError::Corrupt));
}

pub fn check_artifact_content_integrity(id: &str)
    requires cma_documents::deliverable_reference_rules::artifact_id_result(id, true),
{
    use cma_documents::agent_artifact_records::{artifact_content_integrity, ArtifactAuditBinding, ArtifactIdentity};
    proof { reveal_strlit("the digest"); reveal_strlit("a different digest"); }
    let identity = ArtifactIdentity {
        id, agent_id: "agent", bound_agent_id: "agent", size_bytes: 1, sha256: "the digest",
    };
    let audit = ArtifactAuditBinding {
        agent_matches: true, owner_matches: true, sandbox_matches: true,
        sandbox_created_at_matches: true, manages_sharing: true, captured_at_matches: true,
    };
    let accepted = artifact_content_integrity(identity, 1, "the digest", true, audit);
    let wrong_size = artifact_content_integrity(identity, 2, "the digest", true, audit);
    let wrong_digest = artifact_content_integrity(identity, 1, "a different digest", true, audit);
    assert(accepted == Ok(()) && wrong_size == Err(DocumentError::Corrupt) // checks artifact_content_integrity_result with deliverable_service_client::check_artifact_content_integrity in agent_artifact_records_boundary::retained_download_requires_exact_bytes_but_listing_uses_metadata
        && wrong_digest == Err(DocumentError::Corrupt));
}

pub fn check_artifact_replay(
    retained: cma_documents::agent_artifact_policy::ArtifactReplayFields<'_>,
    requested: cma_documents::agent_artifact_policy::ArtifactReplayFields<'_>,
    same_binding: bool,
    same_actor: bool,
) {
    use cma_documents::agent_artifact_policy::{validate_artifact_replay, ArtifactReplayFields};
    let result = validate_artifact_replay(retained, requested, same_binding, same_actor);
    proof {
        let matches = same_binding && same_actor && retained.id@ == requested.id@
            && retained.name@ == requested.name@ && retained.media_type@ == requested.media_type@
            && retained.content_base64@ == requested.content_base64@;
        assert(matches <==> result == Ok(()));
        assert(!matches <==> result == Err(DocumentError::IdempotencyConflict));
    }
    proof { reveal_strlit("x"); reveal_strlit("yz"); }
    let current = ArtifactReplayFields {
        id: "art_example", name: "one.txt", media_type: "text/plain", content_base64: "x",
    };
    let different_body = ArtifactReplayFields { content_base64: "yz", ..current };
    let accepted = validate_artifact_replay(current, current, true, true);
    let different_bytes = validate_artifact_replay(different_body, current, true, true);
    let different_actor = validate_artifact_replay(current, current, true, false);
    assert(accepted == Ok(()) && different_bytes == Err(DocumentError::IdempotencyConflict) // checks artifact_replay_result with deliverable_service_client::check_artifact_replay in agent_artifact_policy_boundary::artifact_replay_binds_every_retained_request_field
        && different_actor == Err(DocumentError::IdempotencyConflict));
}

pub fn check_artifact_lookup(actual: &str, requested: &str, same_binding: bool) {
    use cma_documents::agent_artifact_policy::validate_artifact_lookup;
    let found = validate_artifact_lookup(actual, requested, same_binding);
    assert((found == Ok(())) <==> same_binding && actual@ == requested@);
    assert((found == Err(DocumentError::Corrupt)) <==> !same_binding || actual@ != requested@);
    proof { reveal_strlit("art_a"); reveal_strlit("art_bb"); }
    let accepted = validate_artifact_lookup("art_bb", "art_bb", true);
    let wrong_identity = validate_artifact_lookup("art_bb", "art_a", true);
    let wrong_binding = validate_artifact_lookup("art_bb", "art_bb", false);
    assert(accepted == Ok(()) && wrong_identity == Err(DocumentError::Corrupt) // checks artifact_lookup_result with deliverable_service_client::check_artifact_lookup in agent_artifact_policy_boundary::artifact_point_lookup_and_lookahead_stay_in_scope
        && wrong_binding == Err(DocumentError::Corrupt));
}

pub fn check_artifact_page_row(id: &str) {
    use cma_documents::agent_artifact_policy::validate_artifact_page_row;
    let first = validate_artifact_page_row(id, None, true);
    let repeated = validate_artifact_page_row(id, Some(id), true);
    let wrong_binding = validate_artifact_page_row(id, None, false);
    assert(first == Ok(()) && repeated == Err(DocumentError::Corrupt) // checks artifact_page_row_result with deliverable_service_client::check_artifact_page_row in agent_artifact_policy_boundary::artifact_point_lookup_and_lookahead_stay_in_scope
        && wrong_binding == Err(DocumentError::Corrupt));
}

pub fn check_artifact_publication_key(key: &[u8]) {
    use cma_documents::agent_artifact_admission::valid_artifact_publication_key;
    let publishable = valid_artifact_publication_key(key);
    assert(publishable <==> (1 <= key@.len() <= 255 // checks artifact_publication_key_result with deliverable_service_client::check_artifact_publication_key in agent_artifact_admission_boundary::artifact_publication_keys_allow_spaces_and_count_utf8_bytes
        && forall|i: int| 0 <= i < key@.len() ==> 32 <= #[trigger] key@[i] && key@[i] != 127));
    let space = valid_artifact_publication_key(&[32u8]);
    let utf8 = valid_artifact_publication_key(&[195u8, 169]);
    let control = valid_artifact_publication_key(&[127u8]);
    let empty = valid_artifact_publication_key(&[]);
    let oversized = valid_artifact_publication_key(&[97; 256]);
    assert(space && utf8 && !control && !empty && !oversized);
}

pub fn check_artifact_capacity_step(agent: &str, retained: &str, count: u64) {
    use cma_documents::agent_artifact_admission::artifact_capacity_step;
    let counted = artifact_capacity_step(agent, retained, count);
    let ghost next = count as int + if agent@ == retained@ { 1int } else { 0int };
    assert((counted is Some) == (next < 256) && (counted is Some ==> counted->Some_0 as int == next)); // checks artifact_capacity_step_result with deliverable_service_client::check_artifact_capacity_step in agent_artifact_admission_boundary::artifact_capacity_counts_only_the_same_agent
}

pub fn check_artifact_capacity(count: u64) {
    use cma_documents::agent_artifact_admission::has_artifact_capacity;
    let new_slot = has_artifact_capacity(count);
    assert(new_slot <==> count <= 255);
    let last_slot = has_artifact_capacity(255);
    let full = has_artifact_capacity(256);
    let maximum = has_artifact_capacity(u64::MAX);
    assert(last_slot && !full && !maximum); // checks artifact_capacity_result with deliverable_service_client::check_artifact_capacity in agent_artifact_admission_boundary::artifact_capacity_refuses_new_content_at_256
}

pub fn check_deliverable_home_offset(path: &[u8], sandbox_home: &[u8]) {
    use cma_documents::deliverable_path_policy::deliverable_home_offset;
    let offset = deliverable_home_offset(path, sandbox_home);
    assert(offset is Some ==> offset == Some(6) && path@.len() >= 6 // checks deliverable_home_offset_result with deliverable_service_client::check_deliverable_home_offset in deliverable_path_policy_boundary::runtime_deliverable_route_preserves_the_exact_primary_suffix
        && path@[0] == b'/' && path@[1] == b'h' && path@[2] == b'o'
        && path@[3] == b'm' && path@[4] == b'e' && path@[5] == b'/');
    let home = [b'/', b'h', b'o', b'm', b'e', b'/'];
    let accepted = deliverable_home_offset(&home, &home);
    let sibling = deliverable_home_offset(&[], &home);
    let outside = deliverable_home_offset(&[b'x'], &[b'x']);
    assert(accepted == Some(6) && sibling == None && outside == None);
}

pub fn check_deliverable_path_route(path: &[u8], home: &[u8]) {
    use cma_documents::deliverable_path_policy::{deliverable_path_route, DeliverablePathRoute};
    let selected = deliverable_path_route(path, home);
    assert(path@ == home@ ==> selected == DeliverablePathRoute::RefuseRoot);
    let home = [b'/', b'h', b'o', b'm', b'e', b'/', b'c', b'm', b'a', b'/'];
    let root = [b'/', b'h', b'o', b'm', b'e', b'/', b'c', b'm', b'a'];
    let dot = [b'.', b'/', b'a'];
    assert(is_prefix(dot@, [b'.', b'/']@)) by {
        assert forall|i:int| 0 <= i < 2 implies #[trigger] dot@[i] == [b'.', b'/']@[i] by {
            assert(i == 0 || i == 1);
        };
    };
    assert(is_prefix(home@, root@)) by {
        assert forall|i: int| 0 <= i < root@.len() implies
            #[trigger] home@[i] == root@[i] by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4
                || i == 5 || i == 6 || i == 7 || i == 8);
        };
    };
    assert(home@.len() == 10 && root@.len() == 9 && home@[9] == b'/' && root@.last() == b'a');
    assert(cma_documents::deliverable_path_policy::home_slash_tail(home@, 9));
    let rejected = deliverable_path_route(&root, &home);
    let dot_relative = deliverable_path_route(&dot, &home);
    let relative = deliverable_path_route(&[b'a'], &home);
    assert(dot_relative == DeliverablePathRoute::Relative(2) && relative == DeliverablePathRoute::Relative(0));
    assert(rejected == DeliverablePathRoute::RefuseRoot); // checks deliverable_path_route_result with deliverable_service_client::check_deliverable_path_route in deliverable_path_policy_boundary::runtime_deliverable_route_preserves_the_exact_primary_suffix
}

pub fn check_deliverable_fallback(relative: &[u8], candidate: Option<&[u8]>, first_not_found: bool) {
    use cma_documents::deliverable_path_policy::deliverable_fallback;
    let fallback = deliverable_fallback(relative, candidate, first_not_found);
    assert(fallback ==> first_not_found && relative@.len() > 0 && candidate is Some);
    if let Some(candidate) = candidate {
        assert(first_not_found && relative@.len() > 0 && relative@.len() <= candidate@.len()
            ==> fallback);
    }
    let prefix: Option<&[u8]> = Some(&[97u8]);
    let missing = deliverable_fallback(&[98u8], prefix, true);
    let other_error = deliverable_fallback(&[98u8], prefix, false);
    let canonical = deliverable_fallback(&[97u8, 47, 98], prefix, true);
    assert(missing && !other_error && !canonical); // checks deliverable_fallback_result with deliverable_service_client::check_deliverable_fallback in deliverable_path_policy_boundary::runtime_deliverable_fallback_requires_missing_unprefixed_input
}

pub fn check_deliverable_metadata(
    expected: cma_documents::deliverable_integrity::DeliverableIdentity<'_>,
    observed: cma_documents::deliverable_integrity::DeliverableIdentity<'_>,
) {
    use cma_documents::deliverable_integrity::{deliverable_metadata_agrees, DeliverableIdentity};
    let equal = deliverable_metadata_agrees(expected, observed);
    assert(equal <==> expected.name@ == observed.name@ && expected.media_type@ == observed.media_type@
        && expected.size_bytes == observed.size_bytes && expected.sha256@ == observed.sha256@);
    let expected = DeliverableIdentity { name: "one.txt", media_type: "text/plain", size_bytes: 3, sha256: "digest" };
    let correct = deliverable_metadata_agrees(expected, expected);
    let wrong_length = deliverable_metadata_agrees(expected, DeliverableIdentity { size_bytes: 2, ..expected });
    assert(correct && !wrong_length); // checks deliverable_metadata_result with deliverable_service_client::check_deliverable_metadata in deliverable_integrity_boundary::deliverable_metadata_binds_every_field
}

pub fn check_deliverable_length(expected: u64, observed: u64) {
    use cma_documents::deliverable_integrity::deliverable_length_agrees;
    let actual = deliverable_length_agrees(expected, observed);
    assert(actual <==> expected == observed);
    let exact = deliverable_length_agrees(3, 3);
    let shorter = deliverable_length_agrees(3, 2);
    assert(exact && !shorter); // checks deliverable_length_result with deliverable_service_client::check_deliverable_length in deliverable_integrity_boundary::deliverable_payload_binds_length_and_digest
}

pub fn check_deliverable_payload(expected: &str, observed: &str) {
    use cma_documents::deliverable_integrity::deliverable_payload_agrees;
    let actual = deliverable_payload_agrees(expected, observed);
    assert(actual <==> expected@ == observed@);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = deliverable_payload_agrees("a", "a");
    let changed = deliverable_payload_agrees("a", "b");
    assert(exact && !changed); // checks deliverable_payload_result with deliverable_service_client::check_deliverable_payload in deliverable_integrity_boundary::deliverable_payload_binds_length_and_digest
}

pub fn check_deliverable_bytes(bytes: &[u8], declared: u64, recorded: &str) {
    use cma_documents::deliverable_integrity::deliverable_bytes_agree;
    proof { reveal_strlit("digest"); reveal_strlit("different"); }
    let read_digest = |_: &[u8]| -> (observed: String) ensures observed@ == "digest"@ {
        "digest".to_string()
    };
    let observed = deliverable_bytes_agree(declared, recorded, bytes, read_digest);
    assert(observed == (bytes@.len() == declared && recorded@ == "digest"@)); // checks deliverable_bytes_result with deliverable_service_client::check_deliverable_bytes in deliverable_integrity_boundary::deliverable_download_hashes_only_after_the_exact_length
    let read_digest = |_: &[u8]| -> (observed: String) ensures observed@ == "digest"@ {
        "digest".to_string()
    };
    let exact = deliverable_bytes_agree(2, "digest", &[1, 2], read_digest);
    let read_digest = |_: &[u8]| -> (observed: String) ensures observed@ == "different"@ {
        "different".to_string()
    };
    let changed = deliverable_bytes_agree(2, "digest", &[1, 2], read_digest);
    let read_digest = |_: &[u8]| -> (observed: String) requires false { String::new() };
    let shorter = deliverable_bytes_agree(2, "digest", &[1], read_digest);
    assert(exact && !changed && !shorter);
}

pub fn check_deliverable_media_agreement(declared: &str, observed: &str) {
    use cma_documents::deliverable_integrity::deliverable_media_agrees;
    let permitted = deliverable_media_agrees(declared, observed);
    assert(permitted <==> declared@ == observed@ || declared@ == "application/octet-stream"@);
    proof { reveal_strlit("application/octet-stream"); reveal_strlit("text/plain"); reveal_strlit("application/pdf"); }
    let opaque = deliverable_media_agrees("application/octet-stream", "application/pdf");
    let exact = deliverable_media_agrees("text/plain", "text/plain");
    let changed = deliverable_media_agrees("text/plain", "application/pdf");
    assert(opaque && exact && !changed); // checks deliverable_media_agreement_result with deliverable_service_client::check_deliverable_media_agreement in deliverable_integrity_boundary::deliverable_live_media_allows_the_legacy_opaque_declaration
}

pub fn check_deliverable_revision_cursor(requested: u64) {
    use cma_documents::deliverable_read_target::deliverable_revision_cursor;
    let cursor = deliverable_revision_cursor(requested);
    assert((cursor is None) == (requested == 0)
        && (cursor is Some ==> cursor->Some_0 as int + 1 == requested as int));
    let first = deliverable_revision_cursor(1);
    let invalid = deliverable_revision_cursor(0);
    assert(first == Some(0) && invalid == None); // checks deliverable_revision_cursor_result with deliverable_service_client::check_deliverable_revision_cursor in deliverable_read_target_boundary::deliverable_document_reads_bind_exact_revision_and_cursor
}

fn deliverable_revision_witness(revision: u64) -> (row: cma_documents::document_artifacts::DocumentRevision)
    ensures row.revision == revision,
{
    cma_documents::document_artifacts::DocumentRevision {
        revision, title: String::new(), sha256: String::new(), size_bytes: 0,
        created_at: String::new(), author_subject: String::new(),
    }
}

pub fn check_deliverable_revision_index(rows: &[cma_documents::document_artifacts::DocumentRevision], requested: u64) {
    use cma_documents::deliverable_read_target::deliverable_revision_index;
    let index = deliverable_revision_index(rows, requested);
    assert(index is Some ==> rows@[index->Some_0 as int].revision == requested
        && forall|i: int| 0 <= i < index->Some_0 ==> (#[trigger] rows@[i]).revision != requested);
    let candidates = [deliverable_revision_witness(1), deliverable_revision_witness(4), deliverable_revision_witness(4)];
    let found = deliverable_revision_index(&candidates, 4);
    let missing = deliverable_revision_index(&candidates, 2);
    assert(found == Some(1) && missing == None); // checks deliverable_revision_index_result with deliverable_service_client::check_deliverable_revision_index in deliverable_read_target_boundary::deliverable_document_reads_bind_exact_revision_and_cursor
}

pub fn check_deliverable_file_read_limit(recorded_size: u64) {
    use cma_documents::deliverable_read_target::deliverable_file_read_limit;
    let limit = deliverable_file_read_limit(recorded_size);
    assert(limit == if recorded_size == 0 { 1 } else { recorded_size });
    let empty = deliverable_file_read_limit(0);
    let nonempty = deliverable_file_read_limit(8);
    assert(empty == 1 && nonempty == 8); // checks deliverable_file_read_limit_result with deliverable_service_client::check_deliverable_file_read_limit in deliverable_read_target_boundary::deliverable_live_reads_bind_path_and_ceiling
}

pub fn check_deliverable_receipt_path(requested: &str, received: &str) {
    use cma_documents::deliverable_read_target::deliverable_receipt_path_agrees;
    let agrees = deliverable_receipt_path_agrees(requested, received);
    assert(agrees <==> requested@ == received@);
    proof { reveal_strlit("cma/a"); reveal_strlit("cma/b"); }
    let valid = deliverable_receipt_path_agrees("cma/a", "cma/a");
    let different = deliverable_receipt_path_agrees("cma/a", "cma/b");
    assert(valid && !different); // checks deliverable_receipt_path_result with deliverable_service_client::check_deliverable_receipt_path in deliverable_read_target_boundary::deliverable_live_reads_bind_path_and_ceiling
}

pub fn check_artifact_caller_match(
    caller: (&str, &[isize]), context: (&str, &[isize]),
) {
    use cma_documents::agent_artifact_authority::artifact_caller_matches;
    let matched = artifact_caller_matches(caller, context);
    assert(matched ==> caller.0@ == context.0@ && caller.1@ == context.1@);
    let accepted = artifact_caller_matches(("alice", &[1, 2]), ("alice", &[1, 2]));
    let changed = artifact_caller_matches(("alice", &[1, 2]), ("alice", &[1, 3]));
    assert(accepted && !changed); // checks artifact_caller_match_result with deliverable_service_client::check_artifact_caller_match in agent_artifact_authority_boundary::artifact_publication_requires_matching_direct_custody_after_valid_request
}

pub fn check_artifact_read_caller_contract(
    caller: (&str, &[isize]),
    context: (&str, &[isize]),
) {
    use cma_documents::agent_artifact_authority::{check_artifact_read_caller, ArtifactAuthorityError};
    let outcome = check_artifact_read_caller(caller, context);
    assert(outcome == if caller.0@ == context.0@ && caller.1@ == context.1@ { Ok(()) } else { Err(ArtifactAuthorityError::Rejected) }); // checks artifact_read_caller_result with deliverable_service_client::check_artifact_read_caller_contract in agent_artifact_authority_boundary::artifact_read_authority_checks_the_complete_context
}

pub fn check_artifact_publication_caller() {
    use cma_documents::agent_artifact_authority::{check_artifact_publication_caller, ArtifactPublicationActor};
    let caller = ("alice", &[1isize, 2][..]);
    let other = ("alice", &[1isize, 3][..]);
    let valid = || -> (result: bool) ensures result { true };
    let actor = || -> (result: ArtifactPublicationActor<'static>)
        ensures result == ArtifactPublicationActor::Human("alice") {
        ArtifactPublicationActor::Human("alice")
    };
    let accepted = check_artifact_publication_caller(caller, caller, valid, actor);
    let refused = check_artifact_publication_caller(caller, other, valid, actor);
    proof {
        assert(caller.1@ =~= seq![1isize, 2]);
        assert(other.1@ =~= seq![1isize, 3]);
        assert(caller.1@ != other.1@);
        assert forall|observed: ArtifactPublicationActor<'static>|
            #[trigger] actor.ensures((), observed)
            implies observed == ArtifactPublicationActor::Human("alice") by {};
        assert(!valid.ensures((), false));
    }
    assert(accepted && !refused); // checks artifact_publication_caller_result with deliverable_service_client::check_artifact_publication_caller in agent_artifact_authority_boundary::artifact_publication_requires_matching_direct_custody_after_valid_request
}

pub fn check_artifact_authority_context(
    caller_matches: bool,
    valid_principal: bool,
    actor: cma_documents::agent_artifact_authority::ArtifactPublicationActor<'_>,
    caller: &str,
) {
    use cma_documents::agent_artifact_authority::{permits_artifact_publication, ArtifactPublicationActor};
    let approved = permits_artifact_publication(caller_matches, valid_principal, actor, caller);
    assert(approved ==> caller_matches && valid_principal
        && match actor {
            ArtifactPublicationActor::Human(subject) => subject@ == caller@,
            ArtifactPublicationActor::Api { subject, delegated } => !delegated && subject@ == caller@,
            ArtifactPublicationActor::Other => false,
        });
    let direct = ArtifactPublicationActor::Human("alice");
    let delegated = ArtifactPublicationActor::Api { subject: "alice", delegated: true };
    let accepted = permits_artifact_publication(true, true, direct, "alice");
    let refused = permits_artifact_publication(true, true, delegated, "alice");
    assert(accepted && !refused); // checks artifact_authority_context_result with deliverable_service_client::check_artifact_authority_context in agent_artifact_authority_boundary::artifact_publication_requires_a_direct_principal
}

pub fn check_artifact_observation_uniqueness<F: FnOnce() -> Result<(), u8>>(observe: F)
    requires observe.ensures((), Ok(())), observe.ensures((), Err(7)),
{
    use cma_documents::agent_artifact_authority::unique_artifact_observation;
    assert(!unique_artifact_observation(observe)); // checks unique_artifact_observation with deliverable_service_client::check_artifact_observation_uniqueness in agent_artifact_authority_boundary::artifact_publication_prefers_the_expired_window definition of agent_artifact_authority::check_artifact_publication_window
}

pub fn check_artifact_row_observation_uniqueness<F: Fn(usize) -> Result<(), u8>>(observe: F)
    requires observe.ensures((1usize,), Ok(())), observe.ensures((1usize,), Err(7)),
{
    use cma_documents::agent_artifact_authority::unique_artifact_observation_at;
    assert(!unique_artifact_observation_at(observe, 1usize)); // checks unique_artifact_observation_at with deliverable_service_client::check_artifact_row_observation_uniqueness in agent_artifact_policy_boundary::artifact_service_page_authorizes_lookahead_and_retains_the_original_cursor definition of agent_artifact_policy::select_artifact_service_page
}

pub fn check_artifact_authority_window(expired: bool) {
    use cma_documents::agent_artifact_authority::{check_artifact_publication_window, ArtifactAuthorityError};
    let allowed = || -> (result: Result<(), u8>) ensures result == Ok(()) { Ok(()) };
    let denied = || -> (result: Result<(), u8>) ensures result == Err(7) { Err(7) };
    let with_capability = check_artifact_publication_window(expired, allowed);
    assert(with_capability == if expired { Err(ArtifactAuthorityError::Rejected) } else { Ok(()) }) by {
        assert forall|observed: Result<(), u8>| #[trigger] allowed.ensures((), observed)
            implies observed == Ok(()) by {};
    };
    let elapsed = check_artifact_publication_window(true, denied);
    let denied_again = || -> (result: Result<(), u8>) ensures result == Err(7) { Err(7) };
    let fresh = check_artifact_publication_window(false, denied_again);
    assert(elapsed == Err(ArtifactAuthorityError::Rejected) // checks artifact_authority_window_result with deliverable_service_client::check_artifact_authority_window in agent_artifact_authority_boundary::artifact_publication_prefers_the_expired_window
        && fresh == Err(ArtifactAuthorityError::Observation(7))) by {
        assert forall|observed: Result<(), u8>| #[trigger] denied_again.ensures((), observed)
            implies observed == Err(7) by {};
    };
}

pub fn check_artifact_publication_deadline(order: core::cmp::Ordering) {
    use cma_documents::agent_artifact_authority::{check_artifact_publication_deadline, ArtifactAuthorityError};
    use core::cmp::Ordering;
    let allowed = || -> (result: Result<(), u8>) ensures result == Ok(()) { Ok(()) };
    let denied = || -> (result: Result<(), u8>) ensures result == Err(7) { Err(7) };
    let observed = check_artifact_publication_deadline(order, allowed);
    assert(order is Less ==> observed == Ok(())) by {
        assert forall|outcome: Result<(), u8>| #[trigger] allowed.ensures((), outcome)
            implies outcome == Ok(()) by {};
    };
    let at = check_artifact_publication_deadline(Ordering::Equal, allowed);
    let after = check_artifact_publication_deadline(Ordering::Greater, allowed);
    let before = check_artifact_publication_deadline(Ordering::Less, denied);
    assert(at == Err(ArtifactAuthorityError::Rejected) // checks artifact_publication_deadline_result with deliverable_service_client::check_artifact_publication_deadline in agent_artifact_authority_boundary::observed::artifact_publication_requires_time_strictly_before_its_deadline
        && after == Err(ArtifactAuthorityError::Rejected)
        && before == Err(ArtifactAuthorityError::Observation(7))) by {
        assert forall|outcome: Result<(), u8>| #[trigger] denied.ensures((), outcome)
            implies outcome == Err(7) by {};
    };
}

pub fn check_artifact_publication_fence(
    observed: (&str, &str, u64), original: (&str, &str, u64),
) {
    use cma_documents::agent_artifact_authority::artifact_publication_fence_matches;
    let same = artifact_publication_fence_matches(observed, original);
    assert(same <==> observed.0@ == original.0@ && observed.1@ == original.1@
        && observed.2 == original.2);
    let expected = ("sandbox", "creation", 5u64);
    let old = artifact_publication_fence_matches(("sandbox", "creation", 4), expected);
    let exact = artifact_publication_fence_matches(expected, expected);
    assert(exact && !old); // checks artifact_publication_fence_result with deliverable_service_client::check_artifact_publication_fence in agent_artifact_authority_boundary::observed::artifact_publication_compares_all_observed_fence_fields
}

pub fn check_artifact_publication_scope(
    observed: cma_documents::agent_artifact_authority::ArtifactScopeView<'_>,
    original: cma_documents::agent_artifact_authority::ArtifactScopeView<'_>,
) {
    use cma_documents::agent_artifact_authority::{artifact_publication_scope_matches, ArtifactScopeView};
    let same = artifact_publication_scope_matches(observed, original);
    let ghost agent_matches = match (observed.agent, original.agent) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    };
    assert(same <==> observed.sandbox@ == original.sandbox@ && agent_matches
        && observed.owner.0 == original.owner.0 && observed.owner.1@ == original.owner.1@
        && observed.independently_isolated == original.independently_isolated);
    let expected = ArtifactScopeView {
        sandbox: "sandbox", agent: Some("agent"), owner: (false, "owner"), independently_isolated: true,
    };
    let changed = ArtifactScopeView { owner: (true, "owner"), ..expected };
    let exact = artifact_publication_scope_matches(expected, expected);
    let wrong_kind = artifact_publication_scope_matches(changed, expected);
    assert(exact && !wrong_kind); // checks artifact_publication_scope_result with deliverable_service_client::check_artifact_publication_scope in agent_artifact_authority_boundary::observed::artifact_publication_compares_all_observed_scope_fields
}

pub fn check_artifact_authority_snapshot(fence: bool) {
    use cma_documents::agent_artifact_authority::{check_artifact_publication_snapshot, ArtifactAuthorityError};
    let binding = || -> (result: Result<bool, u8>) ensures result == Ok(true) { Ok(true) };
    let scope = || -> (result: Result<bool, u8>) ensures result == Ok(true) { Ok(true) };
    let keep = check_artifact_publication_snapshot(fence, binding, scope);
    if fence {
        proof { match keep {
            Ok(()) => {},
            Err(ArtifactAuthorityError::Rejected) => {
                assert(binding.ensures((), Ok(false))
                    || (binding.ensures((), Ok(true)) && scope.ensures((), Ok(false))));
                assert(!binding.ensures((), Ok(false)) && !scope.ensures((), Ok(false)));
                assert(false);
            },
            Err(ArtifactAuthorityError::Observation(error)) => {
                assert(binding.ensures((), Err(error))
                    || (binding.ensures((), Ok(true)) && scope.ensures((), Err(error))));
                assert(!binding.ensures((), Err(error)) && !scope.ensures((), Err(error)));
                assert(false);
            },
        } }
    } else {
        assert(keep == Err(ArtifactAuthorityError::Rejected)); // checks artifact_authority_snapshot_result with deliverable_service_client::check_artifact_authority_snapshot in agent_artifact_authority_boundary::artifact_publication_checks_snapshot_in_order
    }
    let mismatch = || -> (result: Result<bool, u8>) ensures result == Ok(false) { Ok(false) };
    let failure = || -> (result: Result<bool, u8>) ensures result == Err(9) { Err(9) };
    let changed = check_artifact_publication_snapshot(true, mismatch, failure);
    assert(changed == Err(ArtifactAuthorityError::Rejected)) by {
        assert forall|observed: Result<bool, u8>| #[trigger] mismatch.ensures((), observed)
            implies observed == Ok(false) by {};
    };
}

pub fn check_deliverable_service_status() {
    use cma_documents::answer_deliverables::{status::deliverable_service_status, DeliverableError};
    use cma_documents::deliverable_reference::DeliverableStatus;
    use cma_documents::deliverable_status::ObservedDeliverableFailure;
    let classify_file = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileTooLarge { ObservedDeliverableFailure::FileTooLarge };
    let classify_artifact = |error: &u8| -> (result: bool) ensures result == (*error == 7) {
        *error == 7
    };
    let document: Result<DeliverableStatus, DeliverableError<u8,u8,u8>> =
        Err(DeliverableError::Document(DocumentError::NotFound));
    let other: Result<DeliverableStatus, DeliverableError<u8,u8,u8>> =
        Err(DeliverableError::Document(DocumentError::Unavailable));
    let artifact: Result<DeliverableStatus, DeliverableError<u8,u8,u8>> =
        Err(DeliverableError::Artifact(7));
    let file: Result<DeliverableStatus, DeliverableError<u8,u8,u8>> =
        Err(DeliverableError::File(9));
    let denied = deliverable_service_status(&document, classify_file, classify_artifact);
    let unavailable = deliverable_service_status(&other, classify_file, classify_artifact);
    let refused = deliverable_service_status(&artifact, classify_file, classify_artifact);
    let oversized = deliverable_service_status(&file, classify_file, classify_artifact);
    assert(refused is Denied && oversized is TooLarge) by {
        assert forall|failure: ObservedDeliverableFailure| #[trigger] classify_file.ensures((&9u8,), failure)
            implies failure is FileTooLarge by {};
    };
    assert(denied is Denied && unavailable is Unavailable); // checks deliverable_service_status_result with deliverable_service_client::check_deliverable_service_status in deliverable_service_status_boundary::deliverable_service_classifies_actual_errors
}

pub fn check_runtime_file_fallback(
    first: &Result<(), cma_documents::answer_deliverables::DeliverableError<u8, u8, u8>>,
    relative: &[u8],
    prefix: &[u8],
) {
    use cma_documents::answer_deliverables::{status::runtime_file_fallback, DeliverableError};
    use cma_documents::deliverable_status::ObservedDeliverableFailure;
    let missing = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileMissing { ObservedDeliverableFailure::FileMissing };
    let denied = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileAccessRefused { ObservedDeliverableFailure::FileAccessRefused };
    let non_file = runtime_file_fallback(first, relative, prefix, missing);
    assert(first is Ok || first is Err && !(first->Err_0 is File) ==> !non_file);
    let observed: Result<(), DeliverableError<u8, u8, u8>> = Err(DeliverableError::File(9));
    let document: Result<(), DeliverableError<u8, u8, u8>> = Err(DeliverableError::Document(DocumentError::NotFound));
    let name = &[b'b'][..];
    let worktree = &[b'a'][..];
    let accepted = runtime_file_fallback(&observed, name, worktree, missing);
    let untouched = runtime_file_fallback(&observed, name, worktree, denied);
    let absent_document = runtime_file_fallback(&document, name, worktree, missing);
    assert(accepted && !untouched && !absent_document) by { // checks runtime_file_fallback_result with deliverable_service_client::check_runtime_file_fallback in deliverable_service_status_boundary::deliverable_runtime_retries_only_a_missing_unprefixed_file
        assert forall|failure: ObservedDeliverableFailure| #[trigger] missing.ensures((&9u8,), failure)
            implies failure is FileMissing by {};
        assert forall|failure: ObservedDeliverableFailure| #[trigger] denied.ensures((&9u8,), failure)
            implies failure is FileAccessRefused by {};
        assert(name@.len() == 1 && (worktree@ + seq![b'/']).len() == 2);
    };
}

pub fn check_retained_file_read_changed(
    observed: &cma_documents::answer_deliverables::DeliverableError<u8, u8, u8>,
) {
    use cma_documents::answer_deliverables::{status::retained_file_read_changed, DeliverableError};
    use cma_documents::deliverable_status::ObservedDeliverableFailure;
    let oversized = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileTooLarge { ObservedDeliverableFailure::FileTooLarge };
    let missing = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileMissing { ObservedDeliverableFailure::FileMissing };
    let arbitrary = retained_file_read_changed(observed, oversized);
    assert(!(observed is File) ==> !arbitrary);
    let original: DeliverableError<u8, u8, u8> = DeliverableError::File(9);
    let changed = retained_file_read_changed(&original, oversized);
    let absent = retained_file_read_changed(&original, missing);
    assert(changed && !absent) by { // checks retained_file_read_changed_result with deliverable_service_client::check_retained_file_read_changed in deliverable_service_status_boundary::deliverable_retained_read_only_maps_a_file_size_refusal_to_changed
        assert forall|failure: ObservedDeliverableFailure| #[trigger] oversized.ensures((&9u8,), failure)
            implies failure is FileTooLarge by {};
        assert forall|failure: ObservedDeliverableFailure| #[trigger] missing.ensures((&9u8,), failure)
            implies failure is FileMissing by {};
    };
}

pub fn check_deliverable_read_status(observed: Result<
    cma_documents::deliverable_reference::DeliverableStatus,
    cma_documents::deliverable_status::ObservedDeliverableFailure,
>) {
    use cma_documents::deliverable_reference::DeliverableStatus;
    use cma_documents::deliverable_status::{deliverable_read_status, ObservedDeliverableFailure};
    let result = deliverable_read_status(observed);
    assert(observed is Ok ==> observed == Ok(result));
    let missing = deliverable_read_status(Err(ObservedDeliverableFailure::FileMissing));
    let denied = deliverable_read_status(Err(ObservedDeliverableFailure::FileAccessRefused));
    let unavailable = deliverable_read_status(Err(ObservedDeliverableFailure::Other));
    let unchecked = deliverable_read_status(Ok(DeliverableStatus::Unchecked));
    assert(missing is Missing && denied is Denied && unavailable is Unavailable && unchecked is Unchecked); // checks deliverable_read_status_result with deliverable_service_client::check_deliverable_read_status in deliverable_status_boundary::deliverable_read_outcomes_keep_the_public_status
}

pub fn check_deliverable_revision_status(current: u64, requested: u64) {
    use cma_documents::deliverable_status::deliverable_revision_status;
    let status = deliverable_revision_status(current, requested);
    assert((status is Ready) <==> current == requested); // checks deliverable_revision_status_result with deliverable_service_client::check_deliverable_revision_status in deliverable_status_boundary::deliverable_revision_keeps_valid_retained_bytes
    assert((status is VersionChanged) <==> current != requested);
    let ready = deliverable_revision_status(1, 1);
    let changed = deliverable_revision_status(2, 1);
    assert(ready is Ready && changed is VersionChanged);
}

pub fn check_may_confirm_deliverable(status: cma_documents::deliverable_reference::DeliverableStatus) {
    use cma_documents::deliverable_reference::DeliverableStatus;
    use cma_documents::deliverable_status::may_confirm_deliverable;
    let eligible = may_confirm_deliverable(status);
    assert(eligible <==> status is Ready || status is VersionChanged);
    let ready = may_confirm_deliverable(DeliverableStatus::Ready);
    let changed_version = may_confirm_deliverable(DeliverableStatus::VersionChanged);
    let changed_bytes = may_confirm_deliverable(DeliverableStatus::Changed);
    let unchecked = may_confirm_deliverable(DeliverableStatus::Unchecked);
    assert(ready && changed_version && !changed_bytes && !unchecked); // checks may_confirm_deliverable_result with deliverable_service_client::check_may_confirm_deliverable in deliverable_status_boundary::deliverable_receipts_require_verified_bytes
}


pub fn check_artifact_store_page(limit: u16, cursor: Option<&str>) {
    use cma_documents::agent_artifact_store_page::artifact_store_page;
    let plan = artifact_store_page(limit, cursor);
    assert(plan.take as int == limit as int + 1 && plan.cursor == cursor);
    let first = artifact_store_page(1, None);
    let last = artifact_store_page(50, Some("art_1"));
    assert(first.take == 2 && first.cursor is None && last.take == 51 // checks artifact_store_page_result with deliverable_service_client::check_artifact_store_page in agent_artifact_store_page_boundary::storage_page_carries_the_original_cursor_and_lookahead
        && last.cursor is Some && last.cursor->Some_0@ == "art_1"@);
}

pub fn check_artifact_page_key_order() {
    use cma_documents::agent_artifact_store_page::compare_artifact_page_keys;
    use std::cmp::Ordering;
    let first = &[0u8][..];
    let later = &[1u8][..];
    let prefix = compare_artifact_page_keys((&[], 5), (first, 0));
    let bytes = compare_artifact_page_keys((first, 10), (later, 0));
    let stable = compare_artifact_page_keys((first, 8), (first, 9));
    let equal = compare_artifact_page_keys((first, 9), (first, 9));
    proof {
        assert(first@ =~= seq![0u8]);
        assert(later@ =~= seq![1u8]);
    }
    assert(prefix == Ordering::Less && bytes == Ordering::Less && stable == Ordering::Less && equal == Ordering::Equal); // checks artifact_page_key_order_result with deliverable_service_client::check_artifact_page_key_order in agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
}

pub fn check_artifact_page_ordered_prefix() {
    use cma_documents::agent_artifact_store_page::{
        artifact_page_key_less, artifact_page_ordered_prefix, numbered_artifact_rows,
    };
    let empty = artifact_page_ordered_prefix(Vec::<(&[u8], u64)>::new(), 4);
    let mut rows = Vec::new();
    rows.push((&[][..], 7u64));
    rows.push((&[][..], 9u64));
    let ghost before = rows@;
    let first = artifact_page_ordered_prefix(rows, 1);
    proof {
        use vstd::seq_lib::group_to_multiset_ensures;
        broadcast use group_to_multiset_ensures;
        let numbered = numbered_artifact_rows(before);
        let left = numbered[0];
        let right = numbered[1];
        assert(numbered =~= seq![left, right]);
        assert(left.1 == 0 && left.2 == 7 && right.1 == 1 && right.2 == 9);
        assert(left.0@ =~= right.0@);
        assert(artifact_page_key_less((left.0, left.1), (right.0, right.1)));
        if exists|ordered: Seq<(&[u8], usize, u64)>| {
            &&& ordered.len() == 2
            &&& #[trigger] ordered.to_multiset() == numbered.to_multiset()
            &&& !artifact_page_key_less((ordered[1].0, ordered[1].1), (ordered[0].0, ordered[0].1))
            &&& first@ == ordered.take(1)
        } {
            let ordered = choose|ordered: Seq<(&[u8], usize, u64)>| {
                &&& ordered.len() == 2
                &&& #[trigger] ordered.to_multiset() == numbered.to_multiset()
                &&& !artifact_page_key_less((ordered[1].0, ordered[1].1), (ordered[0].0, ordered[0].1))
                &&& first@ == ordered.take(1)
            };
            assert(numbered.contains(left) && numbered.contains(right));
            assert(numbered.to_multiset().count(left) > 0);
            assert(numbered.to_multiset().count(right) > 0);
            assert(ordered.to_multiset().count(left) > 0);
            assert(ordered.to_multiset().count(right) > 0);
            assert(ordered.contains(left) && ordered.contains(right));
            assert(ordered[0] == left || ordered[1] == left);
            assert(ordered[0] == right || ordered[1] == right);
            assert(ordered[0] == left && ordered[1] == right);
        }
    }
    assert(empty@.len() == 0 && first@.len() == 1 && first@[0].1 == 0 && first@[0].2 == 7); // checks artifact_page_ordered_prefix_result with deliverable_service_client::check_artifact_page_ordered_prefix in agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
}

pub fn check_artifact_service_page(
    rows: &[(&str, cma_documents::agent_artifact_policy::ArtifactBindingView<'_>)],
    limit: usize,
    binding: cma_documents::agent_artifact_policy::ArtifactBindingView<'_>,
) {
    use cma_documents::agent_artifact_policy::{
        artifact_service_prefix, artifact_service_scope, select_artifact_service_page,
        ArtifactPageReadFailure,
    };
    use cma_documents::rules::after_cursor_result;

    let valid = |_index: usize| -> (observed: Result<(), u8>) ensures observed == Ok(()) { Ok(()) };
    let observed = select_artifact_service_page(rows, limit, None, binding, valid);
    if let Ok(page) = observed {
        assert(page.take <= limit && page.take <= rows@.len());
        assert((page.next is Some) == (limit < rows@.len()));
    }

    let first = "";
    let next_row = "a";
    proof {
        reveal_strlit("");
        reveal_strlit("a");
    }
    let a = first.as_bytes();
    let b = next_row.as_bytes();
    let sample = [(first, binding), (next_row, binding)];
    let sample = &sample[..];
    proof {
        use cma_documents::rules::is_prefix;
        use vstd::utf8::encode_utf8;
        assert(sample@ =~= seq![(first, binding), (next_row, binding)]);
        assert(first@ =~= Seq::<char>::empty() && next_row@ =~= seq!['a']);
        assert(encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
        assert(encode_utf8(seq!['a']).len() == 1) by (compute);
        assert(is_prefix(b@, a@) && after_cursor_result(b@, a@, true));
        assert(artifact_service_scope(sample@, None, binding, 0));
        assert(artifact_service_scope(sample@, None, binding, 1));
    }
    let both_valid = |_index: usize| -> (observed: Result<(), u8>) ensures observed == Ok(()) { Ok(()) };
    let page = select_artifact_service_page(sample, 1, None, binding, both_valid);
    proof {
        if page is Err {
            match page->Err_0 {
                ArtifactPageReadFailure::Corrupt => {
                    let i = choose|i: usize| i < sample@.len()
                        && artifact_service_prefix(sample@, None, binding, both_valid, i)
                        && #[trigger] both_valid.ensures((i,), Ok(()))
                        && !artifact_service_scope(sample@, None, binding, i as int);
                    assert(i == 0 || i == 1);
                    assert(false);
                }
                ArtifactPageReadFailure::Validation(index, error) => {
                    assert(!both_valid.ensures((index,), Err(error)));
                }
            }
        }
    }
    assert(page is Ok && page->Ok_0.take == 1 // checks artifact_service_page_result with deliverable_service_client::check_artifact_service_page in agent_artifact_policy_boundary::artifact_service_page_authorizes_lookahead_and_retains_the_original_cursor
        && page->Ok_0.next is Some && page->Ok_0.next->Some_0@ == ""@);

    let fails_at_lookahead = |index: usize| -> (observed: Result<(), u8>)
        ensures observed == if index == 1 { Err(9) } else { Ok(()) } {
        if index == 1 { Err(9) } else { Ok(()) }
    };
    let rejected = select_artifact_service_page(sample, 1, None, binding, fails_at_lookahead);
    proof {
        match rejected {
            Ok(_) => {
                assert(fails_at_lookahead.ensures((1usize,), Ok(())));
                assert(false);
            }
            Err(ArtifactPageReadFailure::Corrupt) => {
                let i = choose|i: usize| i < sample@.len()
                    && artifact_service_prefix(sample@, None, binding, fails_at_lookahead, i)
                    && #[trigger] fails_at_lookahead.ensures((i,), Ok(()))
                    && !artifact_service_scope(sample@, None, binding, i as int);
                assert(i == 0 || i == 1);
                assert(false);
            }
            Err(ArtifactPageReadFailure::Validation(index, error)) => {
                assert(index == 1 && error == 9);
            }
        }
    }
    assert(rejected == Err(ArtifactPageReadFailure::Validation(1, 9)));
}

pub fn check_artifact_store_candidate() {
    use cma_documents::agent_artifact_policy::ArtifactBindingView;
    use cma_documents::agent_artifact_store_page::artifact_store_candidate;
    let requested = ArtifactBindingView {
        owner: (false, "owner"), sandbox: ("sandbox", "creation"),
        workspace: ("workspace", "creation"), worktree: ("worktree", "identity"),
        agent: ("agent", "creation"),
    };
    let other_owner = ArtifactBindingView { owner: (true, "owner"), ..requested };
    let accepted = artifact_store_candidate(requested, requested, "id", None);
    let repeated = artifact_store_candidate(requested, requested, "id", Some("id"));
    let foreign = artifact_store_candidate(other_owner, requested, "id", None);
    assert(accepted && !repeated && !foreign); // checks artifact_store_candidate_result with deliverable_service_client::check_artifact_store_candidate in agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
}

pub fn check_artifact_store_row_matches(same_binding: bool, id: &str, cursor: Option<&str>) {
    use cma_documents::agent_artifact_store_page::artifact_store_row_matches;
    let selected = artifact_store_row_matches(same_binding, id, cursor);
    assert(!same_binding ==> !selected);
    assert(cursor is None ==> selected == same_binding);
    let first = artifact_store_row_matches(true, "art_a", None);
    let repeated = artifact_store_row_matches(true, "art_a", Some("art_a"));
    let other = artifact_store_row_matches(false, "art_a", None);
    assert(first && !repeated && !other); // checks artifact_store_row_matches_result with deliverable_service_client::check_artifact_store_row_matches in agent_artifact_store_page_boundary::storage_page_excludes_other_bindings_and_repeated_cursors
}


pub fn check_encoded_reference_observation<F: Fn(usize) -> Option<String>>(
    encode: F, first: String, second: String,
)
    requires first@ != second@,
        encode.ensures((0usize,), Some(first)),
        encode.ensures((0usize,), Some(second)),
{
    use cma_documents::deliverable_lookup::unique_encoded_reference_at;
    assert(!unique_encoded_reference_at(encode, 0usize)); // checks unique_encoded_reference_at with deliverable_service_client::check_encoded_reference_observation in deliverable_lookup_boundary::deliverable_lookup_compares_the_actual_encoded_id_in_order definition of deliverable_lookup::first_encoded_reference
}

pub fn check_encoded_reference_lookup() {
    use cma_documents::deliverable_lookup::{
        encoded_reference_hit, encoded_reference_missed, first_encoded_reference,
    };
    let wanted = "wanted";
    let similar = "wanted-extra";
    proof {
        reveal_strlit("wanted");
        reveal_strlit("wanted-extra");
    }
    let encode = |index: usize| -> (result: Option<String>)
        ensures if index == 0 { result is None } else {
            result is Some && result->Some_0@ == if index == 1 { similar@ } else { wanted@ }
        }
    {
        if index == 0 {
            None
        } else if index == 1 {
            Some(similar.to_string())
        } else {
            Some(wanted.to_string())
        }
    };
    let found = first_encoded_reference(4, wanted, encode);
    proof {
        assert(wanted@ != similar@);
        assert forall|index: usize, observed: Option<String>|
            #[trigger] encode.ensures((index,), observed)
            implies if index == 0 { observed is None } else {
                observed is Some && observed->Some_0@ == if index == 1 { similar@ } else { wanted@ }
            } by {};
        assert forall|i: usize| i < 2 implies
            !(#[trigger] encoded_reference_hit(wanted, encode, i)) by {
            if encoded_reference_hit(wanted, encode, i) {
                let id = choose|id: Option<String>| #[trigger] encode.ensures((i,), id)
                    && id is Some && id->Some_0@ == wanted@;
                assert(i == 0 || i == 1);
                assert(false);
            }
        }
        assert(!encoded_reference_missed(wanted, encode, 2)) by {
            if encoded_reference_missed(wanted, encode, 2) {
                let id = choose|id: Option<String>| #[trigger] encode.ensures((2usize,), id)
                    && (id is None || id->Some_0@ != wanted@);
                assert(false);
            }
        }
    }
    assert(found == Some(2)); // checks encoded_reference_lookup_result with deliverable_service_client::check_encoded_reference_lookup in deliverable_lookup_boundary::deliverable_lookup_compares_the_actual_encoded_id_in_order
}

pub fn check_deliverable_lookup(length: usize, matching: usize) {
    use cma_documents::deliverable_lookup::first_matching_reference;
    let matches = |index: usize| -> (r: bool) ensures r == (index >= matching) { index >= matching };
    let result = first_matching_reference(length, matches);
    assert(if matching < length { result == Some(matching) } else { result is None }) by {
        assert forall|index: usize, observed: bool| #[trigger] matches.ensures((index,), observed)
            implies observed == (index >= matching) by {};
        assert(!matches.ensures((matching,), false));
    };
    let sparse = |index: usize| -> (r: bool)
        ensures r == (index == 1 || index == 4)
        { index == 1 || index == 4 };
    let never = |_index: usize| -> (r: bool) ensures !r { false };
    let first = first_matching_reference(5, sparse);
    let absent = first_matching_reference(2, never);
    assert(first == Some(1) && absent is None) by { // checks deliverable_lookup_result with deliverable_service_client::check_deliverable_lookup in deliverable_lookup_boundary::deliverable_lookup_returns_the_first_observed_match
        assert forall|index: usize, observed: bool| #[trigger] sparse.ensures((index,), observed)
            implies observed == (index == 1 || index == 4) by {};
        assert forall|index: usize, observed: bool| #[trigger] never.ensures((index,), observed)
            implies !observed by {};
        assert(!sparse.ensures((1usize,), false));
    };
}


pub fn check_may_record_delivery(task: u64, reading: u64, pending: bool,
    status: cma_documents::deliverable_reference::DeliverableStatus)
{
    use cma_documents::deliverable_receipt::may_record_delivery;
    use cma_documents::deliverable_reference::DeliverableStatus;
    let permitted = may_record_delivery(task, reading, pending, status);
    assert(permitted ==> task == reading && pending && (status is Ready || status is VersionChanged));
    let current = may_record_delivery(4, 4, true, DeliverableStatus::VersionChanged);
    let other_turn = may_record_delivery(4, 5, true, DeliverableStatus::Ready);
    let unverified = may_record_delivery(4, 4, true, DeliverableStatus::Unchecked);
    assert(current && !other_turn && !unverified); // checks may_record_delivery_result with deliverable_service_client::check_may_record_delivery in deliverable_receipt_boundary::receipts_require_pending_task_and_same_turn
}

pub fn check_deliverable_receipt_matches(retained_answer: &str, retained_delivery: &str,
    requested_answer: &str, requested_delivery: &str)
{
    use cma_documents::deliverable_receipt::deliverable_receipt_matches;
    let exact = deliverable_receipt_matches(retained_answer, retained_delivery, requested_answer, requested_delivery);
    assert(exact <==> retained_answer@ == requested_answer@ && retained_delivery@ == requested_delivery@);
    proof { reveal_strlit("event:6"); reveal_strlit("event:7"); }
    let same = deliverable_receipt_matches("event:6", "delivery_a", "event:6", "delivery_a");
    let other = deliverable_receipt_matches("event:6", "delivery_a", "event:7", "delivery_a");
    assert(same && !other); // checks deliverable_receipt_matches_result with deliverable_service_client::check_deliverable_receipt_matches in deliverable_receipt_boundary::receipts_bind_both_original_ids
}


pub fn check_complete_artifact_ancestry(agent: Option<u64>, workspace: Option<u64>, worktree: Option<u64>) {
    use cma_documents::agent_artifact_ancestry::complete_artifact_ancestry;
    let ancestry = complete_artifact_ancestry(agent, workspace, worktree);
    assert((ancestry is Some) <==> agent is Some && workspace is Some && worktree is Some);
    if let Some((a, w, t)) = ancestry {
        assert(agent == Some(a) && workspace == Some(w) && worktree == Some(t));
    }
    let complete = complete_artifact_ancestry(Some(1u64), Some(2u64), Some(3u64));
    let absent = complete_artifact_ancestry(Some(1u64), None::<u64>, Some(3u64));
    assert(complete == Some((1, 2, 3)) && absent is None); // checks complete_artifact_ancestry_result with deliverable_service_client::check_complete_artifact_ancestry in agent_artifact_ancestry_boundary::artifact_binding_requires_the_original_ancestry
}


}

use cma_documents::deliverable_runtime_authority::{
    deliverable_runtime_authority, DeliverableRuntimeBinding, DeliverableRuntimeIdentity,
};

verus! {

pub fn check_runtime_requester_recheck() {
    use cma_documents::deliverable_runtime_authority::{
        runtime_requester_matches, DeliverableRuntimeBinding, RuntimeRequesterView,
    };
    let requester = RuntimeRequesterView {
        agent: "agent", owner: "owner", sandbox: "sandbox", conversation: "conversation",
        runtime: DeliverableRuntimeBinding {
            boot_id: Some("boot"), runtime_id: "runtime", runtime_version: "version",
            provision_generation: Some(7), bound_at: "binding",
        },
    };
    let different_owner = RuntimeRequesterView { owner: "other", ..requester };
    let same_creation = || -> (result: bool) ensures result { true };
    let different_creation = || -> (result: bool) ensures !result { false };
    let exact = runtime_requester_matches(requester, requester, same_creation);
    let transferred = runtime_requester_matches(requester, different_owner, same_creation);
    let recreated = runtime_requester_matches(requester, requester, different_creation);
    assert(exact && !transferred && !recreated); // checks runtime_requester_recheck_result with deliverable_service_client::check_runtime_requester_recheck in deliverable_runtime_authority_boundary::runtime_requester_recheck_preserves_identity_and_creation
}

pub fn check_runtime_deliverable_route() {
    use cma_documents::deliverable_runtime_authority::{
        runtime_deliverable_route, RuntimeDeliverable, RuntimeDeliverableRoute,
    };
    let file = runtime_deliverable_route(RuntimeDeliverable::File(4u64));
    let artifact = runtime_deliverable_route(RuntimeDeliverable::Artifact(9u64));
    let document = runtime_deliverable_route::<u64>(RuntimeDeliverable::Document);
    assert(file == Some(RuntimeDeliverableRoute::File(4))
        && artifact == Some(RuntimeDeliverableRoute::Artifact(9)));
    assert(document is None); // checks runtime_deliverable_route_result with deliverable_service_client::check_runtime_deliverable_route in deliverable_runtime_authority_boundary::runtime_deliverable_admits_only_files_and_artifacts
}

pub fn check_deliverable_runtime_authority() {
    let runtime = DeliverableRuntimeBinding {
        boot_id: Some("boot-original"), runtime_id: "runtime", runtime_version: "1",
        provision_generation: Some(7), bound_at: "original-binding",
    };
    let old = DeliverableRuntimeIdentity {
        sandbox_id: "sandbox", sandbox_created_at: "initial-sandbox",
        workspace_id: "workspace", worktree_id: "worktree",
        agent_created_at: "initial-agent", creation_fingerprint: "creation",
        conversation: Some("native"), runtime: Some(runtime),
    };
    let replaced = DeliverableRuntimeIdentity {
        runtime: Some(DeliverableRuntimeBinding { boot_id: Some("boot-new"), ..runtime }),
        ..old
    };
    let exact = deliverable_runtime_authority(old, old);
    let changed = deliverable_runtime_authority(old, replaced);
    assert(exact && !changed); // checks deliverable_runtime_authority_result with deliverable_service_client::check_deliverable_runtime_authority in deliverable_runtime_identity_preserves_each_binding_field
}

pub fn check_deliverable_runtime_authority_fields(
    requested: DeliverableRuntimeIdentity<'_>, observed: DeliverableRuntimeIdentity<'_>,
) {
    let accepted = deliverable_runtime_authority(requested, observed);
    assert(accepted ==> requested.workspace_id@ == observed.workspace_id@
        && requested.worktree_id@ == observed.worktree_id@
        && requested.sandbox_id@ == observed.sandbox_id@
        && requested.sandbox_created_at@ == observed.sandbox_created_at@
        && requested.agent_created_at@ == observed.agent_created_at@
        && requested.creation_fingerprint@ == observed.creation_fingerprint@);
    if let (Some(wanted), Some(found)) = (requested.runtime, observed.runtime) {
        assert(accepted ==> wanted.provision_generation == found.provision_generation
            && wanted.runtime_id@ == found.runtime_id@
            && wanted.runtime_version@ == found.runtime_version@
            && wanted.bound_at@ == found.bound_at@);
    } else {
        assert(!accepted);
    }
}

}

verus! {

pub fn check_deliverable_task_identity(stored: &str, requested: &str, turn: u64)
    requires stored@ != requested@,
{
    use cma_documents::deliverable_receipt::deliverable_task_identity;
    let unrelated = deliverable_task_identity(stored, turn, requested, turn);
    assert(!unrelated); // checks deliverable_task_identity_result with deliverable_service_client::check_deliverable_task_identity in deliverable_task_receipt_requires_exact_identity_and_next_revision
    let exact = deliverable_task_identity("task", 17, "task", 17);
    let different_turn = deliverable_task_identity("task", 17, "task", 18);
    assert(exact && !different_turn);
}

pub fn check_deliverable_task_revision() {
    use cma_documents::deliverable_receipt::deliverable_task_revision;
    let last_valid = deliverable_task_revision(u64::MAX - 1);
    let exhausted = deliverable_task_revision(u64::MAX);
    assert(last_valid == Some(u64::MAX) && exhausted is None); // checks deliverable_task_revision_result with deliverable_service_client::check_deliverable_task_revision in deliverable_task_receipt_requires_exact_identity_and_next_revision
}

}

verus! {

use cma_documents::deliverable_lookup::{
    encoded_reference_hit, encoded_reference_lookup_result, encoded_reference_missed,
    unique_encoded_reference_at,
};

/// The first matching index is unique for one complete encoded answer at each input.
proof fn first_encoded_reference_has_one_answer<F: Fn(usize) -> Option<String>>(
    length: usize, requested: &str, encode: F, one: Option<usize>, other: Option<usize>,
)
    requires
        forall|index: usize| index < length ==> (#[trigger] encode.requires((index,))
            && unique_encoded_reference_at(encode, index)),
        encoded_reference_lookup_result(length, requested, encode, one),
        encoded_reference_lookup_result(length, requested, encode, other),
    ensures
        one == other,
{
    if one != other {
        let first = match (one, other) {
            (Some(left), Some(right)) => if left < right { left } else { right },
            (Some(index), None) | (None, Some(index)) => index,
            (None, None) => 0usize,
        };
        assert(first < length);
        assert(encoded_reference_hit(requested, encode, first));
        assert(encoded_reference_missed(requested, encode, first));
        let hit = choose |observed: Option<String>| #[trigger] encode.ensures((first,), observed)
            && observed is Some && observed->Some_0@ == requested@;
        let miss = choose |observed: Option<String>| #[trigger] encode.ensures((first,), observed)
            && (observed is None || observed->Some_0@ != requested@);
        assert(encode.requires((first,)));
        assert(unique_encoded_reference_at(encode, first));
        assert(encode.ensures((first,), hit));
        assert(encode.ensures((first,), miss));
        assert(false);
    }
}

}
