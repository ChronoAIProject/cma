//! Exact deployment-owned browser origins during a canonical domain migration.
use super::{AuthMode, AuthState};
use axum::http::{header, HeaderMap, HeaderValue, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use std::sync::Arc;

impl AuthState {
    pub fn approval_review_origin(&self) -> &str {
        &self.nyxid_public_url
    }

    pub(super) fn model_credits_management_url(&self) -> Option<reqwest::Url> {
        let origin = reqwest::Url::parse(&self.nyxid_public_url).ok()?;
        if origin.scheme() != "https"
            || origin.path() != "/"
            || origin.origin().ascii_serialization() != self.nyxid_public_url.trim_end_matches('/')
        {
            return None;
        }
        origin.join("/billing").ok()
    }

    pub fn with_browser_origins(mut self: Arc<Self>, origins: &[HeaderValue]) -> Arc<Self> {
        let state = Arc::get_mut(&mut self).expect("configure before sharing");
        for origin in origins {
            let origin = origin
                .to_str()
                .expect("validated browser origin")
                .to_owned();
            if !state.browser_origins.contains(&origin) {
                state.browser_origins.push(origin);
            }
        }
        self
    }

    // formal: core — Read the Origin header as text and identify any second value. | rules::browser_origin_is_allowed
    pub(super) fn permits_browser_origin(&self, headers: &HeaderMap) -> bool {
        let mut values = headers.get_all(header::ORIGIN).iter();
        let origin = values.next().and_then(|value| value.to_str().ok());
        crate::rules::browser_origin_is_allowed(
            origin,
            values.next().is_some(),
            &self.browser_origins,
        )
    }

    /// Move login entry navigation before issuing a host-only PKCE cookie.
    /// Callbacks and credential-bearing API requests never use this redirect.
    pub(super) fn canonical_login_redirect(
        &self,
        headers: &HeaderMap,
        uri: &Uri,
    ) -> Option<Response> {
        let AuthMode::Provider { public_url, .. } = &self.mode else {
            return None;
        };
        let canonical = reqwest::Url::parse(public_url).ok()?;
        let incoming = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .or_else(|| uri.authority().map(|value| value.as_str()))?;
        if incoming == &canonical[url::Position::BeforeHost..url::Position::AfterPort] {
            return None;
        }
        let path = uri.path_and_query()?.as_str();
        Some(
            Redirect::temporary(&format!("{}{path}", public_url.trim_end_matches('/')))
                .into_response(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::persistence::MemoryAuthStore;
    use axum::{body::Body, http::Request};
    use layer1_public::AuthenticatedSubject;
    use layer2_core::{
        account_deletion::OwnerSessionAuthority, Authorization, Capability, SubjectId,
    };
    use tower::ServiceExt;
    fn auth() -> Arc<AuthState> {
        AuthState::in_memory(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: "https://identity.example".into(),
                client_id: "client".into(),
                client_secret: "fixture-client-secret".into(),
                public_url: "https://new.example".into(),
            },
            None,
        )
        .with_browser_origins(&[HeaderValue::from_static("https://old.example")])
    }

    #[tokio::test]
    async fn personal_sessions_get_only_the_configured_https_billing_page() {
        for (origin, authority, usable, expected) in [
            ("https://identity.example.test", Some("caller"), true, true),
            ("https://identity.example.test", Some("other"), true, false),
            ("https://identity.example.test", None, true, false),
            (
                "https://identity.example.test",
                Some("caller"),
                false,
                false,
            ),
            ("http://identity.example.test", Some("caller"), true, false),
            (
                "https://user@identity.example.test",
                Some("caller"),
                true,
                false,
            ),
            (
                "https://identity.example.test/redirect",
                Some("caller"),
                true,
                false,
            ),
            (
                "https://identity.example.test/?next=elsewhere",
                Some("caller"),
                true,
                false,
            ),
        ] {
            let state = AuthState::with_store_and_nyxid_public_url(
                crate::http_projection_fixture::PROJECTION,
                AuthMode::Provider {
                    base_url: "https://authority.example.test".into(),
                    client_id: "fixture-client".into(),
                    client_secret: "fixture-client-secret".into(),
                    public_url: "https://cma.example.test".into(),
                },
                None,
                Arc::new(MemoryAuthStore::default()),
                Some(origin.into()),
            );
            let mut request = Request::get("/auth/session").body(Body::empty()).unwrap();
            request
                .extensions_mut()
                .insert(AuthenticatedSubject(SubjectId::new("caller")));
            if usable {
                request
                    .extensions_mut()
                    .insert(Authorization::new([Capability::UseOwnSandboxes]));
            }
            if let Some(authority) = authority {
                request
                    .extensions_mut()
                    .insert(OwnerSessionAuthority::verified_personal(SubjectId::new(
                        authority,
                    )));
            }
            let response = crate::auth::router(state).oneshot(request).await.unwrap();
            assert_eq!(response.status(), axum::http::StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 4_096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                body.get("model_credits_management_url")
                    .and_then(serde_json::Value::as_str),
                expected.then_some("https://identity.example.test/billing"),
                "{origin} {authority:?} {usable}",
            );
        }
    }
    #[test]
    fn browser_aliases_are_exact_and_never_allow_duplicate_origins() {
        let auth = auth();
        let mut headers = HeaderMap::new();
        assert!(!auth.permits_browser_origin(&headers));
        for origin in [
            "null",
            "https://foreign.example",
            "https://old.example.evil",
            "https://old.example/",
        ] {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            assert!(!auth.permits_browser_origin(&headers));
        }
        for origin in ["https://new.example", "https://old.example"] {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            assert!(auth.permits_browser_origin(&headers));
        }
        headers.append(
            header::ORIGIN,
            HeaderValue::from_static("https://new.example"),
        );
        assert!(!auth.permits_browser_origin(&headers));
    }
    #[test]
    fn canonical_login_navigation_preserves_return_path_without_issuing_a_cookie() {
        let auth = auth();
        let mut headers = HeaderMap::new();
        let uri: Uri = "/auth/login?return_to=%2Fagents%2Fexample".parse().unwrap();
        headers.insert(header::HOST, HeaderValue::from_static("old.example"));
        let response = auth.canonical_login_redirect(&headers, &uri).unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::TEMPORARY_REDIRECT
        );
        assert_eq!(
            response.headers()[header::LOCATION],
            "https://new.example/auth/login?return_to=%2Fagents%2Fexample"
        );
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        headers.insert(header::HOST, HeaderValue::from_static("new.example"));
        assert!(auth.canonical_login_redirect(&headers, &uri).is_none());
    }
}
