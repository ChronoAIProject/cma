use super::protected_outage_tests::{application, assert_transient, credentials, request};
use super::*;
use crate::auth::persistence::test_observer::{ObservedAuthStore, ReadGate};
use axum::http::Method;
use layer1_public::AuthenticatedCaller;

fn assert_hard((status, headers, body): (StatusCode, HeaderMap, Value)) {
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], "store_failed");
    assert_eq!(body["retryable"], false);
    assert!(!headers.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn final_receipt_expiry_and_epoch_change_are_not_provider_outages() {
    for method in [Method::GET, Method::POST] {
        for expire in [false, true] {
            let mut fixture = Fixture::new().await;
            let retained = fixture.seed().await;
            if expire {
                let expiry = (SystemTime::now() + Duration::from_secs(30))
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                fixture.control.introspection.write().await.body = json!({
                    "active":true,"sub":"owner","permissions":["cma:sandbox:use"],"exp":expiry
                })
                .to_string();
            }
            let observed = Arc::new(ObservedAuthStore::new(
                fixture.store.clone(),
                Duration::ZERO,
            ));
            Arc::get_mut(&mut fixture.auth)
                .unwrap()
                .set_fixture_store(observed.clone());
            let headers = credentials(&fixture, true).await;
            let calls = Arc::new(AtomicUsize::new(0));
            let app = application(fixture.auth.clone(), calls.clone());
            let provider = Arc::new(Gate::default());
            fixture.control.introspection.write().await.gate = Some(provider.clone());
            let method = method.clone();
            let pending = tokio::spawn(async move {
                request(&app, &headers, method, "/api/v1/sandboxes/fixture").await
            });
            reached(&provider.reached).await;
            let gate = Arc::new(ReadGate::default());
            *observed.held_read.lock().unwrap() = Some(("join", gate.clone()));
            fixture.control.introspection.write().await.gate = None;
            provider.release.notify_one();
            reached(&gate.reached).await;
            if expire {
                tokio::time::pause();
                tokio::time::advance(Duration::from_secs(31)).await;
                tokio::time::resume();
            } else {
                fixture.control.introspection.write().await.body =
                    json!({"active":true,"sub":"owner","permissions":[]}).to_string();
                fixture.request(retained).await.unwrap();
            }
            gate.release.notify_one();
            assert_hard(pending.await.unwrap());
            assert_eq!(calls.load(Ordering::SeqCst), 0);
        }
    }
}

#[tokio::test]
async fn incomplete_evidence_waits_for_hard_sibling_errors_and_does_not_replay() {
    fn application(auth: Arc<AuthState>, calls: Arc<AtomicUsize>) -> Router {
        async fn protected(
            AuthenticatedCaller(caller): AuthenticatedCaller,
            State(calls): State<Arc<AtomicUsize>>,
        ) -> StatusCode {
            calls.fetch_add(1, Ordering::SeqCst);
            if caller.authorization.allows(Capability::UseOwnSandboxes) {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            }
        }
        Router::new()
            .route("/api/v1/sandboxes/fixture", post(protected))
            .with_state(calls)
            .layer(axum::middleware::from_fn_with_state(
                auth,
                crate::auth::attach_subject,
            ))
    }

    for incomplete_userinfo in [false, true] {
        for hard_first in [false, true] {
            for fault in ["401", "403", "inactive", "invalid", "429"] {
                let fixture = Fixture::new().await;
                fixture.seed().await;
                fixture.auth.metadata().await.unwrap();
                let headers = credentials(&fixture, true).await;
                let calls = Arc::new(AtomicUsize::new(0));
                let app = application(fixture.auth.clone(), calls.clone());
                let (incomplete, hard) = if incomplete_userinfo {
                    (&fixture.control.userinfo, &fixture.control.introspection)
                } else {
                    (&fixture.control.introspection, &fixture.control.userinfo)
                };
                // active:false has its defined meaning only on introspection.
                if fault == "inactive" && !incomplete_userinfo {
                    continue;
                }
                {
                    let mut reply = incomplete.write().await;
                    reply.body = "{".into();
                    reply.stream_tail = Some((
                        Duration::from_millis(if hard_first { 30 } else { 1 }),
                        Err("interrupted fixture body"),
                    ));
                }
                {
                    let mut reply = hard.write().await;
                    reply.delay = Duration::from_millis(if hard_first { 0 } else { 30 });
                    match fault {
                        "401" => reply.status = StatusCode::UNAUTHORIZED,
                        "403" => reply.status = StatusCode::FORBIDDEN,
                        "inactive" => reply.body = json!({"active":false}).to_string(),
                        "invalid" => reply.body = "{".into(),
                        _ => {
                            reply.status = StatusCode::TOO_MANY_REQUESTS;
                            reply
                                .headers
                                .insert(header::RETRY_AFTER, "60".parse().unwrap());
                        }
                    }
                }
                let before = fixture.control.requests.load(Ordering::SeqCst);
                let response =
                    request(&app, &headers, Method::POST, "/api/v1/sandboxes/fixture").await;
                match fault {
                    "429" => assert_transient(response, 60),
                    "invalid" => assert_hard(response),
                    _ => {
                        assert_eq!(response.0, StatusCode::UNAUTHORIZED);
                        assert!(!response.1.contains_key(header::RETRY_AFTER));
                    }
                }
                assert!(fixture.control.requests.load(Ordering::SeqCst) - before <= 2);
                assert_eq!(fixture.auth.fixture_active_receipts(), 0);
                assert_eq!(calls.load(Ordering::SeqCst), 0);
            }
        }
    }
}

#[tokio::test]
async fn refresh_cleanup_failure_overrides_provider_backoff() {
    let fixture = Fixture::new().await;
    let mut state = fixture.seed().await;
    state.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(30);
    fixture.store.put_subject(state).await.unwrap();
    let headers = credentials(&fixture, true).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let app = application(fixture.auth.clone(), calls.clone());
    let gate = Arc::new(Gate::default());
    {
        let mut reply = fixture.control.exchange.write().await;
        reply.gate = Some(gate.clone());
        reply.status = StatusCode::TOO_MANY_REQUESTS;
        reply
            .headers
            .insert(header::RETRY_AFTER, "60".parse().unwrap());
    }
    let pending = tokio::spawn(async move {
        request(&app, &headers, Method::POST, "/api/v1/sandboxes/fixture").await
    });
    reached(&gate.reached).await;
    fixture.store.set_unavailable(true);
    gate.release.notify_one();
    assert_hard(pending.await.unwrap());
    assert_eq!(fixture.control.exchange_requests.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

struct HintThenStoreFailure;
#[async_trait::async_trait]
impl AuthStore for HintThenStoreFailure {
    async fn insert_api_bearer(
        &self,
        _: crate::auth::persistence::ApiBearerCustody,
    ) -> Result<bool, StoreError> {
        unreachable!()
    }
    async fn api_bearer(
        &self,
        _: &SecretDigest,
    ) -> Result<Option<crate::auth::persistence::ApiBearerCustody>, StoreError> {
        unreachable!()
    }
    async fn put_login_attempt(
        &self,
        _: crate::auth::persistence::LoginAttempt,
    ) -> Result<(), StoreError> {
        unreachable!()
    }
    async fn take_login_attempt(
        &self,
        _: &SecretDigest,
        _: &SecretDigest,
    ) -> Result<Option<crate::auth::persistence::LoginAttempt>, StoreError> {
        unreachable!()
    }
    async fn browser_login(
        &self,
        _: &SecretDigest,
    ) -> Result<Option<crate::auth::persistence::BrowserLogin>, StoreError> {
        let mut headers = HeaderMap::new();
        headers.insert(header::RETRY_AFTER, "60".parse().unwrap());
        cma_auth::provider::identity_throttle::RetryAfter::from_headers(&headers).record();
        Err(StoreError::Unavailable(
            "fixture durable read failed".into(),
        ))
    }
    async fn browser_session(
        &self,
        id: &SecretDigest,
    ) -> Result<
        Option<(
            crate::auth::persistence::BrowserLogin,
            Option<SubjectAuthState>,
        )>,
        StoreError,
    > {
        self.browser_login(id).await.map(|_| None)
    }
    async fn delete_browser_login(&self, _: &SecretDigest) -> Result<(), StoreError> {
        unreachable!()
    }
    async fn insert_subject(&self, _: SubjectAuthState) -> Result<bool, StoreError> {
        unreachable!()
    }
    async fn replace_unfenced_subject(&self, _: SubjectAuthState) -> Result<bool, StoreError> {
        unreachable!()
    }
    async fn replace_subject(
        &self,
        _: &str,
        _: u64,
        _: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        unreachable!()
    }
    async fn subject(&self, _: &SubjectId) -> Result<Option<SubjectAuthState>, StoreError> {
        unreachable!()
    }
}

#[tokio::test]
async fn a_captured_hint_cannot_override_the_selected_store_failure() {
    let auth = AuthState::with_store(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: "https://identity.example.test".into(),
            client_id: "fixture-client".into(),
            client_secret: "fixture-value".into(),
            public_url: "https://cma.example.test".into(),
        },
        None,
        Arc::new(HintThenStoreFailure),
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let app = application(auth, calls.clone());
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, "cma_session=fixture".parse().unwrap());
    for method in [Method::GET, Method::POST] {
        assert_hard(request(&app, &headers, method, "/api/v1/sandboxes/fixture").await);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn recovered_refresh_outage_cannot_override_later_invalid_evidence() {
    for invalid in [false, true] {
        let fixture = Fixture::new().await;
        let mut state = fixture.seed().await;
        state.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(30);
        fixture.store.put_subject(state).await.unwrap();
        let headers = credentials(&fixture, true).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let app = application(fixture.auth.clone(), calls.clone());
        let gate = Arc::new(Gate::default());
        {
            let mut reply = fixture.control.exchange.write().await;
            reply.gate = Some(gate.clone());
            reply.status = StatusCode::TOO_MANY_REQUESTS;
            reply
                .headers
                .insert(header::RETRY_AFTER, "60".parse().unwrap());
        }
        let pending = tokio::spawn(async move {
            request(&app, &headers, Method::POST, "/api/v1/sandboxes/fixture").await
        });
        reached(&gate.reached).await;
        let mut newer = fixture
            .store
            .subject(&SubjectId::new("owner"))
            .await
            .unwrap()
            .unwrap();
        newer.revision += 1;
        newer.token_generation += 1;
        newer.refresh_lease = None;
        newer.tokens.as_mut().unwrap().access_token =
            SecretValue::new("new-generation-fixture".into());
        newer.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(3600);
        fixture.store.put_subject(newer).await.unwrap();
        if invalid {
            fixture.control.userinfo.write().await.body = "{".into();
        }
        gate.release.notify_one();
        let response = pending.await.unwrap();
        if invalid {
            assert_hard(response);
            assert_eq!(calls.load(Ordering::SeqCst), 0);
        } else {
            assert_eq!(response.0, StatusCode::OK);
            assert!(!response.1.contains_key(header::RETRY_AFTER));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
        assert_eq!(fixture.control.exchange_requests.load(Ordering::SeqCst), 1);
    }
}

async fn reached(notify: &Notify) {
    tokio::time::timeout(Duration::from_secs(2), notify.notified())
        .await
        .expect("request reaches the held boundary");
}
