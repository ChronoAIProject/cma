use cma_runtime::admission::JournalStatus;
use cma_runtime::ledger_import_budget::Charge;
use cma_runtime::ledger_import_retention::{
    RetainedHistory, charge_retained_index, retain_journal_history, retained_journal_order,
};
use vstd::prelude::*;

verus! {

pub fn check_order(description: &str) {
    let key = retained_journal_order((10, 20), 8, description);
    assert(key == ((10, 20), 8, description)); // checks retained_journal_order_rule with ledger_import_retention_client::check_order in ledger_import_retention::order_keeps_original_time_scope_and_operation
}

pub fn check_retention() {
    let full = RetainedHistory { count: 256, has_failure: false };
    let failed = retain_journal_history(JournalStatus::Failed, false, full);
    let dropped = retain_journal_history(JournalStatus::Completed, false, full);
    let witness = retain_journal_history(JournalStatus::Completed, true, full);
    assert(failed == Some(RetainedHistory { count: 256, has_failure: true })
        && dropped.is_none()
        && witness == Some(full)); // checks retained_journal_history_rule with ledger_import_retention_client::check_retention in ledger_import_retention::terminal_cap_keeps_first_failure_and_all_authority_witnesses

    let already_failed = RetainedHistory { count: 256, has_failure: true };
    let redundant = retain_journal_history(JournalStatus::Failed, false, already_failed);
    assert(redundant.is_none());
    let near = RetainedHistory { count: 255, has_failure: false };
    let next = retain_journal_history(JournalStatus::Completed, false, near);
    assert(next == Some(full));
}

pub fn check_metadata_limit() {
    let key: &[u8] = &[120u8];
    assert(key@.len() == 1);
    let exact = charge_retained_index(8_388_094, key);
    let over = charge_retained_index(8_388_095, key);
    assert(exact == Charge::Within(8_388_608) && over == Charge::Exceeds(8_388_609)); // checks retained_index_charge_rule with ledger_import_retention_client::check_metadata_limit in ledger_import_retention::index_limit_returns_the_total_on_oversize
    let overflow = charge_retained_index(usize::MAX, key);
    assert(overflow is Overflow);
}

}
