use cma_core_store::restart_acceptance_receipt::decode;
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
    let not_requested = || panic!("invalid receipt must not request an operation identity");
    let mut row = doc! {
        "_id": stored_key(), "document_schema_version": 1_i64,
        "fingerprint": frame(vec![0x34; 32]), "outcome": false,
    };
    assert_eq!(
        decode(&claim(), &row, 1, not_requested),
        Err(AgentControlStoreError::Conflict)
    );
    row.insert("document_schema_version", 1_i32);
    assert_eq!(decode(&claim(), &row, 1, not_requested), Err(bad_receipt()));
    row.insert("document_schema_version", 1_i64);
    row.insert(
        "_id",
        doc! {
            "key": "fixture-restart", "operation": "agent:owner-restart:fixture-agent",
            "subject": "fixture-owner",
        },
    );
    assert_eq!(
        decode(&claim(), &row, 1, not_requested),
        Err(AgentControlStoreError::Conflict)
    );
    row.get_document_mut("_id")
        .unwrap()
        .insert("extra", "unknown");
    assert_eq!(decode(&claim(), &row, 1, not_requested), Err(bad_receipt()));
    row.insert("_id", stored_key());
    row.insert("fingerprint", frame(vec![0x12; 31]));
    assert_eq!(
        decode(&claim(), &row, 1, not_requested),
        Err(AgentControlStoreError::Conflict)
    );
    row.remove("fingerprint");
    assert_eq!(decode(&claim(), &row, 1, not_requested), Err(bad_receipt()));
}

#[test]
fn receipt_keeps_its_exact_stored_identity() {
    let claim = claim();
    let outcome = historical_outcome();
    let acceptance = decode(&claim, &receipt(&outcome), 1, || OPERATION.into()).unwrap();
    assert_eq!(acceptance.operation_id, OPERATION);
    let mut mismatch = outcome;
    mismatch["operation_id"] = json!("fixture-other-operation");
    assert_eq!(
        decode(&claim, &receipt(&mismatch), 1, || OPERATION.into()),
        Err(bad_receipt())
    );
}

#[test]
fn historical_receipt_requires_exact_source_shape_and_positive_revisions() {
    let claim = claim();
    let valid = historical_outcome();
    let acceptance = decode(&claim, &receipt(&valid), 1, || OPERATION.into()).unwrap();
    assert_eq!(acceptance.revision, 7);
    assert_eq!(acceptance.next_incarnation, 3);
    assert!(acceptance.source.is_none());

    let mut zero_revision = valid.clone();
    zero_revision["source"]["sandbox_revision"] = json!(0);
    let mut wrong_object = valid.clone();
    wrong_object["source"]["predecessor_close"] = json!(false);
    let mut empty_conversation = valid.clone();
    empty_conversation["source"]["conversation_id"] = json!("");
    let mut extra_field = valid;
    extra_field["source"]["unknown"] = json!("extra");
    for outcome in [zero_revision, wrong_object, empty_conversation, extra_field] {
        assert_eq!(
            decode(&claim, &receipt(&outcome), 1, || OPERATION.into()),
            Err(bad_receipt())
        );
    }
}

#[test]
fn malformed_current_restart_source_cannot_enter_the_historical_codec() {
    let claim = claim();
    let mut current = historical_outcome();
    let source = current["source"].as_object_mut().unwrap();
    source.remove("runtime");
    source.insert(
        "stop".into(),
        json!({"originating_fence": "not an integer"}),
    );
    assert_eq!(
        decode(&claim, &receipt(&current), 1, || panic!(
            "a malformed outcome has no replay identity"
        )),
        Err(bad_receipt()),
    );

    let mut absent = historical_outcome();
    absent.as_object_mut().unwrap().remove("source");
    assert_eq!(
        decode(&claim, &receipt(&absent), 1, || panic!(
            "an absent source has no replay identity"
        )),
        Err(bad_receipt()),
    );
    let legacy = decode(&claim, &receipt(&historical_outcome()), 1, || {
        OPERATION.into()
    })
    .unwrap();
    assert!(legacy.source.is_none());
}
