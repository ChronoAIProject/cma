use super::{h2_peer::*, *};

#[cfg(target_os = "linux")]
#[tokio::test]
async fn platform_https_bounds_segments_before_the_tls_handshake() {
    use tokio::io::AsyncReadExt as _;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = TargetBase::parse(&format!("https://{}", listener.local_addr().unwrap())).unwrap();
    let task = send(proxy_router(target, credential().await, None, false, false));
    let mss = tokio::time::timeout(Duration::from_secs(2), async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mss = socket2::SockRef::from(&socket).tcp_mss().unwrap();
        let mut header = [0; 5];
        socket.read_exact(&mut header).await.unwrap();
        assert_eq!(header[0], 22, "expected a TLS handshake");
        mss
    })
    .await
    .expect("platform proxy starts TLS");
    assert_failed(task).await;
    assert!((1..=1024).contains(&mss), "negotiated MSS: {mss}");
}

#[tokio::test]
async fn platform_post_never_replays_a_refused_stream() {
    let mut peer = H2Peer::start().await;
    let task = send(peer.bounded_router(false).await);
    let mut exchange = peer.next().await;
    assert_request(&exchange.request);
    exchange.reply.send_reset(h2::Reason::REFUSED_STREAM);
    tokio::select! {
        () = assert_failed(task) => (),
        _ = peer.next() => panic!("platform POST was replayed"),
    }
    assert_eq!(peer.stream_count(), 1);
    peer.stop().await;
}

#[tokio::test]
async fn platform_preserves_upstream_status_and_body_without_redirect_or_retry() {
    for status in [307, 429, 503] {
        let mut peer = H2Peer::start().await;
        let task = send(peer.bounded_router(false).await);
        let mut exchange = peer.next().await;
        assert_request(&exchange.request);
        let mut stream = exchange
            .reply
            .send_response(
                axum::http::Response::builder()
                    .status(status)
                    .header(header::LOCATION, "/redirect")
                    .header(header::RETRY_AFTER, "2")
                    .body(())
                    .unwrap(),
                false,
            )
            .unwrap();
        let body = Bytes::from(vec![b'x'; 4096]);
        stream.send_data(body.clone(), true).unwrap();
        let response = finish(task).await;
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::RETRY_AFTER], "2");
        let received = tokio::time::timeout(
            Duration::from_secs(2),
            to_bytes(response.into_body(), body.len()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(received, body);
        assert_eq!(peer.stream_count(), 1);
        peer.stop().await;
    }
}

#[tokio::test]
async fn model_stream_bounds_initial_burst_and_delivers_the_full_response() {
    assert_stream_window(true).await;
}

#[tokio::test]
async fn platform_stream_bounds_initial_burst_and_delivers_the_full_response() {
    assert_stream_window(false).await;
}

async fn assert_stream_window(model_proxy: bool) {
    let mut peer = H2Peer::start().await;
    let task = send(peer.bounded_router(model_proxy).await);
    let mut exchange = peer.next().await;
    assert_request(&exchange.request);
    let mut stream = exchange
        .reply
        .send_response(
            axum::http::Response::builder()
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(())
                .unwrap(),
            false,
        )
        .unwrap();
    let body = Bytes::from("data: response.output_text.delta\n\n".repeat(4096));
    stream.reserve_capacity(body.len());
    let initial = std::future::poll_fn(|cx| stream.poll_capacity(cx))
        .await
        .unwrap()
        .unwrap();
    assert!((1..=768).contains(&initial), "initial burst: {initial}");
    stream.send_data(body.clone(), true).unwrap();
    let response = finish(task).await;
    assert_eq!(response.status(), StatusCode::OK);
    let received = tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(response.into_body(), body.len()),
    )
    .await
    .expect("stream updates receive credit")
    .unwrap();
    assert_eq!(received, body);
    assert_eq!(peer.stream_count(), 1);
    peer.stop().await;
}

#[tokio::test]
async fn model_retries_only_explicitly_unprocessed_streams() {
    for (reason, attempts) in [(h2::Reason::CANCEL, 1), (h2::Reason::REFUSED_STREAM, 3)] {
        let mut peer = H2Peer::start().await;
        let task = send(peer.bounded_router(true).await);
        for _ in 0..attempts {
            let mut exchange = peer.next().await;
            assert_request(&exchange.request);
            exchange.reply.send_reset(reason);
        }
        assert_failed(task).await;
        assert_eq!(peer.stream_count(), attempts);
        peer.stop().await;
    }
}

#[tokio::test]
async fn model_deadline_applies_after_response_headers_without_replay() {
    assert_body_deadline(true).await;
}

#[tokio::test]
async fn platform_deadline_applies_after_response_headers_without_replay() {
    assert_body_deadline(false).await;
}

async fn assert_body_deadline(model_proxy: bool) {
    let mut peer = H2Peer::start().await;
    let task = send(peer.bounded_router(model_proxy).await);
    let mut exchange = peer.next().await;
    let held = exchange
        .reply
        .send_response(axum::http::Response::new(()), false)
        .unwrap();
    let response = finish(task).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = tokio::spawn(to_bytes(response.into_body(), 4096));
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(600)).await;
    assert!(finish(body).await.is_err());
    assert_eq!(peer.stream_count(), 1);
    drop(held);
    peer.stop().await;
}

#[tokio::test]
async fn default_policy_retries_refused_h2_stream_with_frozen_body_and_credential() {
    let mut peer = H2Peer::start().await;
    let credential = credential().await;
    let task = send(peer.router(credential.clone(), reqwest::Client::builder(), false));
    let mut first = peer.next().await;
    assert_request(&first.request);
    credential
        .install(&CredentialPlan {
            value: RuntimeCredential::new("h2-rotated-fixture"),
            custody_generation: Some(2),
            github_route: None,
        })
        .await
        .unwrap();
    first.reply.send_reset(h2::Reason::REFUSED_STREAM);
    let mut second = peer.next().await;
    assert_request(&second.request);
    assert_eq!(first.request.uri(), second.request.uri());
    assert_eq!(first.request.headers(), second.request.headers());
    let mut response = second
        .reply
        .send_response(
            axum::http::Response::builder()
                .status(200)
                .body(())
                .unwrap(),
            false,
        )
        .unwrap();
    response
        .send_data(Bytes::from_static(b"accepted"), true)
        .unwrap();
    let response = finish(task).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), 4096).await.unwrap(),
        "accepted"
    );
    assert_eq!(peer.stream_count(), 2);
    peer.stop().await;
}

#[tokio::test]
async fn explicit_no_retry_control_returns_502_after_one_refused_h2_stream() {
    let mut peer = H2Peer::start().await;
    let task = send(peer.router(
        credential().await,
        reqwest::Client::builder().retry(reqwest::retry::never()),
        false,
    ));
    let mut exchange = peer.next().await;
    assert_request(&exchange.request);
    exchange.reply.send_reset(h2::Reason::REFUSED_STREAM);
    assert_failed(task).await;
    assert_eq!(peer.stream_count(), 1);
    peer.stop().await;
}

#[tokio::test]
async fn default_policy_bounds_repeated_h2_refusals_to_three_attempts() {
    let mut peer = H2Peer::start().await;
    let task = send(peer.router(credential().await, reqwest::Client::builder(), false));
    for _ in 0..3 {
        let mut exchange = peer.next().await;
        assert_request(&exchange.request);
        exchange.reply.send_reset(h2::Reason::REFUSED_STREAM);
    }
    assert_failed(task).await;
    assert_eq!(peer.stream_count(), 3);
    peer.stop().await;
}

#[tokio::test]
async fn default_policy_does_not_retry_non_refusal_h2_resets() {
    for reason in [h2::Reason::CANCEL, h2::Reason::INTERNAL_ERROR] {
        let mut peer = H2Peer::start().await;
        let task = send(peer.router(credential().await, reqwest::Client::builder(), false));
        let mut exchange = peer.next().await;
        assert_request(&exchange.request);
        exchange.reply.send_reset(reason);
        assert_failed(task).await;
        assert_eq!(peer.stream_count(), 1);
        peer.stop().await;
    }
}

#[tokio::test]
async fn missing_credential_and_unsupported_funding_open_no_h2_connection() {
    let peer = H2Peer::start().await;
    for (credential, required, expected) in [
        (
            CredentialHolder::new(),
            false,
            "no upstream credential available yet",
        ),
        (credential().await, true, "model_funding_unsupported"),
        (CredentialHolder::new(), true, "model_funding_unsupported"),
    ] {
        let response = finish(send(peer.router(
            credential,
            reqwest::Client::builder(),
            required,
        )))
        .await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            to_bytes(response.into_body(), 4096).await.unwrap(),
            expected
        );
    }
    assert_eq!(peer.connection_count(), 0);
    assert_eq!(peer.stream_count(), 0);
    peer.stop().await;
}

async fn assert_failed(task: tokio::task::JoinHandle<Response>) {
    let response = finish(task).await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        to_bytes(response.into_body(), 4096).await.unwrap(),
        "upstream request failed"
    );
}
