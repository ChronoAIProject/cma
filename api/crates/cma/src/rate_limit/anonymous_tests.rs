use super::{is_anonymous_public_route, AnonymousPublicBudget};

use std::num::NonZeroU32;

#[tokio::test]
async fn budget_is_shared_across_client_networks() {
    let budget =
        AnonymousPublicBudget::new(NonZeroU32::new(3).unwrap(), NonZeroU32::new(16).unwrap());

    for _ in 0..3 {
        let permit = budget
            .admit()
            .await
            .expect("anonymous request fits the pod budget");
        drop(permit);
    }
    let refusal = budget
        .admit()
        .await
        .expect_err("the fourth network must share the exhausted pod budget");
    assert!(matches!(refusal, super::anonymous::Refusal::Limited(1..)));
}

#[tokio::test]
async fn authenticated_launch_creation_is_outside_the_budget() {
    use axum::{
        body::Body,
        middleware,
        routing::{get, post},
        Router,
    };
    use tower::ServiceExt;

    let mut limiters = super::RateLimiters::from_quotas(
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        super::TrustedProxyConfig::sample(),
    );
    limiters.anonymous_public = Some(AnonymousPublicBudget::new(
        NonZeroU32::new(1).unwrap(),
        NonZeroU32::new(1).unwrap(),
    ));
    let app = Router::new()
        .route(
            "/api/v1/triggers/public/pub_one",
            get(|| async { "preview" }),
        )
        .route(
            "/api/v1/triggers/public/pub_one/launches",
            post(|| async { "launch" }),
        )
        .layer(middleware::from_fn_with_state(
            std::sync::Arc::new(limiters),
            super::admit,
        ));
    let request = |method: &str, path: &str| {
        let mut request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        if path.ends_with("/launches") {
            request.extensions_mut().insert(super::AuthenticatedSubject(
                layer2_core::SubjectId::new("visitor"),
            ));
        }
        request
    };
    assert_eq!(
        app.clone()
            .oneshot(request("GET", "/api/v1/triggers/public/pub_one"))
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        app.oneshot(request("POST", "/api/v1/triggers/public/pub_one/launches",))
            .await
            .unwrap()
            .status(),
        200,
        "authenticated Launch creation must not consume the anonymous read budget"
    );
}

#[tokio::test(start_paused = true)]
async fn saturated_concurrency_times_out_and_recovers_permits() {
    let budget =
        AnonymousPublicBudget::new(NonZeroU32::new(100).unwrap(), NonZeroU32::new(2).unwrap());
    let first = budget.admit().await.unwrap();
    let second = budget.admit().await.unwrap();
    let mut waiting = Box::pin(budget.admit());
    assert!(futures_util::poll!(&mut waiting).is_pending());
    assert!(matches!(
        waiting.await,
        Err(super::anonymous::Refusal::Limited(1))
    ));
    drop(first);
    assert!(budget.admit().await.is_ok());
    drop(second);
}

#[test]
fn routes_match_exact_templates() {
    for path in [
        "/api/v1/triggers/public/pub_one",
        "/api/v1/triggers/public/pub_one/badge.svg",
        "/api/v1/triggers/public/pub_one/open/plc_one",
        "/api/v1/triggers/public/pub_one/button/plc_one",
        "/api/v1/triggers/public/pub_one/entry-intent",
    ] {
        assert!(is_anonymous_public_route(path), "{path}");
    }
    for path in [
        "/api/v1/triggers/public/pub_one/launches",
        "/api/v1/triggers/pub_one",
        "/api/v1/triggers/public/pub_one/open/plc_one/extra",
    ] {
        assert!(!is_anonymous_public_route(path), "{path}");
    }
}

#[tokio::test]
async fn refusal_precedes_downstream_budget_io() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use axum::{body::Body, middleware, routing::get, Router};
    use tower::ServiceExt;

    let mut limiters = super::RateLimiters::from_quotas(
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        governor::Quota::per_minute(NonZeroU32::new(100).unwrap()),
        super::TrustedProxyConfig::sample(),
    );
    limiters.anonymous_public = Some(AnonymousPublicBudget::new(
        NonZeroU32::new(1).unwrap(),
        NonZeroU32::new(1).unwrap(),
    ));
    let limiters = std::sync::Arc::new(limiters);
    let downstream_calls = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&downstream_calls);
    let app = Router::new()
        .route(
            "/api/v1/triggers/public/pub_one",
            get(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                async { "ok" }
            }),
        )
        .layer(middleware::from_fn_with_state(limiters, super::admit));

    let request = || {
        axum::http::Request::builder()
            .uri("/api/v1/triggers/public/pub_one")
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(app.clone().oneshot(request()).await.unwrap().status(), 200);
    assert_eq!(app.clone().oneshot(request()).await.unwrap().status(), 429);
    assert_eq!(downstream_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn default_local_admission_has_no_anonymous_total_limit() {
    use axum::{body::Body, middleware, routing::get, Router};
    use tower::ServiceExt;

    let quota = governor::Quota::per_minute(NonZeroU32::new(6000).unwrap());
    let limiters = super::RateLimiters::from_quotas(
        quota,
        quota,
        quota,
        quota,
        quota,
        quota,
        super::TrustedProxyConfig::sample(),
    );
    let app = Router::new()
        .route("/api/v1/triggers/public/pub_one", get(|| async { "ok" }))
        .layer(middleware::from_fn_with_state(
            std::sync::Arc::new(limiters),
            super::admit,
        ));
    for attempt in 0..1201 {
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::get("/api/v1/triggers/public/pub_one")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            200,
            "default policy refused request {attempt}"
        );
    }
}
