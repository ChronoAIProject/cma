use std::{cell::Cell, time::Duration};

use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode},
};
use cma_conversation_service::{
    poke_inbound::{confirm_member, proof_header, read_body},
    poke_inbound_policy::RefreshRefusal,
};
use tokio::sync::watch;

#[test]
fn inbound_header_keeps_one_decoded_proof_and_refuses_other_shapes() {
    let mut headers = HeaderMap::new();
    assert_eq!(
        proof_header(&headers, "x-proof"),
        Err(StatusCode::FORBIDDEN)
    );
    headers.insert("x-proof", HeaderValue::from_static("synthetic-proof"));
    assert_eq!(proof_header(&headers, "x-proof"), Ok("synthetic-proof"));
    headers.append("x-proof", HeaderValue::from_static("another"));
    assert_eq!(
        proof_header(&headers, "x-proof"),
        Err(StatusCode::FORBIDDEN)
    );
    headers.insert("x-proof", HeaderValue::from_bytes(&[0xff]).unwrap());
    assert_eq!(
        proof_header(&headers, "x-proof"),
        Err(StatusCode::FORBIDDEN)
    );
}

#[tokio::test(start_paused = true)]
async fn inbound_body_keeps_the_bytes_and_maps_either_limit_to_413() {
    let budget = Duration::from_secs(1);
    assert_eq!(
        read_body(Body::from("hint"), 4, budget).await.unwrap(),
        "hint"
    );
    assert_eq!(
        read_body(Body::from("hint"), 3, budget).await,
        Err(StatusCode::PAYLOAD_TOO_LARGE)
    );
    let stalled = futures_util::stream::pending::<Result<axum::body::Bytes, std::io::Error>>();
    assert_eq!(
        read_body(Body::from_stream(stalled), 4, budget).await,
        Err(StatusCode::PAYLOAD_TOO_LARGE)
    );
}

#[tokio::test(start_paused = true)]
async fn membership_refresh_keeps_the_matching_view_without_a_third_read() {
    let (sender, receiver) = watch::channel(0);
    let snapshot = Cell::new(3);
    let reads = Cell::new(0);
    let refreshes = Cell::new(0);
    let confirmed = confirm_member(
        receiver,
        Duration::from_secs(1),
        || {
            reads.set(reads.get() + 1);
            Some(snapshot.get())
        },
        |view| *view == 4,
        || {
            refreshes.set(refreshes.get() + 1);
            snapshot.set(4);
            sender.send(1).unwrap();
        },
        || true,
        || true,
    )
    .await;
    assert_eq!(confirmed, Ok(4));
    assert_eq!(refreshes.get(), 1);
    assert_eq!(reads.get(), 2);
}

#[tokio::test(start_paused = true)]
async fn membership_refresh_distinguishes_missing_view_and_closed_receiver() {
    let (_sender, receiver) = watch::channel(0);
    for (snapshot, accepting, expected) in [
        (None, true, RefreshRefusal::Unavailable),
        (Some(3), true, RefreshRefusal::Unconfirmed),
        (Some(3), false, RefreshRefusal::Unavailable),
    ] {
        let result = confirm_member(
            receiver.clone(),
            Duration::from_secs(1),
            || snapshot,
            |_: &u64| false,
            || {},
            || true,
            || accepting,
        )
        .await;
        assert_eq!(result, Err(expected));
    }
}
