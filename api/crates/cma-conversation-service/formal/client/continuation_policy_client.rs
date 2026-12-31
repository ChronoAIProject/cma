use cma_conversation_service::media_continuations::continuation_policy::*;

verus! {

pub fn only_unavailable_upload_source_retries(error: SourceGuardFailure) {
    let waiting = retry_upload_source_guard(SourceGuardFailure::NotReady);
    assert(!waiting); // checks upload_source_guard_retry_rule with only_unavailable_upload_source_retries in upload_source_retries_only_unavailable_evidence
    let unavailable = retry_upload_source_guard(SourceGuardFailure::Unavailable);
    assert(unavailable);
    let refused = retry_upload_source_guard(SourceGuardFailure::Refused);
    assert(!refused);
    let actual = retry_upload_source_guard(error);
    assert(actual <==> error is Unavailable);
}

pub fn continuation_keeps_the_original_file() {
    let name = "a.wav".to_string();
    let media_type = "audio/wav".to_string();
    let source_digest = "digest".to_string();
    let requested = OriginalFile { index: 4, name: &name, media_type: &media_type, size_bytes: 32, source_digest: &source_digest };
    let original = StoredArtifact { file: requested, original: true, content_digest: "digest", text_digest: None };
    let replaced = StoredArtifact { content_digest: "different", ..original };
    let accepted = matches_original_artifact(requested, original);
    let rejected = matches_original_artifact(requested, replaced);
    proof { reveal_strlit("digest"); reveal_strlit("different"); }
    assert(accepted && !rejected); // checks original_artifact_rule with continuation_keeps_the_original_file in continuation_checks_bind_the_completed_upload
}

pub fn continuation_refuses_mismatched_expiry_and_prioritizes_missing_receipt() {
    let source = SourceWindow { generation: Some(7), expires_at: 60 };
    let stored = StoredSource { has_receipt: true, parent_fingerprint: "parent", binding_generation: 3, source_generation: Some(7), source_expires_at: 60 };
    let pending = StoredSource { has_receipt: false, ..stored };
    let wrong_expiry = SourceWindow { expires_at: 61, ..source };
    let exact = continuation_readiness(stored, ContinuationSource::Resume { binding_generation: 3, source });
    let expired = continuation_readiness(stored, ContinuationSource::Resume { binding_generation: 3, source: wrong_expiry });
    let missing = continuation_readiness(pending, ContinuationSource::Supplement { parent_fingerprint: "different", source: wrong_expiry });
    let conflict = continuation_readiness(stored, ContinuationSource::Supplement { parent_fingerprint: "parent", source: wrong_expiry });
    assert(exact is Ready && expired is Forbidden && missing is NotReady && conflict is Conflict); // checks continuation_source_rule with continuation_refuses_mismatched_expiry_and_prioritizes_missing_receipt in continuation_checks_bind_the_completed_upload
}

pub fn supplement_rejects_another_index(requested: u8, observed: u8) {
    let arbitrary = supplement_index_matches(requested, observed);
    let exact = supplement_index_matches(4, 4);
    let other = supplement_index_matches(4, 5);
    assert((arbitrary ==> requested == observed) && exact && !other); // checks supplement_index_rule with supplement_rejects_another_index in continuation_checks_bind_the_completed_upload
}

pub fn supplement_text_digest_is_required() {
    let exact = rendered_digest_matches(Some("abc"), "abc");
    let missing = rendered_digest_matches(None, "abc");
    let other = rendered_digest_matches(Some("abc"), "abd");
    proof { reveal_strlit("abc"); reveal_strlit("abd"); }
    assert(exact && !missing && !other); // checks rendered_digest_rule with supplement_text_digest_is_required in continuation_checks_bind_the_completed_upload
}

pub fn slot_keeps_index_separator_and_kind(index: &str, kind: MediaContinuationKind) {
    let actual = artifact_slot(index, kind);
    let label = kind.as_str();
    let exact = artifact_slot("4", MediaContinuationKind::Transcript);
    proof { reveal_strlit("4"); reveal_strlit(":"); reveal_strlit("transcript"); reveal_strlit("4:transcript"); }
    assert(actual@.len() == index@.len() + 1 + label@.len() && exact@ =~= "4:transcript"@); // checks artifact_slot_rule with slot_keeps_index_separator_and_kind in continuation_checks_bind_the_completed_upload
}

pub fn slot_does_not_accept_another_artifact() {
    let matches = artifact_slot_matches("4", MediaContinuationKind::Original, "4:original");
    let wrong = artifact_slot_matches("4", MediaContinuationKind::Original, "5:original");
    let wrong_kind = artifact_slot_matches("4", MediaContinuationKind::Original, "4:transcript");
    proof {
        reveal_strlit("4"); reveal_strlit(":"); reveal_strlit("original"); reveal_strlit("4:original"); reveal_strlit("5:original"); reveal_strlit("4:transcript");
        assert("4:original"@ =~= "4"@ + ":"@ + "original"@);
        assert("5:original"@[0] != "4:original"@[0]);
        assert("4:transcript"@.len() != "4:original"@.len());
    }
    assert(matches && !wrong && !wrong_kind); // checks artifact_slot_match_rule with slot_does_not_accept_another_artifact in continuation_checks_bind_the_completed_upload
}

pub fn continuation_preserves_order_and_refuses_non_text() {
    let mut text = "first".to_string();
    let first = append_continuation_text(&mut text, Some("second"));
    let second = append_continuation_text(&mut text, Some("third"));
    let refused = append_continuation_text(&mut text, None);
    proof { reveal_strlit("first"); reveal_strlit("second"); reveal_strlit("third"); reveal_strlit("firstsecondthird"); }
    assert(first && second && !refused && text@ =~= "firstsecondthird"@); // checks append_continuation_rule with continuation_preserves_order_and_refuses_non_text in continuation_checks_bind_the_completed_upload
}

pub fn ordinary_command_or_original_proof(proof: &u64) {
    let ordinary = continuation_proof_check(None::<&u64>);
    let check = continuation_proof_check(Some(proof));
    assert(ordinary is Ordinary && check == ContinuationProofCheck::Validate(proof)); // checks retained_continuation_proof_rule with ordinary_command_or_original_proof in command_continuation_requires_the_original_proof_when_present
}

pub fn source_guard_retries_only_transient_states() {
    let unavailable = retry_source_guard(SourceGuardFailure::Unavailable);
    let waiting = retry_source_guard(SourceGuardFailure::NotReady);
    let revoked = retry_source_guard(SourceGuardFailure::Refused);
    assert(unavailable && waiting && !revoked); // checks source_guard_retry_rule with source_guard_retries_only_transient_states in continuation_checks_bind_the_completed_upload
}

} // verus!
