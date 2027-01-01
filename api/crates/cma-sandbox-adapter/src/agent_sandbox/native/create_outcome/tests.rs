use std::{error::Error as StdError, net::SocketAddr, time::Duration};

use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

use super::*;
use crate::agent_sandbox::native::{allocation_dispatch::SingleCreateDispatch, PoolReconcileTrace, ProviderWrite};
use crate::connection::standard_client;

const PATH: &str = "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxwarmpools";
const CONNECT_LIMIT: Duration = Duration::from_millis(150);
const FIXTURE_LIMIT: Duration = Duration::from_secs(5);

fn client(address: SocketAddr) -> kube::Client {
    client_for_origin(format!("http://{address}"))
}

fn client_for_origin(origin: String) -> kube::Client {
    let mut config = kube::Config::new(origin.parse().unwrap());
    config.connect_timeout = Some(CONNECT_LIMIT);
    config.read_timeout = Some(CONNECT_LIMIT);
    standard_client(config).unwrap()
}

async fn post(client: &kube::Client) -> kube::Result<Value> {
    let mut request = http::Request::post(PATH)
        .header("content-type", "application/json")
        .body(b"{}".to_vec())
        .unwrap();
    request.extensions_mut().insert(SingleCreateDispatch);
    timeout(FIXTURE_LIMIT, client.request(request))
        .await
        .unwrap()
}

fn assert_failure(result: kube::Result<Value>, expected: CreateDisposition) {
    assert!(result.is_err());
    assert_eq!(outcome(CreatePolicy::Pool, &result), expected);
    assert_eq!(outcome(CreatePolicy::Allocation, &result), expected);

    let mut trace = PoolReconcileTrace::default();
    trace.create_sent(ProviderWrite::PoolCreate);
    trace.create_answered(
        ProviderWrite::PoolCreate,
        crate::agent_sandbox::native::create_outcome::outcome(
            crate::CreatePolicy::Pool,
            &result,
        ),
    );
    assert_eq!(trace.writes_attempted, [ProviderWrite::PoolCreate]);
    if expected == CreateDisposition::NotSent {
        assert!(trace.creates_unanswered.is_empty());
    } else {
        assert_eq!(trace.creates_unanswered, [ProviderWrite::PoolCreate]);
    }
}

async fn request_bytes(stream: &mut TcpStream, suffix: &[u8]) -> Vec<u8> {
    timeout(FIXTURE_LIMIT, async {
        let mut bytes = Vec::new();
        while !bytes.ends_with(suffix) {
            let mut buffer = [0; 512];
            let count = stream.read(&mut buffer).await.unwrap();
            assert!(count > 0, "fixture connection ended before the request");
            bytes.extend_from_slice(&buffer[..count]);
        }
        bytes
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn refused_connection_is_not_sent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    assert_failure(post(&client(address)).await, CreateDisposition::NotSent);
}

#[tokio::test]
async fn invalid_token_file_header_is_not_sent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let token_file =
        std::env::temp_dir().join(format!("cma-token-fixture-{}", uuid::Uuid::new_v4()));
    std::fs::write(&token_file, b"invalid\nheader").unwrap();
    let mut config = kube::Config::new(origin.parse().unwrap());
    config.auth_info.token_file = Some(token_file.to_str().unwrap().to_owned());
    let client = standard_client(config);
    std::fs::remove_file(token_file).unwrap();
    assert_failure(post(&client.unwrap()).await, CreateDisposition::NotSent);
    assert!(timeout(CONNECT_LIMIT, listener.accept()).await.is_err());
}

#[tokio::test]
async fn connect_deadline_is_not_sent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    // Hold the TLS negotiation open so the connector never hands the HTTP
    // client a connection. A full TCP accept queue resets instead of waiting
    // on some operating systems.
    let (got_hello, hello) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut record = [0; 2];
        stream.read_exact(&mut record).await.unwrap();
        assert_eq!(record, [0x16, 0x03]);
        got_hello.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let result = post(&client_for_origin(format!("https://{address}"))).await;
    timeout(FIXTURE_LIMIT, hello).await.unwrap().unwrap();
    let mut cause: Option<&dyn StdError> =
        result.as_ref().err().map(|error| error as &dyn StdError);
    let mut timed_out = false;
    while let Some(error) = cause {
        timed_out |= error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::TimedOut);
        cause = error.source();
    }
    assert!(
        timed_out,
        "expected the configured connect deadline: {result:?}"
    );
    assert_failure(result, CreateDisposition::NotSent);
    server.abort();
}

#[tokio::test]
async fn closing_an_accepted_connection_without_reading_is_unanswered() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        drop(listener.accept().await.unwrap());
    });
    assert_failure(post(&client(address)).await, CreateDisposition::Unanswered);
    server.await.unwrap();
}

#[tokio::test]
async fn closing_after_reading_the_create_is_unanswered() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert!(request_bytes(&mut stream, b"\r\n\r\n{}")
            .await
            .starts_with(b"POST "));
    });
    assert_failure(post(&client(address)).await, CreateDisposition::Unanswered);
    server.await.unwrap();
}

async fn try_reused_connection(hold_open: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (read_post, posted) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert!(request_bytes(&mut stream, b"\r\n\r\n")
            .await
            .starts_with(b"GET "));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
            .await
            .unwrap();
        assert!(request_bytes(&mut stream, b"\r\n\r\n{}")
            .await
            .starts_with(b"POST "));
        read_post.send(()).unwrap();
        if hold_open {
            std::future::pending::<()>().await;
        }
    });
    let client = client(address);
    let request = http::Request::get(PATH).body(Vec::new()).unwrap();
    client.request::<Value>(request).await.unwrap();
    assert_failure(post(&client).await, CreateDisposition::Unanswered);
    timeout(FIXTURE_LIMIT, posted).await.unwrap().unwrap();
    server.abort();
}

#[tokio::test]
async fn failed_response_on_a_reused_connection_is_unanswered() {
    try_reused_connection(false).await;
    try_reused_connection(true).await;
}
