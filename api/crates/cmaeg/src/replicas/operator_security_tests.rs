use super::*;
use axum::{body::Body, http::Request as HttpRequest};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{io::Write, sync::Mutex};
use tower::ServiceExt;
use tracing::instrument::WithSubscriber;

#[path = "operator_replay_tests.rs"]
mod replay;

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

fn drain(keys: Arc<MasterKeyRing>) -> crate::replicas::drain::Control {
    crate::replicas::drain::Control::new(
        keys,
        crate::turns::TurnTracker::new(crate::http::readiness::Readiness::initialized()),
        8090,
        ORIGIN,
    )
}

async fn challenge(router: &Router, keys: &MasterKeyRing, path: &str) -> Challenge {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let raw = challenge_request(keys, ORIGIN, path, now).unwrap();
    let response = router
        .clone()
        .oneshot(request(&format!("{path}/challenge"), &raw, b""))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let bytes = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn sign(router: &Router, keys: &MasterKeyRing, path: &str, body: &[u8]) -> String {
    let challenge = challenge(router, keys, path).await;
    ticket_v2(
        keys,
        ORIGIN,
        path,
        body,
        time::OffsetDateTime::now_utc().unix_timestamp(),
        &challenge,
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
            v2: crate::replicas::operator_auth::Verifier::new(keys.clone(), ORIGIN),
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
    let challenges = crate::replicas::operator_challenge::router(
        execution.auth.v2.clone(),
        CHALLENGE_PATH,
        PATH,
    );
    Router::new()
        .route(PATH, post(handle))
        .route_layer(middleware::from_fn_with_state(
            PATH,
            crate::replicas::operator_audit::record,
        ))
        .with_state(execution)
        .merge(challenges)
}

fn command(action: &str) -> Vec<u8> {
    serde_json::to_vec(&Command {
        action: action.into(),
        request: matches!(action, "dry_run" | "apply").then(|| Request {
            binding: crate::replicas::unresolved::Binding {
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

#[path = "operator_forwarding_tests.rs"]
mod forwarding;

#[path = "operator_audit_tests.rs"]
mod audit;

#[path = "operator_challenge_tests.rs"]
mod challenges;
