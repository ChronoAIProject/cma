use cma_core_store::legacy_command_reconciliation::rules::*;

#[test]
fn only_the_later_messages_adjacent_turn_uses_a_prefix() {
    assert!(bounded_prefix(true, false, 7, 8, 7));
    assert!(!bounded_prefix(true, true, 7, 8, 7));
    assert!(!bounded_prefix(false, false, 7, 8, 7));
    assert!(!bounded_prefix(true, false, 8, 9, 7));
    assert!(!bounded_prefix(true, false, 7, 9, 9));
    assert!(!bounded_prefix(true, false, u64::MAX, 0, u64::MAX));
}

#[test]
fn a_gap_duplicate_or_extra_row_refuses_the_interval() {
    assert!(sequence_matches(Some(8), 8));
    assert!(!sequence_matches(Some(8), 9));
    assert!(!sequence_matches(Some(8), 7));
    assert!(!sequence_matches(None, 8));
}

#[test]
fn contradiction_keeps_its_coordinate_even_after_a_fold_error() {
    assert_eq!(
        observe_point(None, 7, true, false, true),
        PointAction::Contradiction(7)
    );
    assert_eq!(
        observe_point(None, 8, false, true, false),
        PointAction::Contradiction(8)
    );
    assert_eq!(
        observe_point(Some(7), 8, false, true, false),
        PointAction::Contradiction(7),
    );
    assert_eq!(
        observe_point(None, 9, false, false, true),
        PointAction::Skip
    );
    assert_eq!(
        observe_point(None, 9, false, false, false),
        PointAction::Feed
    );
}

#[test]
fn contradiction_precedes_unavailable_evidence() {
    assert_eq!(
        evidence_result(Some(7), true),
        EvidenceResult::Contradiction(7)
    );
    assert_eq!(evidence_result(None, true), EvidenceResult::Unavailable);
    assert_eq!(evidence_result(None, false), EvidenceResult::Complete);
}
