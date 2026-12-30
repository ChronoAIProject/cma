use cma_core_store::command_bulk_reservation::rules::*;

#[test]
fn only_incompatible_or_unknown_commands_permit_fallback() {
    assert!(sequential_fallback(BulkFailure::IncompatibleServer));
    assert!(sequential_fallback(BulkFailure::Command(59)));
    assert!(!sequential_fallback(BulkFailure::Command(60)));
    assert!(!sequential_fallback(BulkFailure::Command(11000)));
    assert!(!sequential_fallback(BulkFailure::Other));
}

#[test]
fn one_record_is_the_only_valid_guarded_match() {
    assert!(one_update(Some(1)));
    for not_matched in [None, Some(0), Some(2), Some(u64::MAX)] {
        assert!(!one_update(not_matched));
    }
}

#[test]
fn missing_evidence_uses_the_first_unacknowledged_position() {
    assert_eq!(first_missing(&[true, false, false]), Some(1));
    assert_eq!(first_missing(&[false, true, false]), Some(0));
    assert_eq!(first_missing(&[true, true]), None);
    assert_eq!(first_missing(&[]), None);
}

#[test]
fn an_absent_or_unmatched_claim_is_never_sealed() {
    assert!(claim_sealed(ClaimWrite::Inserted));
    assert!(claim_sealed(ClaimWrite::Updated(Some(1))));
    assert!(!claim_sealed(ClaimWrite::Absent));
    assert!(!claim_sealed(ClaimWrite::Updated(None)));
    assert!(!claim_sealed(ClaimWrite::Updated(Some(2))));
}
