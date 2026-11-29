use super::*;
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
}

impl Browser {
    async fn new(joined: bool) -> (Self, SubjectAuthState) {
        let mut fixture = Fixture::new().await;
        if joined {
            Arc::get_mut(&mut fixture.auth)
                .unwrap()
                .enable_fixture_browser_session_join();
        }
        let state = fixture.seed().await;
        fixture.auth.metadata().await.unwrap();
        let session = fixture
            .auth
            .issue_browser_login(state.subject.clone())
            .await
            .unwrap();
        let login = SecretDigest::identify(crate::auth::AUTH_COOKIE_DOMAIN, &session);
        let effects = Arc::new(AtomicUsize::new(0));
        let count = effects.clone();
        let protected =
            move |AuthenticatedCaller(caller): AuthenticatedCaller,
                  delegated: Option<Extension<DelegatedCredential>>| async move {
                if !caller.authorization.allows(Capability::UseOwnSandboxes) {
                    return StatusCode::FORBIDDEN;
                }
                assert_eq!(delegated.unwrap().0.value(), SUCCESSOR);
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
            },
            state,
        )
    }

    fn request(
        &self,
        path: &'static str,
        method: &'static str,
    ) -> tokio::task::JoinHandle<Response> {
        let app = self.app.clone();
        let request = Request::builder()
            .uri(path)
            .method(method)
            .header(header::COOKIE, format!("cma_session={}", self.session))
            .header(header::AUTHORIZATION, "Bearer fixture-fallback")
            .body(Body::empty())
            .unwrap();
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
