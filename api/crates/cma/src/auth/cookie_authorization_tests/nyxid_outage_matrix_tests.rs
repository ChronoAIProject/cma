//! Auth-boundary outage contracts; no lifecycle or command service is constructed.
//! Run with `--nocapture` to retain the per-cell Markdown timing rows.
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request},
    middleware::Next,
};
use cma_am_auth::auth::test_support::{request_descriptor, RESOURCE_REQUEST_HEADER};
use layer1_public::{rest::create_refusal, AuthenticatedCaller};
use std::time::Instant;
use tower::ServiceExt;

use crate::auth::nyxid_proxy::{jwt::Signer, HEADER as PROXY_HEADER};

const READ: &str = "/api/v1/agents/outage-fixture";
const INPUT: &str = "/api/v1/agents/outage-fixture/input";
const CREATE: &str = "/api/v1/sandboxes";
const SERVICE: &str = "outage-matrix-service";
const ISSUER: &str = "https://identity.example.test";
const AUDIENCE: &str = "https://cma.example.test";
const KID: &str = "outage-matrix-key";
const RETRY_AFTER: Duration = Duration::from_secs(2);
const DELAY: Duration = Duration::from_millis(100);
const REQUEST_LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    CookieFresh,
    CookieRefresh,
    DirectJwt,
    AgentKey,
    ProxyOwner,
    ProxyRefresh,
    ProxyNoOwner,
    ProxyExpiredKeys,
    ReadProof,
}

impl Entry {
    fn refreshes(self) -> bool {
        matches!(self, Self::CookieRefresh | Self::ProxyRefresh)
    }

    fn retains_cooldown(self) -> bool {
        matches!(self, Self::CookieFresh | Self::DirectJwt | Self::ProxyOwner)
    }

    fn is_proxy(self) -> bool {
        matches!(
            self,
            Self::ProxyOwner | Self::ProxyRefresh | Self::ProxyNoOwner | Self::ProxyExpiredKeys
        )
    }

    fn endpoint(self, fixture: &Fixture) -> &RwLock<Reply> {
        match self {
            Self::CookieRefresh | Self::ProxyRefresh => &fixture.control.exchange,
            Self::AgentKey | Self::ReadProof => &fixture.control.introspection,
            Self::ProxyNoOwner | Self::ProxyExpiredKeys => &fixture.control.jwks,
            _ => &fixture.control.userinfo,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Http503,
    Hung,
    Delayed,
    Truncated,
    RateLimited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Read,
    Input,
    Create,
}

impl Kind {
    fn path(self) -> &'static str {
        match self {
            Self::Read => READ,
            Self::Input => INPUT,
            Self::Create => CREATE,
        }
    }

    fn method(self) -> Method {
        if self == Self::Read {
            Method::GET
        } else {
            Method::POST
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    status: StatusCode,
    code: Option<&'static str>,
    retryable: Option<bool>,
}

const OK: Outcome = Outcome {
    status: StatusCode::OK,
    code: None,
    retryable: None,
};
const STORE_FAILED: Outcome = Outcome {
    status: StatusCode::SERVICE_UNAVAILABLE,
    code: Some("store_failed"),
    retryable: Some(false),
};
const IDENTITY_UNAVAILABLE: Outcome = Outcome {
    status: StatusCode::SERVICE_UNAVAILABLE,
    code: Some("identity_unavailable"),
    retryable: Some(true),
};
const PROOF_UNAVAILABLE: Outcome = Outcome {
    status: StatusCode::SERVICE_UNAVAILABLE,
    code: Some("resource_request_unavailable"),
    retryable: None,
};
const PROOF_UNSUPPORTED: Outcome = Outcome {
    status: StatusCode::FORBIDDEN,
    code: Some("resource_request_unsupported"),
    retryable: None,
};

fn expected(entry: Entry, fault: Fault, kind: Kind) -> Outcome {
    if entry == Entry::ReadProof && kind != Kind::Read {
        return PROOF_UNSUPPORTED;
    }
    if fault == Fault::Delayed || entry == Entry::ProxyNoOwner {
        return OK;
    }
    if entry == Entry::ReadProof {
        return PROOF_UNAVAILABLE;
    }
    if entry.refreshes() || entry == Entry::ProxyExpiredKeys || fault == Fault::Truncated {
        return STORE_FAILED;
    }
    if fault == Fault::RateLimited || kind == Kind::Read {
        IDENTITY_UNAVAILABLE
    } else {
        STORE_FAILED
    }
}

#[derive(Default)]
struct Boundary {
    entered: AtomicUsize,
    writes: AtomicUsize,
}

fn application(auth: Arc<AuthState>, boundary: Arc<Boundary>) -> Router {
    async fn admitted(AuthenticatedCaller(caller): AuthenticatedCaller) -> StatusCode {
        assert_eq!(caller.subject, SubjectId::new("owner"));
        assert!(caller.authorization.allows(Capability::UseOwnSandboxes));
        StatusCode::OK
    }

    Router::new()
        .route(READ, get(admitted))
        .route(INPUT, post(admitted))
        .route(CREATE, post(admitted))
        // Count entry before extractors, so anonymous fallthrough cannot look
        // like a middleware refusal. This is the entire command-admission spy.
        .layer(axum::middleware::from_fn(
            move |request: Request<Body>, next: Next| {
                let boundary = boundary.clone();
                async move {
                    boundary.entered.fetch_add(1, Ordering::SeqCst);
                    if request.method() == Method::POST {
                        boundary.writes.fetch_add(1, Ordering::SeqCst);
                    }
                    if request.uri().path() == INPUT {
                        assert_eq!(request.headers()["idempotency-key"], "outage-input-attempt");
                    }
                    next.run(request).await
                }
            },
        ))
        .layer(axum::middleware::from_fn_with_state(
            auth,
            crate::auth::attach_subject,
        ))
}

struct Observed {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
    elapsed: Duration,
}

impl Observed {
    fn assert_outcome(&self, expected: Outcome, kind: Kind, evidence: bool) {
        assert_eq!(self.status, expected.status, "{}", self.body);
        assert_eq!(self.body.get("code"), expected.code.map(json).as_ref());
        assert_eq!(
            self.body.get("retryable"),
            expected.retryable.map(json).as_ref()
        );
        if !expected.status.is_success() {
            assert_eq!(self.body["status"], expected.status.as_u16());
        }
        let create_evidence = evidence && kind == Kind::Create && expected == STORE_FAILED;
        assert_eq!(
            self.headers.get(create_refusal::HEADER),
            create_evidence
                .then(|| axum::http::HeaderValue::from_static(create_refusal::NOT_ADMITTED))
                .as_ref(),
        );
        if create_evidence {
            assert_eq!(self.headers[header::CACHE_CONTROL], "no-store");
        }
        if expected == IDENTITY_UNAVAILABLE {
            assert_eq!(
                self.headers[header::CONTENT_TYPE],
                "application/problem+json"
            );
            assert_eq!(self.headers[header::CACHE_CONTROL], "no-store");
            assert!(
                self.headers[header::RETRY_AFTER]
                    .to_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
                    > 0
            );
        } else {
            assert!(!self.headers.contains_key(header::RETRY_AFTER));
        }
    }

    fn row(&self, entry: Entry, fault: Fault, kind: Kind, phase: &str, writes: usize) {
        let code = self
            .body
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("absent");
        let retryable = self
            .body
            .get("retryable")
            .map(Value::to_string)
            .unwrap_or_else(|| "absent".into());
        let flags = match (
            self.elapsed > Duration::from_secs(3),
            code == "store_failed",
        ) {
            (true, true) => "LATENCY >3s; NON-RETRYABLE",
            (true, false) => "LATENCY >3s",
            (false, true) => "NON-RETRYABLE",
            (false, false) => "—",
        };
        println!(
            "| {entry:?} | {fault:?} | {kind:?} | {phase} | {} | {code} | {retryable} | {:.3}s | {writes} | {flags} |",
            self.status.as_u16(), self.elapsed.as_secs_f64(),
        );
    }
}

fn json<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap()
}

async fn request(app: &Router, credentials: &HeaderMap, kind: Kind) -> Observed {
    let mut request = Request::builder()
        .method(kind.method())
        .uri(kind.path())
        .body(Body::empty())
        .unwrap();
    *request.headers_mut() = credentials.clone();
    if kind == Kind::Input {
        request
            .headers_mut()
            .insert("idempotency-key", "outage-input-attempt".parse().unwrap());
    }
    let started = Instant::now();
    let (status, headers, bytes) = tokio::time::timeout(REQUEST_LIMIT, async {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 65_536).await.unwrap();
        (status, headers, bytes)
    })
    .await
    .expect("auth request exceeded the bounded outage test deadline");
    Observed {
        status,
        headers,
        body: if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
        elapsed: started.elapsed(),
    }
}

fn claims() -> Value {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    json!({
        "iss": ISSUER, "aud": AUDIENCE, "nyx_service_id": SERVICE,
        "sub": "owner", "iat": now, "exp": now + 60,
        "jti": uuid::Uuid::new_v4().to_string(), "permissions": ["cma:*"],
    })
}

async fn setup(entry: Entry, evidence: bool) -> (Fixture, HeaderMap) {
    let mut fixture = Fixture::new().await;
    let AuthMode::Provider { base_url, .. } = fixture.auth.fixture_mode() else {
        unreachable!()
    };
    let jwks_url = format!("{base_url}/.well-known/jwks.json");
    let mut auth = AuthState::with_store(
        fixture.auth.fixture_mode().clone(),
        None,
        fixture.store.clone(),
    )
    .with_agent_key_service(Some(SERVICE.into()))
    .with_resource_request_enabled(true)
    .with_create_refusal_evidence(evidence);
    if entry.is_proxy() {
        *fixture.control.jwks.write().await = Reply::json(json!({
            "keys": [Signer::primary().key(KID)],
        }));
        auth = auth
            .with_identity_proxy(
                true,
                Some(ISSUER.into()),
                Some(jwks_url),
                Some(AUDIENCE.into()),
            )
            .unwrap();
    }
    fixture.auth = auth;
    fixture.auth.metadata().await.unwrap();
    if !matches!(
        entry,
        Entry::ProxyNoOwner | Entry::ProxyExpiredKeys | Entry::ReadProof
    ) {
        fixture.seed().await;
    }
    let mut headers = HeaderMap::new();
    match entry {
        Entry::CookieFresh | Entry::CookieRefresh => {
            headers = super::protected_outage_tests::credentials(&fixture, true).await;
        }
        Entry::DirectJwt => {
            let token = Signer::primary().token(&claims(), KID);
            headers.insert(
                header::AUTHORIZATION,
                format!("Bearer {token}").parse().unwrap(),
            );
        }
        Entry::AgentKey => {
            let token = format!("nyx_{}", uuid::Uuid::new_v4().simple());
            headers.insert(
                header::AUTHORIZATION,
                format!("Bearer {token}").parse().unwrap(),
            );
            *fixture.control.introspection.write().await = Reply::json(json!({
                "active": true, "sub": "owner", "token_type": "api_key",
                "aud": SERVICE, "scope": "proxy", "permissions": ["cma:*"],
            }));
        }
        Entry::ReadProof => {
            headers.insert(
                RESOURCE_REQUEST_HEADER,
                uuid::Uuid::new_v4().to_string().parse().unwrap(),
            );
            let mut body = claims();
            body["active"] = json!(true);
            body["aud"] = json!(SERVICE);
            body["token_type"] = json!("resource_request");
            body["scope"] = json!("proxy");
            body["independent_commands"] = json!(false);
            body["resource_request"] =
                json(request_descriptor(&Method::GET, &READ.parse().unwrap(), &headers).unwrap());
            *fixture.control.introspection.write().await = Reply::json(body);
        }
        _ => {
            headers.insert(
                PROXY_HEADER,
                Signer::primary().token(&claims(), KID).parse().unwrap(),
            );
        }
    }
    (fixture, headers)
}

async fn expire_owner(fixture: &Fixture) {
    let previous = fixture
        .store
        .subject(&SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap();
    let mut expired = previous.clone();
    expired.revision += 1;
    expired.tokens.as_mut().unwrap().expires_at = SystemTime::now() - Duration::from_secs(1);
    assert!(fixture
        .store
        .replace_subject(&previous.incarnation, previous.revision, expired)
        .await
        .unwrap());
}

// Advance only idle cache clocks. HTTP and all reported request durations use
// real time, including the default 15s refresh/proof and 3s JWKS client limits.
async fn advance_idle(duration: Duration) {
    tokio::time::pause();
    tokio::time::advance(duration).await;
    tokio::time::resume();
}

async fn install_fault(endpoint: &RwLock<Reply>, fault: Fault) -> Option<Arc<Gate>> {
    let mut reply = endpoint.write().await;
    match fault {
        Fault::Http503 => reply.status = StatusCode::SERVICE_UNAVAILABLE,
        Fault::Hung => {
            let gate = Arc::new(Gate::default());
            reply.gate = Some(gate.clone());
            return Some(gate);
        }
        Fault::Delayed => reply.delay = DELAY,
        Fault::Truncated => {
            reply.body = "{\"partial\":".into();
            // Flush headers and part of the JSON before failing the stream.
            reply.stream_tail =
                Some((Duration::from_millis(25), Err("fixture connection dropped")));
        }
        Fault::RateLimited => {
            reply.status = StatusCode::TOO_MANY_REQUESTS;
            reply.headers.insert(
                header::RETRY_AFTER,
                RETRY_AFTER.as_secs().to_string().parse().unwrap(),
            );
        }
    }
    None
}

async fn assert_boundary(
    app: &Router,
    headers: &HeaderMap,
    boundary: &Boundary,
    kind: Kind,
    expected: Outcome,
    evidence: bool,
) -> Observed {
    let entered = boundary.entered.load(Ordering::SeqCst);
    let writes = boundary.writes.load(Ordering::SeqCst);
    let response = request(app, headers, kind).await;
    response.assert_outcome(expected, kind, evidence);
    let admitted = usize::from(expected.status.is_success());
    assert_eq!(boundary.entered.load(Ordering::SeqCst) - entered, admitted);
    assert_eq!(
        boundary.writes.load(Ordering::SeqCst) - writes,
        admitted * usize::from(kind != Kind::Read)
    );
    response
}

async fn run(entry: Entry, fault: Fault, kind: Kind, evidence: bool) {
    let (fixture, headers) = setup(entry, evidence).await;
    let boundary = Arc::new(Boundary::default());
    let app = application(fixture.auth.clone(), boundary.clone());
    assert_boundary(&app, &headers, &boundary, Kind::Read, OK, evidence).await;
    if entry.refreshes() {
        expire_owner(&fixture).await;
    }
    if entry == Entry::ProxyExpiredKeys {
        advance_idle(Duration::from_secs(300)).await;
    }
    let endpoint = entry.endpoint(&fixture);
    let original = endpoint.read().await.clone();
    let gate = install_fault(endpoint, fault).await;
    let before = fixture.control.requests.load(Ordering::SeqCst);
    let expected = expected(entry, fault, kind);
    let response = assert_boundary(&app, &headers, &boundary, kind, expected, evidence).await;
    response.row(
        entry,
        fault,
        kind,
        "fault",
        usize::from(expected == OK && kind != Kind::Read),
    );
    let attempted = fixture.control.requests.load(Ordering::SeqCst) - before;
    let bypasses_provider = entry == Entry::ProxyNoOwner || expected == PROOF_UNSUPPORTED;
    if bypasses_provider {
        assert_eq!(attempted, 0);
    } else {
        assert!(
            (1..=6).contains(&attempted),
            "unexpected provider dispatches: {attempted}"
        );
        if let Some(gate) = &gate {
            tokio::time::timeout(Duration::from_secs(1), gate.reached.notified())
                .await
                .expect("hung endpoint must actually be reached");
        }
        if fault == Fault::Delayed {
            assert!(response.elapsed >= DELAY);
        }
        if fault == Fault::Hung && (entry.refreshes() || entry == Entry::ReadProof) {
            assert!(
                response.elapsed >= Duration::from_secs(14),
                "retain the real 15s timeout finding"
            );
        }
    }
    if fault == Fault::RateLimited && expected == IDENTITY_UNAVAILABLE {
        assert_eq!(response.headers[header::RETRY_AFTER], "2");
    }
    *endpoint.write().await = original;
    if let Some(gate) = gate {
        gate.release.notify_waiters();
    }

    if entry.retains_cooldown() && fault == Fault::RateLimited {
        // The same credential stays refused until the provider's deadline.
        // Exactly Retry-After, with no extra second, must suffice for recovery.
        let before = fixture.control.requests.load(Ordering::SeqCst);
        let cooled = assert_boundary(
            &app,
            &headers,
            &boundary,
            kind,
            IDENTITY_UNAVAILABLE,
            evidence,
        )
        .await;
        cooled.row(entry, fault, kind, "cooldown", 0);
        assert!(fixture.control.requests.load(Ordering::SeqCst) - before <= 1);
        advance_idle(RETRY_AFTER).await;
    }
    if entry == Entry::ProxyExpiredKeys && fault != Fault::Delayed {
        // Failed JWKS refresh has its own five-second gate, even for 429.
        let before = fixture.control.requests.load(Ordering::SeqCst);
        let cooled = assert_boundary(&app, &headers, &boundary, kind, STORE_FAILED, evidence).await;
        cooled.row(entry, fault, kind, "JWKS cooldown after clear", 0);
        assert_eq!(fixture.control.requests.load(Ordering::SeqCst), before);
        if fault == Fault::RateLimited {
            advance_idle(RETRY_AFTER).await;
            let cooled =
                assert_boundary(&app, &headers, &boundary, kind, STORE_FAILED, evidence).await;
            cooled.row(entry, fault, kind, "JWKS cooldown exceeds Retry-After", 0);
            assert_eq!(fixture.control.requests.load(Ordering::SeqCst), before);
            advance_idle(Duration::from_secs(3)).await;
        } else {
            advance_idle(Duration::from_secs(5)).await;
        }
    }
    let recovery = if entry == Entry::ReadProof && kind != Kind::Read {
        PROOF_UNSUPPORTED
    } else {
        OK
    };
    let recovered = assert_boundary(&app, &headers, &boundary, kind, recovery, evidence).await;
    recovered.row(
        entry,
        fault,
        kind,
        "first eligible recovery",
        usize::from(recovery == OK && kind != Kind::Read),
    );
    if recovery == PROOF_UNSUPPORTED {
        // Read proofs remain unable to write after recovery; the same proof's
        // first supported GET succeeds once the fault has cleared.
        let read = assert_boundary(&app, &headers, &boundary, Kind::Read, OK, evidence).await;
        read.row(entry, fault, Kind::Read, "proof recovery", 0);
    }
}

macro_rules! requests {
    ($module:ident, $entry:ident, $fault:ident) => {
        mod $module {
            use super::*;
            #[tokio::test]
            async fn get_read() {
                run(Entry::$entry, Fault::$fault, Kind::Read, true).await;
            }
            #[tokio::test]
            async fn post_input_with_idempotency_key() {
                run(Entry::$entry, Fault::$fault, Kind::Input, true).await;
            }
            #[tokio::test]
            async fn post_create_auth_boundary() {
                run(Entry::$entry, Fault::$fault, Kind::Create, true).await;
            }
        }
    };
}

macro_rules! entry {
    ($module:ident, $entry:ident) => {
        mod $module {
            use super::*;
            requests!(http_503, $entry, Http503);
            requests!(hung, $entry, Hung);
            requests!(delayed, $entry, Delayed);
            requests!(truncated, $entry, Truncated);
            requests!(retry_after, $entry, RateLimited);
        }
    };
}

entry!(cookie_fresh, CookieFresh);
entry!(cookie_refresh, CookieRefresh);
entry!(direct_jwt, DirectJwt);
entry!(agent_key, AgentKey);
entry!(proxy_owner, ProxyOwner);
entry!(proxy_refresh, ProxyRefresh);
entry!(proxy_no_owner, ProxyNoOwner);
entry!(proxy_expired_keys, ProxyExpiredKeys);
entry!(read_proof, ReadProof);

#[tokio::test]
async fn create_refusal_evidence_disabled() {
    run(Entry::CookieFresh, Fault::Http503, Kind::Create, false).await;
}
