use super::approval::ApprovalKey;
use serde_json::{json, Value};

fn detail() -> Value {
    json!({"id":"key-a","credential_source":{"type":"personal"},"purpose":"general",
        "scopes":"proxy read","is_active":true,"state_version":1,"allow_all_services":false,
        "allow_all_nodes":false,"allow_auto_connected_services":false,
        "allowed_service_ids":["cma-connection","first","second"],"allowed_node_ids":["node"],
        "rotation_predecessor_id":null})
}

fn covers(value: Value) -> bool {
    let key: ApprovalKey = serde_json::from_value(value).unwrap();
    let request = json!({"selected_service_ids":["cma-connection","first","second"]});
    let plan = super::scope_plan_fixture("owner", &request, &["node"]);
    let plan = serde_json::from_value(plan).unwrap();
    key.current("key-a")
        && ["cma-connection", "first", "second"]
            .iter()
            .all(|id| key.covers(&plan, id))
}

#[test]
fn proxy_approval_requires_explicit_cma_service_and_node_grants() {
    assert!(covers(detail()));
    for (field, value) in [
        ("allowed_service_ids", json!(["first", "second"])),
        ("allowed_service_ids", json!(["cma-connection", "first"])),
        ("allowed_node_ids", json!([])),
        ("allowed_node_ids", json!(["node", "node"])),
        (
            "allowed_service_ids",
            json!(["cma-connection", "first", "second", "first"]),
        ),
    ] {
        let mut bad = detail();
        bad[field] = value;
        assert!(!covers(bad), "{field}");
    }
}

#[test]
fn proxy_approval_service_and_node_wildcards_are_independent() {
    let mut value = detail();
    value["allowed_service_ids"] = json!([]);
    value["allowed_node_ids"] = json!([]);
    value["allow_all_services"] = true.into();
    assert!(!covers(value.clone()));
    value["allow_all_nodes"] = true.into();
    assert!(covers(value.clone()));
    value["allow_all_services"] = false.into();
    assert!(!covers(value));
}

#[test]
fn proxy_approval_auto_grant_needs_provider_evidence_and_preserves_explicit_grants() {
    let mut value = detail();
    value["allow_auto_connected_services"] = true.into();
    assert!(covers(value.clone()));
    value["allowed_service_ids"] = json!(["cma-connection", "first"]);
    assert!(!covers(value.clone()));
    let key: ApprovalKey = serde_json::from_value(value).unwrap();
    let mut plan = super::scope_plan_fixture(
        "owner",
        &json!({"selected_service_ids":["second"]}),
        &["node"],
    );
    plan["services"][0]["auto_connected"] = true.into();
    let plan = serde_json::from_value(plan).unwrap();
    assert!(key.covers(&plan, "second"));
    assert!(!key.covers(&plan, "unresolved"));
}

#[test]
fn proxy_approval_requires_only_nodes_for_the_selected_connection() {
    let key: ApprovalKey = serde_json::from_value(detail()).unwrap();
    let mut plan = super::scope_plan_fixture(
        "owner",
        &json!({"selected_service_ids":["first","second"]}),
        &["node"],
    );
    plan["services"][1]["node_grant"]["node_ids"] = json!(["prior-node"]);
    plan["allowed_node_ids"] = json!(["node", "prior-node"]);
    let plan = serde_json::from_value(plan).unwrap();
    assert!(key.covers(&plan, "first"));
    assert!(!key.covers(&plan, "second"));
}

#[test]
fn proxy_approval_requires_current_personal_key_detail() {
    for (field, value) in [
        ("id", json!("another")),
        ("credential_source", json!({"type":"org"})),
        ("scopes", json!("read")),
        ("purpose", json!("scheduled")),
        ("is_active", json!(false)),
        ("state_version", json!(0)),
        ("expires_at", json!("2000-01-01T00:00:00Z")),
        ("expires_at", json!("invalid")),
    ] {
        let mut bad = detail();
        bad[field] = value;
        assert!(!covers(bad), "{field}");
    }
}
