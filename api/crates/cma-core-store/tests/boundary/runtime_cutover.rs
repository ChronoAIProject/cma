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
    assert_eq!(
        retained_row(true, Ok::<_, u8>("sandbox")),
        RetainedRow::Held
    );
    assert_eq!(retained_row::<&str, _>(true, Err(17u8)), RetainedRow::Held);
    assert_eq!(
        retained_row(false, Ok::<_, u8>("sandbox")),
        RetainedRow::Ready("sandbox")
    );
    assert_eq!(
        retained_row::<&str, _>(false, Err(19u8)),
        RetainedRow::Refused(19u8)
    );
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

#[test]
fn retained_cutover_surfaces_a_malformed_row_before_any_quarantine_write() {
    use cma_core_store::sandbox_storage::{
        runtime_cutover::retained_candidate,
        sandbox_records::{read_sandbox, SandboxRowSchema},
    };
    use mongodb::bson::doc;

    let schema = SandboxRowSchema {
        version: |_| panic!("the malformed source cannot supply a version"),
        read: |row| {
            let record = row
                .get_document("record")
                .map_err(|error| error.to_string())?;
            mongodb::bson::deserialize_from_document(record.clone())
                .map_err(|error| error.to_string())
        },
        take: |_| panic!("the stored document must remain intact"),
        hydrate: |_, _| panic!("malformed record cannot be hydrated"),
        add_generation: |_, _| panic!("malformed record cannot be changed"),
        generation_matches: |_, _| panic!("malformed record has no generation"),
        quarantined: |row| row.contains_key("held"),
        detached_home: |_, _| panic!("malformed record has no Home"),
    };
    let row = doc! {"_id": "sbx_fixture", "record": "malformed"};
    let expected = read_sandbox(&row, schema).unwrap_err().to_string();
    assert_eq!(retained_candidate(&row, schema).unwrap_err(), expected);
    let mut already_held = row;
    already_held.insert("held", true);
    assert!(retained_candidate(&already_held, schema).unwrap().is_none());
}
