use bson::doc;
use cma_access::{
    execution_records::{decode, encode, update_record},
    revocations::ExecutionError,
};

#[test]
fn retained_envelopes_preserve_wire_values_and_bounds() {
    use serde_json::{json, Value};

    let record = json!({"epoch":2,"state":"open"});
    let row = doc! {"_id":"row_a","protocol":1_i32,"record":r#"{"epoch":2,"state":"open"}"#};
    assert_eq!(encode("row_a", &record), Ok(row.clone()));
    assert_eq!(decode::<Value>(&row), Ok(record));
    assert_eq!(
        update_record(row),
        doc! {"$set":{"protocol":1_i32,"record":r#"{"epoch":2,"state":"open"}"#}}
    );
    let boundary = "x".repeat(65_534);
    let encoded = encode("row_b", &boundary).unwrap();
    assert_eq!(
        encoded.get_str("record").unwrap(),
        format!("\"{boundary}\"")
    );
    assert_eq!(decode::<String>(&encoded), Ok(boundary));
    let oversized = "x".repeat(65_535);
    assert_eq!(encode("row_b", &oversized), Err(ExecutionError::Capacity));
    assert_eq!(
        decode::<String>(&doc! {"protocol":1_i32,"record":format!("\"{oversized}\"")}),
        Err(ExecutionError::Corrupt)
    );
    for invalid in [
        doc! {"protocol":1_i64,"record":"null"},
        doc! {"protocol":2_i32,"record":"null"},
        doc! {"protocol":1_i32,"record":"{"},
        doc! {"protocol":1_i32},
    ] {
        assert_eq!(decode::<Value>(&invalid), Err(ExecutionError::Corrupt));
    }
}

#[test]
fn activation_latch_requires_matching_retained_receipt() {
    use cma_access::execution_records::{activation_records, ActivationReceipt, ActivationStateV1};
    use cma_access::revocations::ExecutionError;
    use cma_runtime_wire::resource_execution_protocol::Generation;

    let active = ActivationStateV1::Activated {
        epoch: Generation::new(17).unwrap(),
    };
    let inactive = ActivationStateV1::NeverActivated;
    assert_eq!(
        activation_records(None, ActivationReceipt::Missing),
        Ok(None)
    );
    assert_eq!(
        activation_records(Some(inactive.clone()), ActivationReceipt::Missing),
        Ok(Some(inactive.clone()))
    );
    assert_eq!(
        activation_records(Some(active.clone()), ActivationReceipt::Matching),
        Ok(Some(active.clone()))
    );
    for (latch, receipt) in [
        (None, ActivationReceipt::Matching),
        (Some(inactive), ActivationReceipt::Matching),
        (Some(active.clone()), ActivationReceipt::Missing),
        (Some(active), ActivationReceipt::Mismatched),
    ] {
        assert_eq!(activation_records(latch, receipt), Err(ExecutionError::Corrupt));
    }
    assert_eq!(
        serde_json::to_string(&ActivationStateV1::NeverActivated).unwrap(),
        r#"{"state":"never_activated"}"#
    );
    let stored = r#"{"state":"activated","epoch":17}"#;
    assert_eq!(
        serde_json::from_str::<ActivationStateV1>(stored).unwrap(),
        ActivationStateV1::Activated {
            epoch: Generation::new(17).unwrap(),
        }
    );
    let malformed = r#"{"state":"activated","epoch":17,"unknown":true}"#;
    assert!(serde_json::from_str::<ActivationStateV1>(malformed).is_err());
}
