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
