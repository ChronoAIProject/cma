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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut requests = Vec::new();
        for status in statuses {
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
            requests.push(headers.lines().next().unwrap().to_owned());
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
            let (reason, body) = if status == 200 {
                ("OK", "{\"services\":[]}")
            } else {
                ("Too Many Requests", "{}")
            };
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
