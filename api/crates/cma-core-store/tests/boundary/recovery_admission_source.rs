use cma_core_store::{
    agent_capacity_recovery::admission_source::{
        recovery_admission_source_ready, recovery_checkpoint_digest_matches,
        recovery_settlement_source_ready,
    },
    agent_log_segments::writer_plan::SourceFormat,
};

#[test]
fn bootstrap_is_required_only_for_legacy() {
    assert!(!recovery_admission_source_ready(
        SourceFormat::Legacy,
        false
    ));
    assert!(recovery_admission_source_ready(SourceFormat::Legacy, true));
    assert!(recovery_admission_source_ready(
        SourceFormat::Segmented,
        false
    ));
    assert!(recovery_admission_source_ready(
        SourceFormat::Segmented,
        true
    ));
}

#[test]
fn checkpoint_witness_requires_same_presence_and_bytes() {
    let original = [9; 32];
    let mut changed = original;
    changed[31] = 7;
    assert!(recovery_checkpoint_digest_matches(None, None));
    assert!(!recovery_checkpoint_digest_matches(Some(&original), None));
    assert!(!recovery_checkpoint_digest_matches(None, Some(&original)));
    assert!(recovery_checkpoint_digest_matches(
        Some(&original),
        Some(&original)
    ));
    assert!(!recovery_checkpoint_digest_matches(
        Some(&changed),
        Some(&original)
    ));
}

#[test]
fn settlement_refuses_legacy_capture() {
    assert!(!recovery_settlement_source_ready(SourceFormat::Legacy));
    assert!(recovery_settlement_source_ready(SourceFormat::Segmented));
}
