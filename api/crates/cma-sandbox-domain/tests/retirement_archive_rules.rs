use cma_sandbox_domain::retirement_archive_rules::retirement_archive_pending;

#[test]
fn only_present_unverified_archive_holds_the_sandbox() {
    assert!(!retirement_archive_pending::<u64>(None));
    assert!(retirement_archive_pending::<u64>(Some(None)));
    assert!(!retirement_archive_pending(Some(Some(7u64))));
}
