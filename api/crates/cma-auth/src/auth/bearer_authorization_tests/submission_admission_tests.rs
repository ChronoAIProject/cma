use super::*;
use axum::{body::Body, http::Request, middleware::from_fn_with_state, Extension};
use layer1_public::AuthenticatedSubject;
use tower::ServiceExt;

async fn subject(Extension(owner): Extension<AuthenticatedSubject>) -> String {
    owner.0.as_str().to_owned()
}

#[tokio::test]
async fn five_replicas_send_one_live_lookup_per_user_across_a_hundred_mixed_requests() {
    mixed_requests(false).await;
}

#[tokio::test]
async fn five_replicas_pace_browser_sessions_without_substituting_a_different_login() {
    mixed_requests(true).await;
}

#[tokio::test]
async fn browser_interrupt_expedites_its_pending_submission_without_another_provider_call() {
    let f = Fixture::new().await;
    f.control.token_subjects.store(true, Ordering::SeqCst);
    install_login(&f.auth, 0).await;
    let app = Router::new()
        .route("/api/v2/responses", post(subject))
        .route(
            "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt",
            post(subject),
        )
        .layer(from_fn_with_state(
            f.auth.clone(),
            crate::auth::middleware::attach_subject,
        ));
    let request = |path| {
        app.clone().oneshot(
            Request::post(path)
                .header("cookie", "cma_session=browser-0")
                .body(Body::empty())
                .unwrap(),
        )
    };
    f.auth.inventory_admission.observe_interactive();
    let submission = request("/api/v2/responses");
    tokio::pin!(submission);
    assert!(futures_util::poll!(&mut submission).is_pending());
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 0);
    let interrupt = request("/api/v2/agents/agent/responses/response/interrupt");
    let (sent, stopped) = tokio::time::timeout(Duration::from_millis(500), async {
        tokio::join!(submission, interrupt)
    })
    .await
    .expect("the interrupt must bypass the inventory wait");
    for response in [sent, stopped] {
        assert_eq!(response.unwrap().status(), StatusCode::OK);
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 1);
}

async fn mixed_requests(browser: bool) {
    let f = Fixture::new().await;
    f.control.token_subjects.store(true, Ordering::SeqCst);
    let mut replicas = Vec::new();
    for replica in 0..5 {
        let auth = AuthState::in_memory(
            crate::http_projection_fixture::PROJECTION,
            f.auth.mode.clone(),
            None,
        );
        *auth.metadata.write().await = Some(f.metadata.clone());
        if browser {
            for index in (replica..100).step_by(5) {
                install_login(&auth, index).await;
            }
        }
        replicas.push(
            Router::new()
                .route("/api/v2/responses", post(subject))
                .route("/api/v2/agents/{agent_id}/responses", post(subject))
                .route("/api/v1/sandboxes/{id}/revive", post(subject))
                .route("/api/v1/agents/{id}", get(subject))
                .route(
                    "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt",
                    post(subject),
                )
                .layer(from_fn_with_state(
                    auth,
                    crate::auth::middleware::attach_subject,
                )),
        );
    }
    let requests = (0..100).map(|index| {
        let app = replicas[index % replicas.len()].clone();
        async move {
            let request = match index {
                0..40 => Request::post("/api/v2/responses"),
                40..70 => Request::post("/api/v2/agents/agent/responses"),
                70..80 => Request::post("/api/v1/sandboxes/sandbox/revive"),
                80..95 => Request::get("/api/v1/agents/agent"),
                _ => Request::post("/api/v2/agents/agent/responses/response/interrupt"),
            };
            let request = if browser {
                request.header("cookie", format!("cma_session=browser-{index}"))
            } else {
                request.header("authorization", format!("Bearer fixture-{index}"))
            }
            .body(Body::empty())
            .unwrap();
            let response = app.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 128)
                .await
                .unwrap();
            assert_eq!(body, format!("fixture-subject-fixture-{index}"));
        }
    });
    let collect = async {
        let mut starts = Vec::new();
        for _ in 0..100 {
            f.control.arrivals.acquire().await.unwrap().forget();
            starts.push(tokio::time::Instant::now());
        }
        starts
    };
    let (_, starts) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(futures_util::future::join_all(requests), collect)
    })
    .await
    .expect("all requests reached the issuer");
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 100);
    assert_eq!(
        f.control.userinfo_calls.load(Ordering::SeqCst),
        if browser { 100 } else { 0 }
    );
    assert!(starts
        .windows(51)
        .all(|w| w[50] - w[0] >= Duration::from_secs(1)));
}

async fn install_login(auth: &AuthState, index: usize) {
    use crate::auth::{
        persistence::{BrowserLogin, DurableSubjectTokens, SecretValue, SubjectAuthState},
        Profile, AUTH_COOKIE_DOMAIN,
    };
    let expires_at = std::time::SystemTime::now() + Duration::from_secs(3600);
    let subject = layer2_core::SubjectId::new(format!("fixture-subject-fixture-{index}"));
    let id = SecretDigest::identify(AUTH_COOKIE_DOMAIN, &format!("browser-{index}"));
    auth.store
        .put_browser_login(BrowserLogin {
            id,
            subject: subject.clone(),
            expires_at,
        })
        .await
        .unwrap();
    let state = SubjectAuthState::new(
        subject,
        layer2_core::Authorization::none(),
        Profile::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new(format!("fixture-{index}")),
            refresh_token: None,
            expires_at,
        }),
    );
    assert!(auth.store.insert_subject(state).await.unwrap());
}
