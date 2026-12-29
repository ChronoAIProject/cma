//! Ordinary personal keys have a different introspection contract from OAuth.
//! This verifies identity only; a service must separately exclude worker keys.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_key_principal_spec.rs");

use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::HeaderMap;
use serde_json::Value;

use crate::evidence::{check_key_evidence, is_proxy_scope, KeyClaims, KeyIdentity};
use crate::nyx::auth_refusal;
use crate::{bounded_text, permissions::allows_permission, AuthError, NyxIdAuth, Service};

pub(crate) mod prefix;
pub(crate) mod service_id;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_key_token_classification(token, result)))]
pub fn is_service_key(token: &str) -> bool {
    prefix::has_key_prefix(token.as_bytes())
}

#[derive(Clone, Debug)]
pub struct ServiceKeyAuth {
    identity: NyxIdAuth,
    service_id: String,
}

/// No fabricated expiry: NyxID may explicitly verify a nonexpiring key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug)]
pub struct ServiceKeyPrincipal {
    pub subject: String,
    pub permissions: Vec<String>,
    pub issued_at: u64,
    pub key_id: String,
    pub expires_at: Option<u64>,
    admin_permission: String,
}

impl ServiceKeyPrincipal {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_key_requirement(self, permission, result)))]
    pub fn require(&self, permission: &str) -> Result<(), AuthError> {
        if allows_permission(&self.permissions, permission, &self.admin_permission) {
            Ok(())
        } else {
            Err(AuthError::Forbidden)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_key_principal_rule(issuer, audience, service, &claims, now, permissions, result)))]
pub fn validate_key_claims(
    issuer: &str,
    audience: &str,
    service: Service,
    claims: KeyClaims<'_>,
    now: u64,
    permissions: Option<Vec<String>>,
) -> Result<ServiceKeyPrincipal, AuthError> {
    let subject = match claims.subject {
        Some(subject) if bounded_text(subject, 512) => Some(subject),
        _ => None,
    };
    let key_id = match claims.key_id {
        Some(key_id) if bounded_text(key_id, 512) => Some(key_id),
        _ => None,
    };
    let checked = KeyClaims {
        active: claims.active,
        identity: claims.identity,
        subject,
        key_id,
        issued_at: claims.issued_at,
        expires_at: claims.expires_at,
    };
    let evidence = check_key_evidence(checked, issuer, audience, now, permissions);
    match evidence {
        Err(refusal) => Err(auth_refusal(refusal)),
        Ok((subject, key_id, issued_at, expires_at, permissions)) => Ok(ServiceKeyPrincipal {
            subject: subject.to_owned(),
            permissions,
            issued_at,
            key_id: key_id.to_owned(),
            expires_at,
            admin_permission: match service {
                Service::EventGateway => "cma-eg:admin".to_owned(),
            },
        }),
    }
}

impl ServiceKeyAuth {
    // formal: core — Accept only lowercase, hyphenated, non-nil service UUIDs. | service_key::service_id::valid_service_id
    pub fn new(identity: NyxIdAuth, service_id: &str) -> Result<Self, AuthError> {
        if !service_id::valid_service_id(service_id.as_bytes()) {
            return Err(AuthError::Configuration);
        }
        Ok(Self {
            identity,
            service_id: service_id.into(),
        })
    }

    pub async fn authenticate(
        &self,
        headers: &HeaderMap,
    ) -> Result<ServiceKeyPrincipal, AuthError> {
        let token = crate::bearer_headers::from_headers(headers, true)?;
        let mut response = self
            .identity
            .http
            .post(format!("{}/oauth/introspect", self.identity.issuer))
            .form(&[
                ("token", token),
                ("token_type_hint", "api_key"),
                ("service_id", self.service_id.as_str()),
                ("client_id", self.identity.client_id.as_str()),
                ("client_secret", self.identity.client_secret.as_ref()),
            ])
            .send()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        // HTTP rejection is a resource-server/client failure. Revoked user
        // credentials arrive as successful introspection with active=false.
        if !response.status().is_success() {
            return Err(AuthError::Unavailable);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| AuthError::Unavailable)? {
            if bytes.len() + chunk.len() > 65_536 {
                return Err(AuthError::Unavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        let evidence = serde_json::from_slice(&bytes).map_err(|_| AuthError::Unavailable)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AuthError::Unavailable)?
            .as_secs();
        self.validate(&evidence, now)
    }

    // formal: core — Decode key claims and construct the principal from accepted evidence. | service_key::validate_key_claims
    fn validate(&self, evidence: &Value, now: u64) -> Result<ServiceKeyPrincipal, AuthError> {
        let claims = KeyClaims {
            active: evidence.get("active").and_then(Value::as_bool),
            identity: KeyIdentity {
                issuer: evidence.get("iss").and_then(Value::as_str),
                audience: evidence.get("aud").and_then(Value::as_str),
                token_type: evidence.get("token_type").and_then(Value::as_str),
                proxy_scope: evidence
                    .get("scope")
                    .and_then(Value::as_str)
                    .is_some_and(|scope| scope.split_whitespace().any(is_proxy_scope)),
                has_resource: evidence
                    .get("resource")
                    .is_some_and(|value| !value.is_null()),
            },
            subject: evidence.get("sub").and_then(Value::as_str),
            key_id: evidence.get("jti").and_then(Value::as_str),
            issued_at: evidence.get("iat").and_then(Value::as_u64),
            expires_at: evidence.get("exp").map(Value::as_u64),
        };
        let permissions = evidence
            .get("permissions")
            .and_then(Value::as_array)
            .filter(|values| values.len() <= 512)
            .and_then(|values| {
                values
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .filter(|value| bounded_text(value, 256))
                            .map(str::to_owned)
                    })
                    .collect()
            });
        crate::service_key::validate_key_claims(
            self.identity.issuer.as_str(),
            self.service_id.as_str(),
            self.identity.service,
            claims,
            now,
            permissions,
        )
    }
}

#[cfg(test)]
#[path = "service_key_tests.rs"]
mod tests;
