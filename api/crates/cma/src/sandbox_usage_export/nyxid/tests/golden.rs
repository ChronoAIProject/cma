use super::*;
use crate::billing_golden as fixtures;
use crate::sandbox_usage_export::completeness_contract::Statement;
use serde_json::{json, Value};

const STREAM: &str = "00000000-0000-4000-8000-000000000001";

fn body(step: &Value, member: &str) -> Vec<u8> {
    fixtures::bytes(step[member].as_str().unwrap())
}

fn frozen(name: &str) -> FrozenUsageEvent {
    let payload = fixtures::bytes(name);
    let value: Value = serde_json::from_slice(&payload).unwrap();
    FrozenUsageEvent {
        event_id: value["event_id"].as_str().unwrap().into(),
        stream_id: value["stream_id"].as_str().unwrap().into(),
        namespace: value["producer_namespace"].as_str().unwrap().into(),
        sequence: value["sequence"].as_str().unwrap().parse().unwrap(),
        produced_at_ms: value["produced_at_ms"].as_str().unwrap().parse().unwrap(),
        digest: fixtures::digest(&payload),
        payload,
    }
}

#[test]
fn billing_golden_c0_receiver_capability_is_closed() {
    wire::capabilities(&fixtures::bytes("c0-capabilities.json")).unwrap();
    for suffix in [
        "unknown",
        "scalar-type",
        "missing",
        "null",
        "duplicate",
        "enum-or-container",
    ] {
        let name = format!("c0-response-{suffix}.json");
        assert!(
            wire::capabilities(&fixtures::bytes(&name)).is_err(),
            "{name}"
        );
    }
}

#[tokio::test]
async fn billing_golden_c0_http_support_is_required() {
    let cases = fixtures::cases("nyxid_server", "C0");
    for case in &cases {
        let step = &case["steps"][0];
        let status = step["expected_status"].as_u64().unwrap() as u16;
        let response = String::from_utf8(body(step, "response_body_file")).unwrap();
        let mut replies = vec![issued("fixture", 3600), (status, response.clone())];
        if status == 401 {
            replies.extend([issued("refreshed", 3600), (status, response)]);
        }
        let server = Server::new(replies).await;
        assert_eq!(
            transport(&server).require_v2_receiver().await.is_ok(),
            status == 200,
            "{}",
            case["id"]
        );
    }
    assert_eq!(cases.len(), 7);
}

#[test]
fn billing_golden_c1_receipts_validate_custody_at_the_fixture_clock() {
    let cases: Vec<_> = fixtures::cases("cma_client", "C1")
        .into_iter()
        .filter(|case| case["contract_section"] == "C1.7")
        .collect();
    for case in &cases {
        let step = &case["steps"][0];
        let event = frozen(step["request_file"].as_str().unwrap());
        let now = case["clock_ms"].as_str().unwrap().parse().unwrap();
        let result = wire::receipt(&body(step, "body_file"))
            .and_then(|receipt| receipt.validate_at(&event, now));
        assert_eq!(result.is_ok(), step["result"] == "accept", "{}", case["id"]);
    }
    assert_eq!(cases.len(), 13);
}

#[tokio::test]
async fn billing_golden_c1_oauth_refresh_reuses_exact_request_and_receipt() {
    let case = fixtures::cases("cma_client", "C1")
        .into_iter()
        .find(|case| case["id"] == "c1-exact-bytes-through-refresh")
        .unwrap();
    let event = frozen(case["steps"][0]["request_body_file"].as_str().unwrap());
    let receipt = receipt(&event);
    let server = Server::new(vec![
        issued("first", 3600),
        (401, String::new()),
        issued("second", 3600),
        (201, receipt.clone()),
        (200, receipt),
    ])
    .await;
    let client = transport(&server);
    let accepted = client.submit(&event).await.unwrap();
    assert_eq!(
        client.receipt(&event.event_id).await.unwrap(),
        Some(accepted)
    );
    let calls = server.calls.lock().unwrap();
    assert_eq!(calls.len(), 5);
    for index in [1, 3] {
        assert!(calls[index].2.as_bytes() == event.payload);
    }
}

#[tokio::test]
async fn billing_golden_c2_observed_cursor_pages() {
    let cases = fixtures::cases("cma_client", "C2");
    let mut executed = 0;
    for case in cases
        .iter()
        .filter(|case| case["steps"][0]["kind"] == "observe")
    {
        let steps = case["steps"].as_array().unwrap();
        let observations: Vec<_> = steps
            .iter()
            .filter(|step| step["kind"] == "observe")
            .collect();
        let final_expected = steps.last().unwrap();
        let expected = if final_expected["kind"] == "operation" {
            final_expected["expected_result"] == "accept"
        } else {
            final_expected["result"] == "accept"
        };
        let responses = observations
            .iter()
            .map(|step| (200, String::from_utf8(body(step, "body_file")).unwrap()));
        let server = Server::new(
            std::iter::once(issued("fixture", 3600))
                .chain(responses)
                .collect(),
        )
        .await;
        let result = transport(&server).cursor(STREAM).await;
        assert_eq!(result.is_ok(), expected, "{}", case["id"]);
        if let Some(count) = final_expected["expected_range_count"].as_u64() {
            assert_eq!(
                result.unwrap().unwrap().missing_ranges.len() as u64,
                count,
                "{}",
                case["id"]
            );
        }
        executed += 1;
    }
    assert_eq!(executed, 24);
}

#[tokio::test]
async fn billing_golden_c2_http_continuations() {
    let cases = fixtures::cases("cma_client", "C2");
    let page1 = String::from_utf8(fixtures::bytes("c2-cursor-page-1.json")).unwrap();
    let page2 = String::from_utf8(fixtures::bytes("c2-cursor-page-2.json")).unwrap();
    for case in cases
        .iter()
        .filter(|case| case["steps"][0]["kind"] == "http")
    {
        match case["id"].as_str().unwrap() {
            "c2-encoded-second-page" => {
                let server = Server::new(vec![
                    issued("fixture", 3600),
                    (200, page1.clone()),
                    (200, page2.clone()),
                ])
                .await;
                let cursor = transport(&server).cursor(STREAM).await.unwrap().unwrap();
                let calls = server.calls.lock().unwrap();
                let query = case["steps"][1]["encoded_query"].as_str().unwrap();
                assert_eq!(
                    calls[2].0,
                    format!("/api/v1/billing/sandboxes/usage-cursors/{STREAM}?{query}")
                );
                let missing: Vec<_> = cursor
                    .missing_ranges
                    .iter()
                    .map(|range| {
                        json!({
                            "first":range.from, "last":range.through
                        })
                    })
                    .collect();
                assert_eq!(json!(missing), case["steps"][2]["expected_ranges"]);
            }
            "c2-stale-snapshot-restart" | "c2-continuation-missing" => {
                let status = if case["id"] == "c2-stale-snapshot-restart" {
                    409
                } else {
                    404
                };
                let server = Server::new(vec![
                    issued("fixture", 3600),
                    (200, page1.clone()),
                    (
                        status,
                        if status == 409 {
                            r#"{"error":"conflict"}"#.into()
                        } else {
                            String::new()
                        },
                    ),
                    (200, page1.clone()),
                    (200, page2.clone()),
                ])
                .await;
                let client = transport(&server);
                assert_eq!(
                    client.cursor(STREAM).await,
                    Err(TransportError::CursorChanged)
                );
                let cursor = client.cursor(STREAM).await.unwrap().unwrap();
                assert_eq!(cursor.missing_ranges.len(), 2);
                let calls = server.calls.lock().unwrap();
                assert_eq!(calls[1].0, calls[3].0);
                assert_eq!(calls[2].0, calls[4].0);
            }
            other => panic!("unhandled cursor scenario {other}"),
        }
    }
    assert_eq!(cases.len(), 27);
}

#[test]
fn billing_golden_c3_completeness_contract() {
    let cases = fixtures::cases("cma_client", "C3");
    for case in &cases {
        let mut previous: Option<CompletenessReceipt> = None;
        for step in case["steps"].as_array().unwrap() {
            match step["schema"].as_str() {
                Some("Statement") => {
                    let statement = fixtures::json(step["body_file"].as_str().unwrap());
                    assert_eq!(
                        Statement::from_value(statement).is_ok(),
                        step["result"] == "accept",
                        "{}",
                        case["id"]
                    );
                }
                Some("CompletenessResponse") => {
                    let receipt = wire::completeness(&body(step, "body_file")).unwrap();
                    let request = body(step, "statement_request_file");
                    assert_eq!(receipt.statement_digest, fixtures::digest(&request));
                    if let Some(previous) = previous.as_ref() {
                        assert_eq!(
                            serde_json::to_value(previous).unwrap(),
                            serde_json::to_value(&receipt).unwrap()
                        );
                    }
                    previous = Some(receipt);
                }
                _ => assert_eq!(step["kind"], "operation", "{}", case["id"]),
            }
        }
    }
    assert_eq!(cases.len(), 16);
}
