use axum::{body::Body, extract::Request};
use cma_conversation_service::relay_diagnostics::{parse_peer_live_request_id, RelayDiagnostic};
use std::cell::Cell;

#[test]
fn only_reads_correlation_inputs_for_the_selected_surface() {
    let live_id = "12345678-1234-4234-8234-123456789abc";
    let expected = live_id.parse().unwrap();
    let request = Request::builder()
        .uri("/internal/agent-manager/v1/live/example")
        .header("x-request-id", live_id)
        .body(Body::empty())
        .unwrap();
    let observed = Cell::new(0);
    let diagnostic = RelayDiagnostic::from_request(
        &request,
        |headers| {
            observed.set(observed.get() + 1);
            parse_peer_live_request_id(headers["x-request-id"].to_str().unwrap())
        },
        || {
            observed.set(observed.get() + 1);
            "opaque".into()
        },
    )
    .unwrap();
    assert_eq!(diagnostic.peer_live_id(), Some(expected));
    assert_eq!(observed.get(), 2);

    assert!(RelayDiagnostic::from_request(
        &request,
        |_| None,
        || { panic!("an unqualified peer live request has no diagnostic context") }
    )
    .is_none());

    let request = Request::builder()
        .uri("/api/v1/agents/example/files/content")
        .body(Body::empty())
        .unwrap();
    let mut diagnostic = RelayDiagnostic::from_request(
        &request,
        |_| panic!("a public route does not read the peer live identifier"),
        || "opaque".into(),
    )
    .unwrap();
    diagnostic.correlate_hop(b"opaque test input");
    assert_eq!(diagnostic.peer_live_id(), None);
    assert_eq!(diagnostic.hop_hash().unwrap().len(), 64);
    assert!(parse_peer_live_request_id("12345678-1234-7234-8234-123456789abc").is_none());
}
