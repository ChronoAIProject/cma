#![cfg(feature = "reporting")]

use cma_usage::{
    allocated_transport::{Custody, MissingRange, TransportError},
    nyxid_wire::{cursor, receipt},
};
use serde_json::{json, to_vec, Value};

const STREAM: &str = "de305d54-75b4-431b-adb2-eb6b9e546014";
const OTHER_STREAM: &str = "12345678-1234-4234-8234-123456789abc";

fn page() -> Value {
    json!({
        "stream_id": STREAM,
        "contiguous_custody_sequence": "2",
        "custody_chain_head": "a".repeat(64),
        "contiguous_validated_sequence": "1",
        "validated_chain_head": "b".repeat(64),
        "highest_received_sequence": "9",
        "missing_ranges": [{"first":"3","last":"4"},{"first":"8","last":"9"}],
        "next_page": null,
    })
}

#[test]
fn nyxid_cursor_keeps_the_page_fields_and_missing_ranges() {
    let mut input = page();
    input["next_page"] = json!("opaque+page+/=");
    let bytes = to_vec(&input).unwrap();
    let (page, next) = cursor(&bytes, STREAM).unwrap();

    assert_eq!(page.stream_id, STREAM);
    assert_eq!(page.contiguous_sequence, "2");
    assert_eq!(page.validated_sequence, "1");
    assert_eq!(page.highest_sequence, "9");
    assert_eq!(page.head_digest, Some("a".repeat(64)));
    assert_eq!(page.validated_head_digest, Some("b".repeat(64)));
    assert_eq!(
        page.missing_ranges,
        [
            MissingRange {
                from: "3".into(),
                through: "4".into()
            },
            MissingRange {
                from: "8".into(),
                through: "9".into()
            }
        ]
    );
    assert_eq!(next.as_deref(), Some("opaque+page+/="));
    assert_eq!(cursor(&bytes, OTHER_STREAM), Err(TransportError::Invalid));
}

#[test]
fn nyxid_cursor_checks_sequences_heads_and_token_bytes() {
    let mut input = page();
    let token = "é".repeat(2048);
    input["next_page"] = json!(token);
    let (_, next) = cursor(&to_vec(&input).unwrap(), STREAM).unwrap();
    assert_eq!(next.as_deref(), Some(token.as_str()));
    input["next_page"] = json!(format!("{token}x"));
    assert_eq!(
        cursor(&to_vec(&input).unwrap(), STREAM),
        Err(TransportError::Invalid)
    );
    for (field, value) in [
        ("contiguous_validated_sequence", json!("01")),
        ("contiguous_validated_sequence", json!("0")),
        ("validated_chain_head", Value::Null),
        ("next_page", json!("")),
        (
            "missing_ranges",
            json!([{"first":"8","last":"9"},{"first":"3","last":"4"}]),
        ),
        ("unexpected", json!(true)),
    ] {
        let mut input = page();
        input[field] = value;
        assert_eq!(
            cursor(&to_vec(&input).unwrap(), STREAM),
            Err(TransportError::Invalid),
            "{field}"
        );
    }
}

#[test]
fn nyxid_receipt_requires_the_original_processing_and_receipt_envelopes() {
    let response = json!({
        "receipt": {
            "receipt_id": OTHER_STREAM,
            "event_id": "event-fixture",
            "stream_id": STREAM,
            "sequence": "7",
            "payload_digest": "c".repeat(64),
            "accepted_at_ms": "123",
            "custody": "persisted"
        },
        "processing": {
            "validation_status": "waiting_for_predecessor",
            "validation_reason": null,
            "owner_status": "owner_unresolved",
            "financial_status": "nonbillable_shadow"
        }
    });
    let decoded = receipt(&to_vec(&response).unwrap()).unwrap();
    assert_eq!(decoded.receipt_id, OTHER_STREAM);
    assert_eq!(decoded.event_id, "event-fixture");
    assert_eq!(decoded.stream_id, STREAM);
    assert_eq!(decoded.sequence, "7");
    assert_eq!(decoded.payload_digest, "c".repeat(64));
    assert_eq!(decoded.accepted_at_ms, "123");
    assert_eq!(decoded.custody, Custody::Persisted);
    for (field, value) in [("processing", Value::Null), ("unknown", json!("wire"))] {
        let mut input = response.clone();
        input[field] = value;
        assert_eq!(
            receipt(&to_vec(&input).unwrap()),
            Err(TransportError::Invalid)
        );
    }
    for envelope in ["receipt", "processing"] {
        let mut input = response.clone();
        input[envelope]["unknown"] = json!("wire");
        assert_eq!(
            receipt(&to_vec(&input).unwrap()),
            Err(TransportError::Invalid)
        );
    }
}
