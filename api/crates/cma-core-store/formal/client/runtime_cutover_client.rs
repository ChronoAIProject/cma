use cma_core_store::sandbox_storage::runtime_cutover::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_cutover_step() {
    let recorded = cutover_step(true, Some(true));
    let unknown = cutover_step(false, None);
    let retained = cutover_step(false, Some(true));
    let empty = cutover_step(false, Some(false));
    assert(recorded is Finished && unknown is LookForRetained && retained is Walk && empty is Record); // checks cutover_step_rule with runtime_cutover_client::check_cutover_step in runtime_cutover::the_rows_are_walked_only_without_a_receipt_and_with_a_retained_sandbox
}

pub fn check_retained_row() {
    let held = retained_row(true, Ok::<_, u8>(7u64));
    let held_unreadable = retained_row::<u64, _>(true, Err(19u8));
    let ready = retained_row(false, Ok::<_, u8>(7u64));
    let refused = retained_row::<u64, _>(false, Err(29u8));
    let ghost exact = held is Held && held_unreadable is Held
        && ready == RetainedRow::Ready(7u64) && refused == RetainedRow::Refused(29u8);
    assert(exact); // checks retained_row_rule with runtime_cutover_client::check_retained_row in runtime_cutover::a_held_row_is_skipped_even_when_it_can_be_read
}

pub fn check_receipt_reply() {
    let written = receipt_reply(ReceiptWrite::Answered { inserted: true });
    let existing = receipt_reply(ReceiptWrite::Answered { inserted: false });
    let passing = receipt_reply(ReceiptWrite::Failed { retryable: true, duplicate: false });
    let duplicate = receipt_reply(ReceiptWrite::Failed { retryable: false, duplicate: true });
    let refused = receipt_reply(ReceiptWrite::Failed { retryable: false, duplicate: false });
    assert(written is Recorded && existing is Confirm && passing is Confirm && duplicate is Confirm && refused is Refused); // checks receipt_reply_rule with runtime_cutover_client::check_receipt_reply in runtime_cutover::only_an_inserted_receipt_needs_no_confirmation
}

}
