use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{body::Bytes, extract::Request, response::Response, Router};
use futures_util::StreamExt as _;
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, UnixStream};
use tokio::sync::oneshot;
use tokio::time::{advance, Instant};

use super::*;

const WAIT: &str = "x-nyxid-approval-wait-seconds";
const CONNECTION: &str = "fixture-selected-connection";
const CREDENTIAL: &str = "synthetic-write-boundary-value";
const PATH: &str = "/repos/example/project/pulls/1";
const PAYLOAD: &str = "synthetic-request-body";

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn subscribe(&self) -> tracing::subscriber::DefaultGuard {
        let output = self.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .without_time()
            .with_ansi(false)
            .with_writer(move || output.clone())
            .finish();
        tracing::subscriber::set_default(subscriber)
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    async fn wait_for(&self, message: &str) {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !self.text().contains(message) {
            assert!(
                std::time::Instant::now() < until,
                "missing trace: {message}"
            );
            tokio::task::yield_now().await;
        }
    }
}

struct Peer {
    fixture: Fixture,
    holder: CredentialHolder,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    calls: mpsc::UnboundedReceiver<Exchange>,
}

struct Exchange {
    request: Request,
    reply: oneshot::Sender<Response>,
}

impl Peer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sent, calls) = mpsc::unbounded_channel();
        let app = Router::new().fallback(any(move |request: Request| {
            let sent = sent.clone();
            async move {
                let (reply, response) = oneshot::channel();
                sent.send(Exchange { request, reply }).unwrap();
                response.await.unwrap()
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let fixture = Fixture::new(&format!("http://{address}"));
        let holder = CredentialHolder::new();
        holder
            .install(&CredentialPlan {
                value: CREDENTIAL.into(),
                custody_generation: Some(7),
                github_route: Some(cma_runtime_wire::runtime::GithubCredentialRoute {
                    service_id: CONNECTION.into(),
                    catalog_id: "fixture-catalog".into(),
                    repository_scope: Some(cma_runtime_wire::github_repository_scope::GithubRepositoryScope {
                        repository: "example/project".into(),
                        required_scope: cma_runtime_wire::github_repository_scope::GithubRepositoryScopeNeed::PublicRepo,
                        manage_url: format!("https://example.invalid/keys/{CONNECTION}"),
                    }),
                    other_services: vec![cma_runtime_wire::runtime::PlatformServiceRoute {
                        service_id: "fixture-other-connection".into(),
                        catalog_id: None,
                        slug: "fixture-other".into(),
                    }],
                }),
            })
            .await
            .unwrap();
        PreparedGithubProxy::bind(&fixture.config)
            .await
            .unwrap()
            .start(holder.clone());
        Self {
            fixture,
            holder,
            address,
            server,
            calls,
        }
    }

    async fn socket(&self, content: &str) -> UnixStream {
        let mut socket = UnixStream::connect(self.fixture.config.socket())
            .await
            .unwrap();
        socket.write_all(content.as_bytes()).await.unwrap();
        socket
    }

    async fn next(&mut self) -> Exchange {
        tokio::time::timeout(Duration::from_secs(3), self.calls.recv())
            .await
            .unwrap()
            .unwrap()
    }

    fn no_more_dispatches(&mut self) {
        assert!(matches!(
            self.calls.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn wire(headers: &str, length: usize) -> String {
    format!(
        "PATCH {PATH} HTTP/1.1\r\nHost: api.github.com\r\nConnection: close\r\nContent-Length: {length}\r\n{headers}\r\n"
    )
}

fn clock() -> std::sync::mpsc::Sender<()> {
    let (held, released) = std::sync::mpsc::channel();
    // Keep Tokio from jumping to a timer while loopback I/O is still in flight.
    tokio::task::spawn_blocking(move || {
        let _ = released.recv_timeout(Duration::from_secs(15));
    });
    tokio::time::pause();
    held
}

async fn response(mut socket: UnixStream, expected: u16) -> Value {
    let mut bytes = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(3), socket.read_to_end(&mut bytes));
    result.await.unwrap().unwrap();
    let read = std::str::from_utf8(&bytes).unwrap();
    assert!(read.starts_with(&format!("HTTP/1.1 {expected} ")));
    serde_json::from_str(read.split_once("\r\n\r\n").unwrap().1).unwrap()
}

fn assert_problem(problem: &Value, code: &str, status: Option<u16>) {
    assert_eq!(problem["code"], code);
    assert_eq!(problem["service"], "api-github");
    assert_eq!(problem["retryable"], false);
    assert_eq!(problem["connection_id"], CONNECTION);
    assert_eq!(problem["credential_generation"], 7);
    assert_eq!(problem["upstream_http_status"], serde_json::json!(status));
}

fn assert_trace(line: &str, phase: &str) {
    for field in [
        "attempt=",
        "connection_sha256=",
        "credential_generation=7",
        "caller_budget_known=false",
        "elapsed_ms=",
    ] {
        assert!(line.contains(field), "missing {field}");
    }
    assert!(line.contains(&format!("phase=\"{phase}\"")));
    for private in [CONNECTION, CREDENTIAL, PATH, PAYLOAD] {
        assert!(!line.contains(private));
    }
}

#[tokio::test]
async fn github_write_socket_rejects_duplicate_invalid_and_slow_budgets_without_dispatch() {
    let logs = Logs::default();
    let _subscriber = logs.subscribe();
    let mut peer = Peer::start().await;
    for headers in [
        format!("{WAIT}: 10\r\n{WAIT}: 10\r\n"),
        format!("{WAIT}: 9\r\n"),
        format!("{WAIT}: 301\r\n"),
    ] {
        let socket = peer.socket(&wire(&headers, 0)).await;
        let problem = response(socket, 400).await;
        assert_problem(&problem, "github_proxy_invalid_approval_budget", None);
        peer.no_more_dispatches();
    }
    let held = clock();
    let socket = peer
        .socket(&wire(&format!("{WAIT}: 10\r\n"), PAYLOAD.len()))
        .await;
    logs.wait_for("GitHub write budget validated").await;
    advance(Duration::from_secs(19)).await;
    peer.no_more_dispatches();
    assert!(!logs.text().contains("phase=\"request_body\""));
    advance(Duration::from_millis(1001)).await;
    logs.wait_for("phase=\"request_body\"").await;
    tokio::time::resume();
    drop(held);
    let problem = response(socket, 408).await;
    assert_problem(&problem, "github_proxy_write_budget_exhausted", None);
    peer.no_more_dispatches();

    let output = logs.text();
    let refusals: Vec<_> = output
        .lines()
        .filter(|line| line.contains("GitHub write refused"))
        .collect();
    assert_eq!(refusals.len(), 4);
    let mut attempts = std::collections::HashSet::new();
    for line in &refusals[..3] {
        assert_trace(line, "budget");
        assert!(!line.contains("approval_seconds="));
        assert!(attempts.insert(
            line.split("attempt=")
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
        ));
    }
    let slow = refusals[3];
    assert_trace(slow, "request_body");
    assert!(slow.contains("approval_seconds=10"));
    assert!(slow.contains("elapsed_ms=20001"));
    assert!(attempts.insert(
        slow.split("attempt=")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
    ));
}

#[tokio::test]
async fn github_write_socket_keeps_one_deadline_across_body_and_late_headers() {
    let logs = Logs::default();
    let _subscriber = logs.subscribe();
    let mut peer = Peer::start().await;
    let held = clock();
    let started = Instant::now();
    let mut socket = peer
        .socket(&wire(&format!("{WAIT}: 010\r\n"), PAYLOAD.len()))
        .await;
    logs.wait_for("GitHub write budget validated").await;
    advance(Duration::from_secs(12)).await;
    peer.no_more_dispatches();
    socket.write_all(PAYLOAD.as_bytes()).await.unwrap();
    let Exchange { request, reply } = peer.next().await;
    assert_eq!(request.method(), "PATCH");
    assert_eq!(request.headers()[WAIT], "10");
    assert_eq!(
        request.uri().query(),
        Some("_nyxid_via=fixture-selected-connection")
    );
    assert_eq!(
        axum::body::to_bytes(request.into_body(), 1024)
            .await
            .unwrap(),
        PAYLOAD
    );
    advance(Duration::from_secs(17)).await;
    let body = Body::from_stream(
        futures_util::stream::iter([Ok::<_, io::Error>(Bytes::from_static(b"{"))])
            .chain(futures_util::stream::pending()),
    );
    reply
        .send((StatusCode::CREATED, body).into_response())
        .unwrap();
    logs.wait_for("GitHub write response headers received")
        .await;
    let result = tokio::spawn(response(socket, 504));
    assert!(!result.is_finished());
    advance(Duration::from_millis(999)).await;
    assert!(!result.is_finished());
    advance(Duration::from_millis(2)).await;
    logs.wait_for("github_proxy_response_body_deadline").await;
    assert!(Instant::now() - started >= Duration::from_secs(30));
    tokio::time::resume();
    drop(held);
    assert_problem(
        &result.await.unwrap(),
        "github_proxy_response_body_deadline",
        Some(201),
    );
    peer.no_more_dispatches();

    let output = logs.text();
    let mut attempts = output
        .lines()
        .filter(|line| line.contains("github_write{"))
        .map(|line| {
            line.split("attempt=")
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
        });
    let attempt = attempts.next().unwrap();
    assert!(attempts.all(|other| other == attempt));
    let failure = output
        .lines()
        .find(|line| line.contains("github_proxy_response_body_deadline"))
        .unwrap();
    assert_trace(failure, "response_body");
    assert!(failure.contains("elapsed_ms=30001"));
}

#[tokio::test]
async fn github_write_response_refusals_record_the_stage_that_rejected_them() {
    let logs = Logs::default();
    let _subscriber = logs.subscribe();
    let mut peer = Peer::start().await;

    let socket = peer.socket(&wire(&format!("{WAIT}: 10\r\n"), 0)).await;
    let Exchange { reply, .. } = peer.next().await;
    reply
        .send(
            Response::builder()
                .status(StatusCode::CREATED)
                .header("x-fixture-secret", CREDENTIAL)
                .body(Body::empty())
                .unwrap(),
        )
        .unwrap();
    let headers_problem = response(socket, 502).await;
    assert_problem(&headers_problem, "github_proxy_response_refused", Some(201));
    logs.wait_for("phase=\"response_headers\"").await;
    let header_line = logs
        .text()
        .lines()
        .find(|line| line.contains("phase=\"response_headers\""))
        .unwrap()
        .to_owned();
    assert_trace(&header_line, "response_headers");

    let socket = peer.socket(&wire(&format!("{WAIT}: 10\r\n"), 0)).await;
    let Exchange { reply, .. } = peer.next().await;
    reply
        .send(
            Response::builder()
                .status(StatusCode::CREATED)
                .body(Body::from(CREDENTIAL))
                .unwrap(),
        )
        .unwrap();
    let body_problem = response(socket, 502).await;
    assert_problem(&body_problem, "github_proxy_response_refused", Some(201));
    logs.wait_for("phase=\"response_body\"").await;
    let body_line = logs
        .text()
        .lines()
        .find(|line| line.contains("phase=\"response_body\"") && line.contains("response_refused"))
        .unwrap()
        .to_owned();
    assert_trace(&body_line, "response_body");
    peer.no_more_dispatches();
}

#[tokio::test]
async fn selected_platform_github_route_shares_the_socket_write_budget() {
    use tower::ServiceExt as _;

    let mut peer = Peer::start().await;
    let target = TargetBase::parse(&format!("http://{}", peer.address)).unwrap();
    let platform = crate::upstream::router(target, peer.holder.clone(), None);
    let github = "/api/v1/proxy/fixture-catalog/repos/example/project/pulls/1";
    let other = "/api/v1/proxy/s/fixture-other/items";
    let request = |uri, method, wait| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(WAIT, wait)
            .body(Body::empty())
            .unwrap()
    };
    let refused = platform
        .clone()
        .oneshot(request(github, "PATCH", "9"))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(refused.into_body(), 4096)
        .await
        .unwrap();
    assert_problem(
        &serde_json::from_slice(&body).unwrap(),
        "github_proxy_invalid_approval_budget",
        None,
    );
    let stale = Request::builder()
        .method("PATCH")
        .uri(github)
        .header(
            crate::upstream::github_scope::SOURCE_AUTHORITY_HEADER,
            format!("{CONNECTION}:6"),
        )
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        platform.clone().oneshot(stale).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    peer.no_more_dispatches();

    for (uri, method, approval, forwarded, status, selector) in [
        (
            github,
            "PATCH",
            "010",
            "10",
            StatusCode::CREATED,
            CONNECTION,
        ),
        (
            github,
            "PATCH",
            "300",
            "300",
            StatusCode::FORBIDDEN,
            CONNECTION,
        ),
        (github, "GET", "9", "9", StatusCode::OK, CONNECTION),
        (
            other,
            "PATCH",
            "9",
            "9",
            StatusCode::OK,
            "fixture-other-connection",
        ),
    ] {
        let result = tokio::spawn(platform.clone().oneshot(request(uri, method, approval)));
        let Exchange { request, reply } = peer.next().await;
        assert_eq!(request.method(), method);
        assert_eq!(request.headers()[WAIT], forwarded);
        assert_eq!(
            request.uri().query().unwrap(),
            format!("_nyxid_via={selector}")
        );
        assert!(request.headers()[header::AUTHORIZATION] == format!("Bearer {CREDENTIAL}"));
        const DECISION: &str = r#"{"message":"fixture decision"}"#;
        reply.send((status, DECISION).into_response()).unwrap();
        let response = result.await.unwrap().unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap(),
            DECISION
        );
        peer.no_more_dispatches();
    }
}
