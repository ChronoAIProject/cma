use std::sync::Arc;

use axum::{extract::RawQuery, http::StatusCode, routing::get, Json, Router};
use layer2_core::sandbox::agent_access_catalog::CatalogLookup;
use serde_json::{json, Value};

use super::super::super::{SecretValue, StoreError, VisitorCredentialSource};
use super::*;

struct FixtureCredential;

#[async_trait::async_trait]
impl VisitorCredentialSource for FixtureCredential {
    async fn credential_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, StoreError> {
        assert_eq!(owner.as_str(), "fixture-owner");
        Ok(Some(SecretValue::new("fixture-owner-authority".into())))
    }
}

fn catalog_rows() -> Value {
    json!({"entries": [
        {"slug":"lean4human", "name":"Lean4Human", "base_url":"https://lean4human.org",
         "service_type":"http", "auth_method":"none", "offering_kind":"ai_service",
         "resource_uri":"https://identity.example.test/api/v1/proxy/s/lean4human",
         "openapi_spec_url":"https://lean4human.org/api/nyxid/openapi.json"},
        {"slug":"notes", "name":"Notes", "base_url":"https://notes.example.test/",
         "service_type":"http", "auth_method":"bearer"},
        {"slug":"private", "name":"Private", "base_url":"https://private.example.test/",
         "service_type":"http", "auth_method":"none"}
    ]})
}

fn service_rows(lean4human_id: &str) -> Value {
    json!({"services": [
        {"id":lean4human_id, "slug":"lean4human", "base_url":"https://lean4human.org",
         "service_type":"http", "auth_method":"none", "visibility":"public",
         "is_active":true, "service_category":"internal", "identity_propagation_mode":"jwt",
         "identity_jwt_audience":"https://lean4human.org", "forward_access_token":false,
         "inject_delegation_token":false,
         "openapi_spec_url":"https://lean4human.org/api/nyxid/openapi.json"},
        {"id":"catalog-notes", "slug":"notes", "base_url":"https://notes.example.test",
         "service_type":"http", "auth_method":"bearer", "visibility":"public",
         "is_active":true, "service_category":"connection", "identity_propagation_mode":"jwt",
         "identity_jwt_audience":"fixture-audience", "forward_access_token":false,
         "inject_delegation_token":false},
        {"id":"catalog-private", "slug":"private", "base_url":"https://private.example.test",
         "service_type":"http", "auth_method":"none", "visibility":"private",
         "is_active":true, "service_category":"internal", "identity_propagation_mode":"jwt",
         "identity_jwt_audience":"fixture-audience", "forward_access_token":false,
         "inject_delegation_token":false}
    ]})
}

async fn catalog(RawQuery(query): RawQuery) -> Result<Json<Value>, StatusCode> {
    match query.as_deref() {
        Some("include_all=true") => Ok(Json(catalog_rows())),
        None => Ok(Json(json!({"entries": []}))),
        Some(_) => Err(StatusCode::BAD_REQUEST),
    }
}

#[tokio::test]
async fn no_auth_service_is_listed_and_requestable() {
    let catalog_id = uuid::Uuid::new_v4().to_string();
    let metadata = service_rows(&catalog_id);
    let app = Router::new().route("/api/v1/catalog", get(catalog)).route(
        "/api/v1/services",
        get(move || async move { Json(metadata) }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let broker = NyxidServiceConnectionBroker::new(
        reqwest::Client::new(),
        format!("http://{}", listener.local_addr().unwrap()),
        "https://identity.example.test",
        Arc::new(FixtureCredential),
    )
    .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let result = broker
        .read_requestable_catalog(&SubjectId::new("fixture-owner"), None)
        .await;
    server.abort();
    let catalog = result.unwrap();
    assert_eq!(catalog.entries().len(), 2);
    let expected = json!({"status":"found","items":[{
        "slug":"lean4human","catalog_id":catalog_id,"name":"Lean4Human",
        "requestable":true,"granted":false
    }],"more":false});
    for input in [
        json!({"slug":"lean4human"}),
        json!({"catalog_id":catalog_id}),
        json!({"query":"Lean4Human"}),
    ] {
        let lookup = serde_json::from_value::<CatalogLookup>(input).unwrap();
        assert_eq!(
            serde_json::to_value(catalog.lookup(&lookup, &[]).unwrap()).unwrap(),
            expected
        );
    }
    let requested = ServiceId::new("lean4human");
    let bindings = catalog
        .bind_missing(std::slice::from_ref(&requested), &[])
        .unwrap();
    assert_eq!(bindings[0].slug, requested);
    assert_eq!(bindings[0].catalog_id, catalog_id);
    assert_eq!(catalog.verify_bindings(&bindings), Ok(()));
    assert!(catalog.find_slug("private").is_none());

    for (field, value) in [
        ("id", json!(uuid::Uuid::new_v4().to_string())),
        ("identity_jwt_audience", json!("https://other.example.test")),
        ("inject_delegation_token", json!(true)),
    ] {
        let mut changed = service_rows(&catalog_id);
        changed["services"][0][field] = value;
        let changed = join_catalog(
            serde_json::from_value(catalog_rows()).unwrap(),
            serde_json::from_value(changed).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            changed.verify_bindings(&bindings),
            Err(layer2_core::sandbox::agent_access::AgentAccessError::CatalogChanged)
        ));
    }
}

#[test]
fn requestable_catalog_requires_matching_authoritative_metadata() {
    fn join(entries: Value, metadata: Value) -> Result<RequestableCatalog, ServiceConnectionError> {
        join_catalog(
            serde_json::from_value(entries).unwrap(),
            serde_json::from_value(metadata).unwrap(),
        )
    }

    let catalog_id = uuid::Uuid::new_v4().to_string();
    assert!(join(catalog_rows(), json!({"services": []})).is_err());
    let mut metadata = service_rows(&catalog_id);
    metadata["services"][0]["base_url"] = json!("https://other.example.test/");
    assert!(join(catalog_rows(), metadata).is_err());

    let mut metadata = service_rows(&catalog_id);
    metadata["services"][0]["auth_method"] = json!("bearer");
    assert!(join(catalog_rows(), metadata).is_err());

    let mut metadata = service_rows(&catalog_id);
    metadata["services"][0]["id"] = metadata["services"][1]["id"].clone();
    assert!(join(catalog_rows(), metadata).is_err());
}

#[test]
fn requestable_catalog_requires_explicit_activation() {
    let key = "CHRONO_REQUESTABLE_SERVICE_CATALOG_V1_ENABLED";
    for (setting, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
        let mut lookup = |name: &str| Ok(setting.filter(|_| name == key).map(str::to_owned));
        let flags = crate::config::FeatureFlags::from_lookup(&mut lookup).unwrap();
        assert_eq!(flags.requestable_service_catalog_v1, expected);
    }
}
