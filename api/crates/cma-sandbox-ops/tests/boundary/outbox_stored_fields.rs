use cma_sandbox_ops::{
    outbox_stored_fields::*,
    outbox_stored_fields_rules::{stored_due_floor, StoredDue},
};
use cma_types::OutboxStatus;
use mongodb::bson::{doc, Bson, Document};

#[test]
fn stored_fields_preserve_lease_refusal_order() {
    let origin = || StoredLeaseOrigin {
        owner: "owner",
        operation: "operation",
        admitted_fence: 3,
        write_fence: 4,
    };
    let lease = || doc! {"op_fence":4_i32,"op_id":"operation","admitted_fence":3_i64};
    for (row, result) in [
        (doc! {}, Err(StoredFieldError::Superseded)),
        (doc! {"op_lease":null}, Err(StoredFieldError::Superseded)),
        (
            doc! {"op_lease":[]},
            Err(StoredFieldError::Invalid("lifecycle fence")),
        ),
        (
            doc! {"op_lease":{"op_fence":-1_i64}},
            Err(StoredFieldError::Invalid("lifecycle fence")),
        ),
        (
            doc! {"op_lease":{"op_fence":2_i64}},
            Err(StoredFieldError::StaleFence),
        ),
        (
            doc! {"owner":"foreign","op_lease":{"op_fence":4_i64,"op_id":0}},
            Err(StoredFieldError::Superseded),
        ),
        (
            doc! {"owner":"owner","op_lease":{"op_fence":4_i64,"op_id":0}},
            Err(StoredFieldError::Invalid("stored string")),
        ),
        (
            doc! {"owner":"owner","op_lease":{"op_fence":4_i64,"op_id":"  "}},
            Err(StoredFieldError::Invalid("empty or malformed identity")),
        ),
        (
            doc! {"owner":"owner","op_lease":{"op_fence":4_i64,"op_id":"foreign","admitted_fence":null}},
            Err(StoredFieldError::Superseded),
        ),
        (
            doc! {"owner":"owner","op_lease":{"op_fence":4_i64,"op_id":"operation","admitted_fence":null}},
            Err(StoredFieldError::Invalid("stored integer")),
        ),
        (
            doc! {"owner":"owner","op_lease":{"op_fence":4_i64,"op_id":"operation"}},
            Err(StoredFieldError::DuplicateConflict),
        ),
        (doc! {"owner":"owner","op_lease":lease()}, Ok(())),
    ] {
        assert_eq!(verify_origin_lease(&row, origin()), result, "{row}");
    }
    assert_eq!(
        verify_origin_lease(
            &doc! {},
            StoredLeaseOrigin {
                write_fence: u64::MAX,
                ..origin()
            }
        ),
        Err(StoredFieldError::Invalid("BSON integer range")),
    );
}

#[test]
fn stored_fields_decode_exact_bson_and_status() {
    let row = doc! {"narrow":-7_i32,"wide":i64::MAX,"wrong":7.0,"nested":{"a":1_i32}};
    assert_eq!(integer(&row, "narrow"), Ok(-7));
    assert_eq!(integer(&row, "wide"), Ok(i64::MAX));
    assert_eq!(optional_integer(&row, "absent"), Ok(None));
    assert_eq!(
        optional_integer(&row, "wrong"),
        Err(StoredFieldError::Invalid("stored integer"))
    );
    assert_eq!(
        optional_document(&row, "narrow"),
        Err(StoredFieldError::Invalid("stored document"))
    );
    assert_eq!(
        optional_document(&row, "nested"),
        Ok(row.get_document("nested").ok())
    );
    assert_eq!(encode(&row).unwrap(), row);
    assert_eq!(decode::<Document>(&row).unwrap(), row);
    for (text, wanted) in [
        ("guard_pending", OutboxStatus::GuardPending),
        ("pending", OutboxStatus::Pending),
        ("settled", OutboxStatus::Settled),
        ("dead_letter", OutboxStatus::DeadLetter),
    ] {
        assert_eq!(status(&doc! {"status":text}), Ok(wanted));
    }
    assert_eq!(
        status(&doc! {"status":"unknown"}),
        Err(StoredFieldError::Invalid("stored status"))
    );
    assert_eq!(
        status(&doc! {"status":"  "}),
        Err(StoredFieldError::Invalid("empty or malformed identity"))
    );
}

#[test]
fn stored_fields_keep_claim_and_attempt_evidence() {
    let row = doc! {"claim_revision":7_i32,"attempts":4_i64,
    "claim":{"member":"", "expires_at_ms":5_i64,"invalid_metadata":false}};
    let claim = read_claim_metadata(&row);
    assert_eq!(claim.revision, Some(7));
    assert!(!claim.valid);
    assert_eq!(stored_attempts(&row), Ok(4));
    assert_eq!(
        stored_attempts(&doc! {"attempts":-1_i32}),
        Err(StoredFieldError::Invalid("stored attempts"))
    );
}

#[test]
fn stored_fields_match_the_original_subset() {
    let envelope = doc! {"a":1_i32,"b":{"x":true,"y":null}};
    for row in [
        doc! {"b":{"y":null,"x":true},"a":1_i32,"extra":true},
        doc! {"a":Bson::Int64(1),"b":{"x":true,"y":null}},
        doc! {"a":1_i32},
        doc! {"a":1_i32,"b":{"x":true,"y":null,"unexpected":0}},
    ] {
        let previous = envelope
            .iter()
            .all(|(field, value)| row.get(field) == Some(value));
        assert_eq!(same_identity(&row, &envelope), previous);
    }
    assert!(same_identity(&doc! {}, &doc! {}));
}

#[test]
fn stored_fields_retain_retry_and_deferral_payload() {
    match stored_due_floor(StoredDue::<u8, u8, u8>::Retry(7, 3), 9) {
        StoredDue::Retry(due, error) => assert_eq!((due, error), (9, 3)),
        other => panic!("unexpected result {other:?}"),
    }
    match stored_due_floor(StoredDue::<u8, u8, u8>::Defer(11, 4), 9) {
        StoredDue::Defer(due, anchor) => assert_eq!((due, anchor), (11, 4)),
        other => panic!("unexpected result {other:?}"),
    }
    assert!(matches!(
        stored_due_floor(StoredDue::<u8, u8, u8>::Unchanged(5), 9),
        StoredDue::Unchanged(5),
    ));
}
