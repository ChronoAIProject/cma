use super::*;
use crate::auth::{
    nyxid_proxy::jwt::{Config, Verifier, VerifyError},
    persistence::{
        AuthStore, DurableSubjectTokens, MemoryAuthStore, SecretValue, SubjectAuthState,
    },
    refresh,
};
use axum::{http::Request as HttpRequest, routing::get, Router};
use cma_service_auth::signing_keys::TransportCause;
use layer2_core::{Authorization, StoreError, SubjectId};
use serde_json::Value;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use tower::ServiceExt;

#[path = "test_support/nyxid_timeout_harness.rs"]
mod harness;
use harness::Fixture;

const BUDGET: Duration = Duration::from_millis(2500);
const LIMIT: Duration = Duration::from_secs(3);
const READ: &str = "/api/v1/agents";

#[derive(Clone, Copy, Debug)]
enum Operation {
    Exchange,
    Proof,
    Jwks,
}

#[derive(Clone, Copy)]
enum Reply {
    Delayed(Duration),
    HeadersHeld,
    BodyHeld,
    Trickle,
}

async fn bounded(operation: Operation, reply: Reply, discovery: Option<Duration>) {
    let fixture = Fixture::new(operation, reply, discovery).await;
    let started = Instant::now();
    let success = tokio::time::timeout(LIMIT, fixture.run(operation))
        .await
        .expect("NyxID operation must return before 3s without caller cancellation");
    assert!(!success, "incomplete evidence must never authorize");
    assert!(started.elapsed() >= BUDGET);
    assert!(started.elapsed() < LIMIT);
    assert_eq!(fixture.endpoint.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        fixture.discovery.calls.load(Ordering::SeqCst),
        usize::from(discovery.is_some())
    );
    assert_eq!(fixture.entered.load(Ordering::SeqCst), 0);
    if matches!(reply, Reply::BodyHeld | Reply::Trickle) {
        assert!(
            fixture.endpoint.chunks.load(Ordering::SeqCst)
                >= if matches!(reply, Reply::Trickle) {
                    10
                } else {
                    1
                }
        );
    }
    if matches!(operation, Operation::Exchange) {
        let retained = fixture.assert_custody().await;
        if matches!(reply, Reply::HeadersHeld) {
            fixture.endpoint.release.add_permits(1);
            tokio::time::timeout(Duration::from_secs(1), fixture.endpoint.completed.acquire())
                .await
                .unwrap()
                .unwrap()
                .forget();
            let after = fixture.assert_custody().await;
            assert_eq!(
                after.revision, retained.revision,
                "late response cannot publish tokens"
            );
        }
        *fixture.endpoint.reply.write().await = Reply::Delayed(Duration::ZERO);
        assert!(
            fixture.run(operation).await,
            "fresh request must acquire after timeout cleanup"
        );
        let renewed = fixture
            .store
            .subject(&retained.subject)
            .await
            .unwrap()
            .unwrap();
        assert!(renewed.refresh_lease.is_none());
        assert_eq!(renewed.token_generation, retained.token_generation + 1);
        assert_eq!(
            renewed.tokens.unwrap().access_token.expose(),
            "fixture-new-access"
        );
        assert_eq!(fixture.endpoint.calls.load(Ordering::SeqCst), 2);
    }
}

macro_rules! timeout_cases {
    ($name:ident, $operation:ident) => {
        mod $name {
            use super::*;
            #[tokio::test]
            async fn headers_stop_at_auth_budget() {
                bounded(Operation::$operation, Reply::HeadersHeld, None).await;
            }
            #[tokio::test]
            async fn body_stall_stops_at_auth_budget() {
                bounded(Operation::$operation, Reply::BodyHeld, None).await;
            }
            #[tokio::test]
            async fn trickling_body_cannot_restart_auth_budget() {
                bounded(Operation::$operation, Reply::Trickle, None).await;
            }
            #[tokio::test]
            async fn delayed_success_keeps_fast_path_behavior() {
                let delay = Duration::from_millis(100);
                let fixture =
                    Fixture::new(Operation::$operation, Reply::Delayed(delay), None).await;
                let started = Instant::now();
                assert!(
                    tokio::time::timeout(LIMIT, fixture.run(Operation::$operation))
                        .await
                        .unwrap()
                );
                assert!(started.elapsed() >= delay);
                assert_eq!(fixture.endpoint.calls.load(Ordering::SeqCst), 1);
            }
            #[tokio::test]
            async fn stalled_tls_handshake_is_bounded() {
                tls_stall(Operation::$operation).await;
            }
        }
    };
}
timeout_cases!(exchange, Exchange);
timeout_cases!(proof, Proof);
timeout_cases!(jwks, Jwks);

#[tokio::test]
async fn exchange_discovery_and_send_share_one_budget() {
    bounded(
        Operation::Exchange,
        Reply::HeadersHeld,
        Some(Duration::from_secs(1)),
    )
    .await;
}

#[tokio::test]
async fn proof_discovery_and_send_share_one_budget() {
    bounded(
        Operation::Proof,
        Reply::HeadersHeld,
        Some(Duration::from_secs(1)),
    )
    .await;
}

async fn tls_stall(operation: Operation) {
    let mut fixture = Fixture::new(operation, Reply::HeadersHeld, None).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("https://{}/dependency", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let connections = accepted.clone();
    let server = tokio::spawn(async move {
        let (_socket, _) = listener.accept().await.unwrap();
        connections.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<()>().await;
    });
    {
        let mut metadata = fixture.auth.metadata.write().await;
        let metadata = metadata.as_mut().unwrap();
        metadata.token_endpoint = endpoint.clone();
        metadata.introspection_endpoint = Some(endpoint.clone());
    }
    fixture.verifier = Verifier::new(Config {
        issuer: "https://issuer.example.test".into(),
        audience: "fixture-audience".into(),
        service_id: "fixture-service".into(),
        jwks_url: endpoint,
    })
    .unwrap();
    let started = Instant::now();
    let result = tokio::time::timeout(LIMIT, fixture.run(operation)).await;
    server.abort();
    assert!(!result.expect("TLS handshake must fit the operation budget"));
    assert!(started.elapsed() < LIMIT);
    if matches!(operation, Operation::Jwks) {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "retain the one-second connect timeout"
        );
    }
    assert!(
        started.elapsed()
            >= if matches!(operation, Operation::Jwks) {
                Duration::from_secs(1)
            } else {
                BUDGET
            }
    );
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.entered.load(Ordering::SeqCst), 0);
    fixture.assert_custody().await;
}

#[tokio::test]
async fn jwks_refresh_and_joiners_finish_even_after_starter_cancellation() {
    let fixture = Fixture::new(Operation::Jwks, Reply::HeadersHeld, None).await;
    let started = Instant::now();
    assert!(tokio::time::timeout(
        Duration::from_millis(100),
        fixture.verifier.verify(&fixture.token)
    )
    .await
    .is_err());
    let joined = tokio::time::timeout_at(
        tokio::time::Instant::from_std(started + LIMIT),
        futures_util::future::join_all((0..8).map(|_| fixture.verifier.verify(&fixture.token))),
    )
    .await
    .expect("the actual JWKS fetch must expire, including after its starter is cancelled");
    assert!(joined
        .iter()
        .all(|result| matches!(result, Err(VerifyError::Retryable { cause: TransportCause::Timeout, retry_after }) if !retry_after.remaining().is_zero())));
    assert!(started.elapsed() >= BUDGET);
    assert!(started.elapsed() < LIMIT);
    assert_eq!(fixture.endpoint.calls.load(Ordering::SeqCst), 1);
    assert!(matches!(
        fixture.verifier.verify(&fixture.token).await,
        Err(VerifyError::Retryable { cause: TransportCause::Timeout, retry_after }) if !retry_after.remaining().is_zero()
    ));
    assert_eq!(fixture.endpoint.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unrelated_shared_auth_http_requests_keep_their_longer_default() {
    let delay = Duration::from_millis(2700);
    let fixture = Fixture::new(Operation::Exchange, Reply::Delayed(delay), None).await;
    let url = fixture
        .auth
        .metadata
        .read()
        .await
        .as_ref()
        .unwrap()
        .token_endpoint
        .clone();
    let started = Instant::now();
    let response = fixture.auth.http.get(url).send().await.unwrap();
    let body = response.json::<Value>().await.unwrap();
    assert_eq!(body["access_token"], "fixture-new-access");
    assert!(started.elapsed() >= delay);
}

async fn held_metadata(operation: Operation) {
    let store = Arc::new(MemoryAuthStore::default());
    let mut state = SubjectAuthState::new(
        SubjectId::new("fixture-owner"),
        Authorization::none(),
        Profile::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture-old-access".into()),
            refresh_token: Some(SecretValue::new("fixture-old-refresh".into())),
            expires_at: SystemTime::UNIX_EPOCH,
        }),
    );
    store.insert_subject(state.clone()).await.unwrap();
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: "http://127.0.0.1:1".into(),
            client_id: "fixture-client".into(),
            client_secret: "fixture-secret".into(),
            public_url: "https://cma.example.test".into(),
        },
        None,
        store.clone(),
    )
    .with_agent_key_service(Some("fixture-service".into()))
    .with_resource_request_enabled(true);
    let initial = state.clone();
    let _held = auth.metadata.write().await;
    let started = Instant::now();
    tokio::time::timeout(LIMIT, async {
        match operation {
            Operation::Exchange => assert_eq!(
                refresh::refresh_if_needed(&auth, &mut state).await,
                Err(crate::auth::identity_retry::unavailable())
            ),
            Operation::Proof => {
                let entered = Arc::new(AtomicUsize::new(0));
                let observed = entered.clone();
                let app = Router::new()
                    .route(
                        READ,
                        get(move || {
                            observed.fetch_add(1, Ordering::SeqCst);
                            async { StatusCode::OK }
                        }),
                    )
                    .layer(axum::middleware::from_fn_with_state(
                        auth.clone(),
                        crate::auth::middleware::attach_subject,
                    ));
                let response = app
                    .oneshot(
                        HttpRequest::get(READ)
                            .header(HEADER, "fixture-proof")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                assert_eq!(response.headers()[header::RETRY_AFTER], "3");
                assert_eq!(entered.load(Ordering::SeqCst), 0);
                let body = to_bytes(response.into_body(), 4096).await.unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["retryable"], true);
                assert_eq!(body["code"], "resource_request_unavailable");
            }
            Operation::Jwks => unreachable!(),
        }
    })
    .await
    .expect("metadata lock waiting must fit the auth operation budget");
    assert!(started.elapsed() >= BUDGET);
    assert!(started.elapsed() < LIMIT);
    let retained = store.subject(&initial.subject).await.unwrap().unwrap();
    assert!(retained.refresh_lease.is_none());
    assert_eq!(retained.tokens, initial.tokens);
    assert_eq!(retained.token_generation, initial.token_generation);
}

#[tokio::test]
async fn exchange_metadata_lock_is_inside_operation_deadline() {
    held_metadata(Operation::Exchange).await;
}

#[tokio::test]
async fn proof_metadata_lock_is_inside_operation_deadline() {
    held_metadata(Operation::Proof).await;
}
