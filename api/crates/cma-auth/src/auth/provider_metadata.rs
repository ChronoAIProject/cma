//! Provider discovery and internal back-channel transport origin resolution.

use super::{
    rebase, verification_error::ProviderVerificationError as Error, AuthMode, AuthState,
    ProviderMetadata,
};

const INTERNAL_BASE_URL_ENV: &str = "CHRONO_NYXID_INTERNAL_BASE_URL";

/// Read an optional in-cluster transport origin for server-to-server provider calls.
///
/// Unset, empty, or invalid values fail safely to `None` so callers keep using
/// the configured `AuthMode::Provider::base_url`.
pub(super) fn internal_base_url_from_env() -> Option<String> {
    let raw = std::env::var(INTERNAL_BASE_URL_ENV).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = parse_internal_base_url(trimmed);
    if parsed.is_none() {
        tracing::warn!(
            env = INTERNAL_BASE_URL_ENV,
            "ignoring invalid internal identity base URL; using configured provider base URL"
        );
    }
    parsed
}

fn parse_internal_base_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let url = reqwest::Url::parse(trimmed).ok()?;
    let valid_scheme = matches!(url.scheme(), "http" | "https");
    let valid_path = url.path().is_empty() || url.path() == "/";
    if !valid_scheme
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || !valid_path
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url.as_str().trim_end_matches('/').to_owned())
}

fn rewrite_origin_prefix(endpoint: &str, base_url: &str, internal_base_url: &str) -> String {
    let prefix = base_url.trim_end_matches('/');
    if prefix.is_empty() {
        return endpoint.to_owned();
    }
    let Some(rest) = endpoint.strip_prefix(prefix) else {
        return endpoint.to_owned();
    };
    if rest.is_empty() || rest.starts_with('/') {
        format!("{internal_base_url}{rest}")
    } else {
        endpoint.to_owned()
    }
}

impl AuthState {
    /// Rewrite an outbound server-to-server provider URL onto the optional
    /// internal origin when its origin prefix matches `AuthMode::Provider::base_url`.
    ///
    /// Canonical `base_url`, OIDC issuer/metadata, and foreign origins are never altered.
    pub(super) fn transport_url(&self, endpoint: &str) -> String {
        let Some(internal) = self.internal_base_url.as_deref() else {
            return endpoint.to_owned();
        };
        let AuthMode::Provider { base_url, .. } = &self.mode else {
            return endpoint.to_owned();
        };
        rewrite_origin_prefix(endpoint, base_url, internal)
    }

    #[cfg(test)]
    pub(super) fn with_internal_base_url(
        mut self: std::sync::Arc<Self>,
        url: Option<&str>,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::get_mut(&mut self)
            .expect("auth configured before sharing")
            .internal_base_url = url.and_then(parse_internal_base_url);
        self
    }

    pub async fn metadata(&self) -> Result<ProviderMetadata, String> {
        self.verification_metadata()
            .await
            .map_err(|error| error.to_string())
    }

    pub(super) async fn verification_metadata(&self) -> Result<ProviderMetadata, Error> {
        self.verification_metadata_until(
            tokio::time::Instant::now() + super::identity_http::DIRECT_TIMEOUT,
        )
        .await
    }

    pub(super) async fn verification_metadata_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> Result<ProviderMetadata, Error> {
        if let Ok(cached) = self.metadata.try_read() {
            if let Some(metadata) = cached.as_ref() {
                return Ok(metadata.clone());
            }
        }
        // Only the first cold caller fetches the issuer document. Each waiter
        // keeps its own deadline and retries initialization after an error.
        let mut cached = tokio::time::timeout_at(deadline, self.metadata.write())
            .await
            .map_err(|_| Error::Transient("timeout"))?;
        if let Some(metadata) = cached.as_ref() {
            return Ok(metadata.clone());
        }
        let AuthMode::Provider { base_url, .. } = &self.mode else {
            return super::verification_diagnostics::configuration(
                super::verification_diagnostics::Endpoint::Discovery,
                Err(Error::Unavailable(
                    "no identity provider is configured".into(),
                )),
            );
        };
        let discovery_url = format!(
            "{}/.well-known/openid-configuration",
            base_url.trim_end_matches('/')
        );
        let transport_url = self.transport_url(&discovery_url);
        let body = super::identity_http::json(
            self.http.get(&transport_url),
            deadline,
            super::verification_diagnostics::Endpoint::Discovery,
        )
        .await?;
        let parsed = (|| {
            let mut metadata: ProviderMetadata = serde_json::from_value(body)
                .map_err(|_| Error::Unavailable("invalid identity provider metadata".into()))?;
            metadata.token_endpoint =
                rebase(&metadata.token_endpoint, base_url).map_err(Error::Unavailable)?;
            metadata.userinfo_endpoint = metadata
                .userinfo_endpoint
                .as_deref()
                .map(|endpoint| rebase(endpoint, base_url))
                .transpose()
                .map_err(Error::Unavailable)?;
            metadata.introspection_endpoint = metadata
                .introspection_endpoint
                .as_deref()
                .map(|endpoint| rebase(endpoint, base_url))
                .transpose()
                .map_err(Error::Unavailable)?;
            Ok(metadata)
        })();
        let metadata = super::verification_diagnostics::claims(
            super::verification_diagnostics::Endpoint::Discovery,
            parsed,
        )?;
        *cached = Some(metadata.clone());
        Ok(metadata)
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        routing::{get, post},
        Json, Router,
    };
    use serde_json::json;

    use super::*;

    fn provider_auth(base_url: &str, internal: Option<&str>) -> std::sync::Arc<AuthState> {
        AuthState::in_memory(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: base_url.into(),
                client_id: "cma-test".into(),
                client_secret: "synthetic-client-value".into(),
                public_url: "https://cma.example".into(),
            },
            None,
        )
        .with_internal_base_url(internal)
    }

    #[test]
    fn parse_internal_base_url_accepts_origin_only_and_trims_trailing_slash() {
        assert_eq!(
            parse_internal_base_url("http://identity.internal:3001"),
            Some("http://identity.internal:3001".into())
        );
        assert_eq!(
            parse_internal_base_url("  https://identity.internal:8443/  "),
            Some("https://identity.internal:8443".into())
        );
        for invalid in [
            "",
            "   ",
            "ftp://identity.internal:3001",
            "http://identity.internal:3001/oauth",
            "http://identity.internal:3001//",
            "http://identity.internal:3001?a=1",
            "http://identity.internal:3001?",
            "http://identity.internal:3001#frag",
            "http://identity.internal:3001#",
            "http://user@identity.internal:3001",
            "http://user:pass@identity.internal:3001",
            "not-a-url",
        ] {
            assert_eq!(
                parse_internal_base_url(invalid),
                None,
                "must reject invalid internal base URL `{invalid}`"
            );
        }
    }

    #[test]
    fn transport_url_rewrites_matching_origin_and_preserves_foreign_origins() {
        let auth = provider_auth(
            "https://identity.example/",
            Some("http://identity.internal:3001/"),
        );
        assert_eq!(
            auth.transport_url("https://identity.example/oauth/introspect"),
            "http://identity.internal:3001/oauth/introspect"
        );
        assert_eq!(
            auth.transport_url("https://identity.example/oauth/userinfo?scope=profile"),
            "http://identity.internal:3001/oauth/userinfo?scope=profile"
        );
        assert_eq!(
            auth.transport_url("https://identity.example"),
            "http://identity.internal:3001"
        );
        for foreign in [
            "https://other.example/oauth/introspect",
            "https://identity.example.evil.invalid/oauth/introspect",
            "https://identity.example:8443/oauth/introspect",
            "https://identity.example@evil.invalid/oauth/introspect",
            "http://identity.example/oauth/introspect",
        ] {
            assert_eq!(
                auth.transport_url(foreign),
                foreign,
                "must not rewrite foreign origin `{foreign}`"
            );
        }

        let unchanged = provider_auth("https://identity.example", None);
        assert_eq!(
            unchanged.transport_url("https://identity.example/oauth/introspect"),
            "https://identity.example/oauth/introspect"
        );
    }

    #[tokio::test]
    async fn discovery_and_introspection_route_through_internal_origin_while_keeping_canonical_metadata(
    ) {
        let app = Router::new()
            .route(
                "/.well-known/openid-configuration",
                get(|| async {
                    Json(json!({
                        "authorization_endpoint": "https://identity.example/oauth/authorize",
                        "token_endpoint": "https://identity.example/oauth/token",
                        "userinfo_endpoint": "https://identity.example/oauth/userinfo",
                        "introspection_endpoint": "https://identity.example/oauth/introspect"
                    }))
                }),
            )
            .route(
                "/oauth/introspect",
                post(|| async {
                    Json(json!({
                        "active": true,
                        "sub": "acct:alice",
                        "permissions": ["cma:sandbox:read"],
                        "token_type": "access",
                        "exp": 4_102_444_800_u64
                    }))
                }),
            )
            .route(
                "/oauth/userinfo",
                get(|| async {
                    Json(json!({
                        "sub": "acct:alice",
                        "name": "Alice"
                    }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let internal = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let auth = provider_auth("https://identity.example", Some(&internal));
        let metadata = auth.verification_metadata().await.unwrap();
        assert_eq!(
            metadata.introspection_endpoint.as_deref(),
            Some("https://identity.example/oauth/introspect")
        );
        assert_eq!(
            metadata.userinfo_endpoint.as_deref(),
            Some("https://identity.example/oauth/userinfo")
        );

        let verified = super::super::identity::verify_subject(&auth, &metadata, "synthetic-bearer")
            .await
            .unwrap();
        assert_eq!(verified.subject.as_str(), "acct:alice");
        assert_eq!(verified.profile.display_name.as_deref(), Some("Alice"));
        server.abort();
    }
}
