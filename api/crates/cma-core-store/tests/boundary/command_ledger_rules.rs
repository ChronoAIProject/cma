use cma_core_store::agent_commands::ledger_rules::{
    interruption_revisions, queued_input_row, sole_operation_row,
};

#[test]
fn an_interruption_writes_the_next_stored_revision() {
    assert_eq!(interruption_revisions(0), Some((0, 1)));
    assert_eq!(interruption_revisions(7), Some((7, 8)));
    let last = i64::MAX as u64;
    assert_eq!(interruption_revisions(last), Some((i64::MAX, last + 1)));
    assert_eq!(interruption_revisions(last + 1), None);
    assert_eq!(interruption_revisions(u64::MAX), None);
}

#[test]
fn a_second_command_for_one_operation_is_refused() {
    assert_eq!(sole_operation_row::<&str>(None, None), Ok(None));
    assert_eq!(sole_operation_row(Some("first"), None), Ok(Some("first")));
    assert_eq!(sole_operation_row(Some("first"), Some("second")), Err(()));
}

#[test]
fn only_editable_waiting_input_is_listed_up_to_the_capacity() {
    for (cancellable, editable, listed, expected) in [
        (true, true, 0, Ok(true)),
        (true, true, 1, Ok(true)),
        (true, true, 2, Err(())),
        (true, false, 2, Ok(false)),
        (false, true, 2, Ok(false)),
        (false, false, 3, Err(())),
    ] {
        assert_eq!(queued_input_row(cancellable, editable, listed, 2), expected);
    }
}
