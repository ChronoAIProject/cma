use cma_core_store::sandbox_storage::event_append::{
    append_error,
    rules::{event_batch, event_sequence, grant_event_admitted, EventBatch, GrantEvent},
    EventAppendError,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{deserialize_from_document, doc},
    error::{Error, ErrorKind},
};

#[test]
fn mixed_append_errors_preserve_the_original_driver_reply() {
    let batch = |second_code| {
        let insert_many = deserialize_from_document(doc! {
            "writeErrors": [
                {"index": 0_i32, "code": 11_000_i32, "errmsg": "duplicate"},
                {"index": 1_i32, "code": second_code, "errmsg": "other write"},
            ],
        })
        .unwrap();
        Error::from(ErrorKind::InsertMany(insert_many))
    };
    assert!(matches!(
        append_error(batch(11_000)),
        EventAppendError::Domain(SandboxStoreError::SequenceConflict)
    ));

    let mixed = batch(121);
    let original_kind = std::ptr::from_ref(mixed.kind.as_ref());
    let original = format!("{mixed:?}");
    let EventAppendError::Driver(driver) = append_error(mixed) else {
        panic!("mixed write batch was treated as a taken sequence")
    };
    assert_eq!(std::ptr::from_ref(driver.kind.as_ref()), original_kind);
    assert_eq!(format!("{driver:?}"), original);
}

#[test]
fn a_batch_is_named_by_its_exact_length() {
    assert_eq!(event_batch(0), EventBatch::Empty);
    assert_eq!(event_batch(1), EventBatch::One);
    assert_eq!(event_batch(2), EventBatch::Many);
    assert_eq!(event_batch(usize::MAX), EventBatch::Many);
}

#[test]
fn every_event_takes_the_next_unbroken_sequence() {
    let batch: Vec<_> = (0..3).map(|offset| event_sequence(41, offset)).collect();
    assert_eq!(batch, [Some(41), Some(42), Some(43)]);
    assert_eq!(event_sequence(u64::MAX, 0), Some(u64::MAX));
    assert_eq!(event_sequence(u64::MAX, 1), None);
}

#[test]
fn only_an_access_revision_uses_the_grant_append() {
    assert_eq!(
        grant_event_admitted(GrantEvent::<_, &str>::AccessRevised("scope")),
        Ok("scope")
    );
    assert_eq!(
        grant_event_admitted(GrantEvent::<&str, _>::Other("granted")),
        Err(GrantEvent::Other("granted"))
    );
}
