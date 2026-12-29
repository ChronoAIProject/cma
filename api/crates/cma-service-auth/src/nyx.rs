//! NyxID introspection for this service's own resource and permissions. The
//! response is obtained from the configured issuer over an authenticated
//! channel; unverified JWT payloads and caller-supplied owner fields are unused.

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::http::HeaderMap;
use serde::Deserialize;

use crate::{
    bounded_text, evidence::check_access_evidence, permissions::allows_permission, Service,
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuthError {
    #[error("valid service authorization is required")]
    Unauthenticated,
    #[error("service permission is required")]
    Forbidden,
    #[error("NyxID authorization is temporarily unavailable")]
    Unavailable,
    #[error("invalid NyxID configuration")]
    Configuration,
}

impl From<crate::evidence::EvidenceRefusal> for AuthError {
    // formal: blocked — Translate a typed evidence refusal to its corresponding public error. | authority::introspection_refusal_order_and_expiry_boundaries
    fn from(refusal: crate::evidence::EvidenceRefusal) -> Self {
        match refusal {
            crate::evidence::EvidenceRefusal::Unauthenticated => Self::Unauthenticated,
            crate::evidence::EvidenceRefusal::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Principal {
    pub subject: String,
    pub permissions: Vec<String>,
    pub expires_at: u64,
    pub(crate) admin_permission: String,
}

impl Principal {
    // formal: core — Allow the requested permission or the exact service admin grant. | permissions::allows_permission
    pub fn require(&self, permission: &str) -> Result<(), AuthError> {
        if allows_permission(&self.permissions, permission, &self.admin_permission) {
            Ok(())
        } else {
            Err(AuthError::Forbidden)
        }
    }
}

#[derive(Clone)]
pub struct NyxIdAuth {
    pub(crate) http: reqwest::Client,
    pub(crate) issuer: String,
    endpoint: url::Url,
    pub(crate) resource: String,
    pub(crate) client_id: String,
    pub(crate) client_secret: Arc<str>,
    pub(crate) service: Service,
}

#[derive(Deserialize)]
struct Introspection {
    active: bool,
    sub: Option<String>,
    iss: Option<String>,
    exp: Option<u64>,
    token_type: Option<String>,
    resource: Option<Vec<String>>,
    permissions: Option<Vec<String>>,
}

impl NyxIdAuth {
    /// Issuer that must exactly match the assertion returned by introspection.
    // formal: no decision — Borrow the stored issuer without translating it.
    pub fn issuer(&self) -> &str {
        self.issuer.as_str()
    }

    pub fn new(
        issuer: &str,
        service: Service,
        client_id: &str,
        client_secret: String,
    ) -> Result<Self, AuthError> {
        let url = url::Url::parse(issuer).map_err(|_| AuthError::Configuration)?;
        let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(url.scheme() == "https" || url.scheme() == "http" && loopback)
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || !bounded_text(client_id, 256)
            || client_secret.is_empty()
            || client_secret.len() > 8192
        {
            return Err(AuthError::Configuration);
        }
        let resource = format!(
            "{}/api/v1/proxy/s/{}",
            issuer.trim_end_matches('/'),
            service.slug()
        );
        let resource_url = url::Url::parse(&resource).map_err(|_| AuthError::Configuration)?;
        // NyxID resource identifiers are its own service proxy URIs. A different
        // issuer or service cannot become an alias of this service by accident.
        if resource_url.origin() != url.origin()
            || resource_url.query().is_some()
            || resource_url.fragment().is_some()
            || !resource_url.username().is_empty()
            || resource_url.password().is_some()
            || resource_url.path() != format!("/api/v1/proxy/s/{}", service.slug())
        {
            return Err(AuthError::Configuration);
        }
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| AuthError::Configuration)?;
        Ok(Self {
            http,
            issuer: issuer.trim_end_matches('/').into(),
            endpoint: url
                .join("/oauth/introspect")
                .map_err(|_| AuthError::Configuration)?,
            resource,
            service,
            client_id: client_id.to_owned(),
            client_secret: client_secret.into(),
        })
    }

    // NyxID's existing personal tokens may have no RFC 8707 resource restriction.
    // They still require this service's explicit permission; a token restricted
    // to another service is never accepted. This preserves admitted AM Bot work.
    pub async fn authenticate(&self, headers: &HeaderMap) -> Result<Principal, AuthError> {
        let token = crate::bearer_headers::from_headers(headers, false)?;
        let mut response = self
            .http
            .post(self.endpoint.clone())
            .form(&[
                ("token", token),
                ("token_type_hint", "access_token"),
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_ref()),
            ])
            .send()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        // This HTTP status authenticates our confidential client. An invalid
        // user token is the successful inactive response, not a provider error.
        if !response.status().is_success() {
            return Err(AuthError::Unavailable);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| AuthError::Unavailable)? {
            if body.len() + chunk.len() > 65_536 {
                return Err(AuthError::Unavailable);
            }
            body.extend_from_slice(&chunk);
        }
        let observation: Introspection =
            serde_json::from_slice(&body).map_err(|_| AuthError::Unavailable)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AuthError::Unavailable)?
            .as_secs();
        self.validate(observation, now)
    }

    // formal: core — Decode introspection claims and construct the principal from accepted evidence. | evidence::check_access_evidence
    fn validate(&self, observation: Introspection, now: u64) -> Result<Principal, AuthError> {
        let (subject, permissions, expires_at) = check_access_evidence(
            observation.active,
            observation.iss.as_deref() == Some(&self.issuer),
            observation.token_type.as_deref() == Some("access"),
            observation
                .resource
                .as_ref()
                .is_none_or(|resources| resources.contains(&self.resource)),
            observation.exp,
            now,
            observation.sub.filter(|s| bounded_text(s, 512)),
            observation.permissions,
        )?;
        Ok(Principal {
            subject,
            permissions,
            admin_permission: format!("{}:admin", self.service.permission_prefix()),
            expires_at,
        })
    }
}

impl std::fmt::Debug for NyxIdAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NyxIdAuth")
            .field("issuer", &self.issuer)
            .field("resource", &self.resource)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> NyxIdAuth {
        NyxIdAuth::new(
            "https://identity.example",
            Service::EventGateway,
            "sandbox-client",
            "unused".into(),
        )
        .unwrap()
    }

    fn evidence() -> Introspection {
        Introspection {
            active: true,
            sub: Some("owner".into()),
            iss: Some("https://identity.example".into()),
            exp: Some(200),
            token_type: Some("access".into()),
            resource: Some(vec![
                "https://identity.example/api/v1/proxy/s/cma-event-gateway".into(),
            ]),
            permissions: Some(vec!["cma-eg:channels:create".into()]),
        }
    }

    #[test]
    fn unrestricted_personal_token_still_requires_service_permission() {
        let auth = auth();
        let mut claim = evidence();
        claim.resource = None;
        claim.permissions = Some(vec!["cma:admin".into(), "cma:channels:read".into()]);
        let principal = auth.validate(claim, 100).unwrap();
        assert_eq!(
            principal.require("cma-eg:channels:read"),
            Err(AuthError::Forbidden)
        );
    }

    #[test]
    fn target_expiry_type_and_complete_permissions_are_required() {
        let auth = auth();
        auth.validate(evidence(), 100)
            .unwrap()
            .require("cma-eg:channels:create")
            .unwrap();
        for field in [
            "active",
            "subject",
            "issuer",
            "expiry",
            "type",
            "resource",
            "permissions",
        ] {
            let mut claim = evidence();
            match field {
                "active" => claim.active = false,
                "subject" => claim.sub = Some(" ".into()),
                "issuer" => claim.iss = Some("https://other.example".into()),
                "expiry" => claim.exp = Some(100),
                "type" => claim.token_type = Some("refresh".into()),
                "resource" => {
                    claim.resource = Some(vec![
                        "https://identity.example/api/v1/proxy/s/cma-agent-manager".into(),
                    ])
                }
                "permissions" => claim.permissions = None,
                _ => unreachable!(),
            }
            assert!(
                auth.validate(claim, 100).is_err(),
                "accepted invalid {field}"
            );
        }
        let mut claim = evidence();
        claim.resource = Some(vec![]);
        assert!(auth.validate(claim, 100).is_err());
        let mut claim = evidence();
        claim.permissions = Some(vec!["cma-am:admin".into()]);
        assert_eq!(
            auth.validate(claim, 100)
                .unwrap()
                .require("cma-eg:channels:create"),
            Err(AuthError::Forbidden)
        );
    }
}
