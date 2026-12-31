use cma_trigger::nyxid::NyxidTransport;
use cma_types::ServiceId;
use layer2_core::sandbox::{
    agent_access::AgentAccessError, agent_access_catalog::RequestableCatalog,
};
use layer2_core::trigger_domain::ServiceConnectionError;
use reqwest::{header::HeaderMap, Client};
use serde_json::{json, Value};
use std::time::Duration;

use super::nyxid_protocol_cases::local_provider_recording;

const OWNER_CATALOG: &str = "/api/v1/catalog?include_all=true";
const METADATA: &str = "/api/v1/services";
const LIST: &str = "/api/v1/user-services";
const NOTES_URL: &str = "https://notes.example.test/";

fn no_retry(_: &HeaderMap) -> Duration {
    panic!("requestable catalog reads must not consult retry hints");
}

fn offering(kind: &str, auth: &str) -> Value {
    json!({"entries":[{"slug":"notes", "name":"Notes", "base_url":NOTES_URL,
        "service_type":kind, "auth_method":auth}]})
}

fn identity(auth: &str) -> Value {
    json!({"services":[{"id":"catalog-notes", "slug":"notes", "base_url":NOTES_URL,
        "service_type":"http", "visibility":"public", "is_active":true, "auth_method":auth,
        "service_category":"connection", "identity_propagation_mode":"jwt",
        "identity_jwt_audience":"sample-audience", "forward_access_token":false,
        "inject_delegation_token":false}]})
}

async fn snapshot(
    entries: Value,
    metadata: Value,
    rows: Value,
) -> Result<RequestableCatalog, ServiceConnectionError> {
    let (endpoint, requests) = local_provider_recording(
        vec![
            (Some(OWNER_CATALOG), 200, entries),
            (Some(METADATA), 200, metadata),
            (Some(LIST), 200, rows),
        ],
        |headers, body| {
            assert!(body.is_empty());
            assert!(headers
                .lines()
                .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-owner")));
            let mut first_line = headers.lines().next().unwrap().split_whitespace();
            assert_eq!(first_line.next(), Some("GET"));
            first_line.next().unwrap().to_owned()
        },
    )
    .await;
    let client = Client::new();
    let result = NyxidTransport::new(&client, &endpoint, no_retry)
        .requestable_catalog("test-owner")
        .await;
    let mut calls = requests.await.unwrap();
    calls.sort_unstable();
    assert_eq!(calls, [OWNER_CATALOG, METADATA, LIST]);
    result
}

fn malformed() -> ServiceConnectionError {
    ServiceConnectionError::Malformed("NyxID response was not usable".into())
}

#[tokio::test]
async fn requestable_snapshot_requires_all_owner_scoped_complete_feeds() {
    let provider = snapshot(offering("http", "none"), identity("none"), json!([]))
        .await
        .unwrap();
    assert_eq!(provider.entries().len(), 1);
    assert_eq!(provider.entries()[0].catalog_id, "catalog-notes");

    let template = identity("none")["services"][0].clone();
    let mut rows = vec![template.clone()];
    for index in 1..=1000 {
        let mut extra = template.clone();
        extra["id"] = json!(format!("catalog-{index}"));
        extra["slug"] = json!(format!("extra-{index}"));
        rows.push(extra);
    }
    let at_limit = json!({"services": &rows[..1000]});
    assert_eq!(
        snapshot(offering("http", "none"), at_limit, json!([]))
            .await
            .unwrap()
            .entries()
            .len(),
        1
    );
    let too_many = json!({"services": rows});
    assert_eq!(
        snapshot(offering("http", "none"), too_many, json!([]))
            .await
            .unwrap_err(),
        malformed()
    );
}

#[tokio::test]
async fn requestable_catalog_pins_authority_and_approval_fingerprints() {
    for (field, wrong) in [
        ("base_url", json!("https://wrong.example.test/")),
        ("base_url", json!("https://notes.example.test/?")),
        ("service_type", json!("inference")),
        ("id", json!("")),
    ] {
        let mut metadata = identity("none");
        metadata["services"][0][field] = wrong;
        assert_eq!(
            snapshot(offering("http", "none"), metadata, json!([]))
                .await
                .unwrap_err(),
            malformed()
        );
    }
    let mut duplicate = identity("none");
    let repeat = duplicate["services"][0].clone();
    duplicate["services"].as_array_mut().unwrap().push(repeat);
    assert_eq!(
        snapshot(offering("http", "none"), duplicate, json!([]))
            .await
            .unwrap_err(),
        malformed()
    );

    for (field, value) in [
        ("visibility", json!("private")),
        ("is_active", json!(false)),
        ("service_category", json!("other")),
    ] {
        let mut metadata = identity("none");
        metadata["services"][0][field] = value;
        assert!(snapshot(offering("http", "none"), metadata, json!([]))
            .await
            .unwrap()
            .entries()
            .is_empty());
    }
    let mut inference = offering("http", "none");
    inference["entries"][0]["inference"] = json!({});
    assert!(snapshot(inference, json!({"services":[]}), json!([]))
        .await
        .unwrap()
        .entries()
        .is_empty());
    let mut reserved_offering = offering("http", "none");
    reserved_offering["entries"][0]["slug"] = json!("platform-notes");
    let mut reserved_identity = identity("none");
    reserved_identity["services"][0]["slug"] = json!("platform-notes");
    reserved_identity["services"][0]["service_category"] = json!("internal");
    assert!(snapshot(reserved_offering, reserved_identity, json!([]))
        .await
        .unwrap()
        .entries()
        .is_empty());

    let stored = snapshot(offering("http", "none"), identity("none"), json!([]))
        .await
        .unwrap();
    let fallback = snapshot(offering("http", "header"), identity("none"), json!([]))
        .await
        .unwrap();
    let omitted = snapshot(offering("http", "basic"), identity("none"), json!([]))
        .await
        .unwrap();
    assert!(omitted.entries().is_empty());
    let expected_stored = layer2_core::profiles::content_digest(&(
        NOTES_URL,
        "http",
        "none",
        "jwt",
        Some("sample-audience"),
        false,
        false,
    ))
    .unwrap();
    let expected_fallback = layer2_core::profiles::content_digest(&(
        NOTES_URL,
        "http",
        ("none", "header"),
        "jwt",
        Some("sample-audience"),
        false,
        false,
    ))
    .unwrap();
    assert_eq!(stored.entries()[0].approval_fingerprint, expected_stored);
    assert_eq!(
        fallback.entries()[0].approval_fingerprint,
        expected_fallback
    );
}

#[tokio::test]
async fn requestable_catalog_pins_owner_collision_and_canonical_precedence() {
    let service = ServiceId::new("notes");
    let canonical = json!({"id":"canonical", "slug":"notes", "catalog_service_id":"catalog-notes"});
    let aliased = json!({"id":"alternate", "slug":"renamed", "catalog_service_id":"catalog-notes"});
    for (rows, check) in [
        (json!([canonical, aliased]), Some("canonical")),
        (json!([aliased]), Some("alternate")),
        (json!([canonical, canonical, aliased]), None),
    ] {
        let result = snapshot(offering("http", "none"), identity("none"), rows)
            .await
            .unwrap();
        let bindings = result
            .bind_missing(std::slice::from_ref(&service), &[])
            .unwrap();
        assert_eq!(
            result.connection_checks(&bindings, std::slice::from_ref(&service)),
            check.map(|id| vec![ServiceId::new(id)])
        );
    }
    let collision = json!({"id":"notes", "slug":"unrelated", "catalog_service_id":"elsewhere"});
    let result = snapshot(
        offering("http", "none"),
        identity("none"),
        json!([canonical, collision]),
    )
    .await
    .unwrap();
    assert_eq!(
        result.bind_missing(std::slice::from_ref(&service), &[]),
        Err(AgentAccessError::CatalogSlugCollision)
    );
}

#[tokio::test]
async fn owner_authority_selects_the_exact_catalog_credential() {
    use layer2_core::profiles::authoring::AuthoringCredential;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let client = Client::new();
    let presented = AuthoringCredential::new("test-presented".into());
    for (authority, expected, expected_lookups) in [
        (Some(&presented), "authorization: Bearer test-presented", 0),
        (None, "authorization: Bearer test-retained", 1),
    ] {
        let finished_lookups = Arc::new(AtomicUsize::new(0));
        let provider_lookups = Arc::clone(&finished_lookups);
        let (endpoint, requests) = local_provider_recording(
            vec![
                (Some(OWNER_CATALOG), 200, json!({"entries": []})),
                (Some(METADATA), 200, json!({"services": []})),
                (Some(LIST), 200, json!([])),
            ],
            move |headers, body| {
                assert_eq!(provider_lookups.load(Ordering::SeqCst), expected_lookups);
                assert!(body.is_empty());
                assert!(headers
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case(expected)));
                headers.lines().next().unwrap().to_owned()
            },
        )
        .await;
        let lookup = async {
            assert!(authority.is_none());
            tokio::task::yield_now().await;
            finished_lookups.fetch_add(1, Ordering::SeqCst);
            Ok("test-retained".to_owned())
        };
        let transport = NyxidTransport::new(&client, &endpoint, no_retry);
        let catalog = transport
            .read_requestable_catalog(authority, lookup, String::as_str)
            .await
            .unwrap();
        assert!(catalog.entries().is_empty());
        assert_eq!(requests.await.unwrap().len(), 3);
        assert_eq!(finished_lookups.load(Ordering::SeqCst), expected_lookups);
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let transport = NyxidTransport::new(&client, &endpoint, no_retry);
    let refusal = ServiceConnectionError::Unavailable("owner authority fixture failed".into());
    let lookup = std::future::ready(Err::<String, _>(refusal.clone()));
    tokio::select! {
        biased;
        connection = listener.accept() => panic!("refused lookup made a provider request: {connection:?}"),
        result = transport.read_requestable_catalog(None, lookup, String::as_str) => {
            assert_eq!(result.unwrap_err(), refusal);
        }
    }
}
