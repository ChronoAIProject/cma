use super::*;
use crate::auth::persistence::test_observer::{ObservedAuthStore, ReadGate};
use axum::{body::Body, http::Request, Extension};
use layer1_public::{AuthenticatedCaller, DelegatedCredential};
use tower::ServiceExt;

const SUCCESSOR: &str = "fixture-successor";
const EFFECT: &str = "/api/v1/rotation-fixture";

struct Browser {
    fixture: Fixture,
    session: String,
    login: SecretDigest,
    app: Router,
    effects: Arc<AtomicUsize>,
    observed: Arc<ObservedAuthStore>,
}

impl Browser {
    async fn new(joined: bool) -> (Self, SubjectAuthState) {
        Self::expecting(joined, true).await
    }

    async fn expecting(joined: bool, successor: bool) -> (Self, SubjectAuthState) {
        let mut fixture = Fixture::new().await;
        let observed = Arc::new(ObservedAuthStore::new(
            fixture.store.clone(),
            Duration::ZERO,
        ));
        let auth = Arc::get_mut(&mut fixture.auth).unwrap();
        auth.set_fixture_store(observed.clone());
        if joined {
            auth.enable_fixture_browser_session_join();
        }
        let state = fixture.seed().await;
        fixture.auth.metadata().await.unwrap();
        let session = fixture
            .auth
            .issue_browser_login(state.subject.clone())
            .await
            .unwrap();
        fixture.control.requests.store(0, Ordering::SeqCst);
        let login = SecretDigest::identify(crate::auth::AUTH_COOKIE_DOMAIN, &session);
        let effects = Arc::new(AtomicUsize::new(0));
        let count = effects.clone();
        let expected_token = if successor {
            SUCCESSOR
        } else {
            state.tokens.as_ref().unwrap().access_token.expose()
        }
        .to_owned();
        let protected =
            move |AuthenticatedCaller(caller): AuthenticatedCaller,
                  delegated: Option<Extension<DelegatedCredential>>| async move {
                if !caller.authorization.allows(Capability::UseOwnSandboxes) {
                    return StatusCode::FORBIDDEN;
                }
                assert_eq!(delegated.unwrap().0.value(), expected_token);
                count.fetch_add(1, Ordering::SeqCst);
                StatusCode::NO_CONTENT
            };
        let app = crate::auth::router(fixture.auth.clone())
            .route(EFFECT, post(protected))
            .layer(axum::middleware::from_fn_with_state(
                fixture.auth.clone(),
                crate::auth::attach_subject,
            ));
        (
            Self {
                fixture,
                session,
                login,
                app,
                effects,
                observed,
            },
            state,
        )
    }

    fn request(
        &self,
        path: &'static str,
        method: &'static str,
    ) -> tokio::task::JoinHandle<Response> {
        self.request_on(&self.app, path, method)
    }

    fn request_on(
        &self,
        app: &Router,
        path: &'static str,
        method: &'static str,
    ) -> tokio::task::JoinHandle<Response> {
        Self::request_as(
            app,
            &self.session,
            path,
            method,
            Some("Bearer fixture-fallback"),
        )
    }

    fn request_as(
        app: &Router,
        session: &str,
        path: &'static str,
        method: &'static str,
        authorization: Option<&str>,
    ) -> tokio::task::JoinHandle<Response> {
        let app = app.clone();
        let mut request = Request::builder()
            .uri(path)
            .method(method)
            .header(header::COOKIE, format!("cma_session={session}"));
        if path == "/auth/logout" {
            request = request
                .header(header::ORIGIN, "https://cma.example.test")
                .header("x-cma-logout", "1");
        }
        if let Some(authorization) = authorization {
            request = request.header(header::AUTHORIZATION, authorization);
        }
        let request = request.body(Body::empty()).unwrap();
        tokio::spawn(async move { app.oneshot(request).await.unwrap() })
    }

    async fn hold_provider(&self, status: StatusCode, permissions: &[&str]) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        let mut reply =
            Reply::json(json!({"active": true, "sub": "owner", "permissions": permissions}));
        reply.status = status;
        reply.gate = Some(gate.clone());
        *self.fixture.control.introspection.write().await = reply;
        gate
    }

    async fn unhold_provider(&self, permissions: &[&str]) {
        *self.fixture.control.introspection.write().await =
            Reply::json(json!({"active": true, "sub": "owner", "permissions": permissions}));
    }

    async fn store(&self, state: &SubjectAuthState) {
        self.fixture.store.put_subject(state.clone()).await.unwrap();
    }
}

#[derive(Clone, Copy, Debug)]
enum PublicationCase {
    SameCredential,
    LocalRefresh,
    RemoteRefresh,
    LocalLogout,
    RemoteLogout,
    NewIncarnation,
    SecondPublicationChange,
    SecondConsumptionChange,
}

#[tokio::test]
async fn browser_publication_change_reverifies_only_the_original_live_login() {
    use PublicationCase::*;
    let permissions = &["cma:sandbox:use"];
    for joined in [false, true] {
        for case in [
            SameCredential,
            LocalRefresh,
            RemoteRefresh,
            LocalLogout,
            RemoteLogout,
            NewIncarnation,
            SecondPublicationChange,
            SecondConsumptionChange,
        ] {
            let refresh = matches!(case, LocalRefresh | RemoteRefresh);
            let second_change = matches!(case, SecondPublicationChange | SecondConsumptionChange);
            let retry = refresh || second_change || matches!(case, SameCredential);
            let (browser, mut state) = Browser::expecting(joined, refresh).await;
            let original_token = state.tokens.as_ref().unwrap().access_token.clone();
            let provider = browser.hold_provider(StatusCode::OK, permissions).await;
            let pending = browser.request(EFFECT, "POST");
            reached(&provider).await;

            if refresh || matches!(case, NewIncarnation) {
                advance(&mut state, SUCCESSOR);
                if matches!(case, NewIncarnation) {
                    state.incarnation = "fixture-new-sign-in".into();
                }
                browser.store(&state).await;
            }
            match case {
                LocalLogout | RemoteLogout => {
                    let app = if matches!(case, LocalLogout) {
                        browser.app.clone()
                    } else {
                        crate::auth::router(
                            AuthState::with_store(
                                AuthMode::Trusted {
                                    subject: "fixture-peer".into(),
                                },
                                None,
                                browser.fixture.store.clone(),
                            )
                            .with_browser_origins(&["https://cma.example.test".parse().unwrap()]),
                        )
                    };
                    assert_eq!(
                        browser
                            .request_on(&app, "/auth/logout", "POST")
                            .await
                            .unwrap()
                            .status(),
                        StatusCode::SEE_OTHER
                    );
                }
                RemoteRefresh => {}
                _ => browser
                    .fixture
                    .auth
                    .invalidate_fixture_token(original_token.expose()),
            }
            let next = browser.hold_provider(StatusCode::OK, permissions).await;
            provider.release.notify_one();
            if retry {
                reached(&next).await;
                assert_eq!(browser.effects.load(Ordering::SeqCst), 0);
                if matches!(case, SecondPublicationChange) {
                    browser
                        .fixture
                        .auth
                        .invalidate_fixture_token(original_token.expose());
                }
                let final_read = matches!(case, SecondConsumptionChange).then(|| {
                    let gate = Arc::new(ReadGate::default());
                    *browser.observed.held_read.lock().unwrap() = Some(("join", gate.clone()));
                    gate
                });
                browser.unhold_provider(permissions).await;
                next.release.notify_one();
                if let Some(gate) = final_read {
                    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
                        .await
                        .unwrap();
                    browser
                        .fixture
                        .auth
                        .invalidate_fixture_token(original_token.expose());
                    gate.release.notify_one();
                }
            }

            let accepted = retry && !second_change;
            let response = pending.await.unwrap();
            let expected = if accepted {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::UNAUTHORIZED
            };
            assert_eq!(response.status(), expected, "joined={joined} case={case:?}");
            if !accepted {
                let body = axum::body::to_bytes(response.into_body(), 4096)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["code"], "not_authenticated");
            }
            assert_eq!(
                browser.effects.load(Ordering::SeqCst),
                usize::from(accepted)
            );
            assert_eq!(
                browser.fixture.control.requests.load(Ordering::SeqCst),
                if retry { 4 } else { 2 },
                "joined={joined} case={case:?}"
            );
            browser.fixture.assert_unchanged(&state).await;
        }
    }
}

#[tokio::test]
async fn logout_releases_only_the_exact_login_from_durable_custody() {
    let permissions = &["cma:sandbox:use"];
    for joined in [false, true] {
        let (browser, state) = Browser::expecting(joined, false).await;
        let sibling = browser
            .fixture
            .auth
            .issue_browser_login(state.subject.clone())
            .await
            .unwrap();
        let held = browser.hold_provider(StatusCode::OK, permissions).await;
        let surviving = Browser::request_as(&browser.app, &sibling, EFFECT, "POST", None);
        reached(&held).await;
        assert_eq!(
            browser
                .request("/auth/logout", "POST")
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        browser.unhold_provider(permissions).await;
        held.release.notify_one();
        assert_eq!(surviving.await.unwrap().status(), StatusCode::NO_CONTENT);
        assert_eq!(browser.effects.load(Ordering::SeqCst), 1);
        assert_eq!(browser.fixture.control.requests.load(Ordering::SeqCst), 2);
        assert_eq!(
            Browser::request_as(&browser.app, &browser.session, EFFECT, "POST", None)
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );

        let held = browser.hold_provider(StatusCode::OK, permissions).await;
        let revoked = Browser::request_as(&browser.app, &sibling, EFFECT, "POST", None);
        reached(&held).await;
        let final_read = Arc::new(ReadGate::default());
        *browser.observed.held_read.lock().unwrap() = Some(("join", final_read.clone()));
        browser.unhold_provider(permissions).await;
        held.release.notify_one();
        tokio::time::timeout(Duration::from_secs(2), final_read.reached.notified())
            .await
            .unwrap();
        let replica = crate::auth::router(
            AuthState::with_store(
                AuthMode::Trusted {
                    subject: "fixture-peer".into(),
                },
                None,
                browser.fixture.store.clone(),
            )
            .with_browser_origins(&["https://cma.example.test".parse().unwrap()]),
        );
        assert_eq!(
            Browser::request_as(&replica, &sibling, "/auth/logout", "POST", None)
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        final_read.release.notify_one();
        assert_eq!(revoked.await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(browser.effects.load(Ordering::SeqCst), 1);
        browser.fixture.assert_unchanged(&state).await;
    }
}

async fn reached(gate: &Gate) {
    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
        .await
        .unwrap();
}

fn advance(state: &mut SubjectAuthState, token: &str) {
    state.revision += 1;
    state.token_generation += 1;
    state.tokens.as_mut().unwrap().access_token = SecretValue::new(token.into());
}

#[derive(Clone, Copy, Debug)]
enum RefreshOutcome {
    Active,
    LocalLogout,
    RemoteLogout,
    NewIncarnation,
    RevokedTokens,
}

#[tokio::test]
async fn same_replica_refresh_rechecks_in_flight_browser_authority() {
    use RefreshOutcome::*;
    for joined in [false, true] {
        for published in [true, false] {
            for outcome in [
                Active,
                LocalLogout,
                RemoteLogout,
                NewIncarnation,
                RevokedTokens,
            ] {
                let (browser, mut state) = Browser::new(joined).await;
                let provider = Arc::new(Gate::default());
                browser.fixture.control.userinfo.write().await.gate = Some(provider.clone());
                let pending = browser.request("/auth/session", "GET");
                reached(&provider).await;
                browser.fixture.control.userinfo.write().await.gate = None;

                // Hold a completed custody snapshot to invalidate an already-published
                // receipt. Holding only userinfo exercises PublicationChanged instead.
                let final_read = if published {
                    let gate = Arc::new(ReadGate::default());
                    *browser.observed.held_browser_session_result.lock().unwrap() =
                        Some(gate.clone());
                    provider.release.notify_one();
                    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
                        .await
                        .unwrap();
                    Some(gate)
                } else {
                    None
                };

                // Move the durable fixture into the refresh window after A selected
                // its original custody, without sleeps or changing the login epoch.
                state.revision += 1;
                state.tokens.as_mut().unwrap().expires_at =
                    SystemTime::now() + Duration::from_secs(30);
                browser.store(&state).await;
                *browser.fixture.control.exchange.write().await = Reply::json(json!({
                    "access_token": SUCCESSOR,
                    "refresh_token": "fixture-successor-refresh",
                    "expires_in": 3600,
                }));
                // B uses the same router, AuthState, and cookie as A. Its normal
                // request resolution must refresh and invalidate A's old token.
                assert_eq!(
                    browser
                        .request("/auth/session", "GET")
                        .await
                        .unwrap()
                        .status(),
                    StatusCode::OK
                );
                assert_eq!(
                    browser
                        .fixture
                        .control
                        .exchange_requests
                        .load(Ordering::SeqCst),
                    1
                );
                let mut current = browser
                    .fixture
                    .store
                    .subject(&state.subject)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(current.incarnation, state.incarnation);
                assert_eq!(current.token_generation, state.token_generation + 1);
                assert_eq!(
                    current.tokens.as_ref().unwrap().access_token.expose(),
                    SUCCESSOR
                );
                assert!(current.refresh_lease.is_none());

                match outcome {
                    Active => {}
                    LocalLogout | RemoteLogout => {
                        let app = if matches!(outcome, LocalLogout) {
                            browser.app.clone()
                        } else {
                            crate::auth::router(
                                AuthState::with_store(
                                    AuthMode::Trusted {
                                        subject: "fixture-peer".into(),
                                    },
                                    None,
                                    browser.fixture.store.clone(),
                                )
                                .with_browser_origins(&[
                                    "https://cma.example.test".parse().unwrap(),
                                ]),
                            )
                        };
                        assert_eq!(
                            browser
                                .request_on(&app, "/auth/logout", "POST")
                                .await
                                .unwrap()
                                .status(),
                            StatusCode::SEE_OTHER
                        );
                    }
                    NewIncarnation | RevokedTokens => {
                        current.revision += 1;
                        if matches!(outcome, NewIncarnation) {
                            current.incarnation = "fixture-replacement-login".into();
                        } else {
                            current.token_generation += 1;
                            current.tokens = None;
                        }
                        browser.store(&current).await;
                    }
                }
                browser.observed.reads.lock().unwrap().clear();
                if let Some(gate) = final_read {
                    gate.release.notify_one();
                } else {
                    provider.release.notify_one();
                }
                let response = pending.await.unwrap();
                let status = response.status();
                let body = axum::body::to_bytes(response.into_body(), 4096)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                let accepted = matches!(outcome, Active);
                assert_eq!(
                    status,
                    if accepted {
                        StatusCode::OK
                    } else {
                        StatusCode::UNAUTHORIZED
                    },
                    "joined={joined} published={published} outcome={outcome:?} body={body}"
                );
                assert_eq!(body["authenticated"], accepted);
                let reads: Vec<_> = browser
                    .observed
                    .reads
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(operation, _)| *operation)
                    .collect();
                assert_eq!(
                    reads,
                    if accepted {
                        vec!["join", "join"]
                    } else {
                        vec!["join"]
                    }
                );
                if accepted {
                    assert_eq!(body["subject"], state.subject.as_str());
                }
                if matches!(outcome, LocalLogout | RemoteLogout) {
                    assert_eq!(
                        Browser::request_as(
                            &browser.app,
                            &browser.session,
                            "/auth/session",
                            "GET",
                            None
                        )
                        .await
                        .unwrap()
                        .status(),
                        StatusCode::UNAUTHORIZED
                    );
                }
                browser.fixture.assert_unchanged(&current).await;
            }
        }
    }
}

#[tokio::test]
async fn rotation_reverifies_old_acceptance_or_refusal_and_dispatches_only_with_fresh_permissions()
{
    for joined in [false, true] {
        for (old, permissions, expected) in [
            (
                StatusCode::OK,
                &["cma:sandbox:use"][..],
                StatusCode::NO_CONTENT,
            ),
            (
                StatusCode::UNAUTHORIZED,
                &["cma:sandbox:use"][..],
                StatusCode::NO_CONTENT,
            ),
            (StatusCode::OK, &[][..], StatusCode::FORBIDDEN),
        ] {
            let (browser, mut state) = Browser::new(joined).await;
            let original = browser.hold_provider(old, &["cma:sandbox:use"]).await;
            let pending = browser.request(EFFECT, "POST");
            reached(&original).await;
            advance(&mut state, SUCCESSOR);
            browser.store(&state).await;
            let successor = browser.hold_provider(StatusCode::OK, permissions).await;
            original.release.notify_one();
            reached(&successor).await;
            assert_eq!(browser.effects.load(Ordering::SeqCst), 0);
            browser.unhold_provider(permissions).await;
            successor.release.notify_one();
            assert_eq!(
                pending.await.unwrap().status(),
                expected,
                "joined={joined} old={old}"
            );
            assert_eq!(
                browser.effects.load(Ordering::SeqCst),
                usize::from(expected == StatusCode::NO_CONTENT)
            );
            browser.fixture.assert_unchanged(&state).await;
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Change {
    RemoveTokens,
    ExpireTokens,
    ReplaceIncarnation,
    SameGeneration,
    LogoutDuringRetry,
    RotateDuringRetry,
}

#[tokio::test]
async fn session_requires_sign_in_when_latest_cookie_authority_cannot_be_proved() {
    for joined in [false, true] {
        for change in [
            Change::RemoveTokens,
            Change::ExpireTokens,
            Change::ReplaceIncarnation,
            Change::SameGeneration,
            Change::LogoutDuringRetry,
            Change::RotateDuringRetry,
        ] {
            let (browser, mut state) = Browser::new(joined).await;
            let original = browser
                .hold_provider(StatusCode::OK, &["cma:sandbox:use"])
                .await;
            let pending = browser.request("/auth/session", "GET");
            reached(&original).await;
            advance(&mut state, SUCCESSOR);
            match change {
                Change::RemoveTokens => state.tokens = None,
                Change::ExpireTokens => {
                    state.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH
                }
                Change::ReplaceIncarnation => state.incarnation = "fixture-replacement".into(),
                Change::SameGeneration => state.token_generation -= 1,
                Change::LogoutDuringRetry | Change::RotateDuringRetry => {}
            }
            browser.store(&state).await;
            let during_retry = matches!(
                change,
                Change::LogoutDuringRetry | Change::RotateDuringRetry
            );
            let successor = browser
                .hold_provider(StatusCode::OK, &["cma:sandbox:use"])
                .await;
            original.release.notify_one();
            if during_retry {
                reached(&successor).await;
                if matches!(change, Change::LogoutDuringRetry) {
                    browser
                        .fixture
                        .store
                        .delete_browser_login(&browser.login)
                        .await
                        .unwrap();
                } else {
                    advance(&mut state, "fixture-second-successor");
                    browser.store(&state).await;
                }
                // A third verification would otherwise be able to authenticate.
                browser.unhold_provider(&["cma:sandbox:use"]).await;
                successor.release.notify_one();
            }
            let response = pending.await.unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "joined={joined} change={change:?}"
            );
            let body = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["authenticated"], false);
            browser.fixture.assert_unchanged(&state).await;
        }
    }
}

#[tokio::test]
async fn dependency_failure_keeps_the_browser_unavailable_response() {
    for joined in [false, true] {
        for fail_store in [false, true] {
            let (browser, mut state) = Browser::new(joined).await;
            let original = browser
                .hold_provider(StatusCode::OK, &["cma:sandbox:use"])
                .await;
            let pending = browser.request("/auth/session", "GET");
            reached(&original).await;
            if fail_store {
                browser.fixture.store.set_unavailable(true);
            } else {
                advance(&mut state, SUCCESSOR);
                browser.store(&state).await;
                let mut reply = Reply::json(json!({}));
                reply.status = StatusCode::TOO_MANY_REQUESTS;
                reply
                    .headers
                    .insert(header::RETRY_AFTER, "5".parse().unwrap());
                *browser.fixture.control.introspection.write().await = reply;
            }
            original.release.notify_one();
            let response = pending.await.unwrap();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            if !fail_store {
                assert_eq!(response.headers()[header::RETRY_AFTER], "5");
            }
            browser.fixture.store.set_unavailable(false);
            browser.fixture.assert_unchanged(&state).await;
        }
    }
}

#[tokio::test]
async fn final_browser_read_fences_the_verified_token_in_both_reader_modes() {
    for joined in [false, true] {
        for (during_retry, remove_tokens, expected) in [
            (false, false, StatusCode::NO_CONTENT),
            (false, true, StatusCode::UNAUTHORIZED),
            (true, false, StatusCode::UNAUTHORIZED),
        ] {
            let (browser, mut state) = Browser::new(joined).await;
            let provider = browser
                .hold_provider(StatusCode::OK, &["cma:sandbox:use"])
                .await;
            let pending = browser.request(EFFECT, "POST");
            reached(&provider).await;
            let provider = if during_retry {
                advance(&mut state, SUCCESSOR);
                browser.store(&state).await;
                let successor = browser
                    .hold_provider(StatusCode::OK, &["cma:sandbox:use"])
                    .await;
                provider.release.notify_one();
                reached(&successor).await;
                successor
            } else {
                provider
            };
            let final_read = Arc::new(ReadGate::default());
            *browser.observed.held_read.lock().unwrap() = Some(("join", final_read.clone()));
            browser.unhold_provider(&["cma:sandbox:use"]).await;
            provider.release.notify_one();
            tokio::time::timeout(Duration::from_secs(2), final_read.reached.notified())
                .await
                .unwrap();
            let token = if during_retry {
                "fixture-second-successor"
            } else {
                SUCCESSOR
            };
            advance(&mut state, token);
            if remove_tokens {
                state.tokens = None;
            }
            browser.store(&state).await;
            assert_eq!(browser.effects.load(Ordering::SeqCst), 0);
            final_read.release.notify_one();

            assert_eq!(
                pending.await.unwrap().status(),
                expected,
                "joined={joined} during_retry={during_retry} remove_tokens={remove_tokens}"
            );
            assert_eq!(
                browser.effects.load(Ordering::SeqCst),
                usize::from(expected == StatusCode::NO_CONTENT)
            );
            assert_eq!(
                browser.fixture.control.requests.load(Ordering::SeqCst),
                if remove_tokens { 2 } else { 4 }
            );
            browser.fixture.assert_unchanged(&state).await;
        }
    }
}
