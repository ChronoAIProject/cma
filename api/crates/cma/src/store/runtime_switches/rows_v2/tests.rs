use cma_runtime_policy::versioned::{AcceptanceRegistry, DecisionSource};
use mongodb::bson::{doc, Bson};

use super::*;
use crate::store::runtime_switches::rows;

const V1_POLICY: &str =
    include_str!("../../../../../cma-runtime-policy/tests/fixtures/v1/policy-row.json");
const V1_RECEIPT: &str =
    include_str!("../../../../../cma-runtime-policy/tests/fixtures/v1/receipt-row.json");
const EPOCH: &str = "00000000-0000-0000-0000-000000000001";
const OPERATION: &str = "00000000-0000-0000-0000-000000000002";
const REVISION: i64 = 9_007_199_254_740_993;

fn fixture(text: &str) -> Document {
    let value: serde_json::Value = serde_json::from_str(text).unwrap();
    Bson::try_from(value)
        .unwrap()
        .as_document()
        .unwrap()
        .clone()
}

fn roundtrip(document: &Document) -> Document {
    bson::deserialize_from_slice(&bson::serialize_to_vec(document).unwrap()).unwrap()
}

fn version_fields() -> Document {
    doc! {
        "epoch": EPOCH,
        "revision": REVISION,
        "document_schema_version": DOCUMENT_VERSION,
        "registry_version": REGISTRY_VERSION,
        "profile": PROFILE,
        "environment": "staging",
        "defaults_digest": AcceptanceRegistry::defaults_digest(Environment::Staging).unwrap(),
    }
}

fn policy_document() -> Document {
    let mut document = version_fields();
    let decisions: Vec<_> = AcceptanceRegistry::keys(Scope::AgentManager)
        .map(|key| {
            doc! {
                "key": key.spec().name,
                "decision": bson::serialize_to_document(&AcceptanceDecision::startup(false, true)).unwrap(),
            }
        })
        .collect();
    document.extend(doc! {
        "_id": SINGLETON,
        "legacy_overrides": {"CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED": false},
        "decisions": decisions,
        "updated_at": DateTime::from_millis(1234),
        "last_change_id": OPERATION,
    });
    document
}

fn receipt_document() -> Document {
    let mut document = version_fields();
    document.extend(doc! {
        "_id": format!("{EPOCH}:{OPERATION}"),
        "operation_id": OPERATION,
        "actor": "fixture-operator",
        "committed_at": DateTime::from_millis(1234),
        "reason_code": "restore_default",
        "issue_number": 1_i64,
        "changes": [
            {
                "key": AcceptanceKey::ToolExitCodes.spec().name,
                "before": {"override_value": false, "effective": false},
                "after": {"override_value": Bson::Null, "effective": false},
            }
        ],
        "request_digest": "ab".repeat(32),
    });
    document
}

#[test]
fn original_bson_documents_still_use_the_original_reader() {
    let policy_document = roundtrip(&fixture(V1_POLICY));
    let receipt_document = roundtrip(&fixture(V1_RECEIPT));
    let policy = rows::stored(policy_document.clone()).unwrap();
    let (_, receipt) = rows::receipt(receipt_document.clone()).unwrap();
    assert_eq!(policy.version.revision.get(), REVISION);
    assert_eq!(receipt.version, policy.version);
    assert_eq!(receipt.diff[0].before_override, Some(false));
    assert_eq!(receipt.diff[0].after_override, None);
    assert!(stored(policy_document).is_err());
    assert!(super::receipt(receipt_document).is_err());
}

#[test]
fn expanded_policy_preserves_bson_identity_and_legacy_overrides() {
    let document = roundtrip(&policy_document());
    assert!(rows::stored(document.clone()).is_err());
    let stored = stored(document).unwrap();
    let key = AcceptanceKey::ToolExitCodes;
    let decision = stored.snapshot.decisions().get(key).unwrap();
    assert_eq!(stored.snapshot.version().revision.get(), REVISION);
    assert_eq!(stored.snapshot.binding().environment, Environment::Staging);
    assert_eq!(decision.enabled, Some(false));
    assert_eq!(decision.source, DecisionSource::StartupExplicit);
    assert_eq!(
        stored
            .legacy_overrides
            .get(cma_runtime_policy::RuntimeSwitchKey::OutboundMessages),
        Some(false)
    );
    assert_eq!(stored.updated_at.timestamp_millis(), 1234);
    assert_eq!(stored.last_change_id.to_string(), OPERATION);
    assert_eq!(
        roundtrip(&super::policy_document(&stored).unwrap()),
        policy_document()
    );
}

#[test]
fn expanded_policy_refuses_duplicate_keys_and_foreign_profile_metadata() {
    let policy = policy_document();
    let mut duplicate = policy.clone();
    let decisions = duplicate.get_array_mut("decisions").unwrap();
    decisions[1] = decisions[0].clone();
    let mut foreign = policy.clone();
    foreign.insert("environment", "production");
    let mut revision = policy;
    revision.insert("revision", 1_i32);
    for document in [duplicate, foreign, revision] {
        assert!(matches!(
            stored(roundtrip(&document)),
            Err(SwitchFailure::Malformed)
        ));
    }
}

#[test]
fn expanded_receipt_keeps_the_recorded_reset_value_and_profile() {
    let document = roundtrip(&receipt_document());
    assert!(rows::receipt(document.clone()).is_err());
    let receipt = receipt(document).unwrap();
    assert_eq!(receipt.id.operation_id.to_string(), OPERATION);
    assert_eq!(receipt.version.revision.get(), REVISION);
    assert_eq!(receipt.environment, Environment::Staging);
    assert_eq!(receipt.actor.as_str(), "fixture-operator");
    assert_eq!(receipt.committed_at.timestamp_millis(), 1234);
    assert_eq!(receipt.reason, ChangeReason::RestoreDefault);
    assert_eq!(receipt.issue_number, Some(1));
    assert_eq!(receipt.request_digest, "ab".repeat(32));
    let change = &receipt.changes[0];
    assert_eq!(change.before.override_value, Some(false));
    assert_eq!(change.after.override_value, None);
    assert!(!change.after.effective);
    assert_eq!(
        roundtrip(&super::receipt_document(&receipt).unwrap()),
        receipt_document()
    );
}

#[test]
fn expanded_receipt_refuses_inconsistent_historical_values_and_operation_ids() {
    let document = receipt_document();
    let mut inconsistent = document.clone();
    inconsistent.get_array_mut("changes").unwrap()[0]
        .as_document_mut()
        .unwrap()
        .get_document_mut("before")
        .unwrap()
        .insert("effective", true);
    let mut wrong_id = document;
    wrong_id.insert("_id", EPOCH);
    for invalid in [inconsistent, wrong_id] {
        assert!(matches!(
            receipt(roundtrip(&invalid)),
            Err(SwitchFailure::Malformed)
        ));
    }
}
