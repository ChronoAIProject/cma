use cma_trigger::nyxid::{require_owner_credential, NyxidTransport};
use cma_types::ServiceId;
use layer2_core::trigger_domain::{
    ServiceConnectionError, ServiceRequirement, ServiceRequirementState,
};
use reqwest::{header::HeaderMap, Client};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;

use super::nyxid_protocol_cases::local_provider_recording;

const LIST: &str = "/api/v1/user-services";
const CATALOG: &str = "/api/v1/services";
const READINESS: &str = "/api/v1/assistant/readiness";

fn retry_after(_: &HeaderMap) -> Duration {
    Duration::ZERO
}

fn key(id: &str, slug: &str, missing: bool) -> Value {
    json!({"id":id, "slug":slug, "is_active":true, "status":"active", "connected":true,
        "credential_missing":missing})
}

fn readiness(slug: &str, state: &str) -> Value {
    json!({"revision":"nyxid-assistant-readiness.v1",
        "capabilities":[{"capabilityId":slug, "connectionState":state}]})
}

fn requirement(service: &str, state: ServiceRequirementState) -> ServiceRequirement {
    ServiceRequirement {
        service: ServiceId::new(service),
        state,
    }
}

async fn query(
    services: &[&str],
    replies: Vec<(&'static str, u16, Value)>,
) -> (
    Result<Vec<ServiceRequirement>, ServiceConnectionError>,
    Vec<String>,
) {
    let replies = replies
        .into_iter()
        .map(|(path, status, body)| (Some(path), status, body))
        .collect();
    let (endpoint, requests) = local_provider_recording(replies, |headers, body| {
        assert!(body.is_empty());
        assert!(headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-owner")));
        let mut line = headers.lines().next().unwrap().split_whitespace();
        assert_eq!(line.next(), Some("GET"));
        line.next().unwrap().to_owned()
    })
    .await;
    let services: Vec<_> = services
        .iter()
        .map(|service| ServiceId::new(*service))
        .collect();
    let client = Client::new();
    let result = NyxidTransport::new(&client, &endpoint, retry_after)
        .requirements(
            "test-owner",
            &services,
            Instant::now() + Duration::from_secs(3),
        )
        .await;
    (result, requests.await.unwrap())
}

#[tokio::test]
async fn launch_requirements_use_catalog_only_for_missing_aliases() {
    use ServiceRequirementState::{Inactive, Missing, Unknown};

    let listing = json!([
        {"id":"no-catalog", "slug":"unrelated", "catalog_service_slug":"absent", "is_active":true},
        {"id":"inactive", "slug":"unrelated", "is_active":false},
        {"id":"otherwise-usable", "slug":"alternate", "catalog_service_id":"cat-inactive", "catalog_service_slug":"inactive", "is_active":true},
        {"id":"ambiguous", "slug":"one", "is_active":true},
        {"id":"ambiguous", "slug":"two", "is_active":true},
        {"id":"shadow", "slug":"three", "catalog_service_id":"cat-ambiguous", "catalog_service_slug":"ambiguous", "is_active":true},
    ]);
    let (result, calls) = query(
        &["absent", "inactive", "ambiguous"],
        vec![(LIST, 200, listing.clone())],
    )
    .await;
    assert_eq!(calls, [LIST]);
    assert_eq!(
        result,
        Ok(vec![
            requirement("absent", Missing),
            requirement("inactive", Inactive),
            requirement("ambiguous", Unknown)
        ])
    );

    let listing = json!([{"id":"linked", "slug":"alias", "catalog_service_id":"route", "catalog_service_slug":"requested", "is_active":true}]);
    let (result, calls) = query(
        &["requested"],
        vec![(LIST, 200, listing.clone()), (CATALOG, 403, json!({}))],
    )
    .await;
    assert_eq!(calls, [LIST, CATALOG]);
    assert_eq!(result, Err(ServiceConnectionError::Refused));

    let duplicate = json!({"services":[{"slug":"requested","id":"route","is_active":true},
        {"slug":"requested","id":"other","is_active":true}]});
    let (result, calls) = query(
        &["requested"],
        vec![(LIST, 200, listing), (CATALOG, 200, duplicate)],
    )
    .await;
    assert_eq!(calls, [LIST, CATALOG]);
    assert_eq!(
        result,
        Err(ServiceConnectionError::Malformed(
            "NyxID response was not usable".into()
        ))
    );
}

#[tokio::test]
async fn launch_requirements_probe_only_the_selected_usable_owner_row() {
    use ServiceRequirementState::{Inactive, Missing, Satisfied, Unknown};

    let listing = json!([
        {"id":"linked", "slug":"api-github", "catalog_service_id":"main", "catalog_service_slug":"route-main", "is_active":true},
        {"id":"aux", "slug":"vendor", "catalog_service_id":"auxiliary", "is_active":true},
        {"id":"ambiguous", "slug":"one", "is_active":true},
        {"id":"ambiguous", "slug":"two", "is_active":true},
        {"id":"shadow", "slug":"three", "catalog_service_id":"shadow-route", "catalog_service_slug":"ambiguous", "is_active":true},
        {"id":"inactive", "slug":"unrelated", "is_active":false},
        {"id":"substitute", "slug":"alternate", "catalog_service_id":"substitute-route", "catalog_service_slug":"inactive", "is_active":true},
    ]);
    let catalog = json!({"services":[
        {"slug":"route-main", "id":"main", "is_active":true},
        {"slug":"route-aux", "id":"auxiliary", "is_active":true},
        {"slug":"ambiguous", "id":"shadow-route", "is_active":true},
        {"slug":"inactive", "id":"substitute-route", "is_active":true},
    ]});
    let (result, calls) = query(
        &["route-main", "ambiguous", "route-aux", "inactive", "absent"],
        vec![
            (LIST, 200, listing),
            (CATALOG, 200, catalog),
            (
                "/api/v1/keys/linked",
                200,
                key("linked", "api-github", false),
            ),
            ("/api/v1/keys/aux", 200, key("aux", "vendor", true)),
            (READINESS, 200, readiness("api-github", "connected")),
        ],
    )
    .await;
    assert_eq!(
        result,
        Ok(vec![
            requirement("route-main", Satisfied),
            requirement("ambiguous", Unknown),
            requirement("route-aux", Missing),
            requirement("inactive", Inactive),
            requirement("absent", Missing)
        ])
    );
    assert_eq!(&calls[..2], [LIST, CATALOG]);
    let mut probes = calls[2..].to_vec();
    probes.sort_unstable();
    assert_eq!(
        probes,
        [READINESS, "/api/v1/keys/aux", "/api/v1/keys/linked"]
    );
    assert!(
        calls.iter().position(|call| call == "/api/v1/keys/linked")
            < calls.iter().position(|call| call == READINESS)
    );
}

#[tokio::test]
async fn launch_requirements_preserve_exact_github_readiness_binding() {
    use ServiceRequirementState::Missing;

    for (requested, route, alias) in [
        ("api-github", "/api/v1/keys/api-github", None),
        ("selected", "/api/v1/keys/selected", Some("api-github")),
    ] {
        let listing = json!([{"id":requested, "slug":"owner-service", "is_active":true,
            "catalog_service_slug":alias}]);
        let (result, calls) = query(
            &[requested],
            vec![
                (LIST, 200, listing.clone()),
                (route, 200, key(requested, "owner-service", false)),
                (READINESS, 200, readiness("owner-service", "connecting")),
            ],
        )
        .await;
        assert_eq!(calls, [LIST, route, READINESS]);
        assert_eq!(result, Ok(vec![requirement(requested, Missing)]));

        let (result, calls) = query(
            &[requested],
            vec![
                (LIST, 200, listing),
                (route, 200, key(requested, "other-service", false)),
            ],
        )
        .await;
        assert_eq!(calls, [LIST, route]);
        assert_eq!(
            result,
            Err(ServiceConnectionError::Malformed(
                "NyxID response was not usable".into()
            ))
        );
    }
}

#[tokio::test]
async fn launch_requirements_respect_an_exhausted_owner_budget() {
    let (empty, calls) = query(&[], vec![]).await;
    assert_eq!(empty, Ok(vec![]));
    assert!(calls.is_empty());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let client = Client::new();
    let transport = NyxidTransport::new(&client, &endpoint, retry_after);
    let expired = Instant::now();
    assert_eq!(
        transport.requirements("test-owner", &[], expired).await,
        Ok(vec![])
    );
    let result = transport
        .requirements("test-owner", &[ServiceId::new("requested")], expired)
        .await;
    assert_eq!(
        result,
        Err(ServiceConnectionError::Unavailable(
            "NyxID request failed".into()
        ))
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    );
}

#[test]
fn owner_credential_admission_preserves_identity_and_refusals() {
    let original = Box::new(17u8);
    let original_address = &*original as *const u8;
    let accepted = require_owner_credential(Ok::<_, &str>(Some(original))).unwrap();
    assert_eq!(*accepted, 17);
    assert!(std::ptr::eq(&*accepted, original_address));

    assert_eq!(
        require_owner_credential(Ok::<Option<u8>, &str>(None)),
        Err(ServiceConnectionError::Refused),
    );
    assert_eq!(
        require_owner_credential(Err::<Option<u8>, _>("internal lookup error")),
        Err(ServiceConnectionError::Unavailable(
            "visitor credential lookup failed".into(),
        )),
    );
}
