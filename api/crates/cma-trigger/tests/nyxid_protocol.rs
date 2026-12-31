use cma_trigger::nyxid::protocol::{
    bounded_user_services, canonical_browser_origin, canonical_provider_timestamp,
    matching_services, requirement_state, selected_catalog_service, selected_service,
    valid_connect_path, valid_provider_id, ConnectLinkResponse, ConnectLinkStatus,
    CreateConnectLinkRequest, UserServiceListing,
};
use cma_types::ServiceId;
use layer2_core::trigger_domain::{ServiceConnectionError, ServiceRequirementState};
use serde_json::{json, Value};

fn rows(value: Value) -> Vec<cma_trigger::nyxid::protocol::UserServiceRow> {
    bounded_user_services(serde_json::from_value::<UserServiceListing>(value).unwrap()).unwrap()
}

#[test]
fn provider_wire_shapes_and_link_defaults_are_stable() {
    let request = CreateConnectLinkRequest {
        service_slug: "service",
        expires_in: 900,
        callback_url: None,
    };
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        json!({ "service_slug": "service", "expires_in": 900 })
    );
    let completed = serde_json::from_value::<ConnectLinkResponse>(json!({
        "id": "link", "status": "completed", "service_slug": "service",
        "expires_at": "2026-12-23T12:00:00Z", "connected_service": {"id": "row", "slug": "service"}
    }))
    .unwrap();
    assert!(matches!(completed.status, ConnectLinkStatus::Completed));
    assert_eq!(completed.connected_service.unwrap().id, "row");
    let pending = serde_json::from_value::<ConnectLinkResponse>(json!({
        "id": "link", "status": "pending", "service_slug": "service",
        "expires_at": "2026-12-23T12:00:00Z"
    }))
    .unwrap();
    assert!(matches!(pending.status, ConnectLinkStatus::Pending));
    assert!(pending.connected_service.is_none());
}

#[test]
fn provider_listing_aliases_and_exact_row_limit() {
    let row = json!({"id":"one", "slug":"service"});
    for value in [
        json!([row.clone()]),
        json!({"services":[row.clone()]}),
        json!({"items":[row.clone()]}),
        json!({"user_services":[row.clone()]}),
    ] {
        let decoded = rows(value);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].id, "one");
        assert_eq!(
            decoded[0].requirement_state(),
            ServiceRequirementState::Unknown
        );
    }
    assert_eq!(rows(json!(vec![row.clone(); 1000])).len(), 1000);
    let oversized = serde_json::from_value(json!(vec![row; 1001])).unwrap();
    assert!(
        matches!(bounded_user_services(oversized), Err(ServiceConnectionError::Malformed(detail)) if detail == "NyxID response was not usable")
    );
}

#[test]
fn provider_selector_preserves_exact_ids_and_credential_preference() {
    let decoded = rows(json!([
        {"id":"denied", "slug":"service", "is_active":true, "credential_source":{"type":"org","allowed":false}},
        {"id":"org", "slug":"service", "is_active":true, "credential_source":{"type":"org","allowed":true}},
        {"id":"personal", "slug":"service", "is_active":true, "credential_source":{"type":"personal"}},
        {"id":"same", "slug":"other", "catalog_service_id":"cat", "is_active":true},
        {"id":"same", "slug":"another", "catalog_service_id":"cat", "is_active":false}
    ]));
    let service = ServiceId::new("service");
    assert_eq!(
        selected_service(&service, &decoded).map(|row| row.id.as_str()),
        Some("personal")
    );
    assert_eq!(
        requirement_state(&service, &decoded),
        ServiceRequirementState::Satisfied
    );
    let denied = ServiceId::new("denied");
    assert_eq!(
        selected_service(&denied, &decoded).map(|row| row.id.as_str()),
        Some("denied")
    );
    assert_eq!(
        requirement_state(&denied, &decoded),
        ServiceRequirementState::Unknown
    );
    let repeated = ServiceId::new("same");
    assert_eq!(matching_services(&repeated, &decoded).len(), 2);
    assert!(selected_service(&repeated, &decoded).is_none());
    assert_eq!(
        requirement_state(&repeated, &decoded),
        ServiceRequirementState::Unknown
    );
    assert!(selected_catalog_service("cat", &decoded).is_none());
    assert_eq!(
        requirement_state(&ServiceId::new("missing"), &decoded),
        ServiceRequirementState::Missing
    );
}

#[test]
fn provider_origin_timestamp_and_connect_path_keep_exact_boundary() {
    assert_eq!(
        canonical_browser_origin("https://example.test")
            .unwrap()
            .as_str(),
        "https://example.test/"
    );
    for origin in [
        "https://example.test/",
        "http://example.test",
        "https://user@example.test",
        "https://example.test?q=1",
    ] {
        assert!(
            matches!(canonical_browser_origin(origin), Err(ServiceConnectionError::Malformed(detail)) if detail == "NyxID response was not usable")
        );
    }
    assert_eq!(
        canonical_provider_timestamp("2026-12-23T13:00:00+01:00").unwrap(),
        "2026-12-23T12:00:00Z"
    );
    assert!(canonical_provider_timestamp("1969-12-31T23:59:59Z").is_err());
    assert!(canonical_provider_timestamp("not a timestamp").is_err());
    let token = "A1".repeat(32);
    assert!(valid_connect_path(
        &url::Url::parse(&format!("https://example.test/connect/nyx_clk_{token}")).unwrap()
    ));
    for path in [
        format!("/connect/nyx_clk_{token}/extra"),
        format!("/other/nyx_clk_{token}"),
        "/connect/nyx_clk_1234".into(),
    ] {
        assert!(!valid_connect_path(
            &url::Url::parse(&format!("https://example.test{path}")).unwrap()
        ));
    }
    assert!(valid_provider_id(&"a".repeat(256)));
    assert!(!valid_provider_id(&"a".repeat(257)));
    for invalid in ["", " with-space", "with-space ", "key\nline"] {
        assert!(!valid_provider_id(invalid));
    }
}

#[test]
fn provider_rank_orders_all_sources() {
    use cma_trigger::rules::{nyxid_service_rank, NyxidCredentialSource::*};
    for (source, active, inactive) in [
        (Personal, 0, 3),
        (OrganizationAllowed, 1, 4),
        (Unspecified, 2, 5),
        (OrganizationDenied, 6, 6),
    ] {
        assert_eq!(nyxid_service_rank(source, true), active);
        assert_eq!(nyxid_service_rank(source, false), inactive);
    }
}

#[test]
fn provider_retry_requires_get_and_an_exact_endpoint() {
    use cma_trigger::rules::nyxid_retry_endpoint;
    for (path, expected) in [
        ("/api/v1/user-services", Some("user_services")),
        ("/api/v1/assistant/readiness", Some("readiness")),
        ("/api/v1/keys/a", Some("credential")),
        ("/api/v1/keys/", None),
        ("/api/v1/keys/a/b", None),
        ("/api/v1/user-services/", None),
        ("/api/v1/connect-links", None),
        ("/api/v1/keys-extra/a", None),
    ] {
        assert_eq!(nyxid_retry_endpoint(true, path.as_bytes()), expected);
        assert_eq!(nyxid_retry_endpoint(false, path.as_bytes()), None);
    }
}

#[test]
fn provider_path_prefix_compares_each_byte() {
    use cma_trigger::rules::nyxid_path_prefix;
    assert!(nyxid_path_prefix(b"/api", b"/api"));
    assert!(nyxid_path_prefix(b"/api/child", b"/api"));
    assert!(!nyxid_path_prefix(b"/ap", b"/api"));
    assert!(!nyxid_path_prefix(b"/apt", b"/api"));
}

#[tokio::test]
async fn provider_retry_repeats_get_and_preserves_refused_post() {
    use cma_trigger::nyxid::{read_retry::send_until, response::decode};
    use reqwest::{header::HeaderMap, Client, Method, StatusCode};
    use std::time::Duration;
    use tokio::time::Instant;

    fn immediate_hint(_: &HeaderMap) -> Duration {
        Duration::ZERO
    }

    fn no_retry_hint(_: &HeaderMap) -> Duration {
        panic!("a connection mutation must not consult a retry hint")
    }

    let (url, requests) = local_provider(vec![429, 200]).await;
    let request = Client::new()
        .request(Method::GET, format!("{url}/api/v1/user-services?probe=1"))
        .bearer_auth("synthetic-connection-credential");
    let response = send_until(
        request,
        Instant::now() + Duration::from_secs(5),
        immediate_hint,
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        decode::<Value>(response).await.unwrap(),
        json!({ "services": [] })
    );
    assert_eq!(
        requests.await.unwrap(),
        vec![
            "GET /api/v1/user-services?probe=1 HTTP/1.1",
            "GET /api/v1/user-services?probe=1 HTTP/1.1",
        ]
    );

    for path in ["/api/v1/user-services", "/api/v1/connect-links"] {
        let (url, requests) = local_provider(vec![429]).await;
        let request = Client::new()
            .request(Method::POST, format!("{url}{path}"))
            .json(&json!({"service_slug": "service"}));
        let response = send_until(
            request,
            Instant::now() + Duration::from_secs(5),
            no_retry_hint,
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            requests.await.unwrap(),
            vec![format!("POST {path} HTTP/1.1")]
        );
    }
}

async fn local_provider(statuses: Vec<u16>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    local_provider_responses(
        statuses
            .into_iter()
            .map(|status| {
                let body = if status == 200 {
                    json!({"services": []})
                } else {
                    json!({})
                };
                (status, body)
            })
            .collect(),
    )
    .await
}

async fn local_provider_responses(
    replies: Vec<(u16, Value)>,
) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    local_provider_replies(
        replies
            .into_iter()
            .map(|(status, body)| (None, status, body))
            .collect(),
    )
    .await
}

async fn local_provider_replies(
    replies: Vec<(Option<&'static str>, u16, Value)>,
) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    local_provider_recording(replies, |headers, _| {
        headers.lines().next().unwrap().to_owned()
    })
    .await
}

pub(super) async fn local_provider_recording<T: Send + 'static>(
    mut replies: Vec<(Option<&'static str>, u16, Value)>,
    record: impl Fn(&str, &[u8]) -> T + Send + 'static,
) -> (String, tokio::task::JoinHandle<Vec<T>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut requests = Vec::new();
        while !replies.is_empty() {
            let (mut stream, _) =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
            let mut received = Vec::new();
            let mut buffer = [0u8; 1024];
            while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0);
                received.extend_from_slice(&buffer[..count]);
            }
            let header_end = received
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .unwrap()
                + 4;
            let headers = std::str::from_utf8(&received[..header_end]).unwrap();
            let request = headers.lines().next().unwrap();
            let route = request.split_ascii_whitespace().nth(1).unwrap();
            let reply = replies
                .iter()
                .position(|(path, _, _)| path.is_none_or(|path| path == route))
                .expect("provider route has a fixture response");
            let (_, status, body) = replies.remove(reply);
            let body_length: usize = headers
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("Content-Length"))
                .map(|(_, value)| value.trim().parse().unwrap())
                .unwrap_or(0);
            while received.len() < header_end + body_length {
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0);
                received.extend_from_slice(&buffer[..count]);
            }
            requests.push(record(
                std::str::from_utf8(&received[..header_end]).unwrap(),
                &received[header_end..header_end + body_length],
            ));
            let reason = if status == 200 {
                "OK"
            } else {
                "Provider response"
            };
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
        requests
    });
    (url, task)
}

#[tokio::test]
async fn provider_transport_classifies_status_and_opt_in_missing() {
    use cma_trigger::nyxid::NyxidTransport;
    use cma_trigger::rules::{nyxid_http_status, NyxidHttpStatus::*};
    use reqwest::{header::HeaderMap, Client};
    use std::time::Duration;

    fn no_retry(_: &HeaderMap) -> Duration {
        panic!("ordinary transport must not consult a retry hint")
    }

    for status in [200, 299] {
        assert_eq!(nyxid_http_status(status, false), Success);
    }
    for status in [408, 425, 429, 500, 599] {
        assert_eq!(nyxid_http_status(status, false), Unavailable);
    }
    for status in [199, 300, 401, 403, 404, 499, 600] {
        assert_eq!(nyxid_http_status(status, false), Refused);
    }
    assert_eq!(nyxid_http_status(404, true), NotFound);
    let client = Client::new();
    let (url, calls) = local_provider(vec![404, 404, 425, 403, 200]).await;
    let transport = NyxidTransport::new(&client, &url, no_retry);
    for (missing, expected) in [
        (true, ServiceConnectionError::NotFound),
        (false, ServiceConnectionError::Refused),
        (
            false,
            ServiceConnectionError::Unavailable("NyxID request failed".into()),
        ),
        (false, ServiceConnectionError::Refused),
    ] {
        let request = client.get(transport.endpoint("/api/v1/keys/test"));
        assert_eq!(
            transport.send(request, missing, None).await.unwrap_err(),
            expected
        );
    }
    let response = transport
        .send(
            client.get(transport.endpoint("/api/v1/keys/test")),
            true,
            None,
        )
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        calls.await.unwrap(),
        vec!["GET /api/v1/keys/test HTTP/1.1"; 5]
    );
}

#[tokio::test]
async fn provider_credential_binding_and_readiness_precedence() {
    use cma_trigger::nyxid::NyxidTransport;
    use cma_trigger::rules::{
        nyxid_credential_decision, nyxid_readiness_row, nyxid_readiness_state,
        NyxidCredentialDecision::*, NyxidCredentialObservation, NyxidCredentialSource::*,
    };
    use reqwest::{header::HeaderMap, Client};
    use std::time::Duration;

    fn no_retry(_: &HeaderMap) -> Duration {
        panic!("ordinary reads do not consult retry hints")
    }

    let exact = NyxidCredentialObservation {
        id: "key",
        slug: "api-github",
        source: Personal,
        active: true,
        missing: false,
        connected: true,
        status: "active",
        connection_status: None,
        node_id: None,
        node_status: None,
        credential_type: None,
    };
    let decision = |row| nyxid_credential_decision("key", "api-github", true, row);
    assert_eq!(decision(exact), ReadGitHub);
    assert_eq!(
        decision(NyxidCredentialObservation {
            id: "other",
            source: OrganizationDenied,
            ..exact
        }),
        Malformed
    );
    assert_eq!(
        decision(NyxidCredentialObservation {
            slug: "other",
            ..exact
        }),
        Malformed
    );
    assert_eq!(
        decision(NyxidCredentialObservation {
            source: OrganizationDenied,
            active: false,
            ..exact
        }),
        Unknown
    );
    assert_eq!(
        decision(NyxidCredentialObservation {
            active: false,
            missing: true,
            ..exact
        }),
        Inactive
    );
    for status in [
        "pending_auth",
        "expired",
        "revoked",
        "failed",
        "refresh_failed",
    ] {
        assert_eq!(
            decision(NyxidCredentialObservation { status, ..exact }),
            Missing
        );
    }
    assert_eq!(
        decision(NyxidCredentialObservation {
            status: "future",
            ..exact
        }),
        Unknown
    );
    assert_eq!(
        decision(NyxidCredentialObservation {
            node_id: Some("node"),
            node_status: Some("online"),
            ..exact
        }),
        Satisfied
    );
    assert_eq!(
        decision(NyxidCredentialObservation {
            node_id: Some("node"),
            node_status: Some("stale"),
            ..exact
        }),
        Inactive
    );
    assert_eq!(
        decision(NyxidCredentialObservation {
            credential_type: Some("node_managed"),
            ..exact
        }),
        Missing
    );
    let revision = "nyxid-assistant-readiness.v1";
    assert_eq!(
        nyxid_readiness_row(
            revision,
            "api-github",
            &[("api-github", "connected"), ("api-github", "connected")]
        ),
        None
    );
    assert_eq!(
        nyxid_readiness_row("changed", "api-github", &[("api-github", "connected")]),
        None
    );
    assert_eq!(
        nyxid_readiness_row(
            revision,
            "api-github",
            &[("other", "connected"), ("api-github", "expired")]
        ),
        Some("expired")
    );
    assert_eq!(nyxid_readiness_state("connected"), Satisfied);
    assert_eq!(nyxid_readiness_state("expired"), Missing);
    assert_eq!(nyxid_readiness_state("future"), Unknown);

    let connection = json!({
        "id":"key", "slug":"api-github", "is_active":true, "status":"active",
        "connected":true, "credential_missing":false
    });
    let mut denied = connection.clone();
    denied["credential_source"] = json!({"type":"org","allowed":false});
    let mut foreign = connection.clone();
    foreign["id"] = json!("other");
    let client = Client::new();
    let cases = [
        (
            vec![(200, denied)],
            Ok(ServiceRequirementState::Unknown),
            false,
        ),
        (
            vec![(200, foreign)],
            Err(ServiceConnectionError::Malformed(
                "NyxID response was not usable".into(),
            )),
            false,
        ),
        (
            vec![(404, json!({}))],
            Ok(ServiceRequirementState::Missing),
            false,
        ),
        (
            vec![
                (200, connection.clone()),
                (
                    200,
                    json!({"revision":revision,"capabilities":[{"capabilityId":"api-github","connectionState":"connected"}]}),
                ),
            ],
            Ok(ServiceRequirementState::Satisfied),
            true,
        ),
        (
            vec![
                (200, connection),
                (
                    200,
                    json!({"revision":revision,"capabilities":[{"capabilityId":"api-github","connectionState":"connected"},{"capabilityId":"api-github","connectionState":"expired"}]}),
                ),
            ],
            Err(ServiceConnectionError::Malformed(
                "NyxID response was not usable".into(),
            )),
            true,
        ),
    ];
    for (replies, expected, readiness) in cases {
        let (url, calls) = local_provider_responses(replies).await;
        let transport = NyxidTransport::new(&client, &url, no_retry);
        assert_eq!(
            transport
                .credential_requirement("synthetic-credential", "key", "api-github", true, None)
                .await,
            expected
        );
        let mut paths = vec!["GET /api/v1/keys/key HTTP/1.1"];
        if readiness {
            paths.push("GET /api/v1/assistant/readiness HTTP/1.1");
        }
        assert_eq!(calls.await.unwrap(), paths);
    }
}

#[test]
fn provider_selector_pins_ties_aliases_and_row_states() {
    let decoded = rows(json!([
        {"id":"z", "slug":"service", "is_active":true, "credential_source":{"type":"personal"}},
        {"id":"aé", "slug":"service", "is_active":true, "credential_source":{"type":"personal"}},
        {"id":"a", "slug":"service", "is_active":true, "catalog_service_id":"cat", "catalog_service_slug":"alias", "credential_source":{"type":"personal"}},
        {"id":"a", "slug":"service", "is_active":true, "catalog_service_id":"cat2", "credential_source":{"type":"personal"}},
        {"id":"aa", "slug":"other", "catalog_service_slug":"alias", "is_active":false},
        {"id":"service", "slug":"another", "is_active":false}
    ]));
    let service = ServiceId::new("service");
    let alias = ServiceId::new("alias");
    let selected = selected_service(&service, &decoded).unwrap();
    assert_eq!(selected.id, "service");
    assert_eq!(
        selected.requirement_state(),
        ServiceRequirementState::Inactive
    );
    assert_eq!(
        matching_services(&service, &decoded)
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec!["service"]
    );
    let selected = selected_service(&service, &decoded[..5]).unwrap();
    assert_eq!(selected.catalog_service_id.as_deref(), Some("cat"));
    assert!(selected.is_usable());
    assert!(selected.has_catalog_slug(&alias));
    assert!(!decoded[4].has_catalog_slug(&alias));
    assert_eq!(
        selected_catalog_service("cat2", &decoded)
            .unwrap()
            .catalog_service_id
            .as_deref(),
        Some("cat2")
    );
    assert!(selected_catalog_service("missing", &decoded).is_none());
    assert_eq!(
        matching_services(&service, &decoded[..5])
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec!["z", "aé", "a", "a"]
    );
    assert_eq!(
        requirement_state(&ServiceId::new("a"), &decoded),
        ServiceRequirementState::Unknown
    );
    let refused = rows(
        json!([{"id":"id", "slug":"service", "is_active":true, "credential_source":{"type":"org","allowed":false}}]),
    );
    assert!(!refused[0].is_allowed());
    assert!(!refused[0].is_usable());
    assert_eq!(
        refused[0].requirement_state(),
        ServiceRequirementState::Unknown
    );
}

#[test]
fn provider_id_and_connected_evidence_keep_unicode_and_byte_limits() {
    use cma_trigger::nyxid::protocol::ConnectedService;
    let valid = "é".repeat(128);
    assert!(valid_provider_id(&valid));
    assert!(!valid_provider_id(&format!("{valid}a")));
    for invalid in ["\u{a0}id", "id\u{2003}", "key\u{85}value", "key\u{7f}value"] {
        assert!(!valid_provider_id(invalid));
    }
    assert!(valid_provider_id("key with space"));
    let mut row = ConnectedService {
        id: valid,
        slug: "service".into(),
    };
    assert!(row.is_valid());
    row.slug = "\u{a0}\u{3000}".into();
    assert!(!row.is_valid());
    row.slug = "service".into();
    row.id = "bad\u{1f}key".into();
    assert!(!row.is_valid());
}

#[test]
fn provider_link_grammar_and_origin_reject_noncanonical_observations() {
    let token = format!("nyx_clk_{}", "fF09".repeat(16));
    assert!(valid_connect_path(
        &url::Url::parse(&format!("https://example.test/connect/{token}")).unwrap()
    ));
    for path in [
        format!("/connect/{token}/"),
        format!("/connect/{token}g"),
        format!("/connect/nyx_clk_{}", "g".repeat(64)),
        format!("/connect/other___{}", "a".repeat(64)),
        format!("/connect/nyx_clk_{}", "é".repeat(32)),
        format!("/connect/nyx_clk_{}", "a".repeat(63)),
    ] {
        assert!(
            !valid_connect_path(&url::Url::parse(&format!("https://example.test{path}")).unwrap()),
            "{path}"
        );
    }
    for origin in [
        "https://example.test#",
        "https://example.test?",
        "https://example.test:443",
        "https://EXAMPLE.test",
        "https://name:secret@example.test",
        "https://example.test/other",
        "https://example.test/../",
    ] {
        assert!(canonical_browser_origin(origin).is_err(), "{origin}");
    }
    assert_eq!(
        canonical_browser_origin("https://example.test:444")
            .unwrap()
            .port(),
        Some(444)
    );
    assert_eq!(
        canonical_provider_timestamp("1970-01-01T00:00:00Z").unwrap(),
        "1970-01-01T00:00:00Z"
    );
}

#[tokio::test]
async fn provider_decode_preserves_limit_and_read_refusals() {
    use cma_trigger::nyxid::response::decode;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn raw_response(length: usize, body: &'static [u8]) -> reqwest::Response {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let serve = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0);
                request.extend_from_slice(&buffer[..count]);
            }
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            stream.write_all(body).await.unwrap();
        });
        let response = reqwest::Client::new()
            .get(format!("http://{address}/"))
            .send()
            .await
            .unwrap();
        serve.await.unwrap();
        response
    }
    let oversized = raw_response(1024 * 1024 + 1, b"{}").await;
    assert_eq!(
        decode::<Value>(oversized).await.unwrap_err(),
        ServiceConnectionError::Malformed("NyxID response was not usable".into())
    );
    let interrupted = raw_response(12, b"{}").await;
    assert_eq!(
        decode::<Value>(interrupted).await.unwrap_err(),
        ServiceConnectionError::Unavailable("NyxID request failed".into())
    );
    let complete = raw_response(2, b"{}").await;
    assert_eq!(decode::<Value>(complete).await.unwrap(), json!({}));
}

#[tokio::test]
async fn catalog_projection_preserves_active_routes_and_exact_repairs() {
    use cma_trigger::nyxid::NyxidTransport;
    use cma_trigger::rules::{
        nyxid_catalog_guidance, nyxid_catalog_keys_unique, nyxid_catalog_route, nyxid_catalog_text,
        NyxidCatalogSetup,
    };
    use layer2_core::trigger_domain::{ServiceConnectionMetadata, ServiceConnectionMode::*};
    use reqwest::{header::HeaderMap, Client, Url};
    use std::time::Duration;
    use tokio::time::Instant;

    fn no_retry(_: &HeaderMap) -> Duration {
        panic!("catalog routes are not retried")
    }

    assert_eq!(nyxid_catalog_route(Some("key"), Some(false)), None);
    assert_eq!(nyxid_catalog_route(Some("key"), Some(true)), Some("key"));
    assert!(!nyxid_catalog_keys_unique(&["same", "same"]));
    assert!(nyxid_catalog_keys_unique(&["first", "second"]));
    assert!(!nyxid_catalog_text(&['x', ' '], 2, 128, true));
    assert!(nyxid_catalog_text(&['x', ' '], 2, 256, false));
    assert!(!nyxid_catalog_text(&['x', '\u{85}'], 3, 256, false));
    let guidance = nyxid_catalog_guidance(Some("key"), "slug", None, Some(true), Some("http"));
    assert_eq!(guidance.setup, NyxidCatalogSetup::Repair("key"));
    assert_eq!(guidance.display, Some("slug"));

    let client = Client::new();
    let (url, calls) = local_provider_responses(vec![(
        200,
        json!({"services":[
            {"id":"live", "slug":"same", "is_active":true},
            {"id":"off", "slug":"same", "is_active":false},
            {"id":"", "slug":"blank", "is_active":true},
            {"id":null, "slug":"missing", "is_active":true}
        ]}),
    )])
    .await;
    let transport = NyxidTransport::new(&client, &url, no_retry);
    assert_eq!(
        transport
            .catalog_route_ids("synthetic", Instant::now() + Duration::from_secs(5))
            .await
            .unwrap(),
        std::collections::BTreeMap::from([("same".into(), "live".into())])
    );
    assert_eq!(calls.await.unwrap(), ["GET /api/v1/services HTTP/1.1"]);

    let (url, calls) = local_provider_responses(vec![(
        200,
        json!({"services":[
            {"id":"one", "slug":"same", "is_active":true},
            {"id":"two", "slug":"same", "is_active":true}
        ]}),
    )])
    .await;
    let transport = NyxidTransport::new(&client, &url, no_retry);
    assert_eq!(
        transport
            .catalog_route_ids("synthetic", Instant::now() + Duration::from_secs(5))
            .await,
        Err(ServiceConnectionError::Malformed(
            "NyxID response was not usable".into()
        ))
    );
    assert_eq!(calls.await.unwrap(), ["GET /api/v1/services HTTP/1.1"]);

    let oversized = vec![json!({"id":"ignored", "slug":"same", "is_active":false}); 1001];
    let (url, calls) = local_provider_responses(vec![(200, json!({"services": oversized}))]).await;
    let transport = NyxidTransport::new(&client, &url, no_retry);
    assert_eq!(
        transport
            .catalog_route_ids("synthetic", Instant::now() + Duration::from_secs(5))
            .await,
        Err(ServiceConnectionError::Malformed(
            "NyxID response was not usable".into()
        ))
    );
    assert_eq!(calls.await.unwrap(), ["GET /api/v1/services HTTP/1.1"]);

    let catalog = json!({"services":[
        {"slug":"hosted","name":"Hosted","service_type":"http","is_active":true},
        {"slug":"manual","name":"Manual ","service_type":"ssh","is_active":true},
        {"slug":"off","name":"Off","service_type":"ssh","is_active":false}
    ]});
    let rows = json!([{"id":"key/part","slug":"repair","is_active":true}]);
    let (url, calls) = local_provider_replies(vec![
        (Some("/api/v1/services"), 200, catalog),
        (Some("/api/v1/user-services"), 200, rows),
    ])
    .await;
    let transport = NyxidTransport::new(&client, &url, no_retry);
    let expected = [
        (
            "repair",
            Some("repair"),
            Manual,
            Some("https://nyx.example/keys/key%2Fpart"),
        ),
        ("hosted", Some("Hosted"), Hosted, None),
        (
            "manual",
            Some("Manual "),
            Manual,
            Some("https://nyx.example/keys"),
        ),
        ("off", Some("Off"), Unknown, None),
    ];
    let services: Vec<_> = expected
        .iter()
        .map(|(service, ..)| ServiceId::new(*service))
        .collect();
    let result = transport
        .catalog_metadata(
            "synthetic",
            &Url::parse("https://nyx.example").unwrap(),
            &services,
        )
        .await;
    let mut recorded = calls.await.unwrap();
    recorded.sort_unstable();
    assert_eq!(
        recorded,
        [
            "GET /api/v1/services HTTP/1.1",
            "GET /api/v1/user-services HTTP/1.1"
        ]
    );
    assert_eq!(
        result.unwrap(),
        expected
            .into_iter()
            .map(
                |(service, display, mode, setup)| ServiceConnectionMetadata {
                    service: ServiceId::new(service),
                    display_name: display.map(str::to_owned),
                    connection_mode: mode,
                    setup_url: setup.map(str::to_owned),
                }
            )
            .collect::<Vec<_>>()
    );

    // Malformed evidence anywhere in the catalog refuses the snapshot.
    let invalid_catalogs = [
        json!({"services":[{"slug":"duplicate","name":"One"},{"slug":"duplicate","name":"Two"}]}),
        json!({"services":[{"slug":"\u{2003}slug","name":"Name"}]}),
        json!({"services":[{"slug":"slug","name":"\u{3000}"}]}),
        json!({"services":[{"slug":"slug","name":"bad\u{85}name"}]}),
        json!({"services":[{"slug":"é".repeat(65),"name":"Name"}]}),
        json!({"services":[{"slug":"slug","name":"é".repeat(129)}]}),
    ];
    for catalog in invalid_catalogs {
        let (url, calls) = local_provider_replies(vec![
            (Some("/api/v1/services"), 200, catalog),
            (Some("/api/v1/user-services"), 200, json!([])),
        ])
        .await;
        let transport = NyxidTransport::new(&client, &url, no_retry);
        assert_eq!(
            transport
                .catalog_metadata(
                    "synthetic",
                    &Url::parse("https://nyx.example").unwrap(),
                    &[ServiceId::new("another")],
                )
                .await,
            Err(ServiceConnectionError::Malformed(
                "NyxID response was not usable".into()
            ))
        );
        let mut paths = calls.await.unwrap();
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                "GET /api/v1/services HTTP/1.1",
                "GET /api/v1/user-services HTTP/1.1"
            ]
        );
    }
}
