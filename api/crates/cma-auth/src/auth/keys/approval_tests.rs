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
        (
            "credential_source",
            json!({"type":"personal","unexpected":true}),
        ),
        ("scopes", json!("read")),
        ("scopes", json!("read proxy:write")),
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

/// Ask whether the key may approve `calendar` for an Agent that has the two others.
async fn approves(rows: Value, services: Value, all_services: bool) -> bool {
    use axum::{extract::Path, routing::get, routing::post, Json, Router};
    let mut key = detail();
    key["allowed_service_ids"] = services;
    key["allow_all_services"] = all_services.into();
    let app = Router::new()
        .route("/api/v1/user-services", get(|| async { Json(rows) }))
        .route(
            "/api/v1/services",
            get(|| async { Json(json!([connection("other", "calendar", true)])) }),
        )
        .route(
            "/api/v1/api-keys/scope-plan",
            post(|Json(body): Json<Value>| async move {
                let mut plan = super::scope_plan_fixture("owner", &body, &[]);
                for grant in plan["services"].as_array_mut().unwrap() {
                    if grant["user_service_id"]
                        .as_str()
                        .unwrap()
                        .starts_with("org-")
                    {
                        grant["resource_owner"] = json!({"id":"org","type":"organization"});
                    }
                }
                let digest = serde_json::from_value::<super::scope_plan::ScopePlan>(plan.clone());
                plan["normalized_grant_digest"] = digest.unwrap().digest().into();
                Json(plan)
            }),
        )
        .route(
            "/api/v1/api-keys/{id}",
            get(|Path(_): Path<String>| async { Json(key) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let services = ["calendar", "llm", "tools"].map(layer2_core::ServiceId::new);
    let result = super::KeyIssuer::new(reqwest::Client::new(), endpoint, "test")
        .approval_scope(
            &layer2_core::SubjectId::new("owner"),
            "owner-credential",
            "key-a",
            &services,
            "cma",
            &["calendar".to_owned()],
        )
        .await;
    server.abort();
    match result {
        Ok(()) => true,
        Err(super::KeyIssuerError::UnexpectedAuthority) => false,
        Err(error) => panic!("unexpected approval error: {error}"),
    }
}

fn connection(id: &str, slug: &str, active: bool) -> Value {
    let catalog = if slug == "cma" { "cma" } else { "other" };
    json!({"id":id,"slug":slug,"catalog_service_id":catalog,"is_active":active})
}

#[tokio::test]
async fn approval_accepts_services_shared_by_a_person_and_an_organization() {
    let shared = json!([
        connection("own-cma", "cma", true),
        connection("org-cma", "cma", true),
        connection("own-llm", "llm", true),
        connection("org-llm", "llm", true),
        connection("own-tools", "tools", true),
        connection("org-tools", "tools", true),
        connection("own-calendar", "calendar", true)
    ]);
    // Neither the Agent's present services nor every CMA connection is needed.
    assert!(approves(shared.clone(), json!(["own-cma", "own-calendar"]), false).await);
    assert!(approves(shared.clone(), json!(["org-cma", "own-calendar"]), false).await);
    assert!(approves(shared.clone(), json!([]), true).await);
    assert!(!approves(shared.clone(), json!(["own-calendar"]), false).await);
    assert!(!approves(shared, json!(["own-cma", "own-llm", "own-tools"]), false).await);
}

#[tokio::test]
async fn approval_needs_every_active_connection_of_a_proposed_service() {
    let rows = |shared: bool| {
        json!([
            connection("own-cma", "cma", true),
            connection("own-llm", "llm", true),
            connection("own-tools", "tools", true),
            connection("own-calendar", "calendar", true),
            connection("org-calendar", "calendar", shared)
        ])
    };
    let both = json!(["own-cma", "own-calendar", "org-calendar"]);
    assert!(approves(rows(true), both, false).await);
    for one in ["own-calendar", "org-calendar"] {
        assert!(
            !approves(rows(true), json!(["own-cma", one]), false).await,
            "{one}"
        );
    }
    // A general grant covers the person's own connections only.
    assert!(!approves(rows(true), json!([]), true).await);
    assert!(approves(rows(false), json!(["own-cma", "own-calendar"]), false).await);
}

#[tokio::test]
async fn approval_checks_a_proposed_service_found_only_through_the_catalog() {
    let mut renamed = connection("own-calendar", "my-calendar", true);
    renamed["catalog_service_slug"] = "calendar".into();
    let rows = json!([
        connection("own-cma", "cma", true),
        connection("own-llm", "llm", true),
        connection("own-tools", "tools", true),
        renamed
    ]);
    assert!(approves(rows.clone(), json!(["own-cma", "own-calendar"]), false).await);
    assert!(!approves(rows, json!(["own-cma", "own-llm"]), false).await);
}
