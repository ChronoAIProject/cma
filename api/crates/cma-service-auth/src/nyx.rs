//! NyxID introspection for this service's own resource and permissions. The
//! response is obtained from the configured issuer over an authenticated
//! channel; unverified JWT payloads and caller-supplied owner fields are unused.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bearer_principal_spec.rs");

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::http::HeaderMap;
use serde::Deserialize;

use crate::{
    bounded_text,
    browser_policy::{accepts_response_chunk, browser_http_success},
    evidence::{check_access_evidence, EvidenceRefusal},
    permissions::allows_permission,
    Service,
};

pub(crate) mod endpoint;

use endpoint::{accepts_client_credentials, accepts_issuer_url, accepts_resource_url, UrlFields};

#[cfg_attr(verus_keep_ghost, verus_verify)]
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures auth_refusal_rule(refusal, result)))]
pub fn auth_refusal(refusal: EvidenceRefusal) -> AuthError {
    match refusal {
        EvidenceRefusal::Unauthenticated => AuthError::Unauthenticated,
        EvidenceRefusal::Unavailable => AuthError::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct Principal {
    pub subject: String,
    pub permissions: Vec<String>,
    pub expires_at: u64,
    pub(crate) admin_permission: String,
}

impl Principal {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bearer_requirement(self, permission, result)))]
    pub fn require(&self, permission: &str) -> Result<(), AuthError> {
        if allows_permission(&self.permissions, permission, &self.admin_permission) {
            Ok(())
        } else {
            Err(AuthError::Forbidden)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub struct NyxPublicIdentity {
    pub issuer: String,
    pub resource: String,
}

impl NyxPublicIdentity {
    /// Rule — The diagnostic view borrows the exact issuer and resource.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyx_public_debug_rule(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn debug_fields(&self) -> (&str, &str) {
        (&self.issuer, &self.resource)
    }
}

#[derive(Clone)]
pub struct NyxIdAuth {
    pub(crate) http: reqwest::Client,
    pub(crate) public_identity: NyxPublicIdentity,
    endpoint: url::Url,
    pub(crate) client_id: String,
    pub(crate) client_secret: Arc<str>,
    pub(crate) service: Service,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Introspection {
    pub active: bool,
    pub sub: Option<String>,
    pub iss: Option<String>,
    pub exp: Option<u64>,
    pub token_type: Option<String>,
    pub resource: Option<Vec<String>>,
    pub permissions: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct IntrospectionWire {
    active: bool,
    sub: Option<String>,
    iss: Option<String>,
    exp: Option<u64>,
    token_type: Option<String>,
    resource: Option<Vec<String>>,
    permissions: Option<Vec<String>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bearer_introspection_rule(issuer, resource, service, &observation, now, result)))]
pub fn validate_introspection(
    issuer: &str,
    resource: &str,
    service: Service,
    observation: Introspection,
    now: u64,
) -> Result<Principal, AuthError> {
    let issuer_matches = matches!(&observation.iss, Some(value) if value.as_str() == issuer);
    let is_access = matches!(&observation.token_type, Some(value) if value.as_str() == "access");
    let resource_matches = match &observation.resource {
        Some(resources) => allows_permission(resources, resource, resource),
        None => true,
    };
    let subject = match observation.sub {
        Some(subject) if bounded_text(subject.as_str(), 512) => Some(subject),
        _ => None,
    };
    let evidence = check_access_evidence(
        observation.active,
        issuer_matches,
        is_access,
        resource_matches,
        observation.exp,
        now,
        subject,
        observation.permissions,
    );
    match evidence {
        Err(refusal) => Err(auth_refusal(refusal)),
        Ok((subject, permissions, expires_at)) => Ok(Principal {
            subject,
            permissions,
            admin_permission: match service {
                Service::EventGateway => "cma-eg:admin".to_owned(),
            },
            expires_at,
        }),
    }
}

impl NyxIdAuth {
    /// Issuer that must exactly match the assertion returned by introspection.
    // formal: core — Return the exact issuer borrowed by the public endpoint view. | nyx::NyxPublicIdentity::debug_fields
    pub fn issuer(&self) -> &str {
        self.public_identity.debug_fields().0
    }

    // formal: core — Pass parsed issuer and resource URL parts and the configured credentials to the endpoint rules. | HTTP boundary | URL parsing and client construction are library effects. | nyx::endpoint::accepts_issuer_url
    pub fn new(
        issuer: &str,
        service: Service,
        client_id: &str,
        client_secret: String,
    ) -> Result<Self, AuthError> {
        let url = url::Url::parse(issuer).map_err(|_| AuthError::Configuration)?;
        let issuer_fields = UrlFields {
            username: url.username(),
            password: url.password(),
            query: url.query(),
            fragment: url.fragment(),
            path: url.path(),
        };
        if !accepts_issuer_url(url.scheme(), url.host_str(), &issuer_fields)
            || !accepts_client_credentials(client_id, client_secret.len())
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
        // An admitted HTTP(S) issuer has a tuple origin. Its canonical
        // serialization preserves the scheme, host and effective port.
        let resource_fields = UrlFields {
            username: resource_url.username(),
            password: resource_url.password(),
            query: resource_url.query(),
            fragment: resource_url.fragment(),
            path: resource_url.path(),
        };
        if !accepts_resource_url(
            &resource_url.origin().ascii_serialization(),
            &url.origin().ascii_serialization(),
            &format!("/api/v1/proxy/s/{}", service.slug()),
            &resource_fields,
        ) {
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
            public_identity: NyxPublicIdentity {
                issuer: issuer.trim_end_matches('/').into(),
                resource,
            },
            endpoint: url
                .join("/oauth/introspect")
                .map_err(|_| AuthError::Configuration)?,
            service,
            client_id: client_id.to_owned(),
            client_secret: client_secret.into(),
        })
    }

    // NyxID's existing personal tokens may have no RFC 8707 resource restriction.
    // They still require this service's explicit permission; a token restricted
    // to another service is never accepted. This preserves admitted AM Bot work.
    // formal: core — Read bounded issuer JSON and validate it against the configured service and observed clock. | HTTP boundary | The issuer response and time are external observations. | nyx::validate_introspection
    pub async fn authenticate(&self, headers: &HeaderMap) -> Result<Principal, AuthError> {
        let token = crate::bearer_headers::from_headers(headers, false)?;
        let response = self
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
        let IntrospectionWire {
            active,
            sub,
            iss,
            exp,
            token_type,
            resource,
            permissions,
        } = read_response(response).await?;
        let observation = Introspection {
            active,
            sub,
            iss,
            exp,
            token_type,
            resource,
            permissions,
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AuthError::Unavailable)?
            .as_secs();
        self.validate(observation, now)
    }

    // formal: core — Project the configured issuer, resource and service out of the HTTP verifier. | nyx::validate_introspection
    fn validate(&self, observation: Introspection, now: u64) -> Result<Principal, AuthError> {
        validate_introspection(
            self.issuer(),
            &self.public_identity.resource,
            self.service,
            observation,
            now,
        )
    }
}

// formal: core — Check the status and each chunk before decoding the response body. | HTTP boundary | Reqwest supplies the numeric status and chunk lengths. Serde supplies the decoded value or its error. | browser_policy::accepts_response_chunk
pub(crate) async fn read_response<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T, AuthError> {
    if !browser_http_success(response.status().as_u16()) {
        return Err(AuthError::Unavailable);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| AuthError::Unavailable)? {
        if !accepts_response_chunk(bytes.len(), chunk.len()) {
            return Err(AuthError::Unavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| AuthError::Unavailable)
}

impl std::fmt::Debug for NyxIdAuth {
    // formal: core — Render the exact public issuer and resource fields. | Debug formatting | The formatter receives only the proved public view. | nyx::NyxPublicIdentity::debug_fields
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (issuer, resource) = self.public_identity.debug_fields();
        f.debug_struct("NyxIdAuth")
            .field("issuer", &issuer)
            .field("resource", &resource)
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
