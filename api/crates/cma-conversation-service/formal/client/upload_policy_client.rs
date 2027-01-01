use cma_conversation_service::media_continuations::upload_policy::*;

verus! {

pub fn original_record_requires_the_derived_id_and_live_source(shape: UploadRecordShape) {
    let accepted = upload_record_shape_is_valid(shape);
    let id = "att_parent".to_string();
    let another_id = "att_other".to_string();
    let valid = UploadRecordShape { id: &id, derived_id: &id, original: true, has_derived_digest: false, parent_fingerprint_bytes: 64, binding_generation: 3, source_generation: None, source_expiry: 20 };
    let expired = UploadRecordShape { source_expiry: 0, ..valid };
    let zero = UploadRecordShape { source_generation: Some(0), ..valid };
    let foreign = UploadRecordShape { id: &another_id, ..valid };
    let exact = upload_record_shape_is_valid(valid);
    let expired = upload_record_shape_is_valid(expired);
    let zero = upload_record_shape_is_valid(zero);
    let foreign = upload_record_shape_is_valid(foreign);
    proof { reveal_strlit("att_parent"); reveal_strlit("att_other"); }
    assert((accepted ==> shape.id@ == shape.derived_id@ && shape.source_expiry > 0 && shape.binding_generation > 0 && shape.source_generation != Some(0)) && exact && !expired && !zero && !foreign); // checks upload_record_shape_rule with original_record_requires_the_derived_id_and_live_source in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn writer_cannot_replace_receipt_path() {
    let id = "att_a".to_string();
    let agent = "agt_a".to_string();
    let name = "recording.wav".to_string();
    let path = "/home/attachments/agt_a/att_a/recording.wav".to_string();
    let other_path = "/tmp/recording.wav".to_string();
    let media_type = "audio/wav".to_string();
    let digest = "digest".to_string();
    let expected = AttachmentReceiptFields { id: &id, agent: &agent, name: &name, path: &path, size_bytes: 12, media_type: &media_type, digest: &digest };
    let different = AttachmentReceiptFields { path: &other_path, ..expected };
    let refreshed = AttachmentReceiptFields { path: &path, ..expected };
    let same = exact_attachment_receipt(AttachmentReceiptFields { ..expected }, refreshed);
    let wrong = exact_attachment_receipt(expected, different);
    proof {
        reveal_strlit("/home/attachments/agt_a/att_a/recording.wav");
        reveal_strlit("/tmp/recording.wav");
    }
    assert(same && !wrong); // checks exact_attachment_receipt_rule with writer_cannot_replace_receipt_path in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn upload_authority_keeps_the_resource_error(original: u64) {
    let transient = media_upload_authority_failure::<u64>(UploadAuthorityFailure::CustodyUnavailable);
    let denied = media_upload_authority_failure::<u64>(UploadAuthorityFailure::CustodyRefused);
    let retained = media_upload_authority_failure(UploadAuthorityFailure::Resource(original));
    assert(transient is Unavailable && denied is Forbidden && retained == UploadAuthorityRoute::Resource(original)); // checks media_upload_authority_rule with upload_authority_keeps_the_resource_error in media_upload_authority_preserves_custody_and_resource_errors
}

pub fn supplement_distinguishes_conflict_and_preserves_resource(original: u64) {
    let same_key_other_input =
        media_supplement_admission_failure::<u64>(SupplementAdmissionFailure::LedgerIdempotencyConflict);
    let queue_full =
        media_supplement_admission_failure::<u64>(SupplementAdmissionFailure::LedgerQueueFull);
    let returned = media_supplement_admission_failure(SupplementAdmissionFailure::Resource(original));
    assert(same_key_other_input is Conflict && queue_full is Unavailable && returned == SupplementAdmissionRoute::Resource(original)); // checks media_supplement_admission_rule with supplement_distinguishes_conflict_and_preserves_resource in media_supplement_keeps_the_admission_failure_class
}

pub fn pending_upload_or_exact_receipt(
    expected: AttachmentReceiptFields,
    observed: AttachmentReceiptFields,
) {
    let pending = retained_upload_receipt_is_valid(None);
    let exact = retained_upload_receipt_is_valid(Some((expected, expected)));
    let mismatched = retained_upload_receipt_is_valid(Some((expected, AttachmentReceiptFields {
        path: observed.path,
        ..expected
    })));
    assert(pending && exact && (mismatched <==> expected.path@ == observed.path@)); // checks retained_upload_receipt_rule with pending_upload_or_exact_receipt in retained_upload_receipt_accepts_pending_or_exact
}

pub fn upload_parent_keeps_the_original_revision() {
    let expected = UploadParentBinding { fingerprint: "parent", agent: "agt_a", binding_generation: 7 };
    let correct = ObservedParentBinding { fingerprint: "parent", agent: "agt_a", binding_generation: Some(7) };
    let missing = ObservedParentBinding { binding_generation: None, ..correct };
    let same = upload_parent_binding_matches(expected, correct);
    let wrong = upload_parent_binding_matches(UploadParentBinding { fingerprint: "parent", agent: "agt_a", binding_generation: 7 }, missing);
    assert(same && !wrong); // checks upload_parent_binding_rule with upload_parent_keeps_the_original_revision in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn truncated_upload_is_refused(expected: u64, observed: u64) {
    let arbitrary = upload_size_matches(expected, observed);
    let same = upload_size_matches(32, 32);
    let short = upload_size_matches(32, 31);
    assert((arbitrary ==> expected == observed) && same && !short); // checks upload_size_rule with truncated_upload_is_refused in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn equal_length_digest_substitution_is_refused(expected: &str, observed: &str) {
    let arbitrary = upload_digest_matches(expected, observed);
    let same = upload_digest_matches("a", "a");
    let wrong = upload_digest_matches("a", "b");
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert((arbitrary ==> expected@ == observed@) && same && !wrong); // checks upload_digest_rule with equal_length_digest_substitution_is_refused in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn body_admission_rejects_either_mismatch(
    expected_size: u64,
    observed_size: u64,
    expected_digest: &str,
    observed_digest: &str,
) {
    let actual = admit_upload_body(expected_size, observed_size, expected_digest, Some(observed_digest));
    let exact = admit_upload_body(32, 32, "a", Some("a"));
    let wrong_length = admit_upload_body(32, 31, "a", Some("a"));
    let wrong_digest = admit_upload_body(32, 32, "a", Some("b"));
    let missing_digest = admit_upload_body(32, 32, "a", None);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert((actual is Ok ==> observed_size == expected_size && observed_digest@ == expected_digest@)
        && exact is Ok && wrong_length is Err);
    assert(wrong_digest is Err && missing_digest is Err); // checks upload_body_admission_rule with body_admission_rejects_either_mismatch in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn completed_receipt_revalidates_then_replays() {
    let completed = upload_action(true);
    let pending = upload_action(false);
    assert(completed is RevalidateThenReplay && pending is RevalidateThenWriteAndConfirm); // checks upload_action_rule with completed_receipt_revalidates_then_replays in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn original_access_failures_keep_distinct_observations(source: MediaAccessSource) {
    let observed = observe_media_access(source);
    let corrupt = observe_media_access(MediaAccessSource::StoreCorrupt);
    let conflict = observe_media_access(MediaAccessSource::StoreConflict);
    let invalid_member = observe_media_access(MediaAccessSource::MembershipInvalidEvidence);
    let deleted = observe_media_access(MediaAccessSource::AccountDeletionInProgress);
    let recheck = observe_media_access(MediaAccessSource::AccessRevalidationRequired);
    assert((observed is MembershipUnavailable <==> source is MembershipUnavailable) && (observed is StoreCorrupt <==> source is StoreCorrupt) && corrupt is StoreCorrupt && conflict is StoreConflict && invalid_member is Refused && deleted is Refused && recheck is RevalidationRequired); // checks media_access_observation_rule with original_access_failures_keep_distinct_observations in media_access_projection_covers_every_original_refusal
}

pub fn media_access_keeps_dependency_failure_transient() {
    let revalidate = media_access_failure(MediaAccessObservation::RevalidationRequired);
    let refused = media_access_failure(MediaAccessObservation::Refused);
    assert(revalidate is Unavailable && refused is Forbidden); // checks media_access_failure_rule with media_access_keeps_dependency_failure_transient in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn media_writer_keeps_capacity_and_readiness_distinct(reason: u16) {
    let capacity = media_writer_failure(AttachmentWriterFailure::RuntimeCapacity(reason));
    let unsupported = media_writer_failure::<u16>(AttachmentWriterFailure::Unsupported);
    let forbidden = media_writer_failure::<u16>(AttachmentWriterFailure::Resource(MediaAccessFailure::Forbidden));
    assert((match capacity { MediaWriterFailure::RuntimeCapacity(observed) => observed == reason, _ => false }) && unsupported is NotReady && forbidden is Forbidden); // checks media_writer_failure_rule with media_writer_keeps_capacity_and_readiness_distinct in media_upload_policy_requires_exact_record_body_and_receipt
}

pub fn missing_receipt_preserves_the_effect_boundary() {
    let present = require_media_evidence(Some(42u8), MediaEvidence::CompletedWrite);
    let missing = require_media_evidence::<u8>(None, MediaEvidence::CompletedWrite);
    let unknown = require_media_evidence::<u8>(None, MediaEvidence::AttachmentLookup);
    let pending = require_media_evidence::<u8>(None, MediaEvidence::SupplementUpload);
    let forbidden = require_media_evidence::<u8>(None, MediaEvidence::ContinuationAuthority);
    assert(present == Ok(42u8) && missing == Err(MissingMediaEvidence::Unavailable) && unknown == Err(MissingMediaEvidence::NotFound) && pending == Err(MissingMediaEvidence::NotReady) && forbidden == Err(MissingMediaEvidence::Forbidden)); // checks required_evidence_rule with missing_receipt_preserves_the_effect_boundary in media_upload_policy_requires_exact_record_body_and_receipt
}

} // verus!
