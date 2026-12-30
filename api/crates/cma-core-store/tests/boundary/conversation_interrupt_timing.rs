use cma_core_store::conversation_interrupt_timing::rules::*;

#[test]
fn only_backoff_to_member_admission_counts_an_attempt() {
    assert!(retry_attempt(Stage::Backoff, Stage::MemberAdmission));
    assert!(!retry_attempt(Stage::Adoption, Stage::MemberAdmission));
    assert!(!retry_attempt(Stage::Backoff, Stage::Transaction));
}

#[test]
fn only_write_conflict_counts_as_contention() {
    assert!(write_conflict(Some(112)));
    assert!(!write_conflict(Some(50)));
    assert!(!write_conflict(None));
}

#[test]
fn fast_success_is_silent_and_failures_are_recorded() {
    assert_eq!(record(true, 99), Record::Skip);
    assert_eq!(record(true, 100), Record::Committed);
    assert_eq!(record(false, 0), Record::Uncommitted);
    assert_eq!(record(false, 100), Record::Uncommitted);
}
