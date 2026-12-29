use super::*;
use axum::{body::Body, extract::ConnectInfo, http::StatusCode, middleware, Router};
use cma_auth::auth::{
    self,
    persistence::{AuthStore, BrowserLogin, MemoryAuthStore, SecretDigest},
    AuthMode, AuthState, AUTH_COOKIE_DOMAIN,
};
use layer2_core::SubjectId;
use std::{net::SocketAddr, num::NonZeroU32, time::SystemTime};
use tower::ServiceExt;

struct Fixture {
    app: Router,
    auth: Arc<AuthState>,
    store: Arc<MemoryAuthStore>,
}

impl Fixture {
    fn new(network: u32, creates: u32) -> Self {
        let quota = |n| Quota::per_minute(NonZeroU32::new(n).unwrap());
        let limits = Arc::new(RateLimiters::from_quotas(
            quota(network),
            quota(120),
            quota(600),
            quota(creates),
            quota(120),
            quota(120),
            TrustedProxyConfig::sample(),
        ));
        let store = Arc::new(MemoryAuthStore::default());
        let auth = AuthState::with_store(
            crate::auth::http_projection::PROJECTION,
            AuthMode::Provider {
                base_url: "https://issuer.example.test".into(),
                client_id: "fixture".into(),
                client_secret: "fixture".into(),
                public_url: "https://app.example.test".into(),
            },
            None,
            store.clone(),
        );
        let app = auth::router(auth.clone())
            .layer(middleware::from_fn_with_state(limits.clone(), enforce))
            .layer(middleware::from_fn_with_state(
                auth.clone(),
                auth::attach_subject,
            ))
            .layer(middleware::from_fn_with_state(limits, admit));
        Self { app, auth, store }
    }

    async fn login(&self, owner: &str) -> String {
        self.auth
            .issue_browser_login(SubjectId::new(owner))
            .await
            .unwrap()
    }

    async fn is_current(&self, cookie: &str) -> bool {
        self.store
            .browser_login(&SecretDigest::identify(AUTH_COOKIE_DOMAIN, cookie))
            .await
            .unwrap()
            .is_some()
    }

    async fn logout(&self, cookies: &str, origin: &str) -> StatusCode {
        let mut req = Request::post("/auth/logout")
            .header(header::ORIGIN, origin)
            .header("x-cma-logout", "1")
            .header(header::COOKIE, cookies)
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([192, 0, 2, 1], 443))));
        self.app.clone().oneshot(req).await.unwrap().status()
    }
}

const ORIGIN: &str = "https://app.example.test";

#[tokio::test]
async fn concurrent_owners_log_out_from_one_network_and_revoke_each_original_login() {
    let f = Fixture::new(6000, 10);
    let mut cookies = Vec::new();
    for i in 0..100 {
        cookies.push(f.login(&format!("owner-{i}")).await);
    }
    let fixture = &f;
    let ready = &tokio::sync::Barrier::new(cookies.len());
    let results = futures_util::future::join_all(cookies.iter().map(|cookie| async move {
        ready.wait().await;
        fixture
            .logout(&format!("cma_session={cookie}"), ORIGIN)
            .await
    }))
    .await;
    assert_eq!(
        results
            .iter()
            .filter(|&&s| s == StatusCode::SEE_OTHER)
            .count(),
        100
    );
    for cookie in cookies {
        assert!(!f.is_current(&cookie).await);
    }
}

#[tokio::test]
async fn logout_separates_current_owners_but_keeps_network_and_origin_limits() {
    let f = Fixture::new(6000, 1);
    let first = f.login("alice").await;
    let second = f.login("alice").await;
    let bob = f.login("bob").await;
    assert_eq!(
        f.logout(
            &format!("cma_session={first}"),
            "https://other.example.test"
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert!(f.is_current(&first).await);
    assert_eq!(
        f.logout("cma_session=unissued", ORIGIN).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        f.logout(&format!("cma_session={first}"), ORIGIN).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        f.logout(&format!("cma_session={second}"), ORIGIN).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert!(f.is_current(&second).await);
    assert_eq!(
        f.logout(&format!("cma_session={bob}"), ORIGIN).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        f.logout(&format!("cma_session={bob}"), ORIGIN).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn expired_and_ambiguous_cookies_use_the_network_operation_budget() {
    let f = Fixture::new(6000, 1);
    let valid = f.login("valid").await;
    let expired = f.login("expired").await;
    f.store
        .put_browser_login(BrowserLogin {
            id: SecretDigest::identify(AUTH_COOKIE_DOMAIN, &expired),
            subject: SubjectId::new("expired"),
            expires_at: SystemTime::UNIX_EPOCH,
        })
        .await
        .unwrap();
    assert_eq!(f.logout("", ORIGIN).await, StatusCode::SEE_OTHER);
    for cookie in [
        format!("cma_session={expired}"),
        format!("cma_session={valid}; cma_session={expired}"),
    ] {
        assert_eq!(
            f.logout(&cookie, ORIGIN).await,
            StatusCode::TOO_MANY_REQUESTS
        );
    }
    assert!(f.is_current(&valid).await);
}

#[tokio::test]
async fn outer_network_admission_still_limits_distinct_valid_logouts() {
    let f = Fixture::new(1, 10);
    for (owner, status) in [
        ("alice", StatusCode::SEE_OTHER),
        ("bob", StatusCode::TOO_MANY_REQUESTS),
    ] {
        let cookie = f.login(owner).await;
        assert_eq!(
            f.logout(&format!("cma_session={cookie}"), ORIGIN).await,
            status
        );
        assert_eq!(
            f.is_current(&cookie).await,
            status == StatusCode::TOO_MANY_REQUESTS
        );
    }
}
