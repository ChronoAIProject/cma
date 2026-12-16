use super::{request, AuthenticatedSubject, ConnectInfo, Method, RateLimiters, SubjectId};
use crate::{config::TrustedProxyConfig, rate_limit};
use axum::{
    http::StatusCode,
    middleware,
    routing::{get, post},
    Router,
};
use governor::Quota;
use std::{net::SocketAddr, num::NonZeroU32, sync::Arc};
use tower::ServiceExt;

const SESSION: &str = "/auth/session";
const GRANT: &str = "/auth/service-authorization";
const START: &str = "/auth/service-authorization/start";
const CALLBACK: &str = "/auth/service-authorization/callback";

fn router(admission: u32, reads: u32, creates: u32) -> Router {
    let quota = |limit| Quota::per_minute(NonZeroU32::new(limit).unwrap());
    let limits = Arc::new(RateLimiters::from_quotas(
        quota(admission),
        quota(120),
        quota(reads),
        quota(creates),
        quota(120),
        quota(120),
        TrustedProxyConfig::sample(),
    ));
    async fn admitted() -> StatusCode {
        StatusCode::NO_CONTENT
    }
    Router::new()
        .route(SESSION, get(admitted))
        .route(GRANT, get(admitted))
        .route(START, post(admitted))
        .route(CALLBACK, get(admitted))
        .layer(middleware::from_fn_with_state(
            limits.clone(),
            rate_limit::enforce,
        ))
        .layer(middleware::from_fn_with_state(limits, rate_limit::admit))
}

async fn call(app: &Router, path: &str, subject: Option<&str>) -> StatusCode {
    let method = if path == START {
        Method::POST
    } else {
        Method::GET
    };
    let mut req = request(method, path);
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([192, 0, 2, 10], 443))));
    if let Some(subject) = subject {
        // The authentication middleware supplies this extension before enforce.
        req.extensions_mut()
            .insert(AuthenticatedSubject(SubjectId::new(subject)));
    }
    app.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn service_authorization_start_charges_each_verified_owner() {
    let app = router(6_000, 600, 10);
    let start = tokio::sync::Barrier::new(100);
    let results = futures_util::future::join_all((0..100).map(|owner| {
        let app = &app;
        let start = &start;
        async move {
            let subject = format!("owner-{owner}");
            start.wait().await;
            call(app, START, Some(&subject)).await
        }
    }))
    .await;
    assert!(results
        .iter()
        .all(|s| matches!(*s, StatusCode::NO_CONTENT | StatusCode::TOO_MANY_REQUESTS)));
    assert_eq!(
        results
            .iter()
            .filter(|s| **s == StatusCode::NO_CONTENT)
            .count(),
        100
    );
    for _ in 1..10 {
        assert_eq!(
            call(&app, START, Some("owner-0")).await,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        call(&app, START, Some("owner-0")).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        call(&app, START, Some("owner-1")).await,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn signed_session_and_grant_reads_share_only_the_owners_default_allowance() {
    let app = router(100, 2, 10);
    for _ in 0..2 {
        assert_eq!(call(&app, SESSION, None).await, StatusCode::NO_CONTENT);
    }
    assert_eq!(
        call(&app, SESSION, None).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        call(&app, CALLBACK, Some("owner")).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        call(&app, SESSION, Some("owner")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, GRANT, Some("owner")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, GRANT, Some("owner")).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        call(&app, SESSION, Some("next-owner")).await,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn independent_owners_still_share_network_admission() {
    let app = router(1, 600, 10);
    assert_eq!(
        call(&app, START, Some("first")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, START, Some("second")).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}
