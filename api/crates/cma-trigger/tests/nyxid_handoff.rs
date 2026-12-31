use cma_trigger::nyxid::{protocol::canonical_browser_origin, HandoffService, NyxidTransport};
use cma_types::ServiceId;
use layer2_core::trigger_domain::{BrokerHandoff, BrokerHandoffState, ServiceConnectionError};
use reqwest::{header::HeaderMap, Client};
use serde_json::{json, Value};
use std::time::Duration;

use super::nyxid_protocol_cases::local_provider_recording;

const LINK: &str = "/api/v1/connect-links/link-one";
const LIST: &str = "/api/v1/user-services";
const KEY: &str = "/api/v1/keys/linked";
const READY: &str = "/api/v1/assistant/readiness";
const EXPIRES: &str = "2030-01-01T01:02:03Z";

fn no_retry(_: &HeaderMap) -> Duration {
    panic!("a handoff must not consult retry hints")
}

fn malformed() -> ServiceConnectionError {
    ServiceConnectionError::Malformed("NyxID response was not usable".into())
}

fn assert_owner_credential(headers: &str) {
    assert!(headers
        .lines()
        .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-owner")));
}

fn refresh_reply(status: &str, connected: Value) -> Value {
    json!({"id":"link-one", "service_slug":"requested", "status":status,
        "expires_at":EXPIRES, "connected_service":connected})
}

async fn refresh(
    id: &str,
    replies: Vec<(Option<&'static str>, u16, Value)>,
) -> (
    Result<BrokerHandoffState, ServiceConnectionError>,
    Vec<String>,
) {
    let (endpoint, requests) = local_provider_recording(replies, |headers, body| {
        assert_owner_credential(headers);
        assert!(body.is_empty());
        let mut first_line = headers.lines().next().unwrap().split_whitespace();
        assert_eq!(first_line.next(), Some("GET"));
        first_line.next().unwrap().to_owned()
    })
    .await;
    let client = Client::new();
    let result = NyxidTransport::new(&client, &endpoint, no_retry)
        .handoff_state("test-owner", id, &ServiceId::new("requested"))
        .await;
    (result, requests.await.unwrap())
}

#[test]
fn handoff_service_admits_exact_nonblank_text() {
    for blank in ["", " \t\r\n", "\u{85}\u{2003}\u{3000}"] {
        assert!(matches!(
            HandoffService::new(&ServiceId::new(blank)),
            Err(ServiceConnectionError::Refused)
        ));
    }
    assert!(HandoffService::new(&ServiceId::new(" service ")).is_ok());
}

#[tokio::test]
async fn handoff_create_pins_request_and_hosted_url_validation() {
    let browser = canonical_browser_origin("https://nyx.example").unwrap();
    let callback = canonical_browser_origin("https://cma.example:444").unwrap();
    let token = format!("nyx_clk_{}", "a".repeat(64));
    let hosted = format!("https://nyx.example/connect/{token}");
    let valid =
        json!({"id":"link-one","connect_url":hosted,"expires_at":"2030-01-01T03:02:03+02:00"});
    let mut replies = vec![(200, valid.clone()), (200, valid.clone())];
    for url in [
        format!("https://other.example/connect/{token}"),
        format!("https://nyx.example:444/connect/{token}"),
        format!("https://user@nyx.example/connect/{token}"),
        format!("https://:password@nyx.example/connect/{token}"),
        format!("{hosted}?"),
        format!("{hosted}#"),
        format!("{hosted}/extra"),
    ] {
        let mut response = valid.clone();
        response["connect_url"] = json!(url);
        replies.push((200, response));
    }
    let mut bad_id = valid.clone();
    bad_id["id"] = json!(" link-one");
    let mut bad_expiry = valid;
    bad_expiry["expires_at"] = json!("invalid");
    replies.extend([(200, bad_id), (200, bad_expiry), (429, json!({}))]);
    let num_malformed = replies.len() - 3;
    let (endpoint, requests) = local_provider_recording(
        replies
            .into_iter()
            .map(|(code, body)| (Some("/api/v1/connect-links"), code, body))
            .collect(),
        |headers, body| {
            assert_owner_credential(headers);
            assert_eq!(
                headers.lines().next(),
                Some("POST /api/v1/connect-links HTTP/1.1")
            );
            serde_json::from_slice::<Value>(body).unwrap()
        },
    )
    .await;
    let client = Client::new();
    let transport = NyxidTransport::new(&client, &endpoint, no_retry);
    let service = ServiceId::new(" requested ");
    let create = |callback| {
        transport.create_handoff(
            "test-owner",
            HandoffService::new(&service).unwrap(),
            &browser,
            callback,
        )
    };
    let expected = BrokerHandoff {
        external_id: "link-one".into(),
        hosted_url: hosted,
        expires_at: EXPIRES.into(),
    };
    assert_eq!(create(Some(&callback)).await, Ok(expected.clone()));
    assert_eq!(create(None).await, Ok(expected));
    for _ in 0..num_malformed {
        assert_eq!(create(None).await, Err(malformed()));
    }
    assert_eq!(
        create(None).await,
        Err(ServiceConnectionError::Unavailable(
            "NyxID request failed".into()
        ))
    );
    let requests = requests.await.unwrap();
    assert_eq!(
        requests[0],
        json!({"service_slug":" requested ", "expires_in":900,
        "callback_url":"https://cma.example:444/connection-return"})
    );
    assert_eq!(requests.len(), num_malformed + 3);
    assert!(requests[1..]
        .iter()
        .all(|body| body == &json!({"service_slug":" requested ","expires_in":900})));
}

#[tokio::test]
async fn handoff_refresh_encodes_id_as_one_segment_and_preserves_not_found() {
    let (result, requests) = refresh(
        "part/a%2Fb",
        vec![(Some("/api/v1/connect-links/part%2Fa%252Fb"), 404, json!({}))],
    )
    .await;
    assert_eq!(result, Err(ServiceConnectionError::NotFound));
    assert_eq!(requests, ["/api/v1/connect-links/part%2Fa%252Fb"]);
    let (result, requests) = refresh("  link", vec![]).await;
    assert_eq!(result, Err(malformed()));
    assert!(requests.is_empty());
}

#[tokio::test]
async fn handoff_refresh_binds_identity_and_timestamp_before_completion_effects() {
    let connected = json!({"id":"linked", "slug":"api-github"});
    let reply = refresh_reply("completed", connected);
    for (field, wrong) in [
        ("id", "other-link"),
        ("service_slug", "other-service"),
        ("expires_at", "invalid"),
    ] {
        let mut wrong_reply = reply.clone();
        wrong_reply[field] = json!(wrong);
        let (result, calls) = refresh("link-one", vec![(Some(LINK), 200, wrong_reply)]).await;
        assert_eq!(result, Err(malformed()), "{field}");
        assert_eq!(calls, [LINK]);
    }
    for (status, expected) in [
        ("pending", BrokerHandoffState::Pending),
        ("expired", BrokerHandoffState::Expired),
        ("cancelled", BrokerHandoffState::Cancelled),
    ] {
        let reply = refresh_reply(status, json!(null));
        let (result, calls) = refresh("link-one", vec![(Some(LINK), 200, reply.clone())]).await;
        assert_eq!(result, Ok(expected));
        assert_eq!(calls, [LINK]);
        let mut invalid = reply;
        invalid["expires_at"] = json!("invalid");
        let (result, calls) = refresh("link-one", vec![(Some(LINK), 200, invalid)]).await;
        assert_eq!(result, Err(malformed()), "{status}");
        assert_eq!(calls, [LINK]);
    }
}

#[tokio::test]
async fn handoff_completion_requires_unique_usable_evidence_before_credential_reads() {
    use BrokerHandoffState::{Failed, Satisfied};

    for connected in [
        json!(null),
        json!({"id":"linked", "slug":"  "}),
        json!({"id":" linked", "slug":"api-github"}),
    ] {
        let (result, calls) = refresh(
            "link-one",
            vec![(Some(LINK), 200, refresh_reply("completed", connected))],
        )
        .await;
        assert_eq!(result, Ok(Failed));
        assert_eq!(calls, [LINK]);
    }
    let reply = refresh_reply("completed", json!({"id":"linked", "slug":"api-github"}));
    let active = json!({"id":"linked", "slug":"api-github", "is_active":true});
    for rows in [
        json!([{"id":"unbound", "slug":"api-github", "is_active":true}]),
        json!([{"id":"linked", "slug":"other", "is_active":true}]),
        json!([{"id":"linked", "slug":"api-github", "is_active":false}]),
        json!([{"id":"linked", "slug":"api-github", "is_active":true, "credential_source":{"type":"org", "allowed":false}}]),
        json!([active, {"id":"linked", "slug":"other", "is_active":false}]),
    ] {
        let (result, calls) = refresh(
            "link-one",
            vec![(Some(LINK), 200, reply.clone()), (Some(LIST), 200, rows)],
        )
        .await;
        assert_eq!(result, Ok(Failed));
        assert_eq!(calls, [LINK, LIST]);
    }

    for (slug, readiness, expected) in [
        ("api-github", Some("connected"), Satisfied),
        ("api-github", Some("connecting"), Failed),
        ("other-service", None, Satisfied),
    ] {
        let mut replies = vec![
            (
                Some(LINK),
                200,
                refresh_reply("completed", json!({"id":"linked", "slug":slug})),
            ),
            (
                Some(LIST),
                200,
                json!([{"id":"linked", "slug":slug, "is_active":true}]),
            ),
            (
                Some(KEY),
                200,
                json!({"id":"linked", "slug":slug, "is_active":true, "status":"active", "connected":true, "credential_missing":false}),
            ),
        ];
        let mut expected_calls = vec![LINK, LIST, KEY];
        if let Some(state) = readiness {
            replies.push((
                Some(READY),
                200,
                json!({"revision":"nyxid-assistant-readiness.v1",
                "capabilities":[{"capabilityId":"api-github", "connectionState":state}]}),
            ));
            expected_calls.push(READY);
        }
        let (result, calls) = refresh("link-one", replies).await;
        assert_eq!(result, Ok(expected));
        assert_eq!(calls, expected_calls);
    }
}
