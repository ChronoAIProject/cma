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

#[path = "rotation_publication_tests.rs"]
mod publication_tests;
#[path = "rotation_refresh_tests.rs"]
mod refresh_tests;
