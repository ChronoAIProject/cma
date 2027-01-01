use cma_sandbox_contract::provider_finality::provider_handle_matches;

#[test]
fn provision_handle_matches_exact_incarnation() {
    assert!(provider_handle_matches(
        "legacy.name",
        "legacy.name",
        "unused"
    ));
    assert!(provider_handle_matches(
        "agent-sandbox:name:uid",
        "name",
        "uid"
    ));

    for (handle, name, uid) in [
        ("other", "name", "uid"),
        ("agent-sandbox:other:uid", "name", "uid"),
        ("agent-sandbox:name:other", "name", "uid"),
        ("agent-sandbox:name:uid:", "name", "uid"),
        ("agent-sandbox:name.uid", "name", "uid"),
        ("agent-sandbox:name:", "name", ""),
        ("agent-sandbox:-name:uid", "-name", "uid"),
        ("agent-sandbox:name:uid-", "name", "uid-"),
        ("agent-sandbox:Name:uid", "Name", "uid"),
    ] {
        assert!(!provider_handle_matches(handle, name, uid));
    }

    let maximum = "n".repeat(63);
    let oversized = "n".repeat(64);
    assert!(provider_handle_matches(
        &format!("agent-sandbox:{maximum}:uid"),
        &maximum,
        "uid",
    ));
    assert!(!provider_handle_matches(
        &format!("agent-sandbox:{oversized}:uid"),
        &oversized,
        "uid",
    ));
}

use cma_runtime_wire::home_volume::HomeVolumeScope;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_sandbox_contract::provider_finality::{
    RuntimeFinalityReceipt, RuntimeProviderIncarnation, RuntimeProvisionReceipt,
};
use serde_json::{Value, json};

const INVALID_SCOPE: &str = "home provider scope is invalid";
const INVALID_RECEIPT: &str = "provider finality receipt has invalid bound identity";

fn incarnation_json() -> Value {
    json!({
        "scope": "a".repeat(64),
        "namespace": "sandbox-ns",
        "name": "sandbox-name",
        "uid": "sandbox-uid",
        "generation": 3,
        "binding_resource_version": "4",
        "identity_sha256": "b".repeat(64)
    })
}

fn provision_json() -> Value {
    json!({
        "operation_id": "original-operation",
        "request_sha256": "c".repeat(64),
        "provider_response_sha256": "d".repeat(64),
        "handle": "agent-sandbox:sandbox-name:sandbox-uid",
        "incarnation": incarnation_json(),
        "pre_dispatch_list_version": "2"
    })
}

#[test]
fn incarnation_receipt_keeps_wire_scope_and_first_refusal() {
    let record = incarnation_json();
    let decoded: RuntimeProviderIncarnation = serde_json::from_value(record.clone()).unwrap();
    let scope: HomeVolumeScope = serde_json::from_value(record["scope"].clone()).unwrap();
    let constructed = RuntimeProviderIncarnation::new(
        scope.clone(),
        "sandbox-ns".into(),
        "sandbox-name".into(),
        "sandbox-uid".into(),
        3,
        "4".into(),
        "b".repeat(64),
    );
    assert_eq!(decoded, constructed);
    assert_eq!(decoded.scope(), &scope);
    assert_eq!(decoded.generation(), 3);
    assert_eq!(decoded.identity_sha256(), "b".repeat(64));
    assert_eq!(decoded.validate(), Ok(()));
    assert_eq!(serde_json::to_value(&decoded).unwrap(), record);

    for (field, value, reason) in [
        ("scope", json!("a".repeat(63)), INVALID_SCOPE),
        ("scope", json!("A".repeat(64)), INVALID_SCOPE),
        ("namespace", json!(" sandbox-ns"), INVALID_RECEIPT),
        ("name", json!(""), INVALID_RECEIPT),
        ("uid", json!("sandbox\u{0007}uid"), INVALID_RECEIPT),
        ("generation", json!(0), INVALID_RECEIPT),
        (
            "binding_resource_version",
            json!("x".repeat(513)),
            INVALID_RECEIPT,
        ),
        ("identity_sha256", json!("B".repeat(64)), INVALID_RECEIPT),
    ] {
        let mut changed = record.clone();
        changed[field] = value;
        let wrong: RuntimeProviderIncarnation = serde_json::from_value(changed).unwrap();
        assert_eq!(
            wrong.validate(),
            Err(WireValueError::Rejected(reason.into())),
            "{field}"
        );
    }

    let mut wrong = record.clone();
    wrong["scope"] = json!("short");
    wrong["generation"] = json!(0);
    let decoded: RuntimeProviderIncarnation = serde_json::from_value(wrong).unwrap();
    assert_eq!(
        decoded.validate(),
        Err(WireValueError::Rejected(INVALID_SCOPE.into()))
    );

    let mut unknown = record;
    unknown["unexpected"] = json!(true);
    assert!(serde_json::from_value::<RuntimeProviderIncarnation>(unknown).is_err());
}

#[test]
fn provision_receipt_keeps_the_original_wire_fields_and_refusals() {
    let record = provision_json();
    let decoded: RuntimeProvisionReceipt = serde_json::from_value(record.clone()).unwrap();
    let constructed = RuntimeProvisionReceipt::new(
        "original-operation".into(),
        "c".repeat(64),
        "d".repeat(64),
        RuntimeHandle::new("agent-sandbox:sandbox-name:sandbox-uid"),
        serde_json::from_value(incarnation_json()).unwrap(),
        "2".into(),
    );
    assert_eq!(decoded, constructed);
    assert_eq!(decoded.validate(), Ok(()));
    assert_eq!(serde_json::to_value(&decoded).unwrap(), record);
    for (field, value) in [
        ("operation_id", json!("")),
        ("pre_dispatch_list_version", json!("2 ")),
        ("request_sha256", json!("C".repeat(64))),
        ("provider_response_sha256", json!("d".repeat(63))),
        ("handle", json!("agent-sandbox:sandbox-name:other-uid")),
    ] {
        let mut changed = record.clone();
        changed[field] = value;
        let wrong: RuntimeProvisionReceipt = serde_json::from_value(changed).unwrap();
        assert_eq!(
            wrong.validate(),
            Err(WireValueError::Rejected(INVALID_RECEIPT.into())),
            "{field}"
        );
    }

    let mut invalid = record.clone();
    invalid["incarnation"]["scope"] = json!("not-a-scope");
    invalid["operation_id"] = json!("");
    let invalid: RuntimeProvisionReceipt = serde_json::from_value(invalid).unwrap();
    assert_eq!(
        invalid.validate(),
        Err(WireValueError::Rejected(INVALID_SCOPE.into()))
    );

    let mut unknown = record;
    unknown["unexpected"] = json!(true);
    assert!(serde_json::from_value::<RuntimeProvisionReceipt>(unknown).is_err());
}

#[test]
fn finality_receipt_keeps_original_provision_and_rejects_malformed_finality() {
    let record = json!({
        "original": provision_json(),
        "delete_operation_id": "delete-operation",
        "delete_resource_version": "6",
        "delete_response_sha256": "e".repeat(64),
        "absent_runtime_list_version": "7",
        "absent_owned_pods_list_version": "8"
    });
    let decoded: RuntimeFinalityReceipt = serde_json::from_value(record.clone()).unwrap();
    let constructed = RuntimeFinalityReceipt::new(
        serde_json::from_value(provision_json()).unwrap(),
        "delete-operation".into(),
        "6".into(),
        "e".repeat(64),
        "7".into(),
        "8".into(),
    );
    assert_eq!(decoded, constructed);
    assert_eq!(decoded.delete_response_sha256(), "e".repeat(64));
    assert_eq!(decoded.validate(), Ok(()));
    assert_eq!(serde_json::to_value(&decoded).unwrap(), record);
    for (field, value) in [
        ("delete_operation_id", json!("")),
        ("delete_resource_version", json!(" 6")),
        ("delete_response_sha256", json!("E".repeat(64))),
        ("absent_runtime_list_version", json!("7 ")),
        ("absent_owned_pods_list_version", json!("")),
    ] {
        let mut changed = record.clone();
        changed[field] = value;
        let wrong: RuntimeFinalityReceipt = serde_json::from_value(changed).unwrap();
        assert_eq!(
            wrong.validate(),
            Err(WireValueError::Rejected(INVALID_RECEIPT.into())),
            "{field}"
        );
    }

    let mut invalid = record.clone();
    invalid["original"]["incarnation"]["scope"] = json!("not-a-scope");
    invalid["delete_operation_id"] = json!("");
    let invalid: RuntimeFinalityReceipt = serde_json::from_value(invalid).unwrap();
    assert_eq!(
        invalid.validate(),
        Err(WireValueError::Rejected(INVALID_SCOPE.into()))
    );

    let mut unknown = record;
    unknown["unexpected"] = json!(true);
    assert!(serde_json::from_value::<RuntimeFinalityReceipt>(unknown).is_err());
}

#[test]
fn provision_identity_compares_every_typed_field() {
    let original_value = provision_json();
    let original: RuntimeProvisionReceipt = serde_json::from_value(original_value.clone()).unwrap();
    assert!(original.matches_original(&original));
    for (field, value) in [
        ("operation_id", json!("other-operation")),
        ("request_sha256", json!("e".repeat(64))),
        ("provider_response_sha256", json!("f".repeat(64))),
        ("handle", json!("other-runtime")),
        ("pre_dispatch_list_version", json!("3")),
    ] {
        let mut changed = original_value.clone();
        changed[field] = value;
        let observed: RuntimeProvisionReceipt = serde_json::from_value(changed).unwrap();
        assert!(!observed.matches_original(&original), "{field}");
    }
    for (field, value) in [
        ("scope", json!("0".repeat(64))),
        ("namespace", json!("other-ns")),
        ("name", json!("other-name")),
        ("uid", json!("other-uid")),
        ("generation", json!(4)),
        ("binding_resource_version", json!("5")),
        ("identity_sha256", json!("1".repeat(64))),
    ] {
        let mut changed = original_value.clone();
        changed["incarnation"][field] = value;
        let observed: RuntimeProvisionReceipt = serde_json::from_value(changed).unwrap();
        assert!(!observed.matches_original(&original), "{field}");
    }
}
