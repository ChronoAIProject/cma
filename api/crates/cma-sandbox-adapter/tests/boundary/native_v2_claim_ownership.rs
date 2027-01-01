use cma_sandbox_adapter::{
    v2_claim_ownership::member_has_foreign_claim_controller, NATIVE_POOL_API_VERSION,
};
use kube::api::DynamicObject;
use serde_json::{json, Value};

#[test]
fn member_owner_keeps_the_actual_claim_uid_and_reference_kind() {
    let owner = |uid: &str| {
        json!({
            "apiVersion": NATIVE_POOL_API_VERSION,
            "kind": "SandboxClaim",
            "name": "original-claim",
            "uid": uid,
            "controller": true,
        })
    };
    let found = |owners: Value| {
        let member: DynamicObject = serde_json::from_value(json!({
            "apiVersion": NATIVE_POOL_API_VERSION,
            "kind": "Sandbox",
            "metadata": {"name": "member", "ownerReferences": owners},
        }))
        .unwrap();
        member_has_foreign_claim_controller(&member, "original")
    };
    assert!(found(json!([owner("original"), owner("foreign")])));
    assert!(found(json!([owner("foreign"), owner("original")])));
    assert!(!found(json!([])));
    for (field, value) in [
        ("apiVersion", json!("foreign.example/v1")),
        ("kind", json!("Sandbox")),
        ("uid", json!("")),
        ("controller", json!(false)),
    ] {
        let mut unrelated = owner("foreign");
        unrelated[field] = value;
        assert!(!found(json!([owner("original"), unrelated])), "{field}");
    }
}
