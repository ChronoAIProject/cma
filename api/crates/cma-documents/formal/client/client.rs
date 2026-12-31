#[path = "mongo_records_client.rs"]
mod mongo_records_client;
#[path = "mongo_authority_client.rs"]
mod mongo_authority_client;
#[path = "mongo_query_client.rs"]
mod mongo_query_client;
#[path = "mongo_quota_client.rs"]
mod mongo_quota_client;
#[path = "mongo_write_client.rs"]
mod mongo_write_client;
#[path = "live_deletion_client.rs"]
mod live_deletion_client;
#[path = "live_permissions_client.rs"]
mod live_permissions_client;

verus! {
pub fn check_project_artifact_metadata(value: u8, error: u8) {
    use cma_documents::agent_artifact_records::project_artifact_metadata;
    let project = |record: u8| -> (metadata: u8) ensures metadata == record { record };
    let present = project_artifact_metadata::<u8, u8, u8, _>(Ok(Some(value)), project);
    let absent = project_artifact_metadata::<u8, u8, u8, _>(Ok(None), |record: u8| record);
    let failed = project_artifact_metadata::<u8, u8, u8, _>(Err(error), |record: u8| record);
    assert(present == Ok(Some(value)) && absent == Ok(None) && failed == Err(error)); // checks project_artifact_metadata_result with check_project_artifact_metadata in artifact_metadata_preserves_absence_and_store_errors
}

pub fn check_delivery_identity_bytes() {
    use cma_documents::deliverable_reference::InvalidDeliverableReference;
    use cma_documents::deliverable_reference_rules::delivery_identity_bytes;
    let received = delivery_identity_bytes::<u8>(Ok(vec![0u8, 255u8]));
    let refused = delivery_identity_bytes(Err(7u8));
    assert((received is Ok && received->Ok_0@ == seq![0u8, 255u8]) && refused == Err(InvalidDeliverableReference)); // checks delivery_identity_bytes_result with check_delivery_identity_bytes in delivery_identity_refuses_failed_encoding
}

pub fn check_deliverable_read_port() {
    use crate::answer_deliverables::{status::deliverable_read_port, DeliverableError};
    let available = deliverable_read_port::<_, u8, u8, u8>(Some(17u8));
    let missing = deliverable_read_port::<u8, u8, u8, u8>(None);
    assert(available == Ok(17u8) && missing == Err(DeliverableError::Unavailable)); // checks deliverable_read_port_result with check_deliverable_read_port in answer_deliverables::status::tests::deliverable_reads_require_the_original_port_and_path
}

pub fn check_deliverable_file_target(requested: &str, received: &str) {
    use crate::answer_deliverables::{status::deliverable_file_target, DeliverableError};
    let result = deliverable_file_target::<u8, u8, u8>(requested, received);
    assert(result == if requested@ == received@ { Ok(()) } else { Err(DeliverableError::Invalid) }); // checks deliverable_file_target_result with check_deliverable_file_target in answer_deliverables::status::tests::deliverable_reads_require_the_original_port_and_path
}
pub fn check_deliverable_runtime_refusal(refusal: crate::answer_deliverables::DeliverableRuntimeRefusal) {
    use crate::answer_deliverables::{status::deliverable_runtime_refusal, DeliverableError, DeliverableRuntimeRefusal};
    let result = deliverable_runtime_refusal::<u8, u8, u8>(refusal);
    assert(result == match refusal { DeliverableRuntimeRefusal::NotFound => DeliverableError::NotFound, DeliverableRuntimeRefusal::Unavailable => DeliverableError::Unavailable }); // checks deliverable_runtime_refusal_result with check_deliverable_runtime_refusal in answer_deliverables::status::tests::deliverable_runtime_refusals_keep_their_public_result
}
}

use cma_documents::rules::*;
use cma_documents::document_artifacts::{DocumentSourceFence, DocumentSourceWrite, DocumentListing, DocumentQuery, listed_owner_visibility, listing_page};
use vstd::prelude::*;

verus! {

use DocumentError::*;
use DocumentPermission::*;

pub fn check_baseline_scan_next(checked: usize) {
    let result = baseline_scan_next(checked);
    let last = baseline_scan_next(99_999);
    let refused = baseline_scan_next(100_000);
    assert(result is Ok ==> result->Ok_0 > checked && result->Ok_0 <= 100_000);
    assert(last == Ok(100_000) && refused == Err(Capacity)); // checks baseline_scan_next_result with check_baseline_scan_next in baseline_scan_and_checkpoint_exact_positions
}

pub fn check_baseline_checkpoint_position() {
    let earlier = baseline_checkpoint_position(30, 33);
    let boundary = baseline_checkpoint_position(31, 33);
    let last = baseline_checkpoint_position(32, 33);
    let overflow = baseline_checkpoint_position(usize::MAX, 33);
    assert(earlier is None && boundary == Some(32) && last == Some(33) && overflow is None); // checks baseline_checkpoint_position_result with check_baseline_checkpoint_position in baseline_scan_and_checkpoint_exact_positions
}

pub fn check_reclamation_resolve(keys: &[u8]) {
    let selected = reclamation_resolve(keys);
    let missing = reclamation_resolve::<u8>(&[]);
    let one = reclamation_resolve(&[7]);
    assert(selected == (keys@.len() > 0) && !missing && one); // checks reclamation_resolve_result with check_reclamation_resolve in reclamation_uses_original_dispatch_outcomes
}

pub fn check_reclamation_marker(tagged: u64) {
    let versioned = reclamation_marker(Some((tagged, true)));
    let legacy = reclamation_marker(Some((9u64, false)));
    let absent = reclamation_marker::<u64>(None);
    assert(versioned == ReclamationMarker::Current(tagged) && legacy == ReclamationMarker::Legacy(9) && absent == ReclamationMarker::Missing); // checks reclamation_marker_result with check_reclamation_marker in reclamation_uses_original_dispatch_outcomes
}

pub fn check_reclamation_worker_ready() {
    let ready = reclamation_worker_ready(Ok(true));
    let unready = reclamation_worker_ready(Ok(false));
    let corrupt = reclamation_worker_ready(Err(Corrupt));
    assert(ready is Ok && unready == Err(Unavailable) && corrupt == Err(Corrupt)); // checks reclamation_worker_ready_result with check_reclamation_worker_ready in reclamation_uses_original_dispatch_outcomes
}

pub fn check_reclamation_pass() {
    let ok = reclamation_pass::<u64, ()>(Ok(Ok(())));
    let stopped = reclamation_pass::<u64, ()>(Ok(Err(9)));
    let elapsed = reclamation_pass::<u64, ()>(Err(()));
    assert(ok == ReclamationPass::Completed && stopped == ReclamationPass::Stopped(9) && elapsed == ReclamationPass::TimedOut); // checks reclamation_pass_result with check_reclamation_pass in reclamation_uses_original_dispatch_outcomes
}

pub fn check_access() {
    let result = access(false, Some(Read), Some(Comment));
    assert(result == Ok(DocumentAccess::Comment)); // checks access_result with check_access in access_boundary
}

pub fn check_comment() {
    let result = may_comment(DocumentAccess::Read);
    assert(result == Err(NotFound)); // checks comment_result with check_comment in comment_boundary
}

pub fn check_artifact_binding_matches(
    actual: crate::agent_artifact_policy::ArtifactBindingView<'_>,
    expected: crate::agent_artifact_policy::ArtifactBindingView<'_>,
) {
    use crate::agent_artifact_policy::{artifact_binding_matches, ArtifactBindingView};
    let same = artifact_binding_matches(actual, expected);
    assert(same ==> actual.owner.0 == expected.owner.0 // checks artifact_binding_matches_result with check_artifact_binding_matches in retained_artifact_table_returns_only_the_requested_binding_and_lookahead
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
    use crate::deliverable_receipt::{
        deliverable_task_save_action, DeliverableTaskSave as Save,
    };
    let conflict = deliverable_task_save_action(attempt, Save::Conflict);
    let next = deliverable_task_save_action(2, Save::Conflict);
    let exhausted = deliverable_task_save_action(3, Save::Conflict);
    assert((conflict is Retry) == (attempt < 3) && next is Retry && exhausted is Exhausted); // checks deliverable_task_save_action_result with check_deliverable_task_save_action in task_receipt_saves_only_retry_conflicts_before_attempt_three
    let saved = deliverable_task_save_action(3, Save::Saved);
    let missing = deliverable_task_save_action(2, Save::NotFound);
    let unavailable = deliverable_task_save_action(1, Save::Unavailable);
    assert(saved is ReadBack && missing is NotFound && unavailable is Unavailable);
}

pub fn check_artifact_actor_matches(subject: &str, first: &str, second: &str)
    requires first@ != second@,
{
    use crate::agent_artifact_policy::{artifact_actor_matches, ArtifactActorView::*};
    let direct = artifact_actor_matches(Api(subject, None), Api(subject, None));
    let delegated = artifact_actor_matches(Api(subject, None), Api(subject, Some(first)));
    let crossed = artifact_actor_matches(Api(subject, Some(first)), Api(subject, Some(second)));
    let wrong_kind = artifact_actor_matches(Human(subject), Api(subject, None));
    let launch_changed = artifact_actor_matches(Trigger(subject, first), Trigger(subject, second));
    assert(direct && !delegated && !crossed && !wrong_kind && !launch_changed); // checks artifact_actor_matches_result with check_artifact_actor_matches in artifact_replay_retains_the_exact_historical_actor
    proof { reveal_strlit("made-by"); }
    let exact = artifact_actor_matches(Human("made-by"), Human("made-by"));
    let different = artifact_actor_matches(Human("made-by"), Api("made-by", None));
    assert(exact && !different);
}

pub fn check_observe_artifact_audit(timestamp: &str, different: &str)
    requires timestamp@ != different@,
{
    use crate::agent_artifact_policy::ArtifactBindingView;
    use crate::agent_artifact_records::{observe_artifact_audit, ArtifactAuditView};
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
    assert(matched.owner_matches && !transferred.owner_matches && !old.captured_at_matches && matched.manages_sharing && !wrong_capability.manages_sharing); // checks observe_artifact_audit_result with check_observe_artifact_audit in retained_artifact_table_returns_only_the_requested_binding_and_lookahead
    assert(matched.agent_matches && matched.sandbox_matches
        && matched.sandbox_created_at_matches && matched.manages_sharing && matched.captured_at_matches);
}

pub fn check_bound_artifact_custody() {
    use crate::agent_artifact_policy::{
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
    assert(same == Ok(()) && other_actor == Err(DocumentError::IdempotencyConflict) && other_owner == Err(DocumentError::IdempotencyConflict)); // checks artifact_replay_observation_result with check_bound_artifact_custody in artifact_replay_binds_every_retained_request_field

    let same = lookup_bound_artifact("art_b", "art_b", binding, binding);
    let other_owner = lookup_bound_artifact("art_b", "art_b", transferred, binding);
    let wrong_id = lookup_bound_artifact("art_a", "art_b", binding, binding);
    assert(same == Ok(()) && other_owner == Err(DocumentError::Corrupt) && wrong_id == Err(DocumentError::Corrupt)); // checks bound_artifact_lookup_result with check_bound_artifact_custody in artifact_point_lookup_and_lookahead_stay_in_scope

    let first = advance_bound_artifact_page("art_b", None, binding, binding);
    let repeated = advance_bound_artifact_page("art_b", Some("art_b"), binding, binding);
    let other_owner = advance_bound_artifact_page("art_b", None, transferred, binding);
    assert(first is Ok && first->Ok_0@ == "art_b"@ && repeated == Err(DocumentError::Corrupt) && other_owner == Err(DocumentError::Corrupt)); // checks bound_artifact_page_row_result with check_bound_artifact_custody in artifact_point_lookup_and_lookahead_stay_in_scope
}

pub fn check_storage_budget(ordering: std::cmp::Ordering) {
    use std::cmp::Ordering;
    let value = storage_budget(ordering);
    let equality = storage_budget(Ordering::Equal);
    let before = storage_budget(Ordering::Less);
    assert((value is Ok) == (ordering is Less) && equality == Err(Unavailable) && before == Ok(())); // checks storage_budget_result with check_storage_budget in storage_clock_order_and_bucket_suffix
}

pub fn check_storage_bucket_prefix() {
    let valid = [b'a', b'/', b'o', b'b', b'j', b'e', b'c', b't', b's'];
    let invalid = [b'a', b'/', b'O', b'b', b'j', b'e', b'c', b't', b's'];
    let short = [b'o'];
    let valid = &valid[..];
    let invalid = &invalid[..];
    let short = &short[..];
    proof {
        assert(valid@ =~= seq![97u8, 47u8, 111u8, 98u8, 106u8, 101u8, 99u8, 116u8, 115u8]);
        assert(invalid@.len() == 9 && invalid@[2] == b'O');
        assert(valid@.skip(1) =~= seq![b'/', b'o', b'b', b'j', b'e', b'c', b't', b's']);
        assert(invalid@.skip(1)[1] == b'O');
    }
    let accepted = storage_bucket_prefix(valid);
    let wrong = storage_bucket_prefix(invalid);
    let missing = storage_bucket_prefix(short);
    assert(accepted == Some(1) && wrong.is_none() && missing.is_none()); // checks storage_bucket_prefix_result with check_storage_bucket_prefix in storage_clock_order_and_bucket_suffix
}

pub fn check_removal() {
    let result = may_remove_comment(false, true);
    assert(result == Ok(())); // checks removal_result with check_removal in removal_boundary
}

pub fn check_recipient() {
    let result = valid_recipient(255, true, false);
    assert(result == true); // checks recipient_result with check_recipient in recipient_boundary
}

pub fn check_publication() {
    let result = publication(true, Some((true, false)));
    assert(result == Err(NotFound)); // checks publication_result with check_publication in publication_boundary
}

pub fn check_source() {
    let result = valid_source(1048576, false);
    assert(result == true); // checks source_result with check_source in source_boundary
}

pub fn check_request() {
    let result = owner_write(1048577, false);
    assert(result == Err(SourceTooLarge)); // checks request_result with check_request in request_boundary
}

pub fn check_title() {
    let result = valid_title(240, true, false);
    assert(result == true); // checks title_result with check_title in title_boundary
}

pub fn check_body() {
    let result = valid_comment(8192, true, false);
    assert(result == true); // checks body_result with check_body in body_boundary
}

pub fn check_operation() {
    let result = operation_key(255, true);
    assert(result == Ok(())); // checks operation_result with check_operation in operation_boundary
}

pub fn check_page() {
    let result = page_limit(50);
    assert(result == Ok(())); // checks page_result with check_page in page_boundary
}

pub fn check_revision() {
    let result = next_revision(1024, false, true, 7, Some(6));
    assert(result == Err(Capacity)); // checks revision_result with check_revision in revision_boundary
}

pub fn check_history() {
    let result = append_revision(256);
    assert(result == Err(Capacity)); // checks history_result with check_history in history_boundary
}

pub fn check_grant() {
    let result = grant(128, true);
    assert(result == Ok(())); // checks grant_result with check_grant in grant_boundary
}

pub fn check_link() {
    let result = add_link(32, true);
    assert(result == Err(Capacity)); // checks link_result with check_link in link_boundary
}

pub fn check_target() {
    let result = comment_target(255, None, 3, true);
    assert(result == Ok(3)); // checks target_result with check_target in target_boundary
}

pub fn check_order() {
    let result = ordered_revision(3, 3, 4);
    assert(result == false); // checks order_result with check_order in order_boundary
}

pub fn check_counts() {
    let result = stored_counts(2, 1, 1, 128, 32, 256, 1024);
    assert(result == true); // checks counts_result with check_counts in counts_boundary
}

pub fn check_metadata() {
    let result = metadata_fits(128, 31, 12587008);
    assert(result == true); // checks metadata_result with check_metadata in metadata_boundary
}

pub fn check_write() {
    let result = write_fits(true, false, 1025, 0);
    assert(result == false); // checks write_result with check_write in write_boundary
}

pub fn check_replay() {
    let result = replay(false, false);
    assert(result == Err(NotFound)); // checks replay_result with check_replay in replay_boundary
}

pub fn check_deletion() {
    let result = deletion_revision(4, 3);
    assert(result == Err(Conflict)); // checks deletion_result with check_deletion in deletion_boundary
}

pub fn check_generation() {
    let result = valid_generation(9007199254740991);
    assert(result == true); // checks generation_result with check_generation in generation_boundary
}

pub fn check_advance() {
    let result = advance(9007199254740991);
    assert(result == Err(Capacity)); // checks advance_result with check_advance in advance_boundary
}

pub fn check_quota() {
    let result = quota([100, 0, 32768], [1, 1, 1], [100, 1073741824, 32768]);
    assert(result == Err(QuotaExceeded(DocumentQuotaRefusal { document_count: true, retained_bytes: false, retained_objects: true }))); // checks quota_result with check_quota in quota_boundary
}

pub fn check_hex() {
    let result = lower_hex(&[97, 48, 102], 3);
    assert(result == true); // checks hex_result with check_hex in hex_boundary
}

pub fn check_subject() {
    let result = valid_subject(255, false);
    assert(result == true); // checks subject_result with check_subject in subject_boundary
}

pub fn check_principal() {
    let result = principal(true, false);
    assert(result == Err(NotFound)); // checks principal_result with check_principal in principal_boundary
}

pub fn check_update() {
    let result = valid_update(None, None);
    assert(result == false); // checks update_result with check_update in update_boundary
}

pub fn check_origin() {
    let result = valid_origin(Some((true, false)));
    assert(result == false); // checks origin_result with check_origin in origin_boundary
}

pub fn check_integrity() {
    let result = source_integrity(3, 3, false);
    assert(result == Err(Corrupt)); // checks integrity_result with check_integrity in integrity_boundary
}

pub fn check_last() {
    let result = last_revision(5, 4, true, true, true);
    assert(result == false); // checks last_result with check_last in last_boundary
}

pub fn check_tombstone() {
    let result = tombstone_replay(true, false, false);
    assert(result == Err(NotFound)); // checks tombstone_result with check_tombstone in tombstone_boundary
}

pub fn check_replacement() {
    let result = replacement(4, 6);
    assert(result == Err(Corrupt)); // checks replacement_result with check_replacement in replacement_boundary
}

pub fn check_frame() {
    let result = receipt_frame(true, 1);
    assert(result == false); // checks frame_result with check_frame in frame_boundary
}

pub fn check_deletion_receipt() {
    let result = deletion_receipt(false, true, true, true, 1);
    assert(result == Err(Corrupt)); // checks deletion_receipt_result with check_deletion_receipt in deletion_receipt_boundary
}

pub fn check_delete_generation() {
    let result = delete_generation(2);
    assert(result == true); // checks delete_generation_result with check_delete_generation in delete_generation_boundary
}

pub fn check_chunk() {
    let result = chunk_fits(5, 3, 8);
    assert(result == true); // checks chunk_result with check_chunk in chunk_boundary
}

pub fn check_page_size() {
    let result = page_size(None);
    assert(result == 25); // checks page_size_result with check_page_size in page_size_boundary
}

pub fn check_recipient_admission() {
    let result = recipient_admission(false, true, false);
    assert(result == Err(InvalidShareRecipient)); // checks recipient_admission_result with check_recipient_admission in recipient_admission_boundary
}

pub fn check_publication_source() {
    let result = publication_source(true, true, 1, 1, None);
    assert(result == Ok(())); // checks publication_source_result with check_publication_source in publication_source_boundary
}

pub fn check_write_generation() {
    let result = write_generation(None);
    assert(result == 1); // checks write_generation_result with check_write_generation in write_generation_boundary
}

pub fn check_reservation() {
    let result = reservation(true, true, true, 1);
    assert(result == Ok(())); // checks reservation_result with check_reservation in reservation_boundary
}

pub fn check_tombstone_revision() {
    let result = tombstone_revision(0, 1);
    assert(result == false); // checks tombstone_revision_result with check_tombstone_revision in tombstone_revision_boundary
}

pub fn check_deletion_available() {
    let result = deletion_available(true, false);
    assert(result == false); // checks deletion_available_result with check_deletion_available in deletion_available_boundary
}

pub fn check_activation() {
    let result = activation(true, true, true, Some(true));
    assert(result == Ok(true)); // checks activation_result with check_activation in activation_boundary
}

pub fn check_fingerprint() {
    let result = mutation_replay(false);
    assert(result == Err(IdempotencyConflict)); // checks fingerprint_result with check_fingerprint in fingerprint_boundary
}

pub fn check_revocation() {
    let result = revocation(false);
    assert(result == Err(NotFound)); // checks revocation_result with check_revocation in revocation_boundary
}

pub fn check_renewal() {
    let result = renewal(SourceState::Published, Some((true, false)));
    assert(result == Err(Conflict)); // checks renewal_result with check_renewal in renewal_boundary
}

pub fn check_claim() {
    let result = delete_claim(SourceState::DeletePending, true, true, 2, Some(4));
    assert(result == Ok(4)); // checks claim_result with check_claim in claim_boundary
}

pub fn check_settlement() {
    let result = settlement(SourceState::DeletePending, true, false);
    assert(result == Err(Conflict)); // checks settlement_result with check_settlement in settlement_boundary
}

pub fn check_recreation() {
    let result = recreation(SourceState::Settled, Some(4));
    assert(result == Ok(5)); // checks recreation_result with check_recreation in recreation_boundary
}

pub fn check_charge() {
    let result = charge_plan([0, 0, 0], [1, 2, 1], true, 2, true);
    assert(result is Ok && result->Ok_0@ == seq![ChargeEffect::InsertDocument, ChargeEffect::OpenSlot, ChargeEffect::InsertObject, ChargeEffect::ChargeOwner { documents: 1, bytes: 2, objects: 1 }, ChargeEffect::ReserveAuthority { generations: true }]); // checks charge_result with check_charge in charge_boundary
}

pub fn check_commit_target() {
    let result = commit_target(true, true);
    assert(result == CommitTarget::Recipient); // checks commit_target_result with check_commit_target in commit_target_boundary
}


pub fn check_mutation_policy() {
    let result = mutation_policy(&Command::Grant("user".to_string(), GrantDocument { expected_revision: 9, permission: Read }));
    assert(result.owner_only && !result.revokes_access && result.expected == Some(9) && result.operation@ == "grant"@); // checks mutation_policy_result with check_mutation_policy in mutation_policy_boundary
}

pub fn check_direct() {
    let result = direct_permission(&[DocumentShare { subject: "alice".to_string(), permission: Read }], "bob");
    assert(result == None); // checks direct_result with check_direct in direct_boundary
}

pub fn check_linked() {
    let result = linked_permission(&[StoredLink { metadata: DocumentLink { id: "link".to_string(), created_at: "time".to_string(), permission: Comment }, token_sha256: "token".to_string() }], "other");
    assert(result == None); // checks linked_result with check_linked in linked_boundary
}

pub fn check_reference() {
    let result = references(&[StoredRevision { metadata: DocumentRevision { revision: 7, title: "title".to_string(), sha256: "sha".to_string(), size_bytes: 4, author_subject: "alice".to_string(), created_at: "time".to_string() }, object_key: "key".to_string() }], 6, "sha", 4, "key");
    assert(result == false); // checks reference_result with check_reference in reference_boundary
}

pub fn check_renew_authority(name: &str, reservation: String)
    requires reservation@ == name@
{
    let mut a = Authority { source: DocumentSourceReservation { owner_hash: "owner".to_string(), document_id: "doc".to_string(), sha256: "sha".to_string(), bytes: 4 }, state: SourceState::Reserved, generation: 1, reservation: reservation, fence: 5, delete_generation: None, updated_at: 9, lease: None };
    proof {     reveal_strlit("doc"); }
    proof {     reveal_strlit("first"); }
    proof {     reveal_strlit("owner"); }
    proof {     reveal_strlit("sha"); }
    let result = renew_authority(&mut a, 8, Some((1, name)));
    assert(result is Ok ==> a.state is Published && a.fence == 6 && a.updated_at == 9); // checks renew_authority_result with check_renew_authority in renew_authority_boundary
}

pub fn check_claim_authority(holder: &str)
    requires hex_prefix(vstd::utf8::encode_utf8(holder@), 64), vstd::utf8::encode_utf8(holder@).len() == 64
{
    let mut a = Authority { source: DocumentSourceReservation { owner_hash: "owner".to_string(), document_id: "doc".to_string(), sha256: "sha".to_string(), bytes: 4 }, state: SourceState::DeletePending, generation: 1, reservation: "first".to_string(), fence: 5, delete_generation: Some(2), updated_at: 9, lease: Some(Lease { holder: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(), until: 10 }) };
    proof {     reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"); }
    proof {     reveal_strlit("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"); }
    proof {     reveal_strlit("doc"); }
    proof {     reveal_strlit("first"); }
    proof {     reveal_strlit("owner"); }
    proof {     reveal_strlit("sha"); }
    let result = claim_authority(&mut a, Lease { holder: holder.to_string(), until: 19 }, 10);
    assert(result == Ok(2) && a.lease is Some && a.lease->Some_0.until == 19 && a.fence == 6); // checks claim_authority_result with check_claim_authority in claim_authority_boundary
}

pub fn check_settle_authority(holder: &str, identity: String)
    requires identity@ == holder@
{
    let mut a = Authority { source: DocumentSourceReservation { owner_hash: "owner".to_string(), document_id: "doc".to_string(), sha256: "sha".to_string(), bytes: 4 }, state: SourceState::DeletePending, generation: 1, reservation: "first".to_string(), fence: 5, delete_generation: Some(2), updated_at: 9, lease: Some(Lease { holder: identity, until: 10 }) };
    proof {     reveal_strlit("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"); }
    proof {     reveal_strlit("doc"); }
    proof {     reveal_strlit("first"); }
    proof {     reveal_strlit("owner"); }
    proof {     reveal_strlit("sha"); }
    let result = settle_authority(&mut a, 2, holder);
    assert(result is Ok ==> a.lease is None && a.state is Settled && a.fence == 6); // checks settle_authority_result with check_settle_authority in settle_authority_boundary
}

pub fn check_recreate_authority() {
    let mut a = Authority { source: DocumentSourceReservation { owner_hash: "owner".to_string(), document_id: "doc".to_string(), sha256: "sha".to_string(), bytes: 4 }, state: SourceState::Settled, generation: 1, reservation: "first".to_string(), fence: 9007199254740991, delete_generation: Some(2), updated_at: 9, lease: None };
    let result = recreate_authority(&mut a, 10, || "next".to_string());
    assert(result == Err(Capacity) && a.generation == 3 && a.delete_generation == Some(2)); // checks recreate_authority_result with check_recreate_authority in recreate_authority_boundary
}

pub fn check_maturity() {
    let result = maturity_cutoff(3600000);
    assert(result == 0); // checks maturity_result with check_maturity in maturity_boundary
}

pub fn check_candidate_due() {
    let result = candidate_due(SourceState::Published, 0, 3600000);
    assert(result == true); // checks candidate_due_result with check_candidate_due in candidate_due_boundary
}

pub fn check_claim_eligible() {
    let result = claim_eligible(SourceState::DeletePending, true, 0, 0);
    assert(result == false); // checks claim_eligible_result with check_claim_eligible in claim_eligible_boundary
}

pub fn check_acknowledge_delete() {
    let result = acknowledge_delete(("k", 2, "a"), ("k", 2, "b"));
    assert(result == Err(Conflict)); // checks acknowledge_delete_result with check_acknowledge_delete in acknowledge_delete_boundary
}

pub fn check_upload_receipt() {
    let result = upload_receipt(false, ("k", 4, 2, "sha"), ("k", 4, 2, "bad"), true, 2);
    assert(result is Ok && result->Ok_0@ == seq![false, false, false, true, false]); // checks upload_receipt_result with check_upload_receipt in upload_receipt_boundary
}

pub fn check_releasable_slot() {
    let result = releasable_slot(None);
    assert(result == false); // checks releasable_slot_result with check_releasable_slot in releasable_slot_boundary
}

pub fn check_baseline_imported() {
    let result = baseline_imported(Some(3), Some(2));
    assert(result == false); // checks baseline_imported_result with check_baseline_imported in baseline_imported_boundary
}

pub fn check_quota_retryable() {
    let result = quota_retryable(false, Some(11000));
    assert(result == true); // checks quota_retryable_result with check_quota_retryable in quota_retryable_boundary
}

pub fn check_retry_jitter() {
    assert(4int % 3 == 1);
    let result = retry_jitter(8, 4);
    assert(result == 7); // checks retry_jitter_result with check_retry_jitter in retry_jitter_boundary
}

pub fn check_valid_custody() {
    let result = valid_custody(SourceState::Settled, 2, Some(2), 1, false);
    assert(result == false); // checks valid_custody_result with check_valid_custody in valid_custody_boundary
}

pub fn check_exact_recipient() {
    let result = exact_recipient(7u64, true);
    assert(result == None); // checks exact_recipient_result with check_exact_recipient in exact_recipient_boundary
}

pub fn check_operation_bytes() {
    let result = operation_key_bytes(&[97, 32, 98]);
    assert(result == Err(Invalid)); // checks operation_bytes_result with check_operation_bytes in operation_bytes_boundary
}

pub fn check_id_bytes() {
    assert(hex_prefix([100, 111, 99, 95, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48]@.subrange(4,36), 32));
    let result = id_bytes(&[100, 111, 99, 95, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48], &[100, 111, 99, 95]);
    assert(result == true); // checks id_bytes_result with check_id_bytes in id_bytes_boundary
}

pub fn check_document_path() {
    let result = document_path(b"documents/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", true);
    assert(result == false); // checks document_path_result with check_document_path in document_path_boundary
}

pub fn check_validate_query() {
    let result = validate_query(50, None, Some((161, false)), Some("all"));
    assert(result == Err(Invalid)); // checks validate_query_result with check_validate_query in validate_query_boundary
}

pub fn check_page_cursor() {
    let result = page_cursor(3, 2);
    assert(result == Ok(Some(1))); // checks page_cursor_result with check_page_cursor in page_cursor_boundary
}

pub fn check_select_revision(row: StoredRevision) {

    let sample = [row];
    let target = sample[0].metadata.revision;
    let result = select_revision(&sample, None, target);
    proof {
        assert(sample@ =~= seq![row]);
        assert(sample@[0].metadata.revision == target);
    }
    assert(result == Ok(0)); // checks select_revision_result with check_select_revision in select_revision_boundary
}

pub fn check_delete_admission() {
    let result = delete_admission(Some(7u64), false);
    assert(result == Ok(Some(7))); // checks delete_admission_result with check_delete_admission in delete_admission_boundary
}

pub fn check_evict_token() {
    let result = evict_token(Some(2), Some(1));
    assert(result == false); // checks evict_token_result with check_evict_token in evict_token_boundary
}

pub fn check_commit_evidence() {
    let result = commit_evidence(true, SourceState::Settled, false, true);
    assert(result == Err(Unavailable)); // checks commit_evidence_result with check_commit_evidence in commit_evidence_boundary
}

pub fn check_reservation_action() {
    let result = reservation_action(SourceState::Settled, true, true);
    assert(result == Err(Corrupt)); // checks reservation_action_result with check_reservation_action in reservation_action_boundary
}

pub fn check_generation_flag() {
    let result = generation_flag(true, None);
    assert(result == Err(Corrupt)); // checks generation_flag_result with check_generation_flag in generation_flag_boundary
}

pub fn check_counter() {
    let result = counter(Some(-1));
    assert(result == Err(Corrupt)); // checks counter_result with check_counter in counter_boundary
}

pub fn check_activation_id() {
    assert(hex_prefix([48, 48, 48, 48, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48]@.subrange(0,8), 8));
    assert(hex_prefix([48, 48, 48, 48, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48]@.subrange(9,13), 4));
    assert(hex_prefix([48, 48, 48, 48, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48]@.subrange(14,18), 4));
    assert(hex_prefix([48, 48, 48, 48, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48]@.subrange(19,23), 4));
    assert(hex_prefix([48, 48, 48, 48, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48]@.subrange(24,36), 12));
    let result = activation_id(&[48, 48, 48, 48, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48]);
    assert(result == true); // checks activation_id_result with check_activation_id in activation_id_boundary
}

pub fn check_blob_page() {
    let result = blob_page(false, &[], Some(4097), b"documents/");
    assert(result == Err(Corrupt)); // checks blob_page_result with check_blob_page in blob_page_boundary
}

pub fn check_prefix() {
    let result = byte_prefix(&[97, 98], &[97, 99]);
    assert(result == false); // checks prefix_result with check_prefix in prefix_boundary
}

pub fn check_retain_share() {
    let result = retain_share(&DocumentShare { subject: "alice".to_string(), permission: Read }, "bob");
    assert(result == true); // checks retain_share_result with check_retain_share in retain_share_boundary
}

pub fn check_project_view() {
    let result = project_view(DocumentView { id: "id".to_string(), owner_subject: "alice".to_string(), title: "title".to_string(), revision: 7, source_revision: 5, sha256: "sha".to_string(), size_bytes: 4, created_at: "time".to_string(), updated_at: "time".to_string(), origin_agent_id: None, access: DocumentAccess::Owner }, Ok(DocumentAccess::Comment));
    assert(result is Ok && result->Ok_0.access is Comment); // checks project_view_result with check_project_view in project_view_boundary
}

pub fn check_listing() {
    let result = listing(DocumentView { id: "id".to_string(), owner_subject: "alice".to_string(), title: "title".to_string(), revision: 7, source_revision: 5, sha256: "sha".to_string(), size_bytes: 4, created_at: "time".to_string(), updated_at: "time".to_string(), origin_agent_id: None, access: DocumentAccess::Owner }, &[], "alice", true);
    assert(result is Ok && result->Ok_0.access is Owner); // checks listing_result with check_listing in listing_boundary
}

pub fn check_authorize_access() {
    let result = authorize_access(Ok(DocumentAccess::Read), true);
    assert(result == Err(NotFound)); // checks authorize_access_result with check_authorize_access in authorize_access_boundary
}

pub fn check_require_owner() {
    let result = require_owner("alice", "bob");
    assert(result == Err(NotFound)); // checks require_owner_result with check_require_owner in require_owner_boundary
}

pub fn check_release() {
    let result = release(7u64, Err(NotFound));
    assert(result == Err(NotFound)); // checks release_result with check_release in release_boundary
}

pub fn check_validate_tombstone(id: &[u8], owner: &[u8], request: &[u8])
    requires id_bytes_result(id@, b"doc_"@, true), hex_result(owner@, 64, true), hex_result(request@, 64, true)
{
    let result = validate_tombstone(id, owner, request, 7, 8, true);
    assert(result == Ok(())); // checks validate_tombstone_result with check_validate_tombstone in validate_tombstone_boundary
}

pub fn check_refund() {
    let result = refund(true, 9);
    assert(result@ == seq![1i64, 9, 1]); // checks refund_result with check_refund in refund_boundary
}

pub fn check_replay_evidence() {
    let result = replay_evidence("alice", "alice", true, false);
    assert(result == Err(Unavailable)); // checks replay_evidence_result with check_replay_evidence in replay_evidence_boundary
}

pub fn check_owner_counters() {
    let result = owner_counters(Some(1), Some(3), Some(2));
    assert(result is Ok && result->Ok_0@ == seq![1u64,3,2]); // checks owner_counters_result with check_owner_counters in owner_counters_boundary
}

pub fn check_published_reclaim() {
    let result = published_reclaim(SourceState::Published, false, false);
    assert(result == false); // checks published_reclaim_result with check_published_reclaim in published_reclaim_boundary
}

pub fn check_required_charge() {
    let result = required_charge(false);
    assert(result == Err(Corrupt)); // checks required_charge_result with check_required_charge in required_charge_boundary
}

pub fn check_terminal_evidence() {
    let binding = TerminalIdentity { owner: Some("owner"), document: Some("doc"), activation: Some("base"), inventory: Some("x") };
    let obligation = TerminalIdentity { inventory: Some("y"), ..binding };
    let result = terminal_evidence(true, obligation, binding, true, true, Some(2));
    assert(result == Err(Corrupt)); // checks terminal_evidence_result with check_terminal_evidence in terminal_evidence_boundary
}

pub fn check_option_text() {
    let result = option_text_equal(Some("a"), Some("b"));
    assert(result == false); // checks option_text_result with check_option_text in option_text_boundary
}

pub fn check_slot_release() {
    let result = slot_release(false, None);
    assert(result == false); // checks slot_release_result with check_slot_release in slot_release_boundary
}

pub fn check_binding_policy() {
    let result = binding_policy(false, false, true);
    assert(result == (false, true)); // checks binding_policy_result with check_binding_policy in binding_policy_boundary
}

pub fn check_permit_charge() {
    let result = permit_charge(true);
    assert(result == Err(NotFound)); // checks permit_charge_result with check_permit_charge in permit_charge_boundary
}

pub fn check_existing_charge() {
    let result = existing_charge(Some(false));
    assert(result == Err(Corrupt)); // checks existing_charge_result with check_existing_charge in existing_charge_boundary
}

pub fn check_retry_commit() {
    let result = retry_commit(false, true);
    assert(result == true); // checks retry_commit_result with check_retry_commit in retry_commit_boundary
}

pub fn check_row_kind() {
    let result = row_kind(Some(1), Some("owner"), "object");
    assert(result == Err(Corrupt)); // checks row_kind_result with check_row_kind in row_kind_boundary
}

pub fn check_source_fence() {
    let result = source_fence(0, "bad".to_string());
    assert(result == Err(Corrupt)); // checks source_fence_result with check_source_fence in source_fence_boundary
}

pub fn check_replay_fingerprint() {
    let result = replay_fingerprint("a", "b");
    assert(result == Err(IdempotencyConflict)); // checks replay_fingerprint_result with check_replay_fingerprint in replay_fingerprint_boundary
}

pub fn check_deletion_replay() {
    let result = deletion_replay("alice", "bob", "request", "request", 7, 8, 42u8);
    assert(result == Err(NotFound)); // checks deletion_replay_result with check_deletion_replay in deletion_replay_boundary
}

pub fn check_creation_response() {
    let view = DocumentView { id: "id".to_string(), owner_subject: "alice".to_string(), title: "title".to_string(), revision: 7, source_revision: 5, sha256: "sha".to_string(), size_bytes: 4, created_at: "time".to_string(), updated_at: "time".to_string(), origin_agent_id: None, access: DocumentAccess::Owner };
    let result = creation_response(view, "bob", "x", "x");
    assert(result == Err(NotFound)); // checks creation_response_result with check_creation_response in creation_response_boundary
}

pub fn check_retry_delay() {
    let result = retry_delay(429, Some(3600000000001));
    assert(result == Some(3600000000000)); // checks retry_delay_result with check_retry_delay in retry_delay_boundary
}

pub fn check_refresh_action() {
    let result = refresh_action(false, false, false, false);
    assert(result == Err(Unavailable)); // checks refresh_action_result with check_refresh_action in refresh_action_boundary
}

pub fn check_recipient_text() {
    let result = recipient_text("alice", "alice");
    assert(result == false); // checks recipient_text_result with check_recipient_text in recipient_text_boundary
}

pub fn check_digest_bytes() {
    let result = digest_bytes(&[97; 63]);
    assert(result == false); // checks digest_bytes_result with check_digest_bytes in digest_bytes_boundary
}

pub fn check_markdown_bytes() {
    let result = markdown_bytes(&[0]);
    assert(result == false); // checks markdown_bytes_result with check_markdown_bytes in markdown_bytes_boundary
}

pub fn check_subject_text() {
    proof { reveal_strlit("\u{85}"); }
    let result = subject_text("\u{85}");
    assert(result == false); // checks subject_text_result with check_subject_text in subject_text_boundary
}

pub fn check_title_text() {
    proof { reveal_strlit(" "); }
    let result = title_text(" ");
    assert(result == false); // checks title_text_result with check_title_text in title_text_boundary
}

pub fn check_document_principal() {
    let result = document_principal("alice", #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures !allowed))] |_capability| false);
    assert(result == Err(NotFound)); // checks document_principal_result with check_document_principal in document_principal_boundary
}

pub fn check_document_refund() {
    let result = document_refund(false, true, true);
    assert(result == false); // checks document_refund_result with check_document_refund in document_refund_boundary
}

pub fn check_accept_upload() {
    let result = accept_upload([false, false, false, true, false]);
    assert(result == Err(Corrupt)); // checks accept_upload_result with check_accept_upload in accept_upload_boundary
}

pub fn check_remove_share(left: String, right: String)
    requires left@ != right@
{
    let mut shares = Vec::new();
    shares.push(DocumentShare { subject: left.clone(), permission: Read });
    shares.push(DocumentShare { subject: right, permission: Comment });
    let subject: &str = &left;
    let result = remove_share(&mut shares, subject);
    assert(result ==> shares.len() == 1 && shares[0].permission is Comment); // checks remove_share_result with check_remove_share in remove_share_boundary
}

pub fn check_references_key(row: StoredRevision) {
    let rows = [row];
    let key: &str = &rows[0].object_key;
    let result = references_key(&rows, key);
    assert(result); // checks references_key_result with check_references_key in references_key_boundary
}

pub fn check_comment_history() {
    let result = comment_history(&[], &[7]);
    assert(result == false); // checks comment_history_result with check_comment_history in comment_history_boundary
}

pub fn check_edit_metadata() {
    let receipt = DocumentView { id: "id".to_string(), owner_subject: "alice".to_string(), title: "title".to_string(), revision: 7, source_revision: 5, sha256: "sha".to_string(), size_bytes: 4, created_at: "time".to_string(), updated_at: "time".to_string(), origin_agent_id: None, access: DocumentAccess::Owner };
    let proposed = DocumentView { source_revision: 4, ..receipt.clone() };
    let result = edit_metadata(&receipt, &proposed);
    assert(result == Err(Corrupt)); // checks edit_metadata_result with check_edit_metadata in edit_metadata_boundary
}

pub fn check_operation_evidence() {
    let result = operation_evidence(("x", "x"), Some(("edit", Some(("edit", 6)))), 7);
    assert(result == false); // checks operation_evidence_result with check_operation_evidence in operation_evidence_boundary
}

pub fn check_legacy_marker() {
    let result = legacy_marker(true, true);
    assert(result == false); // checks legacy_marker_result with check_legacy_marker in legacy_marker_boundary
}

pub fn check_reconciled() {
    let result = reconciled(Ok(()));
    assert(result == Ok(false)); // checks reconciled_result with check_reconciled in reconciled_boundary
}

pub fn check_same_authority() {
    let current = Authority { source: DocumentSourceReservation { owner_hash: "owner".to_string(), document_id: "doc".to_string(), sha256: "sha".to_string(), bytes: 4 }, state: SourceState::Reserved, generation: 1, reservation: "first".to_string(), fence: 5, delete_generation: None, updated_at: 9, lease: None };
    let selected = Authority { fence: 6, ..current.clone() };
    let result = same_authority(&current, &selected);
    assert(result == false); // checks same_authority_result with check_same_authority in same_authority_boundary
}

pub fn check_legacy_candidate() {
    let result = legacy_candidate(Some(false), true);
    assert(result == Err(Corrupt)); // checks legacy_candidate_result with check_legacy_candidate in legacy_candidate_boundary
}


pub fn check_scan_fields() {
    let result = ScanLane::Effect.fields();
    assert(result.0@ == "reclamation_effect_after"@ && result.1@ == "reclamation_effect_serial"@ && result.2@ == "source_commit:"@); // checks scan_fields_result with check_scan_fields in scan_fields_boundary
}

pub fn check_scan_label() {
    let result = ScanLane::Effect.label();
    assert(result@ == "effect"@); // checks scan_label_result with check_scan_label in scan_label_boundary
}

pub fn check_replay_outcome() {
    let outcome = DocumentMutation { document: DocumentView { id: "id".to_string(), owner_subject: "owner".to_string(), title: "title".to_string(), revision: 7, source_revision: 5, sha256: "sha".to_string(), size_bytes: 4, created_at: "start".to_string(), updated_at: "end".to_string(), origin_agent_id: None, access: DocumentAccess::Owner }, comment: None, link: None };
    let result = replay_outcome(outcome, Ok(DocumentAccess::Read));
    assert(result is Ok && result->Ok_0.document.access is Read && result->Ok_0.document.revision == 7); // checks replay_outcome_result with check_replay_outcome in replay_outcome_boundary
}

pub fn check_current_access() {
    let result = current_access("owner", "bob", &[], &[], None);
    assert(result == Err(NotFound)); // checks current_access_result with check_current_access in current_access_boundary
}

pub fn check_listing_view(metadata: DocumentView)
    requires metadata.id@.len() == 0
{
    let result = listing_view(metadata, &[], "owner");
    assert(result == Err(Corrupt)); // checks listing_view_result with check_listing_view in listing_view_boundary
}

pub fn check_runtime_authority() {
    let result = runtime_authority(true, "owner", "agent", Some(("owner", Some("other"))));
    assert(result == Err(NotFound)); // checks runtime_authority_result with check_runtime_authority in runtime_authority_boundary
}

pub fn check_grant_admission() {
    let result = grant_admission("owner", "owner", false, true);
    assert(result == Err(InvalidShareRecipient)); // checks grant_admission_result with check_grant_admission in grant_admission_boundary
}

pub fn check_recipient_selection() {
    let result = recipient_selection(Some(3u64), true);
    assert(result == Some(None)); // checks recipient_selection_result with check_recipient_selection in recipient_selection_boundary
}

pub fn check_grant_set() {
    let rows = [DocumentShare { subject: "alice".to_string(), permission: Read }, DocumentShare { subject: "alice".to_string(), permission: Read }];
    let result = grant_set(&rows, "owner");
    assert(!result); // checks grant_set_result with check_grant_set in grant_set_boundary
}

pub fn check_raw_page() {
    let result = raw_page(&["first", "second", "third"], 2);
    assert(result is Ok && result->Ok_0 is Some && result->Ok_0->Some_0@ == "second"@); // checks raw_page_result with check_raw_page in raw_page_boundary
}

pub fn check_new_grant(first: String, second: String)
    requires first@ == second@
{
    let rows = [DocumentShare { subject: first, permission: Read }, DocumentShare { subject: second, permission: Read }];
    let result = is_new_grant(&rows, 1);
    assert(rows@[0].subject@ == rows@[1].subject@);
    assert(!result); // checks new_grant_result with check_new_grant in new_grant_boundary
}

pub fn check_revoke_grants(first: String, second: String, third: String, subject: &str)
    requires first@ == subject@, second@ != subject@, third@ == subject@
{
    let mut rows = Vec::new();
    rows.push(DocumentShare { subject: first, permission: Read });
    rows.push(DocumentShare { subject: second, permission: Comment });
    rows.push(DocumentShare { subject: third, permission: Read });
    let ghost before = rows@;
    let result = revoke_grants(&mut rows, subject);
    proof {
        reveal_with_fuel(Seq::filter, 4);
        assert(before.len() == 3);
        assert(before.drop_last().drop_last().drop_last().len() == 0);
        assert(before.filter(|s:DocumentShare| s.subject@ != subject@) =~= seq![before[1]]);
    }
    assert(result == Ok(()) && rows.len() == 1 && rows[0].permission is Comment); // checks revoke_grants_result with check_revoke_grants in revoke_grants_boundary
}

pub fn check_checked_source(source: DocumentSourceReservation)
    requires source.bytes == 0, hex_result(vstd::utf8::encode_utf8(source.owner_hash@), 64, true), id_bytes_result(vstd::utf8::encode_utf8(source.document_id@), b"doc_"@, true), hex_result(vstd::utf8::encode_utf8(source.sha256@), 64, true),
{
    let result = checked_source(&source);
    assert(result == Err(Invalid)); // checks checked_source_result with check_checked_source in checked_source_boundary
}

pub fn check_write_budget() {
    let result = write_budget(false, true, 1025);
    assert(result == Err(Capacity)); // checks write_budget_result with check_write_budget in write_budget_boundary
}

pub fn check_checked_comment(text: &str)
    requires text@.contains('\0'),
{
    let result = checked_comment(text);
    assert(!result); // checks checked_comment_result with check_checked_comment in checked_comment_boundary
}

pub fn check_checked_query(text: &str)
    requires has_control(text@,text@.len() as int), vstd::utf8::encode_utf8(text@).len() <= 160,
{
    let result = checked_query(None, None, Some(text), Some("shared"));
    assert(result == Err(Invalid)); // checks checked_query_result with check_checked_query in checked_query_boundary
}

pub fn check_checked_activation() {
    let result = checked_activation(Some(1), Some("activation"), Some("ready"), Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), Some("11111111-1111-1111-1111-111111111111"), Some(2), Some(1));
    assert(!result); // checks checked_activation_result with check_checked_activation in checked_activation_boundary
}

pub fn check_checked_usage() {
    let result = checked_usage(Some(1), Some("owner"), Some(2), Some(10), Some(3));
    assert(result is Ok && result->Ok_0[0] == 2 && result->Ok_0[1] == 10 && result->Ok_0[2] == 3); // checks checked_usage_result with check_checked_usage in checked_usage_boundary
}

pub fn check_fuzzy_recipient() {
    let result = fuzzy_recipient("owner", "alice", true);
    assert(!result); // checks fuzzy_recipient_result with check_fuzzy_recipient in fuzzy_recipient_boundary
}

pub fn check_grant_view() {
    let result = grant_view(DocumentShare { subject: "alice".to_string(), permission: Comment }, None);
    assert(result.permission is Comment && result.display_name is None); // checks grant_view_result with check_grant_view in grant_view_boundary
}

pub fn check_grant_views(first: DocumentShare, second: DocumentShare, name: String)
    requires first.permission is Read, second.permission is Comment, first.subject@ != second.subject@,
{
    let ghost first_subject = first.subject@;
    let ghost second_subject = second.subject@;
    let ghost second_name = name@;
    let mut rows = Vec::new();
    rows.push((first, None));
    rows.push((second, Some(name)));
    let result = grant_views(rows);
    assert(result.len() == 2 && result@[0].subject@ == first_subject && result@[0].permission is Read && result@[0].display_name is None && result@[1].subject@ == second_subject && result@[1].permission is Comment && result@[1].display_name is Some && result@[1].display_name->Some_0@ == second_name); // checks grant_views_result with check_grant_views in grant_views_boundary
}

pub fn check_bucket_retention(cursor: &str, first: String, same: String, repeat: String, last: String)
    requires
        first@ == cursor@,
        same@ == repeat@,
        same@ != cursor@,
        last@ != same@,
        after_cursor_result(vstd::utf8::encode_utf8(same@), vstd::utf8::encode_utf8(cursor@), true),
        after_cursor_result(vstd::utf8::encode_utf8(last@), vstd::utf8::encode_utf8(cursor@), true),
{
    let ghost expected_second = same@;
    let ghost expected_last = last@;
    let mut keys = Vec::new();
    keys.push(first);
    keys.push(same);
    keys.push(repeat);
    keys.push(last);
    let result = bucket_retention(keys, Some(cursor));
    proof { reveal_with_fuel(bucket_retained, 5); }
    assert(result.len() == 2 && result@[0]@ == expected_second && result@[1]@ == expected_last); // checks bucket_retention_result with check_bucket_retention in bucket_retention_boundary
}

pub fn check_bucket_cursor(keys: &[String])
    requires keys.len() == 256,
{
    let result = bucket_cursor(keys);
    assert(result is None); // checks bucket_cursor_result with check_bucket_cursor in bucket_cursor_boundary
}

pub fn check_bucket_key(key: &[u8], prefix: &[u8])
    requires is_prefix(key@,prefix@), key.len() < 75,
{
    let result = bucket_key(key, prefix);
    assert(result == Err(Corrupt)); // checks bucket_key_result with check_bucket_key in bucket_key_boundary
}

pub fn check_store_grant() {
    let mut rows = Vec::new();
    let result = store_grant(&mut rows, "alice".to_string(), Comment);
    assert(result == Ok(()) && rows.len() == 1 && rows[0].permission is Comment); // checks store_grant_result with check_store_grant in store_grant_boundary
}

pub fn check_unique_ids(ids: &[&str])
    requires ids.len() == 2, ids@[0]@ == ids@[1]@,
{
    let result = unique_ids(ids);
    assert(!no_id(ids@, ids@[1], 1));
    assert(!result); // checks unique_ids_result with check_unique_ids in unique_ids_boundary
}

pub fn check_latest_source(live: DocumentView, last: DocumentRevision)
    requires live.source_revision == last.revision, live.title@ == last.title@, live.sha256@ == last.sha256@, live.size_bytes != last.size_bytes,
{
    let result = latest_source(&live, &last);
    assert(!result); // checks latest_source_result with check_latest_source in latest_source_boundary
}

pub fn check_stored_origin(author: &str)
    requires id_bytes_result(vstd::utf8::encode_utf8(author@), b"agt_"@, true),
{
    let result = stored_origin(Some(author), None);
    assert(!result); // checks stored_origin_result with check_stored_origin in stored_origin_boundary
}

pub fn check_stored_entry(entry: StoredRevision, key: &str)
    requires entry.object_key@ != key@, entry.metadata.revision == 2, entry.metadata.size_bytes == 4, hex_result(vstd::utf8::encode_utf8(entry.metadata.sha256@), 64, true), vstd::utf8::encode_utf8(entry.metadata.title@).len() <= 240, has_nonblank(entry.metadata.title@,entry.metadata.title@.len() as int), !has_control(entry.metadata.title@,entry.metadata.title@.len() as int), 1 <= vstd::utf8::encode_utf8(entry.metadata.author_subject@).len() <= 255, !has_control(entry.metadata.author_subject@,entry.metadata.author_subject@.len() as int),
{
    let result = stored_entry(&entry, 1, 2, key);
    assert(!result); // checks stored_entry_result with check_stored_entry in stored_entry_boundary
}

pub fn check_claim_veto(authority: Authority)
    requires authority.state is Published, authority.updated_at == 0,
{
    let result = claim_veto(&authority, true, true, false, 999999999);
    assert(!result); // checks claim_veto_result with check_claim_veto in claim_veto_boundary
}

pub fn check_state_from_tag() {
    let result = state_from_tag("settled");
    assert(result == Ok(SourceState::Settled)); // checks state_from_tag_result with check_state_from_tag in state_from_tag_boundary
}

pub fn check_state_tag() {
    let result = state_tag(SourceState::DeletePending);
    assert(result@ == "delete_pending"@); // checks state_tag_result with check_state_tag in state_tag_boundary
}

pub fn check_initial_authority(source: DocumentSourceReservation, reservation: String) {
    let result = initial_authority(source, true, reservation, 42);
    assert(result.state is Published && result.generation == 1 && result.fence == 1 && result.updated_at == 42); // checks initial_authority_result with check_initial_authority in initial_authority_boundary
}

pub fn check_current_candidate(authority: Authority, source: DocumentSourceReservation)
    requires authority.source.owner_hash@ == source.owner_hash@, authority.source.document_id@ == source.document_id@, authority.source.sha256@ == source.sha256@, authority.source.bytes != source.bytes,
{
    let result = current_candidate(&authority, &source, 999999999);
    assert(result == Err(Corrupt)); // checks current_candidate_result with check_current_candidate in current_candidate_boundary
}

pub fn check_after_cursor(key: &[u8]) {
    let result = after_cursor(key, key);
    assert(!result); // checks after_cursor_result with check_after_cursor in after_cursor_boundary
}

pub fn check_error_text() {
    let result = error_text(Conflict);
    assert(result@ == "Document revision changed"@); // checks error_text_result with check_error_text in error_text_boundary
}

pub fn check_inventory_rows() {
    let result = inventory_rows(5, 3, 2);
    assert(result == 10); // checks inventory_rows_result with check_inventory_rows in inventory_rows_boundary
}

pub fn check_accounting_evidence() {
    let result = accounting_evidence::<u64>("row".to_string(), Err(Corrupt));
    assert(result.1 is None && result.2 == Some(Corrupt)); // checks accounting_evidence_result with check_accounting_evidence in accounting_evidence_boundary
}

pub fn check_directory_port() {
    let result = directory_port::<u64>(None);
    assert(result == Err(RecipientDirectoryUnavailable)); // checks directory_port_result with check_directory_port in directory_port_boundary
}

pub fn check_store_link(metadata: DocumentLink, token: String)
    requires metadata.permission is Comment,
{
    let mut links = Vec::new();
    let result = store_link(&mut links, token, metadata);
    assert(result == Ok(()) && links.len() == 1 && links[0].metadata.permission is Comment); // checks store_link_result with check_store_link in store_link_boundary
}

pub fn check_store_comment(value: DocumentComment) {
    let mut comments = Vec::new();
    let result = store_comment(&mut comments, &[], None, 1, value);
    assert(result == Err(Invalid) && comments.len() == 0); // checks store_comment_result with check_store_comment in store_comment_boundary
}

pub fn check_record_revision(mut live: DocumentView, key: String, author: String)
    requires live.revision == 7,
{
    let mut rows = Vec::new();
    let result = record_revision(&mut rows, &mut live, key, author);
    assert(result == Ok(()) && rows.len() == 1 && rows[0].metadata.revision == 7 && live.source_revision == 7); // checks record_revision_result with check_record_revision in record_revision_boundary
}

pub fn check_comment_removal() {
    let result = comment_removal(&[], "missing", "owner", "owner");
    assert(result == Err(NotFound)); // checks comment_removal_result with check_comment_removal in comment_removal_boundary
}

pub fn check_publication_custody(authority: Authority, reservation: &str)
    requires authority.generation == 2, authority.reservation@ != reservation@, authority.state is Published,
{
    let result = publication_custody(&authority, &authority.source, Some((2, reservation)), false);
    assert(result == Err(Unavailable)); // checks publication_custody_result with check_publication_custody in publication_custody_boundary
}

pub fn check_claim_target(authority: Authority, row: StoredRevision)
    requires authority.state is Reserved, authority.updated_at == 0, row.object_key@ == "target"@,
{
    let result = claim_target(&authority, Some(&[row]), false, "target", 3_600_000);
    assert(!result); // checks claim_target_result with check_claim_target in claim_target_boundary
}

pub fn check_owner_fenced() {
    let result = owner_fenced(0);
    assert(result == Err(Corrupt)); // checks owner_fenced_result with check_owner_fenced in owner_fenced_boundary
}

pub fn check_reservation_written(authority: Authority) {
    let result = reservation_written(authority, 0);
    assert(result is Err && result->Err_0 is Unavailable); // checks reservation_written_result with check_reservation_written in reservation_written_boundary
}

pub fn check_legacy_reservation() {
    let result = legacy_reservation(Some(true), false, true);
    assert(result == Err(Corrupt)); // checks legacy_reservation_result with check_legacy_reservation in legacy_reservation_boundary
}

pub fn check_legacy_blob_write() {
    let result = legacy_blob_write(2);
    assert(result == Err(Unavailable)); // checks legacy_blob_write_result with check_legacy_blob_write in legacy_blob_write_boundary
}

pub fn check_delete_http_status(status: u16) {
    let result = delete_http_status(status);
    let ghost deleted = status == 200 || status == 204;
    let ghost absent = status == 404;
    assert((result == Some(true)) == deleted && (result == Some(false)) == absent && (result is None) == (!deleted && !absent)); // checks delete_http_status_result with check_delete_http_status in delete_http_status_boundary
    let deletion = delete_http_status(204);
    assert(deletion == Some(true));
    let absent = delete_http_status(404);
    assert(absent == Some(false));
    let refused = delete_http_status(429);
    assert(refused is None);
}

pub fn check_claim_plan(mut authority: Authority, holder: String)
    requires authority.state is Reserved, authority.fence == 1, authority.generation == 1, hex_result(vstd::utf8::encode_utf8(holder@),64,true),
{
    let result = claim_plan(&mut authority, 1, ClaimRow::Current, holder, 0);
    assert(result is Ok && result->Ok_0.0 is ReplaceCurrent && result->Ok_0.1 == 2); // checks claim_plan_result with check_claim_plan in claim_plan_boundary
}

pub fn check_caller_gate() {
    let result = caller_gate(Err(NotFound), Err(AccountDeletionInProgress), "bad");
    assert(result == Err(NotFound)); // checks caller_gate_result with check_caller_gate in caller_gate_boundary
}

pub fn check_fresh_delivery() {
    let result = fresh_delivery(17u64, Ok(()), Err(NotFound));
    assert(result == Err(NotFound)); // checks fresh_delivery_result with check_fresh_delivery in fresh_delivery_boundary
}

pub fn check_mutation_outcome() {
    let result = mutation_outcome(3, Ok(false), 7u64);
    assert(result == Err(Conflict)); // checks mutation_outcome_result with check_mutation_outcome in mutation_outcome_boundary
}

pub fn check_delete_outcome() {
    let result = delete_outcome(Ok(false), 7u64);
    assert(result == Ok(None)); // checks delete_outcome_result with check_delete_outcome in delete_outcome_boundary
}

pub fn check_standing() {
    let result = standing(Ok(true));
    assert(result == Err(AccountDeletionInProgress)); // checks standing_result with check_standing in standing_boundary
}

pub fn check_visible_listing() {
    let result = visible_listing(false, Err(Corrupt));
    assert(result == Err(Corrupt)); // checks visible_listing_result with check_visible_listing in visible_listing_boundary
}

pub fn check_standing_probe() {
    let result = standing_probe(Some(7u64), true);
    assert(result == StandingProbe::Authoritative(7u64)); // checks standing_probe_result with check_standing_probe in standing_probe_boundary
}

pub fn check_namespace_gate() {
    let result = namespace_gate(false, true, Some("invalid"), None);
    assert(result == Err(Unavailable)); // checks namespace_gate_result with check_namespace_gate in namespace_gate_boundary
}

pub fn check_required_stored_value(value: u64) {
    let observed = required_stored_value(Some(value));
    let failed = required_stored_value::<u64>(None);
    assert(observed == Ok(value) && failed == Err(Corrupt)); // checks required_stored_value_result with check_required_stored_value in required_stored_value_boundary
}

pub fn check_reader_priority() {
    let result = reader_priority(Err(Corrupt), Ok(14000000), 0, 0);
    assert(result == Err(Corrupt)); // checks reader_priority_result with check_reader_priority in reader_priority_boundary
}

pub fn check_ordered_results() {
    let mut rows = Vec::new();
    rows.push(Some(2u64));
    rows.push(None);
    rows.push(Some(1u64));
    let result = ordered_results(rows);
    proof { reveal_with_fuel(visible_rows, 4); }
    assert(result@ =~= seq![2u64,1u64]); // checks ordered_results_result with check_ordered_results in ordered_results_boundary
}

pub fn check_edit_action() {
    let cmd = Command::Grant("alice".to_string(), GrantDocument { expected_revision: 3, permission: Read });
    let result = edit_action(&cmd, Ok(()), Some("same"), "same");
    assert(result == Ok(EditAction::Replay)); // checks edit_action_result with check_edit_action in edit_action_boundary
}

pub fn check_edit_commit() {
    let command = Command::Grant("alice".to_string(), GrantDocument { expected_revision: 3, permission: Read });
    let result = edit_commit(&command, Err(NotFound), true);
    assert(result == Err(NotFound)); // checks edit_commit_result with check_edit_commit in edit_commit_boundary
}

pub fn check_cache_decision() {
    let result = cache_decision(Some(60_000_000_000), 90_000_000_000, false, true);
    assert(result == Ok((false, true))); // checks cache_decision_result with check_cache_decision in cache_decision_boundary
}

pub fn check_token_reply() {
    let result = token_reply("access", 119);
    assert(result == Err(Unavailable)); // checks token_reply_result with check_token_reply in token_reply_boundary
}

pub fn check_lost_delete() {
    let result = lost_delete::<u64>(Ok(None));
    assert(result == Err(Conflict)); // checks lost_delete_result with check_lost_delete in lost_delete_boundary
}

pub fn check_reservation_choice(authority: Authority, source: DocumentSourceReservation)
    requires authority.source.owner_hash@ == source.owner_hash@, authority.source.document_id@ == source.document_id@, authority.source.sha256@ == source.sha256@, authority.source.bytes != source.bytes, authority.state is Published, {
    let result = reservation_choice(&authority, &source, true);
    assert(result == Err(Corrupt)); // checks reservation_choice_result with check_reservation_choice in reservation_choice_boundary
}

pub fn check_settlement_debit(source: DocumentSourceReservation)
    requires source.bytes == 5, {
    let result = settlement_debit(&source, 1, false, true, true);
    assert(result is Ok && result->Ok_0[0] == 0 && result->Ok_0[1] == 5 && result->Ok_0[2] == 1); // checks settlement_debit_result with check_settlement_debit in settlement_debit_boundary
}

pub fn check_write_priority() {
    let result = write_priority(true, true, 1025, Err(Unavailable), Err(Corrupt));
    assert(result == Err(Corrupt)); // checks write_priority_result with check_write_priority in write_priority_boundary
}

pub fn check_revoke_links(id: String)
    requires id@ == "remove"@, {
    let mut rows = Vec::new();
    rows.push(StoredLink { metadata: DocumentLink { id, permission: Read, created_at: "time".to_string() }, token_sha256: "hash".to_string() });
    let result = revoke_links(&mut rows, "remove");
    proof { reveal_with_fuel(Seq::filter, 2); }
    assert(result == Ok(()) && rows.len() == 0); // checks revoke_links_result with check_revoke_links in revoke_links_boundary
}

pub fn check_erase_comments(id: String)
    requires id@ == "remove"@, {
    let mut rows = Vec::new();
    rows.push(DocumentComment { id, author_subject: "author".to_string(), body: "text".to_string(), created_at: "time".to_string(), document_revision: 3 });
    let ghost before = rows@;
    proof {
        assert(no_comment(before, "remove", 0));
        assert(exists|i:int| 0 <= i < before.len() && #[trigger] before[i].id@ == "remove"@
            && no_comment(before, "remove", i)) by { assert(before[0].id@ == "remove"@); }
        assert(comment_removal_result(before, "remove", "owner", "owner", Ok(())));
    }
    let result = erase_comments(&mut rows, "remove", "owner", "owner");
    proof { reveal_with_fuel(Seq::filter, 2); }
    assert(result == Ok(()) && rows.len() == 0); // checks erase_comments_result with check_erase_comments in erase_comments_boundary
}

pub fn check_confirmed_delete() {
    let result = confirmed_delete(false, true, ("doc", 4), ("doc", 3), 2);
    assert(result == Err(Corrupt)); // checks confirmed_delete_result with check_confirmed_delete in confirmed_delete_boundary
}

pub fn check_publication_input(view: DocumentView, row: StoredRevision, source: DocumentSourceReservation, owner_hash: &str, key: &str)
    requires source.owner_hash@ == owner_hash@, source.document_id@ != view.id@, view.source_revision == 1, view.revision == 1, revision_reference(row, 1, source.sha256@, source.bytes, key@), {
    let result = publication_input(&view, &[row], &source, owner_hash, key, None);
    assert(result == Err(Corrupt)); // checks publication_input_result with check_publication_input in publication_input_boundary
}

pub fn check_authority_fields(authority: Authority)
    requires checked_source_result(authority.source, Ok(())), authority.state is Reserved, authority.generation == 1, authority.delete_generation is None, authority.fence == 1, authority.lease is None, hex_result(vstd::utf8::encode_utf8(authority.reservation@), 64, true), {
    let result = authority_fields(&authority, Some(1), Some(2), "key", "key", "source_commit");
    assert(result == Err(Corrupt)); // checks authority_fields_result with check_authority_fields in authority_fields_boundary
}

pub fn check_charge_selection(source: DocumentSourceReservation) {
    let result = charge_selection(true, Some(true), Some(false), [0; 3], [1; 3], &source, true);
    assert(result == Err(NotFound)); // checks charge_selection_result with check_charge_selection in charge_selection_boundary
}

pub fn check_page_window() {
    let mut rows = Vec::new();
    rows.push(9u64);
    rows.push(4u64);
    let result = page_window(rows, 1);
    assert(result.0@ =~= seq![9u64] && result.1); // checks page_window_result with check_page_window in page_window_boundary
}

pub fn check_upload_confirmation() {
    let result = upload_confirmation(false, ("key", 7, 2, "bad"), ("key", 7, 2, "good"), true, 2);
    assert(result is Ok && result->Ok_0.0[3] && result->Ok_0.1 == Err(Corrupt)); // checks upload_confirmation_result with check_upload_confirmation in upload_confirmation_boundary
}

pub fn check_fence_construction(generation: u64, reservation: String)
    requires 1 <= generation <= 9007199254740991, hex_result(vstd::utf8::encode_utf8(reservation@),64,true),
{
    let ghost expected = reservation@;
    let fence = DocumentSourceFence::new(generation, reservation.clone()).unwrap();
    let observed_generation = fence.generation();
    let observed_reservation = fence.reservation_id();
    assert(observed_generation == generation && observed_reservation@ == expected); // checks fence_construction_result with check_fence_construction in fence_construction_boundary
    let refused = DocumentSourceFence::new(0, reservation);
    assert(refused == Err(Corrupt));
}

pub fn check_fence_generation(reservation: String)
    requires hex_result(vstd::utf8::encode_utf8(reservation@),64,true)
{
    let fence = DocumentSourceFence::new(2, reservation).unwrap();
    let result = fence.generation();
    assert(result == 2); // checks fence_generation_result with check_fence_generation in fence_generation_boundary
}

pub fn check_fence_reservation(reservation: String)
    requires hex_result(vstd::utf8::encode_utf8(reservation@),64,true)
{
    let ghost expected = reservation@;
    let fence = DocumentSourceFence::new(2, reservation).unwrap();
    let result = fence.reservation_id();
    assert(result@ == expected); // checks fence_reservation_result with check_fence_reservation in fence_reservation_boundary
}

pub fn check_source_write(source: DocumentSourceReservation, reservation: String)
    requires hex_result(vstd::utf8::encode_utf8(reservation@),64,true)
{
    let fence = DocumentSourceFence::new(2, reservation).unwrap();
    let write = DocumentSourceWrite { source, fence: Some(fence) };
    let result = write.generation();
    assert(result == 2); // checks source_write_result with check_source_write in source_write_boundary
}

pub fn check_query_limit() {
    let query = DocumentQuery { limit: None, cursor: None, q: None, scope: None };
    let result = query.limit();
    assert(result == 25); // checks query_limit_result with check_query_limit in query_limit_boundary
}

pub fn check_query_fields() {
    let query = DocumentQuery { limit: Some(0), cursor: None, q: None, scope: None };
    let result = query.validate();
    assert(result == Err(Invalid)); // checks query_fields_result with check_query_fields in query_fields_boundary
}

pub fn check_listing_projection(metadata: DocumentView, shares: Vec<DocumentShare>)
    requires metadata.id@.len() == 0
{
    let row = DocumentListing { metadata, shares };
    let result = row.view("owner");
    assert(result == Err(Corrupt)); // checks listing_projection_result with check_listing_projection in listing_projection_boundary
}

pub fn check_listed_owner_visibility(row: DocumentListing)
    requires row.metadata.id@ == ""@,
{
    let result = listed_owner_visibility(row, "reader", true);
    assert(result == Ok(None)); // checks listed_owner_visibility_result with check_listed_owner_visibility in listed_owner_visibility_boundary
}

pub fn check_listing_page(first: DocumentListing, second: DocumentListing, third: DocumentListing) {
    let ghost middle = second.metadata.id@;
    let mut rows = Vec::new();
    rows.push(first);
    rows.push(second);
    rows.push(third);
    let result = listing_page(rows, 2);
    assert(result is Ok && result->Ok_0.0.len() == 2 && result->Ok_0.1 is Some && result->Ok_0.1->Some_0@ == middle); // checks listing_page_result with check_listing_page in listing_page_boundary
}

pub fn check_source_identity(left: DocumentSourceReservation, right: DocumentSourceReservation)
    requires left.owner_hash@ == right.owner_hash@, left.document_id@ == right.document_id@, left.sha256@ == right.sha256@, left.bytes != right.bytes, {
    let result = source_identity(&left, &right);
    assert(!result); // checks source_identity_result with check_source_identity in source_identity_boundary
}

pub fn check_deletion_fence() {
    let result = deletion_fence(0, true, 1);
    assert(result == Err(Conflict)); // checks deletion_fence_result with check_deletion_fence in deletion_fence_boundary
}

pub fn check_grant_write() {
    let result = grant_write(true, 1);
    assert(result == Err(ShareRecipientUnavailable)); // checks grant_write_result with check_grant_write in grant_write_boundary
}

pub fn check_grant_retry(unknown: bool, transient: bool) {
    let result = grant_retry(unknown, transient);
    let ghost expected = if transient && !unknown { Ok(()) } else { Err(Unavailable) };
    assert(result == expected); // checks grant_retry_result with check_grant_retry in grant_retry_boundary
    let retry = grant_retry(false, true);
    assert(retry == Ok(()));
    let uncertain = grant_retry(true, true);
    assert(uncertain == Err(Unavailable));
}

pub fn check_source_entry(rows: [StoredRevision;2])
    requires rows[0].metadata.revision == 1, rows[1].metadata.revision == 7, {
    let result = source_entry(&rows, None, 7);
    assert(result is Ok && result->Ok_0.metadata.revision == 7); // checks source_entry_result with check_source_entry in source_entry_boundary
}

pub fn check_record_admission(view: DocumentView, caller: &str)
    requires view.owner_subject@ != caller@, {
    let result = record_admission(&view, &[], &[], caller, None, false);
    assert(result == Err(NotFound)); // checks record_admission_result with check_record_admission in record_admission_boundary
}

pub fn check_token_input(token: &str)
    requires hex_result(vstd::utf8::encode_utf8(token@),64,true), {
    let result = token_input("owner", "owner", Some(token));
    assert(result is None); // checks token_input_result with check_token_input in token_input_boundary
}

pub fn check_edit_revision() {
    let command = Command::Revoke("subject".to_string(), 6);
    let result = edit_revision(&command, 7, 1, false);
    assert(result == Err(Conflict)); // checks edit_revision_result with check_edit_revision in edit_revision_boundary
}

pub fn check_legacy_cached() {
    let result = legacy_cached(60_000_000_001, "cached", Some("cached"));
    assert(!result); // checks legacy_cached_result with check_legacy_cached in legacy_cached_boundary
}

pub fn check_scan_position() {
    let result = scan_position(ScanLane::Discovery, None, Some(-1));
    assert(result == Err(Corrupt)); // checks scan_position_result with check_scan_position in scan_position_boundary
}

pub fn check_scan_write() {
    let result = scan_write(ScanLane::Effect, 7, None);
    assert(result is Ok && result->Ok_0.expected_serial == Some(7i64) && result->Ok_0.next_serial == 8); // checks scan_write_result with check_scan_write in scan_write_boundary
}

pub fn check_stored_links(row: StoredLink)
    requires id_bytes_result(vstd::utf8::encode_utf8(row.metadata.id@), b"dln_"@,true), row.token_sha256@.len() == 0, {
    let result = stored_links(&[row]);
    assert(!result); // checks stored_links_result with check_stored_links in stored_links_boundary
}

pub fn check_stored_comments(row: DocumentComment)
    requires id_bytes_result(vstd::utf8::encode_utf8(row.id@), b"dcm_"@,true), valid_subject_text(row.author_subject@), valid_comment_text(row.body@), {
    let result = stored_comments(&[row], &[]);
    assert(!result); // checks stored_comments_result with check_stored_comments in stored_comments_boundary
}

pub fn check_stored_history(view: DocumentView) {
    let result = stored_history(&view, &[], &[]);
    assert(!result); // checks stored_history_result with check_stored_history in stored_history_boundary
}

pub fn check_commit_action(state: CommitState, uncertain: UncertainCommit, staged: u64) {
    let action = commit_action(state, uncertain, staged);
    let ghost expected = match (state, uncertain) {
        (CommitState::Committed, _) => Ok(CommitAction::Return(staged)),
        (CommitState::Retry, _) => Ok(CommitAction::Retry),
        (CommitState::Unknown, UncertainCommit::Reconcile) => Ok(CommitAction::Reconcile),
        _ => Err(Unavailable),
    };
    assert(action == expected); // checks commit_action_result with check_commit_action in commit_action_boundary
    let confirmed = commit_action(CommitState::Committed, UncertainCommit::Reconcile, 19u64);
    assert(confirmed == Ok(CommitAction::Return(19u64)));
    let unresolved = commit_action(CommitState::Unknown, UncertainCommit::Refuse, 19u64);
    assert(unresolved == Err(Unavailable));
}

pub fn check_authority_replaced(matched: u64) {
    let result = authority_replaced(matched);
    assert(result == if matched == 1 { Ok(()) } else { Err(Conflict) }); // checks authority_replaced_result with check_authority_replaced in authority_replaced_boundary
    let applied = authority_replaced(1);
    assert(applied == Ok(()));
    let lost = authority_replaced(0);
    assert(lost == Err(Conflict));
}

pub fn check_publication_cas(matched: u64) {
    let applied = publication_cas(matched);
    assert(applied == (matched > 0)); // checks publication_cas_result with check_publication_cas in publication_cas_boundary
    let success = publication_cas(1);
    assert(success);
    let refused = publication_cas(0);
    assert(!refused);
}

pub fn check_deletion_slot(documents: u64) {
    let result = deletion_slot(documents);
    assert(result == if documents > 0 { Ok(()) } else { Err(Corrupt) }); // checks deletion_slot_result with check_deletion_slot in deletion_slot_boundary
    let accounted = deletion_slot(1);
    assert(accounted == Ok(()));
    let absent = deletion_slot(0);
    assert(absent == Err(Corrupt));
}

pub fn check_enable_generations(enabled: bool, stored: Result<bool, DocumentError>) {
    let result = enable_generations(enabled, stored);
    let ghost expected = match (enabled, stored) {
        (false, _) | (true, Ok(true)) => Ok(false),
        (true, Ok(false)) => Ok(true),
        (true, Err(error)) => Err(error),
    };
    assert(result == expected); // checks enable_generations_result with check_enable_generations in enable_generations_boundary
    let enable = enable_generations(true, Ok(false));
    assert(enable == Ok(true));
    let refused = enable_generations(true, Err(Corrupt));
    assert(refused == Err(Corrupt));
}

pub fn check_settlement_binding(current: SettlementBinding, claim: SettlementBinding) {
    let result = settlement_binding(current, claim);
    let ghost match_fields = current.activation@ == claim.activation@ && current.inventory@ == claim.inventory@
        && current.namespace@ == claim.namespace@ && current.bound_at_millis == claim.bound_at_millis;
    assert(result == if match_fields { Ok(()) } else { Err(Conflict) }); // checks settlement_binding_result with check_settlement_binding in settlement_binding_boundary
    let original = SettlementBinding { activation: "activation", inventory: "inventory", namespace: "original", bound_at_millis: 42 };
    let different = SettlementBinding { namespace: "different", ..original };
    let exact = settlement_binding(original, original);
    assert(exact == Ok(()));
    let refused = settlement_binding(original, different);
    assert(refused == Err(Conflict));
}

pub fn check_document_debit(planned: i64, removed: Option<u64>) {
    let result = document_debit(planned, removed);
    let ghost valid = if planned == 1 { removed == Some(1u64) } else { removed is None };
    assert(result == if valid { Ok(()) } else { Err(Corrupt) }); // checks document_debit_result with check_document_debit in document_debit_boundary
    let exact = document_debit(1, Some(1));
    assert(exact == Ok(()));
    let missing = document_debit(1, Some(0));
    assert(missing == Err(Corrupt));
}

pub fn check_tombstone_snapshot(prior: TombstoneSnapshot, observed: TombstoneSnapshot)
    requires prior.id@ == observed.id@,
        prior.owner_hash@ == observed.owner_hash@,
        prior.expected_revision == observed.expected_revision,
        prior.deleted_revision == observed.deleted_revision,
        prior.deleted_at@ == observed.deleted_at@,
{
    let same = tombstone_snapshot(prior, Some(prior));
    assert(same is Ok);
    let missing = tombstone_snapshot(prior, None);
    assert(missing == Err(Unavailable));
    let comparison = tombstone_snapshot(prior, Some(observed));
    assert((comparison is Ok) == (prior.request_hash@ == observed.request_hash@)); // checks tombstone_snapshot_result with check_tombstone_snapshot in tombstone_snapshot_boundary
}

pub fn check_confirm_deletion_marker(prior: TombstoneSnapshot) {
    let checked = tombstone_snapshot(prior, Some(prior)).unwrap();
    let absent = confirm_deletion_marker(checked, false);
    assert(absent == Err(Unavailable)); // checks confirm_deletion_marker_result with check_confirm_deletion_marker in confirm_deletion_marker_boundary
    let checked = tombstone_snapshot(prior, Some(prior)).unwrap();
    let exists = confirm_deletion_marker(checked, true);
    assert(exists == Ok(true));
}

pub fn check_credential_replay(status: u16) {
    let first = credential_replay(CredentialReplay::Available, status);
    assert((status == 401 ==> first == Some(CredentialReplay::Used)) && (status != 401 ==> first is None));
    let replay = credential_replay(CredentialReplay::Used, 401);
    assert(replay is None); // checks credential_replay_result with check_credential_replay in credential_replay_boundary
}

pub fn check_native_list_action(status: u16) {
    let action = native_list_action(status);
    assert((action is BucketFallback) == (status == 400)); // checks native_list_action_result with check_native_list_action in native_list_action_boundary
    let native = native_list_action(200);
    assert(native is Decode);
    let refused = native_list_action(404);
    assert(refused is Refuse);
}

pub fn check_stored_owner_title(owner: &DocumentView, reader: &DocumentView, title: &str, other: &str)
    requires owner.access is Owner, reader.access is Read, title@ != other@,
{
    let valid = stored_owner_title(owner, title, title);
    assert(valid);
    let wrong_title = stored_owner_title(owner, title, other);
    assert(!wrong_title);
    let wrong_access = stored_owner_title(reader, title, title);
    assert(!wrong_access); // checks stored_owner_title_result with check_stored_owner_title in stored_owner_title_boundary
}

pub fn check_receipt_write(key: String, fingerprint: String, outcome: DocumentMutation)
    requires key@ != fingerprint@,
{
    let ghost expected_key = key@;
    let ghost expected_fingerprint = fingerprint@;
    let ghost expected_outcome = outcome;
    let (written_key, receipt) = receipt_write(key, fingerprint, outcome);
    assert(written_key@ == expected_key && receipt.fingerprint@ == expected_fingerprint && receipt.outcome == expected_outcome); // checks receipt_write_result with check_receipt_write in receipt_write_boundary
}

pub fn check_update_title(update: &UpdateDocument, lowercase: String, mut title: String, mut search: String) {
    let ghost original_title = title@;
    let ghost original_search = search@;
    let ghost normalized = lowercase@;
    update_title(update, lowercase, &mut title, &mut search);
    let ghost original_kept = title@ == original_title && search@ == original_search;
    assert(match update.title { Some(requested) => title@ == requested@ && search@ == normalized, None => original_kept }); // checks update_title_result with check_update_title in update_title_boundary
}

pub fn check_revision_page(first: StoredRevision, second: StoredRevision, third: StoredRevision)
    requires first.metadata.revision == 2, second.metadata.revision == 4, third.metadata.revision == 5,
{
    let ghost expected = second.metadata;
    let mut rows = Vec::new();
    rows.push(first);
    rows.push(second);
    rows.push(third);
    let (items, next) = revision_page(rows, 2, 1);
    proof { reveal_with_fuel(cma_documents::rules::visible_revisions, 5); }
    assert(items@ == seq![expected] && next == Some(4)); // checks revision_page_result with check_revision_page in revision_page_boundary
}

pub fn check_comment_page(first: DocumentComment, second: DocumentComment)
    requires first.id@ != second.id@,
{
    let ghost expected = first;
    let mut rows = Vec::new();
    rows.push(first);
    rows.push(second);
    let (items, next) = comment_page(rows, None, 1);
    proof { reveal_with_fuel(cma_documents::rules::visible_comments, 4); }
    assert(items@ == seq![expected] && next is Some && next->Some_0@ == expected.id@); // checks comment_page_result with check_comment_page in comment_page_boundary
}

pub fn check_uses_source_transaction(write: &DocumentSourceWrite) {
    let enabled = uses_source_transaction(true, write);
    assert(enabled);
    let disabled = uses_source_transaction(false, write);
    assert(disabled == (write.fence is Some)); // checks uses_source_transaction_result with check_uses_source_transaction in uses_source_transaction_boundary
}

pub fn check_require_delete_transaction() {
    let enabled = require_delete_transaction(true);
    assert(enabled == Ok(()));
    let disabled = require_delete_transaction(false);
    assert(disabled == Err(Unavailable)); // checks require_delete_transaction_result with check_require_delete_transaction in require_delete_transaction_boundary
}

pub fn check_deletion_audit_identity(audit: &DocumentView, owner_hash: &str, original: &str)
    requires owner_hash@ != original@,
{
    let same = deletion_audit_identity(audit, owner_hash, audit.id.as_str(), owner_hash, audit.revision);
    assert(same == Ok(()));
    let foreign = deletion_audit_identity(audit, owner_hash, audit.id.as_str(), original, audit.revision);
    assert(foreign == Err(Corrupt)); // checks deletion_audit_identity_result with check_deletion_audit_identity in deletion_audit_identity_boundary
}

pub fn check_reclaim_document_plan(
    source: &DocumentSourceReservation,
    owner: String,
    unrelated: String,
)
    requires owner@ == source.owner_hash@, unrelated@ != source.owner_hash@,
{
    let live = reclaim_document_plan(source, ReclaimDocument::Live { row: 7u64, owner_hash: owner });
    assert(live == Ok(ReclaimDocumentPlan::Return(Some(7u64))));
    let foreign = reclaim_document_plan::<u64>(source, ReclaimDocument::Audit { owner_hash: unrelated });
    assert(foreign == Err(Corrupt)); // checks reclaim_document_plan_result with check_reclaim_document_plan in reclaim_document_plan_boundary
}

pub fn check_require_reclaim_terminal() {
    let accepted = require_reclaim_terminal(true);
    let refused = require_reclaim_terminal(false);
    assert(accepted == Ok(()) && refused == Err(Corrupt)); // checks require_reclaim_terminal_result with check_require_reclaim_terminal in require_reclaim_terminal_boundary
}

pub fn check_upload_source_admission(source: &DocumentSourceReservation, bytes: &[u8])
    requires checked_source_result(*source, Ok(())),
{
    let result = upload_source_admission(source, bytes);
    assert(result == if bytes@.len() == source.bytes { Ok(()) } else { Err(Invalid) }); // checks upload_source_admission_result with check_upload_source_admission in upload_source_admission_boundary
}

pub fn check_transport_retry_available(enabled: bool, retryable: bool, attempt: usize, limit: usize) {
    let action = transport_retry_available(enabled, retryable, attempt, limit);
    assert(action ==> enabled && retryable && attempt as int + 1 < limit as int); // checks transport_retry_available_result with check_transport_retry_available in transport_retry_available_boundary
    let first = transport_retry_available(true, true, 0, 2);
    let last = transport_retry_available(true, true, 1, 2);
    assert(first && !last);
}

pub fn check_transport_retry_budget() {
    let exact = transport_retry_budget(3_000_000_000);
    let short = transport_retry_budget(2_999_999_999);
    assert(exact && !short); // checks transport_retry_budget_result with check_transport_retry_budget in transport_retry_budget_boundary
}

pub fn check_storage_write_access() {
    let write = storage_write_access(false);
    let read = storage_write_access(true);
    assert(write == Ok(()) && read == Err(Invalid)); // checks storage_write_access_result with check_storage_write_access in storage_write_access_boundary
}

pub fn check_charge_parts() {
    let exact = charge_parts([Some("object"), Some("owner"), Some("document"), Some("digest"), None]);
    let trailing = charge_parts([Some("object"), Some("owner"), Some("document"), Some("digest"), Some("")]);
    let wrong_kind = charge_parts([Some("owner"), Some("owner"), Some("document"), Some("digest"), None]);
    assert(exact == Ok(("owner", "document", "digest")) && trailing == Err(Corrupt) && wrong_kind == Err(Corrupt)); // checks charge_parts_result with check_charge_parts in charge_parts_boundary
}

pub fn check_charge_row() {
    let exact = charge_row(true);
    let wrong = charge_row(false);
    assert(exact == Ok(()) && wrong == Err(Corrupt)); // checks charge_row_result with check_charge_row in charge_row_boundary
}

pub fn check_creation_admission() {
    let admitted = creation_admission(false);
    let deleted = creation_admission(true);
    assert(admitted == Ok(()) && deleted == Err(NotFound)); // checks creation_admission_result with check_creation_admission in creation_admission_boundary
}

pub fn check_creation_inserted() {
    let committed = creation_inserted(true, 8u64);
    let lost = creation_inserted(false, 8u64);
    assert(committed == Some(8u64) && lost == None); // checks creation_inserted_result with check_creation_inserted in creation_inserted_boundary
}

pub fn check_creation_readback() {
    let winner = creation_readback(Some(9u64));
    let missing = creation_readback(None::<u64>);
    assert(winner == Ok(9u64) && missing == Err(Unavailable)); // checks creation_readback_result with check_creation_readback in creation_readback_boundary
}

pub fn check_document_insert() {
    let success = document_insert(Ok(()));
    let duplicate = document_insert(Err(Some(11_000)));
    let other = document_insert(Err(Some(11_001)));
    let untyped = document_insert(Err(None));
    assert(success == Ok(true) && duplicate == Ok(false) && other == Err(Unavailable) && untyped == Err(Unavailable)); // checks document_insert_result with check_document_insert in document_insert_boundary
}

pub fn check_document_replace() {
    let none = document_replace(0);
    let one = document_replace(1);
    let two = document_replace(2);
    assert(none == false && one == true && two == false); // checks document_replace_result with check_document_replace in document_replace_boundary
}

pub fn check_transaction_insert_miss() {
    let clean = transaction_insert_miss(true, false);
    let uncertain = transaction_insert_miss(true, true);
    let other = transaction_insert_miss(false, false);
    assert(clean == true && uncertain == false && other == false); // checks transaction_insert_miss_result with check_transaction_insert_miss in transaction_insert_miss_boundary
}

pub fn check_quota_tombstone() {
    let exact = quota_tombstone("one", "owner", "one", "owner");
    let wrong_id = quota_tombstone("one", "owner", "two", "owner");
    let foreign = quota_tombstone("one", "foreign", "one", "owner");
    assert(exact == Ok(()) && wrong_id == Err(NotFound) && foreign == Err(NotFound)); // checks quota_tombstone_result with check_quota_tombstone in quota_tombstone_boundary
}

pub fn check_deletion_writer() {
    let owner = deletion_writer("owner", "owner");
    let foreign = deletion_writer("owner", "other");
    assert(owner == Ok(()) && foreign == Err(Corrupt)); // checks deletion_writer_result with check_deletion_writer in deletion_writer_boundary
}

pub fn check_deletion_revision_bound() {
    let last = deletion_revision_bound(i64::MAX as u64);
    let overflow = deletion_revision_bound((i64::MAX as u64) + 1);
    assert(last == Ok(()) && overflow == Err(Capacity)); // checks deletion_revision_bound_result with check_deletion_revision_bound in deletion_revision_bound_boundary
}

pub fn check_quota_tombstone_owner() {
    let owner = quota_tombstone_owner("owner", "owner");
    let foreign = quota_tombstone_owner("owner", "other");
    assert(owner == Ok(()) && foreign == Err(NotFound)); // checks quota_tombstone_owner_result with check_quota_tombstone_owner in quota_tombstone_owner_boundary
}

pub fn check_deletion_obligation() {
    let exact = deletion_obligation(true);
    let missing = deletion_obligation(false);
    assert(exact == Ok(()) && missing == Err(Unavailable)); // checks deletion_obligation_result with check_deletion_obligation in deletion_obligation_boundary
}

pub fn check_reclaim_slot_state() {
    use cma_documents::document_artifacts::DocumentReclaimState;
    let released = reclaim_slot_state(Ok(false));
    let pending = reclaim_slot_state(Ok(true));
    let bad = reclaim_slot_state(Err(Corrupt));
    assert(released == Ok(DocumentReclaimState::Released) && pending == Ok(DocumentReclaimState::Pending) && bad == Err(Corrupt)); // checks reclaim_slot_state_result with check_reclaim_slot_state in reclaim_slot_state_boundary
}

pub fn check_manifest_length() {
    let result_0 = manifest_length(33_554_432);
    let result_1 = manifest_length(33_554_433);
    assert(result_0 == Ok(()) && result_1 == Err(Capacity)); // checks manifest_length_result with check_manifest_length in manifest_length_boundary
}

pub fn check_manifest_admission() {
    let id = [48, 48, 48, 48, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 45, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48];
    assert(hex_prefix(id@.subrange(0,8), 8));
    assert(hex_prefix(id@.subrange(9,13), 4));
    assert(hex_prefix(id@.subrange(14,18), 4));
    assert(hex_prefix(id@.subrange(19,23), 4));
    assert(hex_prefix(id@.subrange(24,36), 12));
    let result_0 = manifest_admission(1, true, true, &id, 100_000);
    let result_1 = manifest_admission(1, true, false, &id, 100_000);
    assert(result_0 == Ok(()) && result_1 == Err(Invalid)); // checks manifest_admission_result with check_manifest_admission in manifest_admission_boundary
}

pub fn check_baseline_scan() {
    let result_0 = baseline_scan(100_000);
    let result_1 = baseline_scan(100_001);
    assert(result_0 == Ok(()) && result_1 == Err(Capacity)); // checks baseline_scan_result with check_baseline_scan in baseline_scan_boundary
}

pub fn check_baseline_duplicate() {
    let result_0 = baseline_duplicate(false);
    let result_1 = baseline_duplicate(true);
    assert(result_0 == Ok(()) && result_1 == Err(Invalid)); // checks baseline_duplicate_result with check_baseline_duplicate in baseline_duplicate_boundary
}

pub fn check_baseline_reference_identity() {
    let result_0 = baseline_reference_identity("owner","doc",Some("owner"),Some("doc"));
    let result_1 = baseline_reference_identity("owner","doc",Some("other"),Some("doc"));
    assert(result_0 == Ok(()) && result_1 == Err(Corrupt)); // checks baseline_reference_identity_result with check_baseline_reference_identity in baseline_reference_identity_boundary
}

pub fn check_inventory_binding() {
    let result_0 = inventory_binding(Ok(Some("same")), "same");
    let result_1 = inventory_binding(Ok(Some("other")), "same");
    let result_2 = inventory_binding(Err(Corrupt), "same");
    assert(result_0 == Ok(()) && result_1 == Err(Conflict) && result_2 == Err(Corrupt)); // checks inventory_binding_result with check_inventory_binding in inventory_binding_boundary
}

pub fn check_baseline_resume() {
    let result_0 = baseline_resume(Some(44), 44);
    let result_1 = baseline_resume(Some(45), 44);
    let result_2 = baseline_resume(None, 44);
    assert(result_0 == Ok(44) && result_1 == Err(Corrupt) && result_2 == Ok(0)); // checks baseline_resume_result with check_baseline_resume in baseline_resume_boundary
}

pub fn check_baseline_checkpoint() {
    let result_0 = baseline_checkpoint(32, 97);
    let result_1 = baseline_checkpoint(97, 97);
    let result_2 = baseline_checkpoint(31, 97);
    assert(result_0 == true && result_1 == true && result_2 == false); // checks baseline_checkpoint_result with check_baseline_checkpoint in baseline_checkpoint_boundary
}

pub fn check_baseline_row_count() {
    let result_0 = baseline_row_count(45, 44);
    let result_1 = baseline_row_count(46, 44);
    assert(result_0 == Ok(()) && result_1 == Err(Corrupt)); // checks baseline_row_count_result with check_baseline_row_count in baseline_row_count_boundary
}

pub fn check_baseline_activation_write() {
    let result_0 = baseline_activation_write(1);
    let result_1 = baseline_activation_write(2);
    assert(result_0 == Ok(()) && result_1 == Err(Conflict)); // checks baseline_activation_write_result with check_baseline_activation_write in baseline_activation_write_boundary
}

pub fn check_baseline_owner_delta() {
    let added = baseline_owner_delta([3, 7, 11], 5, true);
    let repeat = baseline_owner_delta([3, 7, 11], 5, false);
    let overflow = baseline_owner_delta([3, u64::MAX, 1], 1, false);
    assert(added is Ok && added->Ok_0@ == seq![4u64, 12, 12] && repeat is Ok && repeat->Ok_0@ == seq![3u64, 12, 12] && overflow == Err(Capacity)); // checks baseline_owner_delta_result with check_baseline_owner_delta in baseline_owner_delta_boundary
}

pub fn check_baseline_history() {
    let exact = baseline_history(Some(1), 256);
    let oversized = baseline_history(Some(1), 257);
    let foreign = baseline_history(Some(2), 1);
    assert(exact == Ok(()) && oversized == Err(Corrupt) && foreign == Err(Corrupt)); // checks baseline_history_result with check_baseline_history in baseline_history_boundary
}

pub fn check_baseline_source(source: &DocumentSourceReservation, observed: &DocumentSourceReservation)
    requires source.bytes != observed.bytes,
{
    let exact = baseline_source(source, Some("key"), "key", Some(source));
    let mismatched = baseline_source(source, Some("key"), "key", Some(observed));
    let miskeyed = baseline_source(source, Some("other"), "key", Some(source));
    assert(exact == Ok(()) && mismatched == Err(Corrupt) && miskeyed == Err(Corrupt)); // checks baseline_source_result with check_baseline_source in baseline_source_boundary
}

pub fn check_inventory_install() {
    let result_0 = inventory_install(true, true);
    let result_1 = inventory_install(false, false);
    let result_2 = inventory_install(false, true);
    assert(result_0 == InventoryInstall::Ready && result_1 == InventoryInstall::ValidateOnly && result_2 == InventoryInstall::Install); // checks inventory_install_result with check_inventory_install in inventory_install_boundary
}

pub fn check_baseline_empty_ledger() {
    let result_0 = baseline_empty_ledger(false);
    let result_1 = baseline_empty_ledger(true);
    assert(result_0 == Ok(()) && result_1 == Err(Corrupt)); // checks baseline_empty_ledger_result with check_baseline_empty_ledger in baseline_empty_ledger_boundary
}

pub fn check_baseline_activation_phase() {
    let result_0 = baseline_activation_phase(Some("ready"));
    let result_1 = baseline_activation_phase(Some("preparing"));
    let result_2 = baseline_activation_phase(Some("installed"));
    assert(result_0 == true && result_1 == true && result_2 == false); // checks baseline_activation_phase_result with check_baseline_activation_phase in baseline_activation_phase_boundary
}

pub fn check_baseline_reference_required() {
    let live = baseline_reference_required(Ok(false));
    let deleted = baseline_reference_required(Ok(true));
    let corrupt = baseline_reference_required(Err(Corrupt));
    assert(live == Ok(true) && deleted == Ok(false) && corrupt == Err(Corrupt)); // checks baseline_reference_required_result with check_baseline_reference_required in baseline_reference_required_boundary
}

pub fn check_baseline_activation_identity() {
    let ready = baseline_activation_identity(Some("current"), Some("ready"), "current");
    let foreign = baseline_activation_identity(Some("foreign"), Some("ready"), "current");
    let phase = baseline_activation_identity(Some("current"), Some("unknown"), "current");
    assert(ready == Ok(()) && foreign == Err(Conflict) && phase == Err(Conflict)); // checks baseline_activation_identity_result with check_baseline_activation_identity in baseline_activation_identity_boundary
}

pub fn check_baseline_row_readback() {
    let retained = baseline_row_readback(true);
    let missing = baseline_row_readback(false);
    assert(retained == Ok(()) && missing == Err(Corrupt)); // checks baseline_row_readback_result with check_baseline_row_readback in baseline_row_readback_boundary
}

pub fn check_baseline_cli_status() {
    let absent = baseline_cli_status(None, true);
    let preparing = baseline_cli_status(Some((Some("preparing"), None, Some(86))), false);
    let unknown = baseline_cli_status(Some((Some("rebuilding"), None, None)), false);
    let ghost matched = match preparing {
        Ok(BaselineCliStatus::Prepared { phase, dry_run, installed_rows, baseline_rows }) => {
            phase@ == "preparing"@ && !dry_run && installed_rows == 0 && baseline_rows == 86
        }
        _ => false,
    };
    assert(absent == Ok(BaselineCliStatus::Unprepared { dry_run: true }) && matched && unknown is Err && unknown->Err_0@ == "unsupported quota phase"@); // checks baseline_cli_status_result with check_baseline_cli_status in baseline_cli_status_boundary
}

pub fn check_bind_activation() {
    let requested = NamespaceBinding { activation: "a", inventory: "i", namespace: "n" };
    let result_0 = bind_activation(true, Some("a"), Some("i"), requested);
    let refused = NamespaceBinding { activation: "a", inventory: "i", namespace: "n" };
    let result_1 = bind_activation(true, Some("a"), Some("j"), refused);
    assert(result_0 is Ok && result_0->Ok_0.activation@ == "a"@ && result_0->Ok_0.inventory@ == "i"@ && result_0->Ok_0.namespace@ == "n"@ && result_1 == Err(Conflict)); // checks bind_activation_result with check_bind_activation in bind_activation_boundary
}

pub fn check_binding_readback() {
    let result_0 = binding_readback("a","i","a","i",Ok(true));
    let result_1 = binding_readback("a","j","a","i",Err(Corrupt));
    let result_2 = binding_readback("a","i","a","i",Ok(false));
    assert(result_0 == Ok(()) && result_1 == Err(Conflict) && result_2 == Err(Conflict)); // checks binding_readback_result with check_binding_readback in binding_readback_boundary
}

pub fn check_verify_binding() {
    let result_0 = verify_binding(false,true,true);
    let result_1 = verify_binding(true,false,false);
    let result_2 = verify_binding(false,true,false);
    assert(result_0 == Ok(true) && result_1 == Err(Unavailable) && result_2 == Ok(false)); // checks verify_binding_result with check_verify_binding in verify_binding_boundary
}

pub fn check_reclamation_readiness() {
    let result_0 = reclamation_readiness(true,Ok(true));
    let result_1 = reclamation_readiness(false,Err(Corrupt));
    let result_2 = reclamation_readiness(true,Err(Corrupt));
    assert(result_0 == Ok(true) && result_1 == Ok(false) && result_2 == Err(Corrupt)); // checks reclamation_readiness_result with check_reclamation_readiness in reclamation_readiness_boundary
}

pub fn check_require_generations() {
    let result_0 = require_generations(true);
    let result_1 = require_generations(false);
    assert(result_0 == Ok(()) && result_1 == Err(Unavailable)); // checks require_generations_result with check_require_generations in require_generations_boundary
}

pub fn check_reclamation_entry() {
    let result_0 = reclamation_entry(Some(Corrupt), Some(3u64));
    let result_1 = reclamation_entry(None, Some(3u64));
    assert(result_0 == Err(Corrupt) && result_1 == Ok(Some(3u64))); // checks reclamation_entry_result with check_reclamation_entry in reclamation_entry_boundary
}

pub fn check_reclamation_step() {
    let result_0 = reclamation_step(1u64, Ok(()));
    let result_1 = reclamation_step(2u64, Err(Corrupt));
    assert(result_0 == ReclamationStep::Resolve(1u64) && result_1 == ReclamationStep::Repair(2u64, Corrupt)); // checks reclamation_step_result with check_reclamation_step in reclamation_step_boundary
}

pub fn check_reclamation_last() {
    let result_0 = reclamation_last(&[3u64, 7u64]);
    let result_1 = reclamation_last::<u64>(&[]);
    assert(result_0 == Some(&7u64) && result_1 == None); // checks reclamation_last_result with check_reclamation_last in reclamation_last_boundary
}

pub fn check_reclamation_delete() {
    let result_0 = reclamation_delete::<u64, u64>(Ok(3u64));
    let result_1 = reclamation_delete::<u64, u64>(Err((Unavailable, Some(4u64))));
    let result_2 = reclamation_delete::<u64, u64>(Err((Corrupt, None)));
    assert(result_0 == ReclamationDelete::Settle(3u64) && result_1 == (ReclamationDelete::Defer { reason: Unavailable, delay: Some(4u64) }) && result_2 == (ReclamationDelete::Defer { reason: Corrupt, delay: None })); // checks reclamation_delete_result with check_reclamation_delete in reclamation_delete_boundary
}

pub fn check_reclamation_effect_progress() {
    let stop = reclamation_effect_progress(7u64, Ok(()), true);
    let more = reclamation_effect_progress(7u64, Ok(()), false);
    let failed = reclamation_effect_progress(7u64, Err(Unavailable), false);
    assert(stop == Ok((7u64, false)) && more == Ok((7u64, true)) && failed == Err(Unavailable)); // checks reclamation_effect_progress_result with check_reclamation_effect_progress in reclamation_effect_progress_boundary
}

pub fn check_indexed_listing() {
    let owned = indexed_listing(Some("owned"));
    let shared = indexed_listing(Some("shared"));
    let all = indexed_listing(None);
    assert(owned is Owned && shared is SharedExcludingOwner && all is OwnedOrShared); // checks indexed_listing_result with check_indexed_listing in indexed_listing_boundary
}

pub fn check_listing_search() {
    proof {
        reveal_strlit(" a.* ");
        reveal_strlit("");
    }
    let literal = listing_search(Some(" a.* "));
    let empty = listing_search(Some(""));
    assert(literal is Some && literal->Some_0@ == " a.* "@ && empty is None); // checks listing_search_result with check_listing_search in listing_search_boundary
}

pub fn check_indexed_listing_identity(listing: &DocumentView)
    requires listing.revision == 2, listing.owner_subject@ == "owner"@,
{
    let admitted = indexed_listing_identity(Some(1), Some(listing.id.as_str()), Some("owner"), Some(2), listing);
    let foreign = indexed_listing_identity(Some(1), Some(listing.id.as_str()), Some("other"), Some(2), listing);
    assert(admitted == Ok(()) && foreign == Err(Corrupt)); // checks indexed_listing_identity_result with check_indexed_listing_identity in indexed_listing_identity_boundary
}

pub fn check_indexed_listing_query(query: &cma_documents::document_artifacts::DocumentQuery)
    requires query.limit == Some(9),
        query.cursor is Some, query.cursor->Some_0@ == "cursor"@,
        query.q is Some, query.q->Some_0@ == "literal.*"@,
{
    proof { reveal_strlit("literal.*"); }
    let result = indexed_listing_query("viewer", query);
    assert(result.subject@ == "viewer"@ && result.fetch == 10 && result.strictly_after is Some && result.strictly_after->Some_0@ == "cursor"@ && result.search is Some && result.search->Some_0@ == "literal.*"@); // checks indexed_listing_query_result with check_indexed_listing_query in indexed_listing_query_boundary
}

pub fn check_storage_scope() {
    let result_0 = storage_scope(true);
    let result_1 = storage_scope(false);
    assert(result_0@ == "proxy object:read object:download"@ && result_1@ == "proxy object:create object:read object:download"@); // checks storage_scope_result with check_storage_scope in storage_scope_boundary
}

pub fn check_storage_retry_status() {
    let result_0 = storage_retry_status(502);
    let result_1 = storage_retry_status(504);
    let result_2 = storage_retry_status(505);
    let result_3 = storage_retry_status(403);
    assert(result_0 == true && result_1 == true && result_2 == false && result_3 == false); // checks storage_retry_status_result with check_storage_retry_status in storage_retry_status_boundary
}

pub fn check_storage_retry_transport() {
    let result_0 = storage_retry_transport(false,false,false,true);
    let result_1 = storage_retry_transport(false,false,false,false);
    assert(result_0 == true && result_1 == false); // checks storage_retry_transport_result with check_storage_retry_transport in storage_retry_transport_boundary
}

pub fn check_storage_get_jitter() {
    let result_0 = storage_get_jitter(200);
    let result_1 = storage_get_jitter(201);
    assert(result_0 == 300 && result_1 == 100); // checks storage_get_jitter_result with check_storage_get_jitter in storage_get_jitter_boundary
}

pub fn check_storage_announced_length() {
    let result_0 = storage_announced_length(None, 5);
    let result_1 = storage_announced_length(Some(5), 5);
    let result_2 = storage_announced_length(Some(6), 5);
    assert(result_0 == Ok(()) && result_1 == Ok(()) && result_2 == Err(Corrupt)); // checks storage_announced_length_result with check_storage_announced_length in storage_announced_length_boundary
}

pub fn check_maintenance_admission() {
    let result_0 = maintenance_admission(false, false);
    let result_1 = maintenance_admission(true, false);
    let result_2 = maintenance_admission(true, true);
    assert(result_0 == Err(Unavailable) && result_1 == Err(Invalid) && result_2 == Ok(())); // checks maintenance_admission_result with check_maintenance_admission in maintenance_admission_boundary
}

pub fn check_token_next_generation() {
    let result_0 = token_next_generation(5);
    let result_1 = token_next_generation(u64::MAX);
    assert(result_0 == Ok(6) && result_1 == Err(Unavailable)); // checks token_next_generation_result with check_token_next_generation in token_next_generation_boundary
}

pub fn check_token_failed_refresh() {
    let result_0 = token_failed_refresh(0);
    let result_1 = token_failed_refresh(3);
    let result_2 = token_failed_refresh(4);
    let result_3 = token_failed_refresh(u32::MAX);
    assert(result_0 == (1, 2) && result_1 == (4, 16) && result_2 == (5, 30) && result_3 == (5, 30)); // checks token_failed_refresh_result with check_token_failed_refresh in token_failed_refresh_boundary
}

pub fn check_upload_digest_suffix() {
    let exact = [b'/', b'a', b'.', b'm', b'd'];
    let wrong_digest = [b'/', b'b', b'.', b'm', b'd'];
    let wrong_slash = [b'-', b'a', b'.', b'm', b'd'];
    let digest = [b'a'];
    proof {
        assert(exact@.subrange(1, 2) =~= digest@);
        assert(wrong_digest@[1] != digest@[0]);
    }
    let valid = upload_digest_suffix(&exact, &digest);
    let wrong = upload_digest_suffix(&wrong_digest, &digest);
    let slash = upload_digest_suffix(&wrong_slash, &digest);
    assert(valid && !wrong && !slash); // checks upload_digest_suffix_result with check_upload_digest_suffix in upload_digest_suffix_boundary
}

pub fn check_object_route() {
    let download = object_route(None);
    let original = object_route(Some((1, true)));
    let successor = object_route(Some((2, false)));
    assert(download == ObjectRoute::Download && original == (ObjectRoute::Upload { fenced: true, generation: 1, recreate: false }) && successor == (ObjectRoute::Upload { fenced: false, generation: 2, recreate: true })); // checks object_route_result with check_object_route in object_route_boundary
}

pub fn check_token_refresh_outcome() {
    let updated = token_refresh_outcome(Ok(17u64), 9, 3);
    let overflow = token_refresh_outcome(Ok(17u64), u64::MAX, 4);
    let failed = token_refresh_outcome::<u64>(Err(Corrupt), 9, 0);
    assert(updated == (TokenRefresh::Replace { value: 17u64, generation: 10, failures: 0 }) && overflow == (TokenRefresh::Keep { error: Unavailable, failures: 5, delay_seconds: 30 }) && failed == (TokenRefresh::Keep { error: Corrupt, failures: 1, delay_seconds: 2 })); // checks token_refresh_outcome_result with check_token_refresh_outcome in token_refresh_outcome_boundary
}

pub fn check_quota_cli_requested(prefix: &str)
    requires vstd::utf8::encode_utf8(prefix@) == b"--document-quota-"@,
{
    let matched = quota_cli_requested(Some(prefix));
    let partial = quota_cli_requested(Some(""));
    let absent = quota_cli_requested(None);
    proof {
        reveal_strlit("");
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    assert(matched && !partial && !absent); // checks quota_cli_requested_result with check_quota_cli_requested in quota_cli_requested_boundary
}

pub fn check_quota_cli_plan() {
    let install = quota_cli_plan(&["--document-quota-install", "manifest", "--dry-run"]);
    let bind = quota_cli_plan(&["--document-quota-bind-storage", "activation", "inventory", "namespace", "--writers-drained"]);
    let missing_attestation = quota_cli_plan(&["--document-quota-bind-storage", "activation", "inventory", "namespace"]);
    let implicit_install = quota_cli_plan(&["--document-quota-install", "manifest"]);
    let ghost install_exact = match install {
        Ok(QuotaCliPlan { action: QuotaCliAction::Install { path, apply }, dry_run }) =>
            path@ == "manifest"@ && !apply && dry_run,
        _ => false,
    };
    let ghost binding_exact = match bind {
        Ok(QuotaCliPlan { action: QuotaCliAction::Bind { activation, inventory, namespace }, dry_run }) =>
            activation@ == "activation"@ && inventory@ == "inventory"@
            && namespace@ == "namespace"@ && !dry_run,
        _ => false,
    };
    assert(install_exact && binding_exact && missing_attestation is Err && implicit_install is Err); // checks quota_cli_plan_result with check_quota_cli_plan in quota_cli_plan_boundary
}

pub fn check_quota_cli_database() {
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        reveal_strlit(".");
        assert("a"@ =~= seq!['a']);
        assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
        assert(!'a'.is_whitespace());
    }
    let valid = quota_cli_database("a");
    let empty = quota_cli_database("");
    let dot = quota_cli_database(".");
    assert(valid == Ok(()) && empty == Err("invalid database name") && dot == Err("invalid database name")); // checks quota_cli_database_result with check_quota_cli_database in quota_cli_database_boundary
}

pub fn check_quota_cli_collection() {
    let found = quota_cli_collection(&["unrelated".to_string(), "quota".to_string()], "quota");
    let absent = quota_cli_collection(&["quota_copy".to_string()], "quota");
    assert(found == Ok(()) && absent == Err("deploy compatible readers and initialize the quota collection first")); // checks quota_cli_collection_result with check_quota_cli_collection in quota_cli_collection_boundary
}

pub fn check_stored_inventory_binding() {
    let absent = stored_inventory_binding(false, None, "manifest");
    let malformed = stored_inventory_binding(true, None, "manifest");
    let foreign = stored_inventory_binding(true, Some("other"), "manifest");
    assert(absent == Ok(()) && malformed == Err(Corrupt) && foreign == Err(Conflict)); // checks stored_inventory_binding_result with check_stored_inventory_binding in stored_inventory_binding_boundary
}

pub fn check_storage_binding_request(activation: &[u8], inventory: &[u8], namespace: &[u8])
    requires activation_id_result(activation@, true),
        digest_bytes_result(inventory@, true), digest_bytes_result(namespace@, true),
{
    let bound = storage_binding_request(activation, inventory, namespace);
    let missing_namespace = storage_binding_request(activation, inventory, &[]);
    let missing_inventory = storage_binding_request(activation, &[], namespace);
    assert(bound == Ok(()) && missing_namespace == Err(Invalid) && missing_inventory == Err(Invalid)); // checks storage_binding_request_result with check_storage_binding_request in storage_binding_request_boundary
}

pub fn check_storage_upload_admission() {
    let valid = storage_upload_admission(1, 1, None);
    let zero_generation = storage_upload_admission(1, 0, None);
    let oversize = storage_upload_admission(1_048_577, 1, None);
    let wrong_path = storage_upload_admission(1, 1, Some((&[], &[b'a'])));
    assert(valid == Ok(()) && zero_generation == Err(Invalid) && oversize == Err(Invalid) && wrong_path == Err(Invalid)); // checks storage_upload_admission_result with check_storage_upload_admission in storage_upload_admission_boundary
}

pub fn check_maintenance_listing_request(prefix: &[u8])
    requires document_path_result(prefix@, true, true),
{
    let limit = maintenance_listing_request(true, prefix, Some(4096));
    let too_long = maintenance_listing_request(true, prefix, Some(4097));
    let disabled = maintenance_listing_request(false, &[], Some(4097));
    assert(limit == Ok(()) && too_long == Err(Invalid) && disabled == Err(Unavailable)); // checks maintenance_listing_request_result with check_maintenance_listing_request in maintenance_listing_request_boundary
}

pub fn check_fenced_delete_request(key: &[u8])
    requires document_path_result(key@, false, true),
{
    let successor = fenced_delete_request(true, key, 2);
    let original = fenced_delete_request(true, key, 1);
    let disabled = fenced_delete_request(false, &[], 1);
    assert(successor == Ok(()) && original == Err(Invalid) && disabled == Err(Unavailable)); // checks fenced_delete_request_result with check_fenced_delete_request in fenced_delete_request_boundary
}

pub fn check_native_format() {
    let csv = crate::media_rules::native_format("csv");
    let other = crate::media_rules::native_format("txt");
    assert((match csv { Some(crate::media_rules::NativeFormat::Csv) => true, _ => false }) && other is None); // checks native_format_result with check_native_format in recognized_extensions_keep_their_exact_attachment_type
}

pub fn check_media_type() {
    use crate::media_rules::{media_type, NativeFormat};
    let csv = media_type(NativeFormat::Csv);
    assert(csv@ == "text/csv"@); // checks media_type_result with check_media_type in recognized_extensions_keep_their_exact_attachment_type
}

pub fn check_inspect_media() {
    use crate::media_rules::{inspect_media, MediaInspection, NativeFormat};
    let sheet = inspect_media(NativeFormat::Spreadsheet);
    let zip = inspect_media(NativeFormat::Zip);
    assert((match sheet { MediaInspection::Office(value) => value@ == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"@, _ => false, }) && zip is Zip); // checks inspect_media_result with check_inspect_media in only_matching_office_packages_get_the_native_type
}

pub fn check_allowed_media() {
    use crate::media_rules::{allowed_media, NativeFormat};
    let matched = allowed_media(Some(NativeFormat::Csv), "text/csv");
    let foreign = allowed_media(Some(NativeFormat::Csv), "application/json");
    let opaque = allowed_media(None, "application/octet-stream");
    assert(matched && !foreign && opaque); // checks allowed_media_result with check_allowed_media in recognized_extensions_keep_their_exact_attachment_type
}

pub fn check_verified_media() {
    use crate::media_rules::{verified_media, NativeFormat};
    let json = verified_media(Some(NativeFormat::Json), true);
    let failed = verified_media(Some(NativeFormat::Json), false);
    assert(json@ == "application/json"@ && failed@ == "application/octet-stream"@); // checks verified_media_result with check_verified_media in only_matching_office_packages_get_the_native_type
}

pub fn check_archive_magic() {
    use crate::media_rules::archive_magic;
    let empty = archive_magic(b"PK\x05\x06");
    let short = archive_magic(b"PK");
    assert(empty && !short); // checks archive_magic_result with check_archive_magic in recognized_extensions_keep_their_exact_attachment_type
}

pub fn check_declared_office_part() {
    use crate::media_rules::declared_office_part;
    let match_once = declared_office_part(false, b"type", b"type");
    let duplicate = declared_office_part(true, b"type", b"type");
    assert(match_once && !duplicate); // checks declared_office_part_result with check_declared_office_part in only_matching_office_packages_get_the_native_type
}


pub fn check_office_xml_size() {
    use crate::media_rules::office_xml_size;
    let limit = office_xml_size(65_536);
    let too_large = office_xml_size(65_537);
    assert(limit && !too_large); // checks office_xml_size_result with check_office_xml_size in office_metadata_size_checks_the_exact_limit
}

pub fn check_office_element() {
    use crate::media_rules::office_element;
    let relationship = office_element(b"Relationship");
    let declaration = office_element(b"Override");
    let foreign = office_element(b"OverrideExtra");
    assert(relationship is Relationship && declaration is Override && foreign is Other); // checks office_element_result with check_office_element in only_matching_office_packages_get_the_native_type
}

pub fn check_office_part_path(value: &[u8]) {
    use crate::media_rules::office_part_path;
    let path = office_part_path(value);
    let doubled = office_part_path(&[b'/', b'/', b'a'][..]);
    let plain = office_part_path(&[b'a'][..]);
    let ghost retained = if value@.len() > 0 && value@[0] == b'/' {
        value@.subrange(1, value@.len() as int)
    } else {
        value@
    };
    assert(path@ == retained && doubled@ =~= seq![b'/', b'a'] && plain@ =~= seq![b'a']); // checks office_part_path_result with check_office_part_path in only_matching_office_packages_get_the_native_type
}

pub fn check_office_override_entry() {
    use crate::media_rules::office_override_entry;
    let live = office_override_entry(&[b'/', b'a'][..], &[b'a'][..]);
    let suffix = office_override_entry(&[b'/', b'a', b'b'][..], &[b'a'][..]);
    let unrooted = office_override_entry(&[b'a'][..], &[b'a'][..]);
    assert(live && !suffix && !unrooted); // checks office_override_entry_result with check_office_override_entry in only_matching_office_packages_get_the_native_type
}

pub fn check_office_declaration() {
    use crate::media_rules::office_declaration;
    let accepted = office_declaration(None, b"native", b"native");
    let wrong = office_declaration(None, b"other", b"native");
    let repeat = office_declaration(accepted, b"native", b"native");
    assert(accepted is Some && wrong is None && repeat is None); // checks office_declaration_result with check_office_declaration in only_matching_office_packages_get_the_native_type
}

pub fn check_office_manifest() {
    use crate::media_rules::{office_declaration, office_manifest};
    let observed = office_declaration(None, b"native", b"native");
    let accepted = office_manifest(Some(()), observed);
    let unfinished = office_manifest(None, observed);
    let absent = office_manifest(Some(()), None);
    assert(accepted && !unfinished && !absent); // checks office_manifest_result with check_office_manifest in only_matching_office_packages_get_the_native_type
}

pub fn check_office_main_file(observation: Option<bool>) {
    use crate::media_rules::office_main_file;
    let part = office_main_file(observation);
    let missing = office_main_file(None);
    let directory = office_main_file(Some(false));
    let regular = office_main_file(Some(true));
    assert((part is Some) == (observation == Some(true)) && missing is None && directory is None && regular is Some); // checks office_main_file_result with check_office_main_file in only_matching_office_packages_get_the_native_type
}

pub fn check_office_package() {
    use crate::media_rules::{office_main_file, office_package_result_check};
    let member = office_main_file(Some(true));
    let accepted = office_package_result_check(member, Some(true));
    let absent = office_package_result_check(None, Some(true));
    let missing_manifest = office_package_result_check(member, None);
    let foreign = office_package_result_check(member, Some(false));
    assert(accepted && !absent && !missing_manifest && !foreign); // checks office_package_result with check_office_package in only_matching_office_packages_get_the_native_type
}

pub fn check_package_start() {
    use crate::media_rules::{package_start, PackageEvent};
    let exact = package_start(b"Types", b"Types", Some(b"office"), b"office");
    let foreign = package_start(b"TypesExtra", b"Types", Some(b"office2"), b"office");
    let imported = matches!(exact, PackageEvent::Start { package_namespace: true, root_name: true });
    let refused = matches!(foreign, PackageEvent::Start { package_namespace: false, root_name: false });
    assert(imported && refused); // checks package_start_result with check_package_start in office_requires_one_closed_package_root
}

pub fn check_package_step() {
    use crate::media_rules::{package_step, PackageAction, PackageEvent};
    let root = PackageEvent::Start { package_namespace: true, root_name: true };
    let opened = package_step(0, false, root);
    let child = package_step(opened.depth, opened.closed, root);
    let child_end = package_step(child.depth, child.closed, PackageEvent::End);
    let root_end = package_step(child_end.depth, child_end.closed, PackageEvent::End);
    let finish = package_step(root_end.depth, root_end.closed, PackageEvent::Eof);
    let reopened = package_step(root_end.depth, root_end.closed, root);
    let ghost depth = opened.depth == 1 && child.depth == 2 && child_end.depth == 1 && root_end.depth == 0;
    let ghost closed = !child_end.closed && root_end.closed && finish.action == PackageAction::Finish
        && reopened.action == PackageAction::Refuse;
    assert(depth && closed); // checks package_step_result with check_package_step in office_requires_one_closed_package_root
}

pub fn check_office_relation() {
    use crate::media_rules::{office_relation, RelationshipAction};
    let strict = b"http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
    let internal = office_relation(false, strict, None);
    let external_mode = office_relation(false, strict, Some(b"x"));
    let duplicate = office_relation(true, strict, None);
    let ignored = office_relation(true, b"other", Some(b"External"));
    assert(internal == RelationshipAction::ReadTarget && external_mode == RelationshipAction::Refuse && duplicate == RelationshipAction::Refuse && ignored == RelationshipAction::Ignore); // checks office_relation_result with check_office_relation in only_matching_office_packages_get_the_native_type
}

pub fn check_office_target() {
    use crate::media_rules::office_target;
    let name = [b'a'];
    let escape = [b'%'];
    let good = &name[..];
    let bad = &escape[..];
    proof {
        assert(good@ =~= seq![97u8]);
        assert(bad@ =~= seq![37u8]);
        assert forall|i: int| 0 <= i < good@.len() implies !crate::media_rules::uri_byte(#[trigger] good@[i]) by {
            assert(i == 0);
        }
        assert(crate::media_rules::uri_byte(bad@[0]));
    }
    let accepted = office_target(good, true);
    let filesystem_refused = office_target(good, false);
    let escaped = office_target(bad, true);
    assert(accepted && !filesystem_refused && !escaped); // checks office_target_result with check_office_target in only_matching_office_packages_get_the_native_type
}

pub fn check_csv_text() {
    use crate::media_rules::csv_text;
    proof {
        reveal_strlit("");
        reveal_strlit("{}");
        assert(""@.len() == 0);
        assert("{}"@ =~= seq!['{', '}']);
    }
    let plain = csv_text(None, "");
    let json = csv_text(Some(true), "{}");
    let skipped = csv_text(None, "{}");
    assert(plain && !json && !skipped); // checks csv_text_result with check_csv_text in csv_requires_complete_records_and_plain_text
}

pub fn check_csv_first_visible() {
    use crate::media_rules::csv_first_visible;
    let normal = csv_first_visible("  a");
    let marked = csv_first_visible("\u{feff}\u{2003}[");
    let late_bom = csv_first_visible(" \u{feff}{");
    let empty = csv_first_visible("");
    proof {
        reveal_strlit("  a");
        reveal_strlit("\u{feff}\u{2003}[");
        reveal_strlit(" \u{feff}{");
        reveal_strlit("");
        assert("  a"@ =~= seq![' ', ' ', 'a']);
        assert("\u{feff}\u{2003}["@ =~= seq!['\u{feff}', '\u{2003}', '[']);
        assert(" \u{feff}{"@ =~= seq![' ', '\u{feff}', '{']);
    }
    assert(matches!(normal, Some(('a', _))) && matches!(marked, Some(('[', _))) && matches!(late_bom, Some(('\u{feff}', _))) && empty is None); // checks csv_first_visible_result with check_csv_first_visible in csv_requires_complete_records_and_plain_text
}

pub fn check_csv_json_probe() {
    use crate::media_rules::csv_json_probe;
    let object = csv_json_probe("\u{feff}  {}");
    let array = csv_json_probe("\u{2003}[]");
    let xml = csv_json_probe(" <");
    let plain = csv_json_probe(" a");
    proof {
        reveal_strlit("\u{feff}  {}");
        reveal_strlit("\u{2003}[]");
        reveal_strlit(" <");
        reveal_strlit(" a");
        assert("\u{feff}  {}"@ =~= seq!['\u{feff}', ' ', ' ', '{', '}']);
        assert("\u{2003}[]"@ =~= seq!['\u{2003}', '[', ']']);
        assert(" <"@ =~= seq![' ', '<']);
        assert(" a"@ =~= seq![' ', 'a']);
        reveal_with_fuel(vstd::utf8::encode_utf8, 3);
        assert('{' as u32 == 123 && '}' as u32 == 125 && '[' as u32 == 91 && ']' as u32 == 93);
        assert(vstd::utf8::encode_scalar(123) =~= seq![b'{']) by (compute);
        assert(vstd::utf8::encode_scalar(125) =~= seq![b'}']) by (compute);
        assert(vstd::utf8::encode_scalar(91) =~= seq![b'[']) by (compute);
        assert(vstd::utf8::encode_scalar(93) =~= seq![b']']) by (compute);
        assert(vstd::utf8::encode_utf8(seq!['{', '}']) =~= seq![b'{', b'}']);
        assert(vstd::utf8::encode_utf8(seq!['[', ']']) =~= seq![b'[', b']']);
    }
    assert(object is Some && object->Some_0@ == seq![b'{', b'}'] && array is Some && array->Some_0@ == seq![b'[', b']'] && xml is None && plain is None); // checks csv_json_probe_result with check_csv_json_probe in csv_requires_complete_records_and_plain_text
}

pub fn check_csv_records() {
    use crate::media_rules::csv_records;
    let valid = csv_records(true, true);
    let empty = csv_records(false, true);
    let later_error = csv_records(true, false);
    assert(valid && !empty && !later_error); // checks csv_records_result with check_csv_records in csv_requires_complete_records_and_plain_text
}

pub fn check_package_event() {
    use crate::media_rules::{package_event, PackageAction, PackageEvent};
    let element = PackageEvent::Start { package_namespace: true, root_name: true };
    let root = package_event(0, false, element);
    let duplicate = package_event(0, true, element);
    let child = package_event(1, false, element);
    let nested = package_event(2, false, element);
    let truncated = package_event(1, false, PackageEvent::Eof);
    assert(root == PackageAction::Open && duplicate == PackageAction::Refuse && child == PackageAction::Child && nested == PackageAction::Descend && truncated == PackageAction::Refuse); // checks package_event_result with check_package_event in office_requires_one_closed_package_root
}

pub fn check_artifact_id(exact: &str)
    requires {
        let bytes = vstd::utf8::encode_utf8(exact@);
        bytes.len() == 68 && is_prefix(bytes, b"art_"@) && hex_result(bytes.subrange(4,68),64,true)
    },
{
    use crate::deliverable_reference_rules::valid_artifact_id;
    proof { reveal_strlit(""); assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute); }
    let accepted = valid_artifact_id(exact);
    let refused = valid_artifact_id("");
    assert(accepted && !refused); // checks artifact_id_result with check_artifact_id in reference_validation_preserves_exact_boundaries
}

proof fn known_safe_artifact_name(label: &str)
    requires label@ =~= seq!['a'],
    ensures
        vstd::utf8::encode_utf8(label@).len() == 1,
        label@.len() == 1,
        !label@[0].is_whitespace(),
        !label@.last().is_whitespace(),
        label@ != "."@,
        label@ != ".."@,
        !crate::deliverable_reference_rules::reference_name_unsafe(label@, label@.len() as int),
{
    use crate::deliverable_reference_rules::{reference_name_unsafe, unsafe_filename};
    reveal_strlit(".");
    reveal_strlit("..");
    assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
    assert(label@.len() == 1);
    assert(label@[0] == 'a');
    assert(label@ != "."@ && label@ != ".."@);
    assert forall|index: int| 0 <= index < label@.len() implies
        !unsafe_filename(#[trigger] label@[index]) by {
        assert(index == 0);
    };
    assert(!reference_name_unsafe(label@, label@.len() as int));
}

pub fn check_reference_header(sha: &[u8], label: &str)
    requires hex_result(sha@,64,true), label@ =~= seq!['a'],
{
    use crate::deliverable_reference_rules::reference_header;
    proof { known_safe_artifact_name(label); }
    let accepted = reference_header(128, label, sha);
    let refused = reference_header(129, label, sha);
    assert(accepted && !refused); // checks reference_header_result with check_reference_header in reference_validation_preserves_exact_boundaries
}

pub fn check_live_reference() {
    use crate::deliverable_reference_rules::live_reference;
    let accepted = live_reference(true, 1, "x", "x", true, 0, 0);
    let refused = live_reference(true, 0, "x", "x", true, 0, 0);
    let wrong_name = live_reference(true, 1, "x", "y", true, 0, 0);
    assert(accepted && !refused && !wrong_name); // checks live_reference_result with check_live_reference in reference_validation_preserves_exact_boundaries
}

pub fn check_reference_resource() {
    use crate::deliverable_reference_rules::{reference_resource, ReferenceResource};
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("x");
        assert(vstd::utf8::encode_utf8("x"@).len() == 1) by (compute);
    }
    let live = ReferenceResource::LiveFile {
        path: "a",
        path_valid: true,
        media_allowed: true,
        limit: 10,
    };
    let wrong_name = reference_resource(live, "b", "text/plain", 1);
    let wrong_id = reference_resource(ReferenceResource::AgentArtifact { id: "x" }, "a", "text/plain", 1);
    let no_revision = reference_resource(ReferenceResource::Document { id: "doc_00000000000000000000000000000000", revision: 0 }, "a", "text/markdown", 1);
    proof {
        use crate::deliverable_reference_rules::{reference_basename, rendered_file_name_result};
        reveal_strlit("a");
        reveal_strlit("b");
        if exists|start: usize, basename: &str, filename: String|
            #[trigger] reference_basename("a"@, start, basename)
            && #[trigger] rendered_file_name_result(basename, filename)
            && wrong_name == ("b"@ == filename@)
        {
            let (start, basename, filename) = choose|start: usize, basename: &str, filename: String|
                #[trigger] reference_basename("a"@, start, basename)
                && #[trigger] rendered_file_name_result(basename, filename)
                && wrong_name == ("b"@ == filename@);
            single_letter_reference_name(start, basename, filename);
        }
    }
    assert(!wrong_name && !wrong_id && !no_revision); // checks reference_resource_result with check_reference_resource in deliverable_markers_validate_their_actual_resource_fields
}

proof fn single_letter_reference_name(start: usize, basename: &str, filename: String)
    requires
        crate::deliverable_reference_rules::reference_basename("a"@, start, basename),
        crate::deliverable_reference_rules::rendered_file_name_result(basename, filename),
    ensures filename@ == "a"@,
{
    use crate::deliverable_reference_rules::{
        file_name_prefix_result, file_label_text_result,
    };
    use vstd::utf8::{encode_utf8, encode_utf8_decode_utf8, encode_scalar};
    reveal_strlit("a");
    reveal_strlit(".");
    reveal_strlit("..");
    assert("a"@ =~= seq!['a']);
    assert('a' as u32 == 97);
    assert(encode_scalar(97) =~= seq![b'a']) by (compute);
    reveal_with_fuel(encode_utf8, 3);
    assert(encode_utf8("a"@) =~= seq![b'a']);
    assert(start == 0);
    assert(encode_utf8(basename@) =~= encode_utf8("a"@));
    encode_utf8_decode_utf8(basename@);
    encode_utf8_decode_utf8("a"@);
    assert(basename@ == "a"@);
    let prefix = choose|prefix: String| #[trigger] file_name_prefix_result(basename, prefix)
        && file_label_text_result(prefix@, filename@);
    assert(prefix@.len() <= 1);
    assert(encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    if prefix@.len() == 0 {
        assert(prefix@ =~= Seq::<char>::empty());
        assert(false);
    }
    assert(prefix@ =~= "a"@);
    label_trim_has_one_nonblank_range(prefix@, 0, 1, filename@);
    assert("a"@ =~= prefix@.subrange(0, 1));
}

pub fn check_file_basename_start(path: &[u8]) {
    use crate::deliverable_reference_rules::file_basename_start;
    let start = file_basename_start(path);
    let nested_path = &[b'a', b'/', b'b', b'/', b'c'][..];
    let leaf_path = &[b'x'][..];
    let nested = file_basename_start(nested_path);
    let root = file_basename_start(&[]);
    let leaf = file_basename_start(leaf_path);
    proof {
        assert(nested_path@ =~= seq![b'a', b'/', b'b', b'/', b'c']);
        assert(leaf_path@ =~= seq![b'x']);
        assert(nested_path@[3] == b'/');
        assert(nested_path@[4] != b'/');
    }
    let ghost exact = start <= path@.len() && (start > 0 ==> path@[start as int - 1] == b'/')
        && (forall|index: int| start <= index < path@.len() ==> #[trigger] path@[index] != b'/');
    assert(exact && nested == 4 && root == 0 && leaf == 0); // checks file_basename_start_result with check_file_basename_start in deliverable_markers_validate_their_actual_resource_fields
}

pub fn check_artifact_reference(id: &str)
    requires crate::deliverable_reference_rules::artifact_id_result(id, true),
{
    use crate::deliverable_reference_rules::artifact_reference;
    let accepted = artifact_reference(id, "image/webp", 1_048_576);
    let refused = artifact_reference(id, "image/webp", 0);
    assert(accepted && !refused); // checks artifact_reference_result with check_artifact_reference in reference_validation_preserves_exact_boundaries
}

pub fn check_document_reference(id: &[u8])
    requires id_bytes_result(id@, b"doc_"@, true),
{
    use crate::deliverable_reference_rules::document_reference;
    let accepted = document_reference(id, 1, "text/markdown", 1);
    let refused = document_reference(id, 0, "text/markdown", 1);
    assert(accepted && !refused); // checks document_reference_result with check_document_reference in reference_validation_preserves_exact_boundaries
}

pub fn check_marker_length() {
    use crate::deliverable_reference_rules::marker_length;
    let accepted = marker_length(4096);
    let refused = marker_length(4097);
    assert(accepted && !refused); // checks marker_length_result with check_marker_length in reference_validation_preserves_exact_boundaries
}

pub fn check_legacy_media() {
    use crate::deliverable_reference_rules::legacy_media;
    let live = legacy_media(true);
    let other = legacy_media(false);
    assert(live is Some && live->Some_0@ == "application/octet-stream"@ && other is None); // checks legacy_media_result with check_legacy_media in reference_validation_preserves_exact_boundaries
}

pub fn check_file_character() {
    use crate::deliverable_reference_rules::file_character;
    let replaced = file_character('/');
    let preserved = file_character('é');
    assert(replaced == '_' && preserved == 'é'); // checks file_character_result with check_file_character in reference_validation_preserves_exact_boundaries
}

pub fn check_file_name_fits() {
    use crate::deliverable_reference_rules::file_name_fits;
    let accepted = file_name_fits(148, 2);
    let refused = file_name_fits(149, 2);
    assert(accepted && !refused); // checks file_name_fits_result with check_file_name_fits in reference_validation_preserves_exact_boundaries
}

pub fn check_file_name_prefix(value: &str) {
    use crate::deliverable_reference_rules::file_name_prefix;
    let copied = file_name_prefix(value);
    let example = file_name_prefix("a/b");
    proof {
        reveal_strlit("a/b");
        reveal_strlit("a_b");
        assert("a/b"@ =~= seq!['a', '/', 'b']);
        assert("a_b"@ =~= seq!['a', '_', 'b']);
        assert(vstd::utf8::encode_scalar('a' as u32).len() == 1) by (compute);
        assert(vstd::utf8::encode_scalar('b' as u32).len() == 1) by (compute);
        assert(vstd::utf8::encode_scalar('_' as u32).len() == 1) by (compute);
        reveal_with_fuel(vstd::utf8::encode_utf8, 4);
    }
    let ghost limit = vstd::utf8::encode_utf8(copied@).len();
    let ghost count = copied@.len() as int;
    let ghost next = if count >= value@.len() { ' ' } else if value@[count] == '/' || value@[count] == '\\'
        || (value@[count] as u32) < 32 || 127 <= (value@[count] as u32) < 160
    {
        '_'
    } else {
        value@[count]
    };
    let ghost longest = limit <= 150 && count <= value@.len()
        && (count < value@.len() ==> limit + vstd::utf8::encode_scalar(next as u32).len() > 150);
    let ghost count_exact = example@.len() == 3;
    let ghost characters_exact = example@ =~= "a_b"@;
    assert(longest && count_exact && characters_exact); // checks file_name_prefix_result with check_file_name_prefix in deliverable_file_name_preserves_utf8_cutoff_and_reserved_name_behavior
}

proof fn label_trim_has_one_nonblank_range(raw: Seq<char>, known_low: int, known_high: int, observed: Seq<char>)
    requires
        crate::deliverable_reference_rules::file_label_trim(raw, known_low, known_high),
        known_low < known_high,
        raw != "."@ && raw != ".."@,
    ensures
        crate::deliverable_reference_rules::file_label_text_result(raw, observed) ==>
            observed == raw.subrange(known_low, known_high),
{
    use crate::deliverable_reference_rules::{file_label_text_result, file_label_trim};
    if file_label_text_result(raw, observed) {
        let (low, high) = choose|low: int, high: int| #[trigger] file_label_trim(raw, low, high)
            && observed == if low == high { "deliverable"@ } else { raw.subrange(low, high) };
        if low == high {
            if known_low < low {
                assert(raw.take(low)[known_low] == raw[known_low]);
                assert(raw[known_low].is_whitespace());
            } else {
                assert(raw.skip(high)[known_low - high] == raw[known_low]);
                assert(raw[known_low].is_whitespace());
            }
            assert(false);
        }
        if low < known_low {
            assert(raw.take(known_low)[low] == raw[low]);
            assert(raw[low].is_whitespace());
        } else if known_low < low {
            assert(raw.take(low)[known_low] == raw[known_low]);
            assert(raw[known_low].is_whitespace());
        }
        if high < known_high {
            assert(raw.skip(high)[known_high - 1 - high] == raw[known_high - 1]);
            assert(raw[known_high - 1].is_whitespace());
        } else if known_high < high {
            assert(raw.skip(known_high)[high - 1 - known_high] == raw[high - 1]);
            assert(raw[high - 1].is_whitespace());
        }
        assert(low == known_low && high == known_high);
    }
}

proof fn label_trim_blank_example(observed: Seq<char>)
    requires
        " "@ =~= seq![' '],
        " "@ != "."@ && " "@ != ".."@,
    ensures
        crate::deliverable_reference_rules::file_label_text_result(" "@, observed) ==> observed == "deliverable"@,
{
    use crate::deliverable_reference_rules::{file_label_text_result, file_label_trim};
    assert(' '.is_whitespace());
    if file_label_text_result(" "@, observed) {
        let (low, high) = choose|low: int, high: int| #[trigger] file_label_trim(" "@, low, high)
            && observed == if low == high { "deliverable"@ } else { " "@.subrange(low, high) };
        if low < high {
            assert(low == 0);
            assert(" "@[0].is_whitespace());
        }
    }
}

pub fn check_file_label() {
    use crate::deliverable_reference_rules::file_label;
    let reserved = file_label("..");
    let ordinary = file_label(" .. ");
    let padded = file_label(" a b ");
    let blank = file_label(" ");
    proof {
        reveal_strlit("..");
        reveal_strlit(" .. ");
        reveal_strlit(" a b ");
        reveal_strlit("a b");
        reveal_strlit(" ");
        reveal_strlit(".");
        reveal_strlit("deliverable");
        assert(" .. "@ =~= seq![' ', '.', '.', ' ']);
        assert(".."@ =~= seq!['.', '.']);
        assert("."@ =~= seq!['.']);
        assert(" a b "@ =~= seq![' ', 'a', ' ', 'b', ' ']);
        assert("a b"@ =~= seq!['a', ' ', 'b']);
        assert(" "@ =~= seq![' ']);
        assert(" .. "@.subrange(1, 3) =~= ".."@);
        assert(" a b "@.subrange(1, 4) =~= "a b"@);
        label_trim_has_one_nonblank_range(" .. "@, 1, 3, ordinary@);
        label_trim_has_one_nonblank_range(" a b "@, 1, 4, padded@);
        label_trim_blank_example(blank@);
    }
    let ghost exact = reserved@ == "deliverable"@ && ordinary@ == ".."@ && padded@ == "a b"@
        && blank@ == "deliverable"@;
    assert(exact); // checks file_label_result with check_file_label in deliverable_file_name_preserves_utf8_cutoff_and_reserved_name_behavior
}

pub fn check_rendered_file_name() {
    use crate::deliverable_reference_rules::rendered_file_name;
    let padded = rendered_file_name(" a ");
    proof {
        reveal_strlit(" a ");
        reveal_strlit("a");
        reveal_strlit(".");
        reveal_strlit("..");
        reveal_with_fuel(vstd::utf8::encode_utf8, 4);
        assert(" a "@ =~= seq![' ', 'a', ' ']);
        assert(vstd::utf8::encode_scalar(' ' as u32).len() == 1) by (compute);
        assert(vstd::utf8::encode_scalar('a' as u32).len() == 1) by (compute);
        if exists|prefix: String| #[trigger] crate::deliverable_reference_rules::file_name_prefix_result(" a ", prefix)
            && crate::deliverable_reference_rules::file_label_text_result(prefix@, padded@)
        {
            let prefix = choose|prefix: String| #[trigger] crate::deliverable_reference_rules::file_name_prefix_result(" a ", prefix)
                && crate::deliverable_reference_rules::file_label_text_result(prefix@, padded@);
            if prefix@.len() == 0 {
                assert(prefix@ =~= seq![]);
            } else if prefix@.len() == 1 {
                assert(prefix@ =~= seq![' ']);
            } else if prefix@.len() == 2 {
                assert(prefix@ =~= seq![' ', 'a']);
            }
            assert(prefix@.len() == 3);
            assert(prefix@ =~= " a "@);
            label_trim_has_one_nonblank_range(prefix@, 1, 2, padded@);
        }
    }
    assert(padded@ == "a"@); // checks rendered_file_name_result with check_rendered_file_name in deliverable_file_name_preserves_utf8_cutoff_and_reserved_name_behavior
}

pub fn check_file_name_default() {
    use crate::deliverable_reference_rules::file_name_default;
    let accepted = file_name_default(false, "..");
    let refused = file_name_default(false, "report");
    assert(accepted && !refused); // checks file_name_default_result with check_file_name_default in reference_validation_preserves_exact_boundaries
}

pub fn check_marker_line() {
    use crate::deliverable_reference_rules::marker_line;
    let narrow = marker_line(Some(('~', 4)), '~', 3, true);
    let close = marker_line(Some(('~', 4)), '~', 4, true);
    let normal = marker_line(None, 'x', 1, true);
    assert(narrow.fence == Some(('~',4)) && !narrow.read_marker && close.fence is None && !close.read_marker && normal.read_marker); // checks marker_line_result with check_marker_line in reference_validation_preserves_exact_boundaries
}

pub fn check_marker_fence_line(line: &str)
    requires line@ =~= seq!['\u{2003}', '~', '~', '~', ' ', 'x'],
{
    use crate::deliverable_reference_rules::{
        marker_fence_after_indent, marker_fence_end, marker_fence_line,
        marker_first_nonblank, marker_line_result, marker_whitespace,
    };
    let fence = Some(('~', 3usize));
    let nonblank = marker_fence_line(fence, line);
    proof {
        if exists|indent: int| #[trigger] marker_first_nonblank(line@, indent)
            && marker_fence_after_indent(fence, line@.skip(indent), nonblank) {
            let indent = choose|indent: int| #[trigger] marker_first_nonblank(line@, indent)
                && marker_fence_after_indent(fence, line@.skip(indent), nonblank);
            assert('\u{2003}'.is_whitespace());
            assert(!'~'.is_whitespace());
            if indent > 1 {
                assert(line@.take(indent)[1] == '~');
            }
            assert(indent == 1);
            let trimmed = line@.skip(1);
            assert(trimmed =~= seq!['~', '~', '~', ' ', 'x']);
            if exists|count: usize| #[trigger] marker_fence_end(trimmed, '~', count)
                && marker_line_result(fence, '~', count, marker_whitespace(trimmed.skip(count as int)), nonblank)
            {
                let count = choose|count: usize| #[trigger] marker_fence_end(trimmed, '~', count)
                    && marker_line_result(fence, '~', count, marker_whitespace(trimmed.skip(count as int)), nonblank);
                if count < 3 {
                    assert(trimmed[count as int] == '~');
                } else if count > 3 {
                    assert(trimmed[3] != '~');
                }
                assert(count == 3);
                assert(trimmed.skip(3)[1] == 'x');
                assert(!'x'.is_whitespace());
                assert(!marker_whitespace(trimmed.skip(3)));
            }
        }
    }
    let ghost exact = nonblank.fence == fence && !nonblank.read_marker;
    assert(exact); // checks marker_fence_line_result with check_marker_fence_line in references_preserve_fences_and_owner
}

pub fn check_retained_reference(
    ids: &mut Vec<String>, values: &mut Vec<u64>, id: String, value: u64,
)
    requires old(ids)@.len() == old(values)@.len(),
{
    use crate::deliverable_reference_rules::retain_reference;
    let ghost before_ids = ids@;
    let ghost before_values = values@;
    let ghost repeated = exists|index: int| 0 <= index < before_ids.len()
        && (#[trigger] before_ids[index])@ == id@;
    let ghost append = before_ids.len() < 32 && !repeated;
    let ghost next_ids = if append { before_ids.push(id) } else { before_ids };
    let ghost next_values = if append { before_values.push(value) } else { before_values };
    let result = retain_reference(ids, values, id, value);
    let ghost exact = ids@ == next_ids && values@ == next_values && ids@.len() == values@.len()
        && (result is Some) == (append || (before_ids.len() <= 32 && repeated));
    assert(exact); // checks retained_reference_result with check_retained_reference in references_preserve_fences_and_owner
}

pub fn check_reference_owner() {
    use crate::deliverable_reference_rules::reference_owner;
    let accepted = reference_owner("agt_a", "agt_a");
    let refused = reference_owner("agt_a", "agt_b");
    assert(accepted && !refused); // checks reference_owner_result with check_reference_owner in reference_validation_preserves_exact_boundaries
}

pub fn check_reference_count() {
    use crate::deliverable_reference_rules::reference_count;
    let accepted = reference_count(32);
    let refused = reference_count(33);
    assert(accepted && !refused); // checks reference_count_result with check_reference_count in reference_validation_preserves_exact_boundaries
}

pub fn check_artifact_name(label: &str)
    requires label@ =~= seq!['a'],
{
    use crate::deliverable_reference_rules::artifact_name;
    proof { known_safe_artifact_name(label); }
    let accepted = artifact_name(label);
    let refused = artifact_name(" a");
    proof { reveal_strlit(" a"); }
    assert(accepted && !refused); // checks artifact_name_result with check_artifact_name in artifact_upload_checks_name_media_and_canonical_bytes
}

pub fn check_artifact_media() {
    use crate::deliverable_reference_rules::artifact_media;
    let accepted = artifact_media("image/webp");
    let refused = artifact_media("image/svg+xml");
    assert(accepted && !refused); // checks artifact_media_result with check_artifact_media in artifact_upload_checks_name_media_and_canonical_bytes
}

pub fn check_artifact_size() {
    use crate::deliverable_reference_rules::artifact_size;
    let accepted = artifact_size(1_048_576);
    let zero = artifact_size(0);
    let past_limit = artifact_size(1_048_577);
    assert(accepted && !zero && !past_limit); // checks artifact_size_result with check_artifact_size in artifact_upload_checks_name_media_and_canonical_bytes
}

pub fn check_artifact_upload_header(label: &str)
    requires label@ =~= seq!['a'],
{
    use crate::deliverable_reference_rules::artifact_upload_header;
    proof { known_safe_artifact_name(label); }
    let accepted = artifact_upload_header(label, "text/plain", 1_398_104);
    let oversized = artifact_upload_header(label, "text/plain", 1_398_105);
    let wrong_media = artifact_upload_header(label, "image/svg+xml", 1);
    assert(accepted && !oversized && !wrong_media); // checks artifact_upload_header_result with check_artifact_upload_header in artifact_upload_checks_name_media_and_canonical_bytes
}

pub fn check_artifact_upload_content(bytes: &[u8], encoded: &str, supplied: &str) {
    use crate::deliverable_reference_rules::artifact_upload_content;
    let admitted = artifact_upload_content(bytes, encoded, supplied);
    let accepted = artifact_upload_content(b"a", "YQ==", "YQ==");
    let wrong_encoding = artifact_upload_content(b"a", "YQ==", "YQ");
    let empty = artifact_upload_content(b"", "", "");
    let ghost exact = admitted == (1 <= bytes@.len() <= 1048576 && encoded@ == supplied@);
    assert(exact && accepted && !wrong_encoding && !empty); // checks artifact_upload_content_result with check_artifact_upload_content in artifact_upload_checks_name_media_and_canonical_bytes
}

pub fn check_marker_payload(line: &[u8]) {
    use crate::deliverable_reference_rules::marker_payload;
    use vstd::utf8::{encode_utf8, encode_utf8_concat};
    let observed = marker_payload(line);
    let raw = "<!--cma-deliverable:v1:YWJj-->";
    let payload = marker_payload(raw.as_bytes());
    let absent = marker_payload("".as_bytes());
    let open = "<!--cma-deliverable:v1:";
    let unclosed = marker_payload(open.as_bytes());
    let ghost prefix = encode_utf8("<!--cma-deliverable:v1:"@);
    let ghost suffix = encode_utf8("-->"@);
    let ghost start = prefix.len() as int;
    let ghost end = line@.len() - suffix.len();
    let ghost framed = start <= end && crate::rules::is_prefix(line@, prefix)
        && crate::rules::is_prefix(line@.subrange(end, line@.len() as int), suffix);
    let ghost exact = (observed is Some) == framed
        && (observed is Some ==> observed->Some_0@ == line@.subrange(start, end));
    proof {
        reveal_strlit("<!--cma-deliverable:v1:");
        reveal_strlit("<!--cma-deliverable:v1:YWJj-->");
        reveal_strlit("YWJj");
        reveal_strlit("-->");
        reveal_strlit("");
        assert(raw@ =~= "<!--cma-deliverable:v1:"@ + ("YWJj"@ + "-->"@));
        encode_utf8_concat("YWJj"@, "-->"@);
        encode_utf8_concat("<!--cma-deliverable:v1:"@, "YWJj"@ + "-->"@);
        assert(encode_utf8(raw@) =~= prefix + (encode_utf8("YWJj"@) + suffix));
        assert(encode_utf8(""@).len() == 0);
        vstd::utf8::lemma_encode_utf8_len_strictly_monotonic("-->"@, 0, 3);
        assert("-->"@.take(0) =~= ""@);
        assert("-->"@.take(3) =~= "-->"@);
        assert(suffix.len() > 0);
    }
    assert(exact && payload is Some && payload->Some_0@ == encode_utf8("YWJj"@) && absent is None && unclosed is None); // checks marker_payload_result with check_marker_payload in references_preserve_fences_and_owner
}

pub fn check_artifact_page_request() {
    use crate::agent_artifact_requests::InvalidAgentArtifactRequest;
    use crate::deliverable_reference_rules::artifact_page_request;
    proof { reveal_strlit(""); assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute); }
    let accepted = artifact_page_request(50, None);
    let oversized = artifact_page_request(51, None);
    let malformed_cursor = artifact_page_request(1, Some(""));
    assert(accepted == Ok(()) && oversized == Err(InvalidAgentArtifactRequest) && malformed_cursor == Err(InvalidAgentArtifactRequest)); // checks artifact_page_request_result with check_artifact_page_request in artifact_page_checks_both_limit_and_cursor
}

pub fn check_artifact_audit_binding(observed: crate::agent_artifact_records::ArtifactAuditBinding) {
    use crate::agent_artifact_records::{artifact_audit_binding, ArtifactAuditBinding};
    let complete = artifact_audit_binding(observed);
    assert(complete <==> observed.agent_matches && observed.owner_matches // checks artifact_audit_binding_result with check_artifact_audit_binding in retained_pages_require_every_audit_dimension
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
        crate::deliverable_reference_rules::artifact_id_result(id, true),
        digest_bytes_result(vstd::utf8::encode_utf8(sha256@), true),
{
    use crate::agent_artifact_records::{artifact_metadata_integrity, ArtifactAuditBinding, ArtifactIdentity};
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
    assert(accepted == Ok(()) && oversized == Err(DocumentError::Corrupt) // checks artifact_metadata_integrity_result with check_artifact_metadata_integrity in retained_pages_require_every_audit_dimension
        && wrong_bound_agent == Err(DocumentError::Corrupt));
}

pub fn check_artifact_content_integrity(id: &str)
    requires crate::deliverable_reference_rules::artifact_id_result(id, true),
{
    use crate::agent_artifact_records::{artifact_content_integrity, ArtifactAuditBinding, ArtifactIdentity};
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
    assert(accepted == Ok(()) && wrong_size == Err(DocumentError::Corrupt) // checks artifact_content_integrity_result with check_artifact_content_integrity in retained_download_requires_exact_bytes_but_listing_uses_metadata
        && wrong_digest == Err(DocumentError::Corrupt));
}

pub fn check_artifact_replay(
    retained: crate::agent_artifact_policy::ArtifactReplayFields<'_>,
    requested: crate::agent_artifact_policy::ArtifactReplayFields<'_>,
    same_binding: bool,
    same_actor: bool,
) {
    use crate::agent_artifact_policy::{validate_artifact_replay, ArtifactReplayFields};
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
    assert(accepted == Ok(()) && different_bytes == Err(DocumentError::IdempotencyConflict) // checks artifact_replay_result with check_artifact_replay in artifact_replay_binds_every_retained_request_field
        && different_actor == Err(DocumentError::IdempotencyConflict));
}

pub fn check_artifact_lookup(actual: &str, requested: &str, same_binding: bool) {
    use crate::agent_artifact_policy::validate_artifact_lookup;
    let found = validate_artifact_lookup(actual, requested, same_binding);
    assert((found == Ok(())) <==> same_binding && actual@ == requested@);
    assert((found == Err(DocumentError::Corrupt)) <==> !same_binding || actual@ != requested@);
    proof { reveal_strlit("art_a"); reveal_strlit("art_bb"); }
    let accepted = validate_artifact_lookup("art_bb", "art_bb", true);
    let wrong_identity = validate_artifact_lookup("art_bb", "art_a", true);
    let wrong_binding = validate_artifact_lookup("art_bb", "art_bb", false);
    assert(accepted == Ok(()) && wrong_identity == Err(DocumentError::Corrupt) // checks artifact_lookup_result with check_artifact_lookup in artifact_point_lookup_and_lookahead_stay_in_scope
        && wrong_binding == Err(DocumentError::Corrupt));
}

pub fn check_artifact_page_row(id: &str) {
    use crate::agent_artifact_policy::validate_artifact_page_row;
    let first = validate_artifact_page_row(id, None, true);
    let repeated = validate_artifact_page_row(id, Some(id), true);
    let wrong_binding = validate_artifact_page_row(id, None, false);
    assert(first == Ok(()) && repeated == Err(DocumentError::Corrupt) // checks artifact_page_row_result with check_artifact_page_row in artifact_point_lookup_and_lookahead_stay_in_scope
        && wrong_binding == Err(DocumentError::Corrupt));
}

pub fn check_artifact_publication_key(key: &[u8]) {
    use crate::agent_artifact_admission::valid_artifact_publication_key;
    let publishable = valid_artifact_publication_key(key);
    assert(publishable <==> (1 <= key@.len() <= 255 // checks artifact_publication_key_result with check_artifact_publication_key in artifact_publication_keys_allow_spaces_and_count_utf8_bytes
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
    assert((counted is Some) == (next < 256) && (counted is Some ==> counted->Some_0 as int == next)); // checks artifact_capacity_step_result with check_artifact_capacity_step in artifact_capacity_counts_only_the_same_agent
}

pub fn check_artifact_capacity(count: u64) {
    use crate::agent_artifact_admission::has_artifact_capacity;
    let new_slot = has_artifact_capacity(count);
    assert(new_slot <==> count <= 255);
    let last_slot = has_artifact_capacity(255);
    let full = has_artifact_capacity(256);
    let maximum = has_artifact_capacity(u64::MAX);
    assert(last_slot && !full && !maximum); // checks artifact_capacity_result with check_artifact_capacity in artifact_capacity_refuses_new_content_at_256
}

pub fn check_deliverable_home_offset(path: &[u8], sandbox_home: &[u8]) {
    use crate::deliverable_path_policy::deliverable_home_offset;
    let offset = deliverable_home_offset(path, sandbox_home);
    assert(offset is Some ==> offset == Some(6) && path@.len() >= 6 // checks deliverable_home_offset_result with check_deliverable_home_offset in runtime_deliverable_route_preserves_the_exact_primary_suffix
        && path@[0] == b'/' && path@[1] == b'h' && path@[2] == b'o'
        && path@[3] == b'm' && path@[4] == b'e' && path@[5] == b'/');
    let home = [b'/', b'h', b'o', b'm', b'e', b'/'];
    let accepted = deliverable_home_offset(&home, &home);
    let sibling = deliverable_home_offset(&[], &home);
    let outside = deliverable_home_offset(&[b'x'], &[b'x']);
    assert(accepted == Some(6) && sibling == None && outside == None);
}

pub fn check_reference_retention(id: &str) {
    use crate::deliverable_reference_rules::reference_retention;
    let new = reference_retention(&[], id);
    let repeated = reference_retention(&["first".to_string()], "first");
    let different = reference_retention(&["first".to_string()], "second");
    assert(new == Some(true) && repeated == Some(false) && different == Some(true)); // checks reference_retention_result with check_reference_retention in reference_retention_skips_duplicates_at_capacity
}

pub fn check_deliverable_path_route(path: &[u8], home: &[u8]) {
    use crate::deliverable_path_policy::{deliverable_path_route, DeliverablePathRoute};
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
    assert(crate::deliverable_path_policy::home_slash_tail(home@, 9));
    let rejected = deliverable_path_route(&root, &home);
    let dot_relative = deliverable_path_route(&dot, &home);
    let relative = deliverable_path_route(&[b'a'], &home);
    assert(dot_relative == DeliverablePathRoute::Relative(2) && relative == DeliverablePathRoute::Relative(0));
    assert(rejected == DeliverablePathRoute::RefuseRoot); // checks deliverable_path_route_result with check_deliverable_path_route in runtime_deliverable_route_preserves_the_exact_primary_suffix
}

pub fn check_deliverable_fallback(relative: &[u8], candidate: Option<&[u8]>, first_not_found: bool) {
    use crate::deliverable_path_policy::deliverable_fallback;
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
    assert(missing && !other_error && !canonical); // checks deliverable_fallback_result with check_deliverable_fallback in runtime_deliverable_fallback_requires_missing_unprefixed_input
}

pub fn check_deliverable_metadata(
    expected: crate::deliverable_integrity::DeliverableIdentity<'_>,
    observed: crate::deliverable_integrity::DeliverableIdentity<'_>,
) {
    use crate::deliverable_integrity::{deliverable_metadata_agrees, DeliverableIdentity};
    let equal = deliverable_metadata_agrees(expected, observed);
    assert(equal <==> expected.name@ == observed.name@ && expected.media_type@ == observed.media_type@
        && expected.size_bytes == observed.size_bytes && expected.sha256@ == observed.sha256@);
    let expected = DeliverableIdentity { name: "one.txt", media_type: "text/plain", size_bytes: 3, sha256: "digest" };
    let correct = deliverable_metadata_agrees(expected, expected);
    let wrong_length = deliverable_metadata_agrees(expected, DeliverableIdentity { size_bytes: 2, ..expected });
    assert(correct && !wrong_length); // checks deliverable_metadata_result with check_deliverable_metadata in deliverable_metadata_binds_every_field
}

pub fn check_deliverable_length(expected: u64, observed: u64) {
    use crate::deliverable_integrity::deliverable_length_agrees;
    let actual = deliverable_length_agrees(expected, observed);
    assert(actual <==> expected == observed);
    let exact = deliverable_length_agrees(3, 3);
    let shorter = deliverable_length_agrees(3, 2);
    assert(exact && !shorter); // checks deliverable_length_result with check_deliverable_length in deliverable_payload_binds_length_and_digest
}

pub fn check_deliverable_payload(expected: &str, observed: &str) {
    use crate::deliverable_integrity::deliverable_payload_agrees;
    let actual = deliverable_payload_agrees(expected, observed);
    assert(actual <==> expected@ == observed@);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = deliverable_payload_agrees("a", "a");
    let changed = deliverable_payload_agrees("a", "b");
    assert(exact && !changed); // checks deliverable_payload_result with check_deliverable_payload in deliverable_payload_binds_length_and_digest
}

pub fn check_deliverable_media_agreement(declared: &str, observed: &str) {
    use crate::deliverable_integrity::deliverable_media_agrees;
    let permitted = deliverable_media_agrees(declared, observed);
    assert(permitted <==> declared@ == observed@ || declared@ == "application/octet-stream"@);
    proof { reveal_strlit("application/octet-stream"); reveal_strlit("text/plain"); reveal_strlit("application/pdf"); }
    let opaque = deliverable_media_agrees("application/octet-stream", "application/pdf");
    let exact = deliverable_media_agrees("text/plain", "text/plain");
    let changed = deliverable_media_agrees("text/plain", "application/pdf");
    assert(opaque && exact && !changed); // checks deliverable_media_agreement_result with check_deliverable_media_agreement in deliverable_live_media_allows_the_legacy_opaque_declaration
}

pub fn check_deliverable_revision_cursor(requested: u64) {
    use crate::deliverable_read_target::deliverable_revision_cursor;
    let cursor = deliverable_revision_cursor(requested);
    assert((cursor is None) == (requested == 0)
        && (cursor is Some ==> cursor->Some_0 as int + 1 == requested as int));
    let first = deliverable_revision_cursor(1);
    let invalid = deliverable_revision_cursor(0);
    assert(first == Some(0) && invalid == None); // checks deliverable_revision_cursor_result with check_deliverable_revision_cursor in deliverable_document_reads_bind_exact_revision_and_cursor
}

fn deliverable_revision_witness(revision: u64) -> (row: crate::document_artifacts::DocumentRevision)
    ensures row.revision == revision,
{
    crate::document_artifacts::DocumentRevision {
        revision, title: String::new(), sha256: String::new(), size_bytes: 0,
        created_at: String::new(), author_subject: String::new(),
    }
}

pub fn check_deliverable_revision_index(rows: &[crate::document_artifacts::DocumentRevision], requested: u64) {
    use crate::deliverable_read_target::deliverable_revision_index;
    let index = deliverable_revision_index(rows, requested);
    assert(index is Some ==> rows@[index->Some_0 as int].revision == requested
        && forall|i: int| 0 <= i < index->Some_0 ==> (#[trigger] rows@[i]).revision != requested);
    let candidates = [deliverable_revision_witness(1), deliverable_revision_witness(4), deliverable_revision_witness(4)];
    let found = deliverable_revision_index(&candidates, 4);
    let missing = deliverable_revision_index(&candidates, 2);
    assert(found == Some(1) && missing == None); // checks deliverable_revision_index_result with check_deliverable_revision_index in deliverable_document_reads_bind_exact_revision_and_cursor
}

pub fn check_deliverable_file_read_limit(recorded_size: u64) {
    use crate::deliverable_read_target::deliverable_file_read_limit;
    let limit = deliverable_file_read_limit(recorded_size);
    assert(limit == if recorded_size == 0 { 1 } else { recorded_size });
    let empty = deliverable_file_read_limit(0);
    let nonempty = deliverable_file_read_limit(8);
    assert(empty == 1 && nonempty == 8); // checks deliverable_file_read_limit_result with check_deliverable_file_read_limit in deliverable_live_reads_bind_path_and_ceiling
}

pub fn check_deliverable_receipt_path(requested: &str, received: &str) {
    use crate::deliverable_read_target::deliverable_receipt_path_agrees;
    let agrees = deliverable_receipt_path_agrees(requested, received);
    assert(agrees <==> requested@ == received@);
    proof { reveal_strlit("cma/a"); reveal_strlit("cma/b"); }
    let valid = deliverable_receipt_path_agrees("cma/a", "cma/a");
    let different = deliverable_receipt_path_agrees("cma/a", "cma/b");
    assert(valid && !different); // checks deliverable_receipt_path_result with check_deliverable_receipt_path in deliverable_live_reads_bind_path_and_ceiling
}

pub fn check_artifact_publication_body_retry(transient: bool, duplicate: bool) {
    use crate::agent_artifact_transaction::retry_artifact_publication_body;
    let retry = retry_artifact_publication_body(transient, duplicate);
    assert(retry <==> transient || duplicate);
    let transient_only = retry_artifact_publication_body(true, false);
    let duplicate_only = retry_artifact_publication_body(false, true);
    let other = retry_artifact_publication_body(false, false);
    assert(transient_only && duplicate_only && !other); // checks artifact_publication_body_retry_result with check_artifact_publication_body_retry in artifact_publication_body_retries_only_classified_driver_failures
}

pub fn check_artifact_publication_commit(state: crate::rules::CommitState, staged: u64) {
    use crate::agent_artifact_transaction::finish_artifact_publication;
    use crate::rules::CommitState;
    let result = finish_artifact_publication(state, staged);
    assert((result == Ok(Some(staged))) == (state is Committed)
        && (result == Ok(None)) == (state is Retry)
        && (result == Err(DocumentError::Unavailable)) == (state is Unknown || state is Failed));
    let committed = finish_artifact_publication(CommitState::Committed, 7u64);
    let retry = finish_artifact_publication(CommitState::Retry, 7u64);
    let unknown = finish_artifact_publication(CommitState::Unknown, 7u64);
    let failed = finish_artifact_publication(CommitState::Failed, 7u64);
    assert(committed == Ok(Some(7)) && retry == Ok(None) // checks artifact_publication_commit_result with check_artifact_publication_commit in artifact_publication_refuses_uncertain_commits
        && unknown == Err(DocumentError::Unavailable) && failed == Err(DocumentError::Unavailable));
}

pub fn check_artifact_envelope(observed: crate::agent_artifact_envelope::ArtifactEnvelopeAgreement) {
    use crate::agent_artifact_envelope::{validate_artifact_envelope, ArtifactEnvelopeAgreement};
    let result = validate_artifact_envelope(observed);
    let all = observed.artifact_id && observed.agent_id && observed.binding && observed.schema_version;
    assert((result == Ok(())) == all && (result == Err(DocumentError::Corrupt)) == !all);
    let exact = ArtifactEnvelopeAgreement { artifact_id: true, agent_id: true, binding: true, schema_version: true };
    let accepted = validate_artifact_envelope(exact);
    let missing_version = validate_artifact_envelope(ArtifactEnvelopeAgreement { schema_version: false, ..exact });
    assert(accepted == Ok(()) && missing_version == Err(DocumentError::Corrupt)); // checks artifact_envelope_result with check_artifact_envelope in artifact_envelope_requires_each_indexed_field
}
pub fn check_artifact_caller_match(
    caller: (&str, &[isize]), context: (&str, &[isize]),
) {
    use crate::agent_artifact_authority::artifact_caller_matches;
    let matched = artifact_caller_matches(caller, context);
    assert(matched ==> caller.0@ == context.0@ && caller.1@ == context.1@);
    let accepted = artifact_caller_matches(("alice", &[1, 2]), ("alice", &[1, 2]));
    let changed = artifact_caller_matches(("alice", &[1, 2]), ("alice", &[1, 3]));
    assert(accepted && !changed); // checks artifact_caller_match_result with check_artifact_caller_match in artifact_publication_requires_matching_direct_custody_after_valid_request
}

pub fn check_artifact_read_caller_contract(
    caller: (&str, &[isize]),
    context: (&str, &[isize]),
) {
    use crate::agent_artifact_authority::{check_artifact_read_caller, ArtifactAuthorityError};
    let outcome = check_artifact_read_caller(caller, context);
    assert(outcome == if caller.0@ == context.0@ && caller.1@ == context.1@ { Ok(()) } else { Err(ArtifactAuthorityError::Rejected) }); // checks artifact_read_caller_result with check_artifact_read_caller_contract in artifact_read_authority_checks_the_complete_context
}

pub fn check_artifact_publication_caller() {
    use crate::agent_artifact_authority::{check_artifact_publication_caller, ArtifactPublicationActor};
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
    assert(accepted && !refused); // checks artifact_publication_caller_result with check_artifact_publication_caller in artifact_publication_requires_matching_direct_custody_after_valid_request
}

pub fn check_artifact_authority_context(
    caller_matches: bool,
    valid_principal: bool,
    actor: crate::agent_artifact_authority::ArtifactPublicationActor<'_>,
    caller: &str,
) {
    use crate::agent_artifact_authority::{permits_artifact_publication, ArtifactPublicationActor};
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
    assert(accepted && !refused); // checks artifact_authority_context_result with check_artifact_authority_context in artifact_publication_requires_a_direct_principal
}

pub fn check_artifact_authority_window(expired: bool) {
    use crate::agent_artifact_authority::{check_artifact_publication_window, ArtifactAuthorityError};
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
    assert(elapsed == Err(ArtifactAuthorityError::Rejected) // checks artifact_authority_window_result with check_artifact_authority_window in artifact_publication_prefers_the_expired_window
        && fresh == Err(ArtifactAuthorityError::Observation(7))) by {
        assert forall|observed: Result<(), u8>| #[trigger] denied_again.ensures((), observed)
            implies observed == Err(7) by {};
    };
}

pub fn check_artifact_publication_deadline(order: core::cmp::Ordering) {
    use crate::agent_artifact_authority::{check_artifact_publication_deadline, ArtifactAuthorityError};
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
    assert(at == Err(ArtifactAuthorityError::Rejected) // checks artifact_publication_deadline_result with check_artifact_publication_deadline in artifact_publication_requires_time_strictly_before_its_deadline
        && after == Err(ArtifactAuthorityError::Rejected)
        && before == Err(ArtifactAuthorityError::Observation(7))) by {
        assert forall|outcome: Result<(), u8>| #[trigger] denied.ensures((), outcome)
            implies outcome == Err(7) by {};
    };
}

pub fn check_artifact_publication_fence(
    observed: (&str, &str, u64), original: (&str, &str, u64),
) {
    use crate::agent_artifact_authority::artifact_publication_fence_matches;
    let same = artifact_publication_fence_matches(observed, original);
    assert(same <==> observed.0@ == original.0@ && observed.1@ == original.1@
        && observed.2 == original.2);
    let expected = ("sandbox", "creation", 5u64);
    let old = artifact_publication_fence_matches(("sandbox", "creation", 4), expected);
    let exact = artifact_publication_fence_matches(expected, expected);
    assert(exact && !old); // checks artifact_publication_fence_result with check_artifact_publication_fence in artifact_publication_compares_all_observed_fence_fields
}

pub fn check_artifact_publication_scope(
    observed: crate::agent_artifact_authority::ArtifactScopeView<'_>,
    original: crate::agent_artifact_authority::ArtifactScopeView<'_>,
) {
    use crate::agent_artifact_authority::{artifact_publication_scope_matches, ArtifactScopeView};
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
    assert(exact && !wrong_kind); // checks artifact_publication_scope_result with check_artifact_publication_scope in artifact_publication_compares_all_observed_scope_fields
}

pub fn check_artifact_authority_snapshot(fence: bool) {
    use crate::agent_artifact_authority::{check_artifact_publication_snapshot, ArtifactAuthorityError};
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
        assert(keep == Err(ArtifactAuthorityError::Rejected)); // checks artifact_authority_snapshot_result with check_artifact_authority_snapshot in artifact_publication_checks_snapshot_in_order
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
    use crate::answer_deliverables::{status::deliverable_service_status, DeliverableError};
    use crate::deliverable_reference::DeliverableStatus;
    use crate::deliverable_status::ObservedDeliverableFailure;
    let classify_file = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileTooLarge { ObservedDeliverableFailure::FileTooLarge };
    let classify_artifact = |error: &u8| -> (result: bool) ensures result == (*error == 7) {
        *error == 7
    };
    let document: Result<DeliverableStatus, DeliverableError<u8,u8,u8>> =
        Err(DeliverableError::Document(NotFound));
    let other: Result<DeliverableStatus, DeliverableError<u8,u8,u8>> =
        Err(DeliverableError::Document(Unavailable));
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
    assert(denied is Denied && unavailable is Unavailable); // checks deliverable_service_status_result with check_deliverable_service_status in deliverable_service_classifies_actual_errors
}

pub fn check_runtime_file_fallback(
    first: &Result<(), crate::answer_deliverables::DeliverableError<u8, u8, u8>>,
    relative: &[u8],
    prefix: &[u8],
) {
    use crate::answer_deliverables::{status::runtime_file_fallback, DeliverableError};
    use crate::deliverable_status::ObservedDeliverableFailure;
    let missing = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileMissing { ObservedDeliverableFailure::FileMissing };
    let denied = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileAccessRefused { ObservedDeliverableFailure::FileAccessRefused };
    let non_file = runtime_file_fallback(first, relative, prefix, missing);
    assert(first is Ok || first is Err && !(first->Err_0 is File) ==> !non_file);
    let observed: Result<(), DeliverableError<u8, u8, u8>> = Err(DeliverableError::File(9));
    let document: Result<(), DeliverableError<u8, u8, u8>> = Err(DeliverableError::Document(NotFound));
    let name = &[b'b'][..];
    let worktree = &[b'a'][..];
    let accepted = runtime_file_fallback(&observed, name, worktree, missing);
    let untouched = runtime_file_fallback(&observed, name, worktree, denied);
    let absent_document = runtime_file_fallback(&document, name, worktree, missing);
    assert(accepted && !untouched && !absent_document) by { // checks runtime_file_fallback_result with check_runtime_file_fallback in deliverable_runtime_retries_only_a_missing_unprefixed_file
        assert forall|failure: ObservedDeliverableFailure| #[trigger] missing.ensures((&9u8,), failure)
            implies failure is FileMissing by {};
        assert forall|failure: ObservedDeliverableFailure| #[trigger] denied.ensures((&9u8,), failure)
            implies failure is FileAccessRefused by {};
        assert(name@.len() == 1 && (worktree@ + seq![b'/']).len() == 2);
    };
}

pub fn check_retained_file_read_changed(
    observed: &crate::answer_deliverables::DeliverableError<u8, u8, u8>,
) {
    use crate::answer_deliverables::{status::retained_file_read_changed, DeliverableError};
    use crate::deliverable_status::ObservedDeliverableFailure;
    let oversized = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileTooLarge { ObservedDeliverableFailure::FileTooLarge };
    let missing = |_: &u8| -> (result: ObservedDeliverableFailure)
        ensures result is FileMissing { ObservedDeliverableFailure::FileMissing };
    let arbitrary = retained_file_read_changed(observed, oversized);
    assert(!(observed is File) ==> !arbitrary);
    let original: DeliverableError<u8, u8, u8> = DeliverableError::File(9);
    let changed = retained_file_read_changed(&original, oversized);
    let absent = retained_file_read_changed(&original, missing);
    assert(changed && !absent) by { // checks retained_file_read_changed_result with check_retained_file_read_changed in deliverable_retained_read_only_maps_a_file_size_refusal_to_changed
        assert forall|failure: ObservedDeliverableFailure| #[trigger] oversized.ensures((&9u8,), failure)
            implies failure is FileTooLarge by {};
        assert forall|failure: ObservedDeliverableFailure| #[trigger] missing.ensures((&9u8,), failure)
            implies failure is FileMissing by {};
    };
}

pub fn check_deliverable_read_status(observed: Result<
    crate::deliverable_reference::DeliverableStatus,
    crate::deliverable_status::ObservedDeliverableFailure,
>) {
    use crate::deliverable_reference::DeliverableStatus;
    use crate::deliverable_status::{deliverable_read_status, ObservedDeliverableFailure};
    let result = deliverable_read_status(observed);
    assert(observed is Ok ==> observed == Ok(result));
    let missing = deliverable_read_status(Err(ObservedDeliverableFailure::FileMissing));
    let denied = deliverable_read_status(Err(ObservedDeliverableFailure::FileAccessRefused));
    let unavailable = deliverable_read_status(Err(ObservedDeliverableFailure::Other));
    let unchecked = deliverable_read_status(Ok(DeliverableStatus::Unchecked));
    assert(missing is Missing && denied is Denied && unavailable is Unavailable && unchecked is Unchecked); // checks deliverable_read_status_result with check_deliverable_read_status in deliverable_read_outcomes_keep_the_public_status
}

pub fn check_deliverable_revision_status(current: u64, requested: u64) {
    use crate::deliverable_status::deliverable_revision_status;
    let status = deliverable_revision_status(current, requested);
    assert((status is Ready) <==> current == requested); // checks deliverable_revision_status_result with check_deliverable_revision_status in deliverable_revision_keeps_valid_retained_bytes
    assert((status is VersionChanged) <==> current != requested);
    let ready = deliverable_revision_status(1, 1);
    let changed = deliverable_revision_status(2, 1);
    assert(ready is Ready && changed is VersionChanged);
}

pub fn check_may_confirm_deliverable(status: crate::deliverable_reference::DeliverableStatus) {
    use crate::deliverable_reference::DeliverableStatus;
    use crate::deliverable_status::may_confirm_deliverable;
    let eligible = may_confirm_deliverable(status);
    assert(eligible <==> status is Ready || status is VersionChanged);
    let ready = may_confirm_deliverable(DeliverableStatus::Ready);
    let changed_version = may_confirm_deliverable(DeliverableStatus::VersionChanged);
    let changed_bytes = may_confirm_deliverable(DeliverableStatus::Changed);
    let unchecked = may_confirm_deliverable(DeliverableStatus::Unchecked);
    assert(ready && changed_version && !changed_bytes && !unchecked); // checks may_confirm_deliverable_result with check_may_confirm_deliverable in deliverable_receipts_require_verified_bytes
}


pub fn check_artifact_store_page(limit: u16, cursor: Option<&str>) {
    use crate::agent_artifact_store_page::artifact_store_page;
    let plan = artifact_store_page(limit, cursor);
    assert(plan.take as int == limit as int + 1 && plan.cursor == cursor);
    let first = artifact_store_page(1, None);
    let last = artifact_store_page(50, Some("art_1"));
    assert(first.take == 2 && first.cursor is None && last.take == 51 // checks artifact_store_page_result with check_artifact_store_page in storage_page_carries_the_original_cursor_and_lookahead
        && last.cursor is Some && last.cursor->Some_0@ == "art_1"@);
}

pub fn check_artifact_page_key_order() {
    use crate::agent_artifact_store_page::compare_artifact_page_keys;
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
    assert(prefix == Ordering::Less && bytes == Ordering::Less && stable == Ordering::Less && equal == Ordering::Equal); // checks artifact_page_key_order_result with check_artifact_page_key_order in retained_artifact_table_returns_only_the_requested_binding_and_lookahead
}

pub fn check_artifact_page_ordered_prefix() {
    use crate::agent_artifact_store_page::{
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
    assert(empty@.len() == 0 && first@.len() == 1 && first@[0].1 == 0 && first@[0].2 == 7); // checks artifact_page_ordered_prefix_result with check_artifact_page_ordered_prefix in retained_artifact_table_returns_only_the_requested_binding_and_lookahead
}

pub fn check_artifact_service_page(
    rows: &[(&str, crate::agent_artifact_policy::ArtifactBindingView<'_>)],
    limit: usize,
    binding: crate::agent_artifact_policy::ArtifactBindingView<'_>,
) {
    use crate::agent_artifact_policy::{
        artifact_service_prefix, artifact_service_scope, select_artifact_service_page,
        ArtifactPageReadFailure,
    };
    use crate::rules::after_cursor_result;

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
        use crate::rules::is_prefix;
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
    assert(page is Ok && page->Ok_0.take == 1 // checks artifact_service_page_result with check_artifact_service_page in approved_artifacts_are_immutable_narrow_and_preserve_retained_resources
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
    use crate::agent_artifact_policy::ArtifactBindingView;
    use crate::agent_artifact_store_page::artifact_store_candidate;
    let requested = ArtifactBindingView {
        owner: (false, "owner"), sandbox: ("sandbox", "creation"),
        workspace: ("workspace", "creation"), worktree: ("worktree", "identity"),
        agent: ("agent", "creation"),
    };
    let other_owner = ArtifactBindingView { owner: (true, "owner"), ..requested };
    let accepted = artifact_store_candidate(requested, requested, "id", None);
    let repeated = artifact_store_candidate(requested, requested, "id", Some("id"));
    let foreign = artifact_store_candidate(other_owner, requested, "id", None);
    assert(accepted && !repeated && !foreign); // checks artifact_store_candidate_result with check_artifact_store_candidate in retained_artifact_table_returns_only_the_requested_binding_and_lookahead
}

pub fn check_artifact_store_row_matches(same_binding: bool, id: &str, cursor: Option<&str>) {
    use crate::agent_artifact_store_page::artifact_store_row_matches;
    let selected = artifact_store_row_matches(same_binding, id, cursor);
    assert(!same_binding ==> !selected);
    assert(cursor is None ==> selected == same_binding);
    let first = artifact_store_row_matches(true, "art_a", None);
    let repeated = artifact_store_row_matches(true, "art_a", Some("art_a"));
    let other = artifact_store_row_matches(false, "art_a", None);
    assert(first && !repeated && !other); // checks artifact_store_row_matches_result with check_artifact_store_row_matches in storage_page_excludes_other_bindings_and_repeated_cursors
}


pub fn check_encoded_reference_lookup() {
    use crate::deliverable_lookup::{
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
    assert(found == Some(2)); // checks encoded_reference_lookup_result with check_encoded_reference_lookup in deliverable_lookup_compares_the_actual_encoded_id_in_order
}

pub fn check_deliverable_lookup(length: usize, matching: usize) {
    use crate::deliverable_lookup::first_matching_reference;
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
    assert(first == Some(1) && absent is None) by { // checks deliverable_lookup_result with check_deliverable_lookup in deliverable_lookup_returns_the_first_observed_match
        assert forall|index: usize, observed: bool| #[trigger] sparse.ensures((index,), observed)
            implies observed == (index == 1 || index == 4) by {};
        assert forall|index: usize, observed: bool| #[trigger] never.ensures((index,), observed)
            implies !observed by {};
        assert(!sparse.ensures((1usize,), false));
    };
}


pub fn check_may_record_delivery(task: u64, reading: u64, pending: bool,
    status: crate::deliverable_reference::DeliverableStatus)
{
    use crate::deliverable_receipt::may_record_delivery;
    use crate::deliverable_reference::DeliverableStatus;
    let permitted = may_record_delivery(task, reading, pending, status);
    assert(permitted ==> task == reading && pending && (status is Ready || status is VersionChanged));
    let current = may_record_delivery(4, 4, true, DeliverableStatus::VersionChanged);
    let other_turn = may_record_delivery(4, 5, true, DeliverableStatus::Ready);
    let unverified = may_record_delivery(4, 4, true, DeliverableStatus::Unchecked);
    assert(current && !other_turn && !unverified); // checks may_record_delivery_result with check_may_record_delivery in receipts_require_pending_task_and_same_turn
}

pub fn check_deliverable_receipt_matches(retained_answer: &str, retained_delivery: &str,
    requested_answer: &str, requested_delivery: &str)
{
    use crate::deliverable_receipt::deliverable_receipt_matches;
    let exact = deliverable_receipt_matches(retained_answer, retained_delivery, requested_answer, requested_delivery);
    assert(exact <==> retained_answer@ == requested_answer@ && retained_delivery@ == requested_delivery@);
    proof { reveal_strlit("event:6"); reveal_strlit("event:7"); }
    let same = deliverable_receipt_matches("event:6", "delivery_a", "event:6", "delivery_a");
    let other = deliverable_receipt_matches("event:6", "delivery_a", "event:7", "delivery_a");
    assert(same && !other); // checks deliverable_receipt_matches_result with check_deliverable_receipt_matches in receipts_bind_both_original_ids
}


pub fn check_complete_artifact_ancestry(agent: Option<u64>, workspace: Option<u64>, worktree: Option<u64>) {
    use crate::agent_artifact_ancestry::complete_artifact_ancestry;
    let ancestry = complete_artifact_ancestry(agent, workspace, worktree);
    assert((ancestry is Some) <==> agent is Some && workspace is Some && worktree is Some);
    if let Some((a, w, t)) = ancestry {
        assert(agent == Some(a) && workspace == Some(w) && worktree == Some(t));
    }
    let complete = complete_artifact_ancestry(Some(1u64), Some(2u64), Some(3u64));
    let absent = complete_artifact_ancestry(Some(1u64), None::<u64>, Some(3u64));
    assert(complete == Some((1, 2, 3)) && absent is None); // checks complete_artifact_ancestry_result with check_complete_artifact_ancestry in artifact_binding_requires_the_original_ancestry
}


}

use crate::deliverable_runtime_authority::{
    deliverable_runtime_authority, DeliverableRuntimeBinding, DeliverableRuntimeIdentity,
};

verus! {

pub fn check_runtime_requester_recheck() {
    use crate::deliverable_runtime_authority::{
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
    assert(exact && !transferred && !recreated); // checks runtime_requester_recheck_result with check_runtime_requester_recheck in runtime_requester_recheck_preserves_identity_and_creation
}

pub fn check_runtime_deliverable_route() {
    use crate::deliverable_runtime_authority::{
        runtime_deliverable_route, RuntimeDeliverable, RuntimeDeliverableRoute,
    };
    let file = runtime_deliverable_route(RuntimeDeliverable::File(4u64));
    let artifact = runtime_deliverable_route(RuntimeDeliverable::Artifact(9u64));
    let document = runtime_deliverable_route::<u64>(RuntimeDeliverable::Document);
    assert(file == Some(RuntimeDeliverableRoute::File(4))
        && artifact == Some(RuntimeDeliverableRoute::Artifact(9)));
    assert(document is None); // checks runtime_deliverable_route_result with check_runtime_deliverable_route in runtime_deliverable_admits_only_files_and_artifacts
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
    assert(exact && !changed); // checks deliverable_runtime_authority_result with check_deliverable_runtime_authority in deliverable_runtime_identity_preserves_each_binding_field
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
    use crate::deliverable_receipt::deliverable_task_identity;
    let unrelated = deliverable_task_identity(stored, turn, requested, turn);
    assert(!unrelated); // checks deliverable_task_identity_result with check_deliverable_task_identity in deliverable_task_receipt_requires_exact_identity_and_next_revision
    let exact = deliverable_task_identity("task", 17, "task", 17);
    let different_turn = deliverable_task_identity("task", 17, "task", 18);
    assert(exact && !different_turn);
}

pub fn check_deliverable_task_revision() {
    use crate::deliverable_receipt::deliverable_task_revision;
    let last_valid = deliverable_task_revision(u64::MAX - 1);
    let exhausted = deliverable_task_revision(u64::MAX);
    assert(last_valid == Some(u64::MAX) && exhausted is None); // checks deliverable_task_revision_result with check_deliverable_task_revision in deliverable_task_receipt_requires_exact_identity_and_next_revision
}

}
