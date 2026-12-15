use std::sync::Arc;

use axum::{extract::RawQuery, http::StatusCode, routing::get, Json, Router};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_access_catalog::CatalogLookup;
use serde_json::{json, Value};

use crate::runtime_request_audit::tests::LogCapture;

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
    let (catalog, _) = listed_catalog(&catalog_id, json!([])).await;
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

fn colliding_user_services(catalog_id: &str) -> Value {
    json!([
        {"id":"fixture-personal","slug":"lean4human","catalog_service_id":null,"is_active":true},
        {"id":"fixture-official","slug":"lean4human-2","catalog_service_id":catalog_id,
            "catalog_service_slug":"lean4human","source":"catalog","auto_connected":true,"is_active":true}
    ])
}

async fn listed_catalog(
    catalog_id: &str,
    user_services: Value,
) -> (
    RequestableCatalog,
    layer2_core::trigger_domain::ServiceRequirementState,
) {
    use axum::extract::Path;
    use layer2_core::trigger_domain::ServiceConnectionBroker;

    let metadata = service_rows(catalog_id);
    let details = user_services.clone();
    let app = Router::new()
        .route("/api/v1/catalog", get(catalog))
        .route(
            "/api/v1/services",
            get(move || async move { Json(metadata) }),
        )
        .route(
            "/api/v1/user-services",
            get(move || async move { Json(user_services) }),
        )
        .route(
            "/api/v1/keys/{id}",
            get(move |Path(id): Path<String>| async move {
                let row = details
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["id"] == id)
                    .ok_or(StatusCode::NOT_FOUND)?;
                Ok::<_, StatusCode>(Json(json!({"id":id,"slug":row["slug"],"is_active":true,
                    "status":"active","connected":true,"credential_missing":false})))
            }),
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
    let owner = SubjectId::new("fixture-owner");
    let result = broker.read_requestable_catalog(&owner, None).await;
    let requirements = broker
        .requirements(&owner, &[ServiceId::new("lean4human")])
        .await;
    server.abort();
    (result.unwrap(), requirements.unwrap().remove(0).state)
}

#[tokio::test]
async fn catalog_collision_is_neither_granted_nor_requestable() {
    let catalog_id = "fixture-catalog-id";
    let (catalog, _) = listed_catalog(catalog_id, colliding_user_services(catalog_id)).await;
    let effective = [ServiceId::new("lean4human")];
    for input in [
        json!({"slug":"lean4human"}),
        json!({"catalog_id":catalog_id}),
        json!({"query":"Lean4Human"}),
    ] {
        let lookup = serde_json::from_value::<CatalogLookup>(input).unwrap();
        let result = serde_json::to_value(catalog.lookup(&lookup, &effective).unwrap()).unwrap();
        assert_eq!(
            result["items"][0],
            json!({"slug":"lean4human","catalog_id":catalog_id,"name":"Lean4Human",
                "granted":false,"requestable":false})
        );
    }
}

#[tokio::test]
async fn catalog_collision_refuses_a_new_binding_with_owner_guidance() {
    let catalog_id = "fixture-catalog-id";
    let (catalog, _) = listed_catalog(catalog_id, colliding_user_services(catalog_id)).await;
    assert_eq!(
        catalog
            .bind_missing(&[ServiceId::new("lean4human")], &[])
            .expect_err("a catalog binding cannot authorize the personal service")
            .to_string(),
        "Remove the conflicting personal service before granting access to the official service."
    );
}

#[tokio::test]
async fn catalog_collision_refuses_a_previously_admitted_binding() {
    let catalog_id = "fixture-catalog-id";
    let (official, _) = listed_catalog(catalog_id, json!([
        {"id":"fixture-official","slug":"lean4human","catalog_service_id":catalog_id,"is_active":true}
    ])).await;
    let service = ServiceId::new("lean4human");
    let bindings = official
        .bind_missing(std::slice::from_ref(&service), &[])
        .unwrap();
    assert_eq!(official.verify_bindings(&bindings), Ok(()));
    let lookup = CatalogLookup::Slug {
        slug: service.to_string(),
    };
    let result = serde_json::to_value(official.lookup(&lookup, &[service]).unwrap()).unwrap();
    assert_eq!(result["items"][0]["granted"], true);
    assert_eq!(result["items"][0]["requestable"], true);

    let (colliding, custom_requirement) =
        listed_catalog(catalog_id, colliding_user_services(catalog_id)).await;
    assert_eq!(
        custom_requirement,
        layer2_core::trigger_domain::ServiceRequirementState::Satisfied
    );
    assert_eq!(colliding.verify_bindings(&[]), Ok(()));
    assert_eq!(
        colliding
            .verify_bindings(&bindings)
            .expect_err("approval and the worker must refuse the admitted binding")
            .to_string(),
        "Remove the conflicting personal service before granting access to the official service."
    );
}

mod recovery;

fn join(entries: Value, metadata: Value) -> Result<RequestableCatalog, ServiceConnectionError> {
    join_catalog(
        serde_json::from_value(entries).unwrap(),
        serde_json::from_value(metadata).unwrap(),
    )
}

#[test]
fn requestable_catalog_requires_matching_authoritative_metadata() {
    let catalog_id = uuid::Uuid::new_v4().to_string();
    assert!(join(catalog_rows(), json!({"services": []})).is_err());
    let mut metadata = service_rows(&catalog_id);
    metadata["services"][0]["base_url"] = json!("https://other.example.test/");
    assert!(join(catalog_rows(), metadata).is_err());

    let mut metadata = service_rows(&catalog_id);
    metadata["services"][0]["service_type"] = json!("inference");
    assert!(join(catalog_rows(), metadata).is_err());

    let mut metadata = service_rows(&catalog_id);
    metadata["services"][0]["id"] = metadata["services"][1]["id"].clone();
    assert!(join(catalog_rows(), metadata).is_err());
}

#[test]
fn documented_provider_methods_keep_both_rows_requestable() {
    let mut metadata = service_rows("fixture-formalization");
    metadata["services"][1]["auth_method"] = json!("none");
    let requested = [ServiceId::new("lean4human"), ServiceId::new("notes")];
    let joined = ["bearer", "header", "query", "path"].map(|method| {
        let mut entries = catalog_rows();
        entries["entries"][1]["auth_method"] = json!(method);
        (method, join(entries, metadata.clone()))
    });
    let rejected: Vec<_> = joined
        .iter()
        .filter_map(|(method, result)| result.is_err().then_some(*method))
        .collect();
    assert!(
        rejected.is_empty(),
        "rejected provider methods: {rejected:?}"
    );
    for (_, result) in joined {
        let catalog = result.unwrap();
        assert_eq!(catalog.entries().len(), 2);
        let bindings = catalog.bind_missing(&requested, &[]).unwrap();
        assert_eq!(bindings.len(), 2);
        assert_eq!(
            bindings[0].approval_fingerprint,
            "85f9f6ac6126721c53bdb4f6703ccf6da4a7ba3a7d537313a2b5b7624d734633"
        );
        assert_eq!(catalog.verify_bindings(&bindings), Ok(()));
    }
}

#[test]
fn unexplained_method_conflicts_omit_only_their_rows_and_log_one_count() {
    let mut entries = catalog_rows();
    entries["entries"][2]["auth_method"] = json!("unrecognized");
    let mut metadata = service_rows("fixture-formalization");
    metadata["services"][0]["auth_method"] = json!("bearer");
    metadata["services"][2]["visibility"] = json!("public");
    let mut conflicting_entry = entries["entries"][1].clone();
    conflicting_entry["slug"] = json!("calendar");
    conflicting_entry["auth_method"] = json!("header");
    entries["entries"]
        .as_array_mut()
        .unwrap()
        .push(conflicting_entry);
    let mut conflicting_identity = metadata["services"][1].clone();
    conflicting_identity["id"] = json!("fixture-calendar");
    conflicting_identity["slug"] = json!("calendar");
    metadata["services"]
        .as_array_mut()
        .unwrap()
        .push(conflicting_identity);
    let logs = LogCapture::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(logs.clone())
        .finish();
    let catalog = tracing::subscriber::with_default(subscriber, || join(entries, metadata))
        .expect("an unexplained method only excludes its own row");
    assert_eq!(catalog.entries().len(), 1);
    for slug in ["lean4human", "private", "calendar"] {
        assert_eq!(
            catalog.bind_missing(&[ServiceId::new(slug)], &[]),
            Err(AgentAccessError::CatalogUnlisted)
        );
    }
    let bindings = catalog
        .bind_missing(&[ServiceId::new("notes")], &[])
        .unwrap();
    assert_eq!(catalog.verify_bindings(&bindings), Ok(()));

    let logs = logs.text();
    let mut events = logs.lines();
    let event: Value = serde_json::from_str(events.next().unwrap()).unwrap();
    assert_eq!(event["level"], "WARN");
    assert_eq!(
        event["fields"],
        json!({
            "message": "Omitted requestable service catalog rows with unsupported authentication method combinations",
            "omitted_rows": 3
        })
    );
    assert!(events.next().is_none());
}

#[test]
fn equal_unknown_or_empty_methods_omit_only_their_rows() {
    let mut entries = catalog_rows();
    let mut metadata = service_rows("fixture-formalization");
    for (index, method) in [(0, "unrecognized"), (2, "")] {
        entries["entries"][index]["auth_method"] = json!(method);
        metadata["services"][index]["auth_method"] = json!(method);
        metadata["services"][index]["visibility"] = json!("public");
    }

    let catalog = join(entries, metadata).unwrap();
    let notes = catalog
        .bind_missing(&[ServiceId::new("notes")], &[])
        .unwrap();
    assert_eq!(catalog.verify_bindings(&notes), Ok(()));
    let admitted: Vec<_> = ["lean4human", "private"]
        .into_iter()
        .filter(|slug| catalog.find_slug(slug).is_some())
        .collect();
    assert!(
        admitted.is_empty(),
        "admitted invalid methods: {admitted:?}"
    );
    for slug in ["lean4human", "private"] {
        assert_eq!(
            catalog.bind_missing(&[ServiceId::new(slug)], &[]),
            Err(AgentAccessError::CatalogUnlisted)
        );
    }
}

#[test]
fn equal_canonical_methods_preserve_the_legacy_fingerprint() {
    for method in [
        "bearer",
        "bot_bearer",
        "header",
        "query",
        "basic",
        "body",
        "token_exchange",
        "path",
        "aws_sigv4",
        "ifttt_webhook",
        "ifttt_mcp",
        "none",
    ] {
        let mut entries = catalog_rows();
        let mut metadata = service_rows("fixture-formalization");
        entries["entries"][1]["auth_method"] = json!(method);
        metadata["services"][1]["auth_method"] = json!(method);
        let catalog = join(entries, metadata).unwrap();
        let expected = layer2_core::profiles::content_digest(&(
            "https://notes.example.test/",
            "http",
            method,
            "jwt",
            Some("fixture-audience"),
            false,
            false,
        ))
        .unwrap();
        let notes = catalog.find_slug("notes").expect(method);
        assert_eq!(notes.approval_fingerprint, expected, "{method}");
    }
}

#[test]
fn effective_or_stored_method_drift_invalidates_the_pending_binding() {
    let mut entries = catalog_rows();
    let mut metadata = service_rows("fixture-formalization");
    metadata["services"][1]["auth_method"] = json!("none");
    let original = join(entries.clone(), metadata.clone()).expect("the initial override is valid");
    let binding = original
        .bind_missing(&[ServiceId::new("notes")], &[])
        .unwrap();

    entries["entries"][1]["auth_method"] = json!("header");
    let changed_effective = join(entries, metadata).unwrap();
    assert_eq!(
        changed_effective.verify_bindings(&binding),
        Err(AgentAccessError::CatalogChanged)
    );

    let changed_stored = join(catalog_rows(), service_rows("fixture-formalization")).unwrap();
    assert_eq!(
        changed_stored.verify_bindings(&binding),
        Err(AgentAccessError::CatalogChanged)
    );
}

#[tokio::test]
async fn incomplete_feeds_are_rejected() {
    use axum::http::header::{CONTENT_RANGE, LINK};

    let app = Router::new()
        .route(
            "/partial",
            get(|| async { (StatusCode::PARTIAL_CONTENT, Json(catalog_rows())) }),
        )
        .route(
            "/content-range",
            get(|| async { ([(CONTENT_RANGE, "items 0-2/8")], Json(catalog_rows())) }),
        )
        .route(
            "/link",
            get(|| async { ([(LINK, "</next>; rel=\"next\"")], Json(catalog_rows())) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    for path in ["partial", "content-range", "link"] {
        let response = client.get(format!("{base}/{path}")).send().await.unwrap();
        assert!(decode_complete::<OwnerCatalog>(response).await.is_err());
    }
    server.abort();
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
