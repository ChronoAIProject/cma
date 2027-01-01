use cma_core_store::agent_log_segments::writer_projection::limits::{
    bytes_allowed, evidence_rows_allowed,
};

#[test]
fn publication_bson_must_encode_and_fit_the_inclusive_limit() {
    assert!(bytes_allowed(Some(262_144)));
    assert!(!bytes_allowed(Some(262_145)));
    assert!(!bytes_allowed(None));
}

#[test]
fn publication_evidence_counts_distinct_upserts() {
    assert!(evidence_rows_allowed(0));
    assert!(evidence_rows_allowed(320));
    assert!(!evidence_rows_allowed(321));
}
