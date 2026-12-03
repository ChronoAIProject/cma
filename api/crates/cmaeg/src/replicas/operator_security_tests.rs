use super::*;
use axum::{body::Body, http::Request as HttpRequest};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{io::Write, sync::Mutex};
use tower::ServiceExt;
use tracing::instrument::WithSubscriber;

const ORIGIN: &str = "https://operator-fixture.invalid";
const PEER: &str = "10.1.2.3:42000";
const CANARY: &str = "synthetic-operator-secret-canary";
const FORWARDED: [&str; 6] = [
    "X-Forwarded-For",
    "Forwarded",
    "Via",
    "X-Real-IP",
    "X-Forwarded-Host",
    "X-Forwarded-Proto",
];

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);
impl Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Logs {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
    fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync {
        let writer = self.clone();
        tracing_subscriber::fmt()
            .json()
            .with_writer(move || writer.clone())
            .finish()
    }
}

fn keys() -> Arc<MasterKeyRing> {
    use ring::rand::SecureRandom;
    let mut material = [0; 32];
    ring::rand::SystemRandom::new().fill(&mut material).unwrap();
    Arc::new(MasterKeyRing::parse(&format!("3:{}", STANDARD.encode(material))).unwrap())
}

fn drain(keys: Arc<MasterKeyRing>) -> super::super::drain::Control {
    super::super::drain::Control::new(
        keys,
        crate::turns::TurnTracker::new(crate::http::readiness::Readiness::initialized()),
        8090,
        ORIGIN,
    )
}

fn sign(keys: &MasterKeyRing, path: &str, body: &[u8]) -> String {
    ticket_v2(
        keys,
        ORIGIN,
        path,
        body,
        time::OffsetDateTime::now_utc().unix_timestamp(),
    )
    .unwrap()
}

fn request(path: &str, token: &str, body: &[u8]) -> HttpRequest<Body> {
    HttpRequest::post(path)
        .extension(ConnectInfo(PEER.parse::<SocketAddr>().unwrap()))
        .header("authorization", format!("Bearer {token}"))
        .header("x-operator-correlation-id", CANARY)
        .body(Body::from(body.to_vec()))
        .unwrap()
}

fn assert_audit(
    logs: &Logs,
    response: &Response,
    route: &str,
    action: &str,
    key_id: &str,
    outcome: &str,
    secrets: &[&str],
) -> String {
    let raw = logs.text();
    for secret in secrets.iter().copied().chain([CANARY]) {
        assert!(!raw.contains(secret), "audit leaked a secret");
    }
    let events: Vec<serde_json::Value> = raw
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| event["target"] == "cmaeg::operator_audit")
        .collect();
    assert_eq!(events.len(), 1, "one audit event per invocation: {raw}");
    let fields = &events[0]["fields"];
    assert_eq!(fields["route"], route);
    assert_eq!(fields["action"], action);
    assert_eq!(fields["key_id"], key_id);
    let peer = fields["peer_ip"].as_str().unwrap();
    assert_eq!(peer.parse::<std::net::IpAddr>().unwrap().to_string(), peer);
    assert_eq!(fields["status"], response.status().as_u16());
    assert_eq!(fields["outcome"], outcome);
    let id = fields["correlation_id"].as_str().unwrap();
    assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 4);
    assert_eq!(response.headers()["x-operator-correlation-id"], id);
    id.to_owned()
}

#[tokio::test]
async fn operator_drain_rejects_all_forwarded_headers_before_consuming_valid_ticket() {
    let keys = keys();
    let path = super::super::drain::PATH;
    for header in FORWARDED {
        let control = drain(keys.clone());
        let token = sign(&keys, path, b"");
        for value in [CANARY, ""] {
            let mut req = request(path, &token, b"");
            req.headers_mut().insert(
                axum::http::HeaderName::from_bytes(header.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
            let (logs, response) = captured(&control.router(true), req).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{header}");
            assert!(!control.is_draining());
            assert_audit(
                &logs,
                &response,
                path,
                "drain",
                "none",
                "rejected_forwarded",
                &[&token],
            );
            let body = axum::body::to_bytes(response.into_body(), 8192)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
                "forwarded_operator_request_forbidden"
            );
        }
        let (logs, response) = captured(&control.router(true), request(path, &token, b"")).await;
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "forwarding refusal must not consume nonce"
        );
        assert!(control.is_draining());
        assert_audit(&logs, &response, path, "drain", "3", "allowed", &[&token]);
        let (logs, response) = captured(&control.router(true), request(path, &token, b"")).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_audit(
            &logs,
            &response,
            path,
            "drain",
            "none",
            "rejected_auth",
            &[&token],
        );
    }
}

#[tokio::test]
async fn operator_drain_audits_auth_refusals_without_secrets() {
    let control = drain(keys());
    let path = super::super::drain::PATH;
    let logs = Logs::default();
    let response = control
        .router(true)
        .oneshot(request(path, CANARY, CANARY.as_bytes()))
        .with_subscriber(logs.subscriber())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_audit(
        &logs,
        &response,
        path,
        "drain",
        "none",
        "rejected_auth",
        &[],
    );
}

#[derive(Clone)]
struct Execution {
    auth: Authorization,
    calls: Arc<Mutex<Vec<(String, u8)>>>,
    result: Result<serde_json::Value, Error>,
    stall: bool,
}

fn unresolved(
    keys: Arc<MasterKeyRing>,
    result: Result<serde_json::Value, Error>,
) -> (Router, Execution) {
    let execution = Execution {
        auth: Authorization {
            v2: super::super::operator_auth::Verifier::new(keys.clone(), ORIGIN),
            keys,
            deployment: digest(ORIGIN.as_bytes()),
            port: 8090,
        },
        calls: Default::default(),
        result,
        stall: false,
    };
    (execution_router(execution.clone()), execution)
}

fn execution_router(execution: Execution) -> Router {
    // Use the production HTTP/authentication path; only storage execution is replaced.
    async fn handle(
        State(execution): State<Execution>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        respond(
            &execution.auth,
            peer,
            headers,
            body,
            |command, key_id| async move {
                execution
                    .calls
                    .lock()
                    .unwrap()
                    .push((command.action, key_id));
                if execution.stall {
                    std::future::pending::<()>().await;
                }
                execution.result.map_err(Failure::from)
            },
        )
        .await
    }
    Router::new()
        .route(PATH, post(handle))
        .route_layer(middleware::from_fn_with_state(
            PATH,
            super::super::operator_audit::record,
        ))
        .with_state(execution)
}

fn command(action: &str) -> Vec<u8> {
    serde_json::to_vec(&Command {
        action: action.into(),
        request: matches!(action, "dry_run" | "apply").then(|| Request {
            binding: super::super::unresolved::Binding {
                partition: "synthetic-partition".into(),
                head_work: "synthetic-work".into(),
                head_version: 1,
            },
            request_id: uuid::Uuid::new_v4().to_string(),
            reason: CANARY.into(),
            plan_digest: None,
        }),
        audit: (action == "audit").then(|| uuid::Uuid::new_v4().to_string()),
    })
    .unwrap()
}

async fn captured(router: &Router, req: HttpRequest<Body>) -> (Logs, Response) {
    let logs = Logs::default();
    let response = router
        .clone()
        .oneshot(req)
        .with_subscriber(logs.subscriber())
        .await
        .unwrap();
    (logs, response)
}

#[tokio::test]
async fn operator_unresolved_rejects_all_forwarded_headers_before_ticket_or_execution() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let body = command("list");
    for header in FORWARDED {
        let token = sign(&keys, PATH, &body);
        for value in [CANARY, ""] {
            let mut req = request(PATH, &token, &body);
            req.headers_mut().insert(
                axum::http::HeaderName::from_bytes(header.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
            let (logs, response) = captured(&router, req).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{header}");
            assert_audit(
                &logs,
                &response,
                PATH,
                "unknown",
                "none",
                "rejected_forwarded",
                &[&token],
            );
            let body = axum::body::to_bytes(response.into_body(), 8192)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
                "forwarded_operator_request_forbidden"
            );
        }
        assert!(execution.calls.lock().unwrap().is_empty());
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "forwarding refusal must not consume nonce"
        );
        assert_audit(&logs, &response, PATH, "list", "3", "allowed", &[&token]);
        execution.calls.lock().unwrap().clear();
    }
}

#[tokio::test]
async fn operator_audit_records_all_commands_statuses_and_fresh_correlations() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({"ok":true})));
    let mut ids = std::collections::BTreeSet::new();
    for action in ["list", "dry_run", "apply", "audit"] {
        let body = command(action);
        let token = sign(&keys, PATH, &body);
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let id = assert_audit(&logs, &response, PATH, action, "3", "allowed", &[&token]);
        assert!(ids.insert(id));
        assert_eq!(
            execution.calls.lock().unwrap().pop(),
            Some((action.into(), 3))
        );
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let id = assert_audit(
            &logs,
            &response,
            PATH,
            "unknown",
            "none",
            "rejected_auth",
            &[&token],
        );
        assert!(ids.insert(id));
    }
    let control = drain(keys.clone());
    let path = super::super::drain::PATH;
    let token = sign(&keys, path, b"");
    let (logs, response) = captured(&control.router(true), request(path, &token, b"")).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(control.is_draining());
    assert!(ids.insert(assert_audit(
        &logs,
        &response,
        path,
        "drain",
        "3",
        "allowed",
        &[&token]
    )));
}

#[tokio::test]
async fn operator_audit_records_invalid_payloads_and_actions_without_body_leakage() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    for (body, action) in [
        (CANARY.as_bytes().to_vec(), "unknown"),
        (command(CANARY), "unknown"),
        (br#"{"action":"apply"}"#.to_vec(), "apply"),
        (
            br#"{"action":"list","audit":"unexpected"}"#.to_vec(),
            "list",
        ),
        (
            br#"{"action":"list","extra":"unexpected"}"#.to_vec(),
            "unknown",
        ),
    ] {
        let token = sign(&keys, PATH, &body);
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_audit(
            &logs,
            &response,
            PATH,
            action,
            "3",
            "rejected_invalid_request",
            &[&token],
        );
    }
    assert!(execution.calls.lock().unwrap().is_empty());
    let control = drain(keys.clone());
    let path = super::super::drain::PATH;
    let token = sign(&keys, path, CANARY.as_bytes());
    let (logs, response) = captured(
        &control.router(true),
        request(path, &token, CANARY.as_bytes()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!control.is_draining());
    assert_audit(
        &logs,
        &response,
        path,
        "drain",
        "3",
        "rejected_invalid_request",
        &[&token],
    );
}

#[tokio::test]
async fn operator_audit_records_ticket_scope_peer_and_missing_auth_refusals() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let control = drain(keys.clone());
    for (path, router, body, action) in [
        (PATH, router, command("list"), "unknown"),
        (
            super::super::drain::PATH,
            control.router(true),
            vec![],
            "drain",
        ),
    ] {
        for cause in [
            "missing",
            "malformed",
            "scope",
            "body",
            "expired",
            "origin",
            "peer",
        ] {
            let now = time::OffsetDateTime::now_utc().unix_timestamp();
            let token = ticket_v2(
                &keys,
                if cause == "origin" {
                    "https://other.invalid"
                } else {
                    ORIGIN
                },
                if cause == "scope" { "/other" } else { path },
                if cause == "body" { b"changed" } else { &body },
                if cause == "expired" { now - 26 } else { now },
            )
            .unwrap();
            let mut req = request(
                path,
                if cause == "malformed" { CANARY } else { &token },
                &body,
            );
            if cause == "missing" {
                req.headers_mut().remove("authorization");
            }
            if cause == "peer" {
                req.extensions_mut().insert(ConnectInfo(
                    "192.0.2.1:42000".parse::<SocketAddr>().unwrap(),
                ));
            }
            let (logs, response) = captured(&router, req).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{cause}");
            // Assert the socket address, never a caller supplied forwarding value.
            if cause == "peer" {
                assert!(logs.text().contains("\"peer_ip\":\"192.0.2.1\""));
            } else {
                assert!(logs.text().contains("\"peer_ip\":\"10.1.2.3\""));
            }
            assert_audit(
                &logs,
                &response,
                path,
                action,
                "none",
                "rejected_auth",
                &[&token],
            );
        }
    }
    assert!(execution.calls.lock().unwrap().is_empty());
    assert!(!control.is_draining());
}

#[tokio::test(start_paused = true)]
async fn operator_audit_records_internal_errors_conflicts_and_timeouts() {
    let keys = keys();
    for action in ["list", "dry_run", "apply", "audit"] {
        for (error, status, outcome, stall) in [
            (
                Error::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "failed_internal",
                false,
            ),
            (
                Error::Corrupt,
                StatusCode::CONFLICT,
                "rejected_invalid_request",
                false,
            ),
            (
                Error::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "failed_internal",
                true,
            ),
        ] {
            let (_, mut execution) = unresolved(keys.clone(), Err(error));
            execution.stall = stall;
            let router = execution_router(execution);
            let body = command(action);
            let token = sign(&keys, PATH, &body);
            let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
            assert_eq!(response.status(), status);
            assert_audit(&logs, &response, PATH, action, "3", outcome, &[&token]);
        }
    }
}

#[tokio::test]
async fn operator_audit_covers_extractor_and_method_refusals_and_forwarding_wins() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let control = drain(keys.clone());
    for (path, router, action) in [
        (PATH, router, "unknown"),
        (super::super::drain::PATH, control.router(true), "drain"),
    ] {
        let mut req = request(path, CANARY, b"");
        *req.method_mut() = axum::http::Method::GET;
        let (logs, response) = captured(&router, req).await;
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_audit(
            &logs,
            &response,
            path,
            action,
            "none",
            "rejected_invalid_request",
            &[],
        );
        let (logs, response) = captured(
            &router,
            request(path, CANARY, &vec![b'x'; 2 * 1024 * 1024 + 1]),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_audit(
            &logs,
            &response,
            path,
            action,
            "none",
            "rejected_invalid_request",
            &[],
        );
        let mut req = request(path, CANARY, &vec![b'x'; 2 * 1024 * 1024 + 1]);
        req.headers_mut().insert("via", "".parse().unwrap());
        let (logs, response) = captured(&router, req).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_audit(
            &logs,
            &response,
            path,
            action,
            "none",
            "rejected_forwarded",
            &[],
        );
    }
    assert!(execution.calls.lock().unwrap().is_empty());
    assert!(!control.is_draining());
}

#[tokio::test]
async fn operator_audit_preserves_legacy_ticket_key_ids_and_retries() {
    let keys = keys();
    let (router, _) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let control = drain(keys.clone());
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let body = command("list");
    let unresolved_token = ticket(&keys, ORIGIN, 8090, &body, now).unwrap();
    let drain_token = super::super::drain::ticket(&keys, 8090, ORIGIN, now).unwrap();
    for (path, router, body, token, action, status) in [
        (PATH, router, body, unresolved_token, "list", StatusCode::OK),
        (
            super::super::drain::PATH,
            control.router(true),
            vec![],
            drain_token,
            "drain",
            StatusCode::NO_CONTENT,
        ),
    ] {
        for _ in 0..2 {
            let mut req = request(path, &token, &body);
            req.extensions_mut().insert(ConnectInfo(
                "127.0.0.1:42000".parse::<SocketAddr>().unwrap(),
            ));
            let (logs, response) = captured(&router, req).await;
            assert_eq!(response.status(), status);
            assert_audit(&logs, &response, path, action, "3", "allowed", &[&token]);
            assert!(logs.text().contains("\"peer_ip\":\"127.0.0.1\""));
        }
    }
}

#[tokio::test]
async fn operator_audit_is_scoped_to_operator_routes() {
    let control = drain(keys());
    let peer_path = "/internal/replicas/peer-fixture";
    let router = control
        .router(true)
        .merge(Router::new().route(peer_path, post(|| async { StatusCode::OK })));
    let mut req = request(peer_path, CANARY, b"");
    req.headers_mut().insert("via", CANARY.parse().unwrap());
    let (logs, response) = captured(&router, req).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(!response.headers().contains_key("x-operator-correlation-id"));
    assert!(logs.text().is_empty());
    assert!(!control.is_draining());
}
