use cma_runtime::admission::JournalStatus;
use cma_runtime::ledger_import_budget::Charge;
use cma_runtime::ledger_import_retention::{
    RetainedHistory, charge_retained_index, retain_journal_history, retained_journal_order,
};

#[test]
fn order_keeps_original_time_scope_and_operation() {
    assert_eq!(
        retained_journal_order((10, 20), 8, "worktree:abc"),
        ((10, 20), 8, "worktree:abc"),
    );
}

#[test]
fn terminal_cap_keeps_first_failure_and_all_authority_witnesses() {
    let full = RetainedHistory {
        count: 256,
        has_failure: false,
    };
    let failed = RetainedHistory {
        count: 256,
        has_failure: true,
    };
    assert_eq!(
        retain_journal_history(JournalStatus::Failed, false, full),
        Some(failed)
    );
    assert_eq!(
        retain_journal_history(JournalStatus::Failed, false, failed),
        None
    );
    assert_eq!(
        retain_journal_history(JournalStatus::Completed, false, full),
        None
    );
    assert_eq!(
        retain_journal_history(JournalStatus::Completed, true, full),
        Some(full)
    );
    let near = RetainedHistory {
        count: 255,
        has_failure: false,
    };
    assert_eq!(
        retain_journal_history(JournalStatus::Completed, false, near),
        Some(full)
    );
}

#[test]
fn index_limit_returns_the_total_on_oversize() {
    assert!(matches!(
        charge_retained_index(8_388_094, b"x"),
        Charge::Within(8_388_608)
    ));
    assert!(matches!(
        charge_retained_index(8_388_095, b"x"),
        Charge::Exceeds(8_388_609)
    ));
    assert!(matches!(
        charge_retained_index(usize::MAX, b"x"),
        Charge::Overflow
    ));
}
