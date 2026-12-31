use cma_sandbox_ops::outbox_claim_metadata::*;
use vstd::prelude::*;

verus! {

pub fn check_outbox_claim_member_rule() {
    proof! { reveal_strlit(""); }
    let empty = outbox_identity_text_valid("");
    assert(!empty); // checks outbox_claim_member_rule with outbox_claim_metadata_client::check_outbox_claim_member_rule in outbox_debt::stored_claim_identity_requires_nonblank_control_free_text
}

pub fn check_stored_claim_metadata_rule() {
    let invalid = stored_claim_metadata(StoredField::Invalid, StoredClaim::Missing);
    assert(!invalid.valid); // checks stored_claim_metadata_rule with outbox_claim_metadata_client::check_stored_claim_metadata_rule in outbox_debt::stored_claim_metadata_accepts_only_the_original_qualified_evidence
    let absent = stored_claim_metadata(StoredField::Missing, StoredClaim::Missing);
    assert(absent.valid && absent.revision is None);
    let malformed = stored_claim_metadata(StoredField::Value(9), StoredClaim::Malformed);
    assert(!malformed.valid && malformed.revision == Some(9u64));
    let invalid_marker = stored_claim_metadata(StoredField::Value(9), StoredClaim::Document {
        member: Some("member"), expires_at_ms: Some(0), invalid_metadata: StoredField::Value(true),
    });
    assert(!invalid_marker.valid && invalid_marker.revision == Some(9u64));
}

pub fn check_stored_attempts_rule() {
    let zero = stored_attempts(StoredField::Value(0));
    assert(zero == Ok(0u64)); // checks stored_attempts_rule with outbox_claim_metadata_client::check_stored_attempts_rule in outbox_debt::stored_claim_attempt_count_preserves_integer_failure_categories
    let invalid = stored_attempts(StoredField::Invalid);
    assert(invalid == Err(StoredAttemptsError::IntegerRequired));
    let negative = stored_attempts(StoredField::Value(-1));
    assert(negative == Err(StoredAttemptsError::Negative));
}

}
