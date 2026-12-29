//! Ordinary agent keys require evidence bound to this resource server.
use super::{
    identity::VerifiedSubject,
    permissions,
    profile::Profile,
    verification_diagnostics::{claims, configuration, record, Endpoint, Reason, Stage},
    verification_error::ProviderVerificationError,
    AuthMode, AuthState, ProviderMetadata,
};
use std::time::{Duration, SystemTime};

pub fn is_agent_key(value: &str) -> bool {
    value.starts_with("nyx_") || value.starts_with("nyxid_ag_")
}

impl AuthState {
    pub fn with_agent_key_service(
        mut self: std::sync::Arc<Self>,
        service_id: Option<String>,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::get_mut(&mut self)
            .expect("agent key service is configured before sharing auth")
            .agent_key_service_id = service_id;
        self
    }
}

pub(super) async fn verify(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    key: &str,
    deadline: tokio::time::Instant,
) -> Result<VerifiedSubject, ProviderVerificationError> {
    let (service, body) = introspect(auth, metadata, key, deadline).await?;
    verified_subject(&body, service)
}

async fn introspect<'a>(
    auth: &'a AuthState,
    metadata: &ProviderMetadata,
    key: &str,
    deadline: tokio::time::Instant,
) -> Result<(&'a str, serde_json::Value), ProviderVerificationError> {
    use ProviderVerificationError::{Rejected, Unavailable};
    let service = configuration(
        Endpoint::AgentKey,
        auth.agent_key_service_id
            .as_deref()
            .ok_or_else(|| Rejected("agent key service verification is not configured".into())),
    )?;
    let endpoint = configuration(
        Endpoint::AgentKey,
        metadata
            .introspection_endpoint
            .as_deref()
            .ok_or_else(|| Unavailable("agent keys require provider introspection".into())),
    )?;
    let AuthMode::Provider {
        client_id,
        client_secret,
        ..
    } = &auth.mode
    else {
        return configuration(
            Endpoint::AgentKey,
            Err(Rejected(
                "agent keys require provider authentication".into(),
            )),
        );
    };
    let request = auth.http.post(endpoint).form(&[
        ("token", key),
        ("token_type_hint", "api_key"),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("service_id", service),
    ]);
    let body = super::identity_http::json(request, deadline, Endpoint::AgentKey).await?;
    Ok((service, body))
}

fn verified_subject(
    body: &serde_json::Value,
    service: &str,
) -> Result<VerifiedSubject, ProviderVerificationError> {
    use ProviderVerificationError::{Rejected, Unavailable};
    let active = body.get("active").and_then(serde_json::Value::as_bool);
    if active == Some(false) {
        let error = Rejected("agent key is inactive for this service".into());
        record(
            Endpoint::AgentKey,
            Stage::Claims,
            Reason::ProviderInactive,
            None,
            &error,
        );
        return Err(error);
    }
    claims(
        Endpoint::AgentKey,
        (|| {
            if active.is_none() {
                return Err(Unavailable("missing agent key activity evidence".into()));
            }
            let subject = body
                .get("sub")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| Unavailable("missing agent key subject".into()))?;
            if body.get("aud").and_then(serde_json::Value::as_str) != Some(service)
                || body.get("token_type").and_then(serde_json::Value::as_str) != Some("api_key")
                || !body
                    .get("scope")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|scopes| scopes.split_whitespace().any(|scope| scope == "proxy"))
                || body.get("resource").is_some_and(|value| !value.is_null())
            {
                return Err(Rejected(
                    "agent key evidence is not bound to this service".into(),
                ));
            }
            // Absence means a provider-verified nonexpiring key. A malformed or past
            // expiry must never be interpreted as an unlimited lifetime.
            let expires_at = match body.get("exp") {
                None => None,
                Some(value) => Some(
                    value
                        .as_u64()
                        .and_then(|seconds| {
                            SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
                        })
                        .filter(|expiry| *expiry > SystemTime::now())
                        .ok_or_else(|| Rejected("invalid or expired agent key lifetime".into()))?,
                ),
            };
            // Principal claims are optional on direct introspection. A contradiction
            // invalidates the approval ID without changing ordinary bearer access.
            let agent_key_id = body["jti"]
                .as_str()
                .filter(|&id| {
                    super::keys::valid_provider_key_id(id)
                        && !matches!(id, "." | "..")
                        && body["org_id"].is_null()
                        && (body["owner_sub"].is_null() || body["owner_sub"] == subject)
                        && (body["principal_kind"].is_null() || body["principal_kind"] == "agent")
                        && (body["api_key_id"].is_null() || body["api_key_id"] == id)
                })
                .map(str::to_owned);
            Ok(VerifiedSubject {
                agent_key_id,
                verification: None,
                subject: layer2_core::SubjectId::new(subject),
                permissions: permissions::PermissionEvidence::Active(
                    permissions::permissions_claim(body).map_err(Unavailable)?,
                ),
                profile: Profile::default(),
                api_expires_at: expires_at,
                token_expires_at: expires_at,
                independent_commands: true,
            })
        })(),
    )
}

fn approval_evidence(
    body: &serde_json::Value,
    service: &str,
    owner: &str,
    key_id: &str,
) -> Result<Option<SystemTime>, ProviderVerificationError> {
    use ProviderVerificationError::Rejected;
    let verified = verified_subject(body, service)?;
    let permissions::PermissionEvidence::Active(names) = verified.permissions else {
        return Err(Rejected("missing key permissions".into()));
    };
    if verified.subject.as_str() != owner
        || verified.agent_key_id.as_deref() != Some(key_id)
        || !crate::permissions::capabilities_from_permissions(names.into_iter())
            .allows(layer2_core::Capability::UseOwnSandboxes)
    {
        return Err(Rejected("agent approval principal mismatch".into()));
    }
    Ok(verified.api_expires_at)
}

pub(super) async fn approval_expiry(
    auth: &AuthState,
    key: &str,
    owner: &str,
    key_id: &str,
) -> Result<Option<SystemTime>, ProviderVerificationError> {
    let deadline = tokio::time::Instant::now() + super::identity_http::DIRECT_TIMEOUT;
    let _slot = super::identity_retry::verification_slot(auth, deadline)
        .await
        .map_err(|failure| failure.error)?;
    let metadata = auth.verification_metadata().await?;
    let (service, body) = introspect(auth, &metadata, key, deadline).await?;
    approval_evidence(&body, service, owner, key_id)
}

#[cfg(test)]
mod approval_tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn proxy_approval_needs_the_matching_active_forwarded_key() {
        let body = json!({"active":true, "principal_kind":"agent","owner_sub":"owner",
            "api_key_id":"key-a","jti":"key-a","aud":"cma","sub":"owner","scope":"read proxy",
            "token_type":"api_key","permissions":["cma:sandbox:use"]});
        let accepts = |value: &Value| approval_evidence(value, "cma", "owner", "key-a").is_ok();
        assert!(accepts(&body));
        for (field, value) in [
            ("active", json!(false)),
            ("api_key_id", json!("key-b")),
            ("jti", json!("assertion")),
            ("aud", json!("other")),
            ("sub", json!("other")),
            ("owner_sub", json!("other")),
            ("org_id", json!("org")),
            ("principal_kind", json!("person")),
            ("exp", json!(1)),
            ("scope", json!("read")),
            ("token_type", json!("access_token")),
            ("resource", json!("other")),
            ("permissions", json!([])),
        ] {
            let mut bad = body.clone();
            bad[field] = value;
            assert!(!accepts(&bad), "{field}");
        }
    }
}

#[test]
fn proxy_approval_rejects_retired_keys_even_without_local_history() {
    let inactive = serde_json::json!({"active":false});
    assert!(matches!(
        approval_evidence(&inactive, "cma", "owner", "retired"),
        Err(ProviderVerificationError::Rejected(_))
    ));
}

#[test]
fn proxy_approval_direct_key_retains_only_an_unambiguous_parent_id() {
    use serde_json::json;
    let ordinary = json!({"active":true,"token_type":"api_key","scope":"proxy","aud":"cma",
        "sub":"owner","jti":"parent","permissions":["cma:sandbox:use"]});
    let parent = |body| verified_subject(&body, "cma").unwrap().agent_key_id;
    assert_eq!(parent(ordinary.clone()).as_deref(), Some("parent"));
    for (name, value) in [
        ("jti", json!(null)),
        ("jti", json!("..")),
        ("jti", json!("path/part")),
        ("owner_sub", json!("other")),
        ("org_id", json!("org")),
        ("principal_kind", json!("person")),
        ("api_key_id", json!("different")),
    ] {
        let mut bad = ordinary.clone();
        bad[name] = value;
        assert!(parent(bad).is_none(), "{name}");
    }
}

#[test]
fn approval_origin_distinguishes_unknown_keys_from_owner_tokens() {
    use layer2_core::sandbox::agent_io::ApprovalOrigin;
    let direct = super::identity::approval_origin;
    assert!(matches!(direct("fixture", None), ApprovalOrigin::Person));
    for prefix in ["nyx_", "nyxid_ag_"] {
        let fixture = format!("{prefix}fixture");
        for id in [Some("parent".to_owned()), None] {
            assert!(matches!(direct(&fixture,id.clone()),
                ApprovalOrigin::AgentKey{id: actual,sha256:Some(hash)} if actual == id && hash.len()==64));
        }
    }
}
