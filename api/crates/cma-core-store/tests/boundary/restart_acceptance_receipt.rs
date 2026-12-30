use cma_core_store::restart_acceptance_receipt::{decode, encode, key, operation_id};
use layer2_core::{sandbox::store::AgentControlStoreError, OperationClaim, SubjectId};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Document};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime};

const OPERATION: &str = "arst_1618f55918d54fa471fb234bdfb9d5389f215feaaf6d82e445991d42cbad3cf9";

fn claim() -> OperationClaim {
    OperationClaim::new(
        SubjectId::new("fixture-owner"),
        "agent:owner-restart:fixture-agent",
        "fixture-restart",
        [0x12; 32],
        SystemTime::UNIX_EPOCH,
        Duration::ZERO,
    )
}

fn frame(bytes: Vec<u8>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    }
}

fn stored_key() -> Document {
    doc! {
        "subject": "fixture-owner",
        "operation": "agent:owner-restart:fixture-agent",
        "key": "fixture-restart",
    }
}

fn historical_outcome() -> Value {
    json!({
        "operation_id": OPERATION,
        "agent_id": "fixture-agent",
        "worktree_id": "fixture-worktree",
        "revision": 7,
        "accepted_at": "2026-01-01T00:00:00Z",
        "next_incarnation": 3,
        "predecessor_stop_operation": "fixture-stop",
        "source": {
            "conversation_id": "fixture-conversation",
            "runtime": {},
            "predecessor_open": {},
            "predecessor_close": {},
            "worktree_revision": 1,
            "workspace_revision": 2,
            "sandbox_revision": 3,
        },
    })
}

fn receipt(outcome: &Value) -> Document {
    doc! {
        "_id": stored_key(),
        "document_schema_version": 1_i64,
        "fingerprint": frame(vec![0x12; 32]),
        "outcome": frame(serde_json::to_vec(outcome).unwrap()),
    }
}

fn bad_receipt() -> AgentControlStoreError {
    AgentControlStoreError::Corrupt("stored Agent restart acceptance is invalid".into())
}

#[test]
fn receipt_refuses_bad_envelopes_before_reading_the_outcome() {
    let mut row = doc! {
        "_id": stored_key(), "document_schema_version": 1_i64,
        "fingerprint": frame(vec![0x34; 32]), "outcome": false,
    };
    assert_eq!(
        decode(&claim(), &row, 1),
        Err(AgentControlStoreError::Conflict)
    );
    row.insert("document_schema_version", 1_i32);
    assert_eq!(decode(&claim(), &row, 1), Err(bad_receipt()));
    row.insert("document_schema_version", 1_i64);
    row.remove("fingerprint");
    assert_eq!(decode(&claim(), &row, 1), Err(bad_receipt()));
}

#[test]
fn receipt_keeps_its_exact_stored_identity() {
    let claim = claim();
    assert_eq!(key(&claim), stored_key());
    assert_eq!(operation_id(&claim), OPERATION);
    let outcome = historical_outcome();
    let acceptance = decode(&claim, &receipt(&outcome), 1).unwrap();
    assert_eq!(acceptance.operation_id, OPERATION);
    let encoded = encode(&claim, &acceptance, 1).unwrap();
    assert_eq!(encoded.get_document("_id").unwrap(), &stored_key());
    assert_eq!(encoded.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(
        encoded.get_binary_generic("fingerprint").unwrap(),
        &[0x12; 32]
    );
    let expected = concat!(
        r#"{"operation_id":"arst_1618f55918d54fa471fb234bdfb9d5389f215feaaf6d82e445991d42cbad3cf9","#,
        r#""agent_id":"fixture-agent","worktree_id":"fixture-worktree","revision":7,"#,
        r#""accepted_at":"2026-01-01T00:00:00Z","next_incarnation":3,"predecessor_stop_operation":"fixture-stop"}"#,
    );
    assert_eq!(
        encoded.get_binary_generic("outcome").unwrap(),
        expected.as_bytes()
    );
    let mut mismatch = outcome;
    mismatch["operation_id"] = json!("fixture-other-operation");
    assert_eq!(decode(&claim, &receipt(&mismatch), 1), Err(bad_receipt()));
}

#[test]
fn historical_receipt_requires_exact_source_shape_and_positive_revisions() {
    let claim = claim();
    let valid = historical_outcome();
    let acceptance = decode(&claim, &receipt(&valid), 1).unwrap();
    assert_eq!(acceptance.revision, 7);
    assert_eq!(acceptance.next_incarnation, 3);
    assert!(acceptance.source.is_none());

    let mut zero_revision = valid.clone();
    zero_revision["source"]["sandbox_revision"] = json!(0);
    let mut wrong_object = valid.clone();
    wrong_object["source"]["predecessor_close"] = json!(false);
    let mut extra_field = valid;
    extra_field["source"]["unknown"] = json!("extra");
    for outcome in [zero_revision, wrong_object, extra_field] {
        assert_eq!(decode(&claim, &receipt(&outcome), 1), Err(bad_receipt()));
    }
}
