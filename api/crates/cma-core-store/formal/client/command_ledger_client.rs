use cma_core_store::agent_commands::ledger_rules::{
    interruption_revisions, queued_input_row, sole_operation_row,
};
use vstd::prelude::*;

verus! {
    pub fn check_interruption_revisions(current: u64) {
        let first = interruption_revisions(1);
        let last = interruption_revisions(i64::MAX as u64);
        let above = interruption_revisions(i64::MAX as u64 + 1);
        let any = interruption_revisions(current);
        assert(any is Some ==> (any->0).0 == current && (any->0).1 > current);
        assert(first == Some((1i64, 2u64)) && last is Some && above is None); // checks interruption_revisions_rule with command_ledger_client::check_interruption_revisions in command_ledger_rules::an_interruption_writes_the_next_stored_revision
    }

    pub fn check_sole_operation_row(row: u64, other: u64) {
        let absent = sole_operation_row(None::<u64>, None);
        let one = sole_operation_row(Some(row), None);
        let two = sole_operation_row(Some(row), Some(other));
        assert(absent == Ok::<_, ()>(None::<u64>) && one == Ok::<_, ()>(Some(row)) && two is Err); // checks sole_operation_row_rule with command_ledger_client::check_sole_operation_row in command_ledger_rules::a_second_command_for_one_operation_is_refused
    }

    pub fn check_queued_input_row() {
        let kept = queued_input_row(true, true, 1, 2);
        let full = queued_input_row(true, true, 2, 2);
        let fixed = queued_input_row(true, false, 2, 2);
        let started = queued_input_row(false, true, 0, 2);
        assert(kept == Ok::<_, ()>(true) && full is Err && fixed == Ok::<_, ()>(false) && started == Ok::<_, ()>(false)); // checks queued_input_row_rule with command_ledger_client::check_queued_input_row in command_ledger_rules::only_editable_waiting_input_is_listed_up_to_the_capacity
    }
}
