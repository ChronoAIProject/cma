use cma_core_store::sandbox_storage::runtime_cutover::rules::{
    cutover_step, receipt_reply, retained_row, CutoverStep, ReceiptReply, ReceiptWrite, RetainedRow,
};

#[test]
fn the_rows_are_walked_only_without_a_receipt_and_with_a_retained_sandbox() {
    for retained in [None, Some(false), Some(true)] {
        assert_eq!(cutover_step(true, retained), CutoverStep::Finished);
    }
    assert_eq!(cutover_step(false, None), CutoverStep::LookForRetained);
    assert_eq!(cutover_step(false, Some(true)), CutoverStep::Walk);
    assert_eq!(cutover_step(false, Some(false)), CutoverStep::Record);
}

#[test]
fn a_held_row_is_skipped_even_when_it_can_be_read() {
    assert_eq!(retained_row(true, Some("sandbox")), RetainedRow::Held);
    assert_eq!(retained_row::<&str>(true, None), RetainedRow::Held);
    assert_eq!(
        retained_row(false, Some("sandbox")),
        RetainedRow::Ready("sandbox")
    );
    assert_eq!(retained_row::<&str>(false, None), RetainedRow::Damaged);
}

#[test]
fn only_an_inserted_receipt_needs_no_confirmation() {
    let answered = |inserted| receipt_reply(ReceiptWrite::Answered { inserted });
    assert_eq!(answered(true), ReceiptReply::Recorded);
    assert_eq!(answered(false), ReceiptReply::Confirm);
    let failed = |retryable, duplicate| {
        receipt_reply(ReceiptWrite::Failed {
            retryable,
            duplicate,
        })
    };
    for (retryable, duplicate) in [(true, false), (false, true), (true, true)] {
        assert_eq!(failed(retryable, duplicate), ReceiptReply::Confirm);
    }
    assert_eq!(failed(false, false), ReceiptReply::Refused);
}
