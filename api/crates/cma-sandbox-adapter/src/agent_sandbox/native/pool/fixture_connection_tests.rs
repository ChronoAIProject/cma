use super::{prefix, seed_path, Fixture};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn native_pool_write_preserves_first_reply_while_read_retries() {
    let fixture = Fixture::new().await;
    let mut config = kube::Config::new(format!("http://{}", fixture.address).parse().unwrap());
    config.default_retry = true;
    let client = crate::agent_sandbox::native::connection::standard_client(config).unwrap();
    let path = format!("{}/sandboxclaims/fixture-claim", prefix());
    let write = format!("PATCH {path}");
    let read = format!("GET {path}");
    let timeout = json!({
        "apiVersion": "v1", "kind": "Status", "status": "Failure",
        "reason": "Timeout", "message": "fixture timeout", "code": 504
    });
    let success = json!({"reply": "fixture second attempt"});
    {
        let mut state = fixture.state.lock().unwrap();
        state.write_replies.extend([
            (write.clone(), 504, timeout.clone()),
            (write.clone(), 200, success.clone()),
        ]);
        state.read_replies.extend([
            (path.clone(), 504, timeout),
            (path.clone(), 200, success.clone()),
        ]);
    }

    let patch = http::Request::patch(path.as_str())
        .body(b"{}".to_vec())
        .unwrap();
    let get = http::Request::get(path.as_str()).body(Vec::new()).unwrap();
    let (original, retried) = tokio::time::timeout(Duration::from_secs(10), async {
        let original = client.request::<Value>(patch).await;
        let retried = client.request::<Value>(get).await;
        (original, retried)
    })
    .await
    .expect("fixture requests did not finish");

    assert!(
        matches!(
            &original,
            Err(kube::Error::Api(error)) if error.code == 504 && error.reason == "Timeout"
        ),
        "{original:?}"
    );
    assert_eq!(retried.unwrap(), success);
    let state = fixture.state.lock().unwrap();
    assert_eq!(
        state.calls,
        [
            (write.clone(), json!({})),
            (read.clone(), Value::Null),
            (read, Value::Null),
        ]
    );
    assert_eq!(state.write_replies.len(), 1);
    assert_eq!(state.write_replies[0], (write, 200, success));
    assert!(state.read_replies.is_empty());
}

async fn cancelled_connection_then_read(request_prefix: &[u8]) {
    let fixture = Fixture::new().await;
    let before = fixture.state.lock().unwrap().rows.clone();
    let mut socket = tokio::net::TcpStream::connect(fixture.address)
        .await
        .unwrap();
    socket.write_all(request_prefix).await.unwrap();
    socket.shutdown().await.unwrap();
    // Give the cancelled connection a bounded wait for EOF. Issue the next GET
    // even if that wait expires, so the test also checks accept-loop survival.
    let mut response = Vec::new();
    let cancellation =
        tokio::time::timeout(Duration::from_secs(2), socket.read_to_end(&mut response)).await;
    let closed = matches!(&cancellation, Ok(Ok(_)));

    let request = http::Request::get(seed_path()).body(Vec::new()).unwrap();
    let observed = tokio::time::timeout(
        Duration::from_secs(2),
        fixture.kubernetes.request::<Value>(request),
    )
    .await
    .unwrap_or_else(|_| {
        panic!(
            "fixture stopped serving after cancellation (cancelled socket reached EOF: {closed})"
        )
    })
    .expect("fixture rejected request after cancelled connection");
    cancellation
        .expect("fixture did not finish the cancelled connection")
        .unwrap();
    assert!(response.is_empty(), "an incomplete request got a response");
    assert_eq!(observed, before[seed_path()]);
    let state = fixture.state.lock().unwrap();
    assert_eq!(state.rows, before, "cancelled request changed resources");
    assert_eq!(
        state.calls,
        [(format!("GET {}", seed_path()), Value::Null)],
        "only the complete request may reach the resource handler"
    );
}

#[tokio::test]
async fn cancelled_empty_connection_keeps_fixture_available() {
    cancelled_connection_then_read(b"").await;
}

#[tokio::test]
async fn cancelled_partial_header_keeps_fixture_available() {
    let request = format!("PATCH {} HTTP/1.1\r\nHost: fixt", seed_path());
    cancelled_connection_then_read(request.as_bytes()).await;
}

#[tokio::test]
async fn cancelled_request_body_keeps_fixture_available() {
    let request = format!(
        "PATCH {} HTTP/1.1\r\nHost: fixture\r\nContent-Length: 20\r\n\r\n{{",
        seed_path()
    );
    cancelled_connection_then_read(request.as_bytes()).await;
}

#[tokio::test]
async fn malformed_complete_request_still_fails_the_fixture() {
    let mut fixture = Fixture::new().await;
    let before = fixture.state.lock().unwrap().rows.clone();
    let mut socket = tokio::net::TcpStream::connect(fixture.address)
        .await
        .unwrap();
    let request = format!(
        "PATCH {} HTTP/1.1\r\nHost: fixture\r\nContent-Length: 1\r\n\r\n{{",
        seed_path()
    );
    socket.write_all(request.as_bytes()).await.unwrap();
    socket.shutdown().await.unwrap();
    let error = tokio::time::timeout(Duration::from_secs(2), &mut fixture.task)
        .await
        .expect("fixture did not handle a complete malformed request")
        .expect_err("fixture silently accepted invalid JSON");
    assert!(error.is_panic());
    let state = fixture.state.lock().unwrap();
    assert_eq!(state.rows, before);
    assert!(state.calls.is_empty());
}
