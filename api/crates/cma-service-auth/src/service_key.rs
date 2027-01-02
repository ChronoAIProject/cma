//! Ordinary personal keys have a different introspection contract from OAuth.
//! This verifies identity only; a service must separately exclude worker keys.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_key_principal_spec.rs");

use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::HeaderMap;
use serde_json::Value;

use crate::evidence::{check_key_evidence, proxy_scope_present, KeyClaims, KeyIdentity};
use crate::nyx::auth_refusal;
use crate::{bounded_text, permissions::allows_permission, AuthError, NyxIdAuth};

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

    // formal: core — Decode key claims and construct the principal from accepted evidence. | evidence::check_key_evidence
    fn validate(&self, evidence: &Value, now: u64) -> Result<ServiceKeyPrincipal, AuthError> {
        let text = |field| {
            evidence
                .get(field)
                .and_then(Value::as_str)
                .filter(|value| bounded_text(value, 512))
        };
        let claims = KeyClaims {
            active: evidence.get("active").and_then(Value::as_bool),
            identity: KeyIdentity {
                issuer: evidence.get("iss").and_then(Value::as_str),
                audience: evidence.get("aud").and_then(Value::as_str),
                token_type: evidence.get("token_type").and_then(Value::as_str),
                proxy_scope: evidence
                    .get("scope")
                    .and_then(Value::as_str)
                    .is_some_and(|scope| {
                        let scopes: Vec<_> = scope.split_whitespace().collect();
                        proxy_scope_present(&scopes)
                    }),
                has_resource: evidence
                    .get("resource")
                    .is_some_and(|value| !value.is_null()),
            },
            subject: text("sub"),
            key_id: text("jti"),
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
        let (subject, key_id, issued_at, expires_at, permissions) = check_key_evidence(
            claims,
            &self.identity.issuer,
            &self.service_id,
            now,
            permissions,
        )
        .map_err(auth_refusal)?;
        Ok(ServiceKeyPrincipal {
            subject: subject.to_owned(),
            permissions,
            issued_at,
            key_id: key_id.to_owned(),
            expires_at,
            admin_permission: format!("{}:admin", self.identity.service.permission_prefix()),
        })
    }
}

#[cfg(test)]
#[path = "service_key_tests.rs"]
mod tests;
