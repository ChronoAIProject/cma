#![cfg(feature = "reporting")]

use cma_usage::allocated_outbox::FrozenUsageEvent;
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Document};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const EVENT: &str = "00112233-4455-4677-0899-aabbccddeeff";
const STREAM: &str = "00112233-4455-4677-8899-aabbccddeeff";

fn fixture(sequence: &str, produced_at_ms: &str) -> Value {
    json!({
        "schema_version": 1, "event_id": EVENT, "stream_id": STREAM,
        "sequence": sequence, "produced_at_ms": produced_at_ms,
        "producer_namespace": "fixture",
    })
}

fn retained(payload: Vec<u8>, sequence: i64) -> Document {
    doc! {
        "_id": EVENT, "stream_id": STREAM, "sequence": sequence,
        "digest": format!("{:x}", Sha256::digest(&payload)),
        "document_schema_version": 1_i64, "charge_disposition": "nonbillable_shadow",
        "payload": Binary { subtype: BinarySubtype::Generic, bytes: payload },
    }
}

#[test]
fn retained_outbox_keeps_exact_bytes_and_legacy_optional_fields() {
    let value = fixture("9223372036854775807", "0");
    let payload = serde_json_canonicalizer::to_vec(&value).unwrap();
    let valid = retained(payload.clone(), i64::MAX);
    let event = FrozenUsageEvent::read(&valid).unwrap();
    assert_eq!(event.payload, payload);
    assert_eq!(event.event_id, EVENT);
    assert_eq!(event.sequence, i64::MAX as u64);
    assert_eq!(event.produced_at_ms, 0);

    let mut wrong_digest = valid.clone();
    wrong_digest.insert("digest", "0".repeat(64));
    assert!(FrozenUsageEvent::read(&wrong_digest).is_err());

    let mut wrong_owner = valid.clone();
    wrong_owner.insert("owner", "another-owner");
    assert!(FrozenUsageEvent::read(&wrong_owner).is_err());

    let mut wrong_bson_version = valid;
    wrong_bson_version.insert("document_schema_version", 1_i32);
    assert!(FrozenUsageEvent::read(&wrong_bson_version).is_err());
}

#[test]
fn retained_outbox_rejects_noncanonical_payload_and_decimal_text() {
    let canonical = serde_json_canonicalizer::to_vec(&fixture("1", "0")).unwrap();
    let mut changed = canonical;
    changed.push(b'\n');
    assert!(FrozenUsageEvent::read(&retained(changed, 1)).is_err());

    for sequence in ["+1", "01", "0", "9223372036854775808"] {
        let bytes = serde_json_canonicalizer::to_vec(&fixture(sequence, "0")).unwrap();
        assert!(
            FrozenUsageEvent::read(&retained(bytes, 1)).is_err(),
            "{sequence}"
        );
    }
}
