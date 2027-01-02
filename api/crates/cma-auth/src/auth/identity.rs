//! Provider verification for credentials CMA did not issue.

use layer2_core::{sandbox::agent_io::ApprovalOrigin, StoreError};

pub(super) fn approval_origin(token: &str, id: Option<String>) -> ApprovalOrigin {
    if super::agent_keys::is_agent_key(token) {
        ApprovalOrigin::AgentKey {
            id,
            sha256: Some(key_digest(token)),
        }
    } else {
        ApprovalOrigin::Person
    }
}

pub(super) fn key_digest(token: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

use super::bearer_authorization::BearerUse;
use super::verification_diagnostics::{claims, configuration, Endpoint};
use super::verification_error::ProviderVerificationError;
use super::{
    identity_flight::TokenEpoch, permissions, profile::Profile, AuthState, ProviderMetadata,
    RequestAuth,
};

impl RequestAuth {
    /// Only direct service introspection proves a personal key here. Neither
    /// a forwarded identity nor a binding supplies independent account access.
    // formal: core — Read the credential source, key fields and binding from RequestAuth. | account_access_rules::account_key_identity
    pub(super) fn account_key(&self) -> Option<(&str, Option<std::time::SystemTime>)> {
        use layer2_core::resource_access::CredentialSource;
        let independent_expiry = match self.credential_source {
            CredentialSource::Independent { expires_at } => Some(expires_at),
            _ => None,
        };
        let (id, digest) = match &self.approval_origin {
            ApprovalOrigin::AgentKey { id, sha256 } => (id.as_deref(), sha256.is_some()),
            ApprovalOrigin::Person => (None, false),
        };
        crate::account_access_rules::account_key_identity(
            independent_expiry,
            self.binding.is_some(),
            id,
            digest,
        )
    }
}

pub struct VerifiedSubject {
    /// Parent ID from unambiguous personal CMA agent key introspection.
    pub(super) agent_key_id: Option<String>,
    pub subject: layer2_core::SubjectId,
    pub(super) permissions: permissions::PermissionEvidence,
    pub profile: Profile,
    pub independent_commands: bool,
    pub api_expires_at: Option<std::time::SystemTime>,
    pub token_expires_at: Option<std::time::SystemTime>,
    pub(super) verification: Option<super::identity_lifetime::VerificationLifetime>,
}

pub(super) fn verification_failure(stage: &'static str, reason: &'static str, status: Option<u16>) {
    tracing::warn!(
        stage,
        reason,
        status,
        "identity provider verification failed"
    );
}

pub async fn request_for_bearer(
    auth: &AuthState,
    token: String,
) -> Result<Option<RequestAuth>, StoreError> {
    request_for_bearer_use(auth, token, BearerUse::Request).await
}

pub(super) async fn request_for_bearer_use(
    auth: &AuthState,
    token: String,
    usage: BearerUse,
) -> Result<Option<RequestAuth>, StoreError> {
    request_for_routed_bearer(auth, token, usage, None).await
}

// formal: blocked — Verify the bearer before passing active evidence to routed access. | async, HTTP | Decided by access_request::request_step. | auth::person_access::tests::request_order_tests::an_offer_cannot_turn_an_inactive_or_rejected_bearer_into_an_exchange
pub(super) async fn request_for_routed_bearer(
    auth: &AuthState,
    token: String,
    usage: BearerUse,
    access: Option<&mut super::person_access::AccessCall>,
) -> Result<Option<RequestAuth>, StoreError> {
    let verification = super::bearer_authorization::verify_request(auth, &token, usage).await;
    use crate::access_request::{request_step, RequestEvent, RequestStep, Verification};
    let evidence = match &verification {
        Ok(verified) => match &verified.permissions {
            permissions::PermissionEvidence::Active(_) => Verification::Active,
            permissions::PermissionEvidence::Inactive => Verification::Rejected,
        },
        Err(ProviderVerificationError::Rejected(error)) => {
            tracing::debug!(error = %error, "bearer credential was not accepted");
            Verification::Rejected
        }
        Err(ProviderVerificationError::Unavailable(_)) => Verification::Unavailable,
        Err(
            ProviderVerificationError::Transient(_)
            | ProviderVerificationError::RateLimited(_)
            | ProviderVerificationError::Incomplete { .. },
        ) => Verification::Retryable,
    };
    match (request_step(RequestEvent::Verified(evidence)), verification) {
        (RequestStep::Proceed, Ok(verified)) => {
            let permissions::PermissionEvidence::Active(permission_names) = &verified.permissions
            else {
                return Err(super::identity_retry::unavailable());
            };
            let request = RequestAuth {
                binding: None,
                credential_source: layer2_core::resource_access::CredentialSource::Independent {
                    expires_at: verified.api_expires_at,
                },
                subject: verified.subject.clone(),
                authorization: crate::permissions::capabilities_from_permissions(
                    permission_names.iter().cloned(),
                ),
                profile: verified.profile.clone(),
                approval_origin: approval_origin(&token, verified.agent_key_id.clone()),
                delegated_credential: Some(token),
                asserted_person: false,
            };
            if let Some(access) = access {
                access.bearer(auth, &request, &verified.subject).await?;
            }
            Ok(Some(request))
        }
        (RequestStep::Skip, _) => Ok(None),
        (RequestStep::RetryVerification, Err(error)) => {
            error.record_unavailable();
            Err(super::identity_retry::unavailable())
        }
        (RequestStep::Unavailable, Err(error)) => {
            error.record_unavailable();
            Err(StoreError::Unavailable(
                "bearer authorization could not be verified".into(),
            ))
        }
        _ => Err(super::identity_retry::unavailable()),
    }
}

pub async fn resolve_subject(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    access_token: &str,
) -> Result<(layer2_core::SubjectId, Vec<String>, Profile), String> {
    // Login callbacks run both identity reads. Charge them to the same
    // verification budget while keeping the callback's original deadline.
    let deadline = tokio::time::Instant::now() + super::identity_http::DIRECT_TIMEOUT;
    let _slot = super::identity_retry::verification_slot(auth, deadline)
        .await
        .map_err(|failure| failure.error.to_string())?;
    let verified = verify_subject_expected(
        auth,
        metadata,
        access_token,
        None,
        deadline,
        true,
        &TokenEpoch::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    match verified.permissions {
        permissions::PermissionEvidence::Active(permissions) => {
            Ok((verified.subject, permissions, verified.profile))
        }
        permissions::PermissionEvidence::Inactive => {
            Err("provider reports the access token is inactive".into())
        }
    }
}

pub async fn verify_subject(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    access_token: &str,
) -> Result<VerifiedSubject, ProviderVerificationError> {
    let result = verify_subject_expected(
        auth,
        metadata,
        access_token,
        None,
        tokio::time::Instant::now() + super::identity_http::DIRECT_TIMEOUT,
        true,
        &TokenEpoch::default(),
    )
    .await;
    if result
        .as_ref()
        .err()
        .is_some_and(ProviderVerificationError::invalidates_evidence)
    {
        auth.identity_store.invalidate_token(access_token);
    }
    result
}

pub(super) async fn verify_subject_expected(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    access_token: &str,
    expected_subject: Option<&str>,
    deadline: tokio::time::Instant,
    need_profile: bool,
    epoch: &TokenEpoch,
) -> Result<VerifiedSubject, ProviderVerificationError> {
    if super::agent_keys::is_agent_key(access_token) {
        return super::agent_keys::verify(auth, metadata, access_token, deadline).await;
    }
    use ProviderVerificationError::{Rejected, Unavailable};
    if !super::bearer::permits_ambient_auth(access_token) {
        verification_failure("userinfo", "restricted_credential", None);
        return Err(Rejected(
            "credential is restricted to its dedicated channel interface".into(),
        ));
    }
    if !need_profile && metadata.introspection_endpoint.is_some() {
        return verify_subject_introspection_only(
            auth,
            metadata,
            access_token,
            expected_subject,
            deadline,
            epoch,
        )
        .await;
    }
    // Both requests inspect the same immutable credential. Bind the completed
    // introspection evidence to userinfo only after both have returned; retained
    // callers still recheck durable custody before accepting either result.
    let (userinfo, introspection) = tokio::try_join!(
        async {
            let started = std::time::Instant::now();
            let result = userinfo(auth, metadata, access_token, deadline)
                .await
                .and_then(|(body, subject)| {
                    if expected_subject.is_some_and(|expected| expected != subject) {
                        return claims(
                            Endpoint::Userinfo,
                            Err(Rejected(
                                "userinfo subject does not match retained owner".into(),
                            )),
                        );
                    }
                    Ok((body, subject))
                });
            tracing::info!(
                phase = "userinfo",
                elapsed_ms = started.elapsed().as_millis() as u64,
                success = result.is_ok(),
                "Identity provider verification phase completed"
            );
            // Transient errors must wait for the other endpoint: an explicit
            // rejection there takes precedence over retry.
            match result {
                Err(
                    error @ (ProviderVerificationError::Transient(_)
                    | ProviderVerificationError::RateLimited(_)
                    | ProviderVerificationError::Incomplete { .. }),
                ) => Ok(Err(error)),
                result => result.map(Ok),
            }
        },
        async {
            let started = std::time::Instant::now();
            let result = permissions::fetch_introspection(
                auth,
                metadata,
                access_token,
                deadline,
                epoch,
                true,
            )
            .await
            .and_then(|response| {
                if let (Some(expected), Some(response)) = (expected_subject, response.as_ref()) {
                    claims(Endpoint::Introspection, response.require_subject(expected))?;
                }
                Ok(response)
            });
            tracing::info!(
                phase = "introspection",
                elapsed_ms = started.elapsed().as_millis() as u64,
                success = result.is_ok(),
                "Identity provider verification phase completed"
            );
            match result {
                Err(
                    error @ (ProviderVerificationError::Transient(_)
                    | ProviderVerificationError::RateLimited(_)
                    | ProviderVerificationError::Incomplete { .. }),
                ) => Ok(Err(error)),
                result => result.map(Ok),
            }
        }
    )?;
    if let Some(error) = super::identity_throttle::select(&userinfo, &introspection) {
        return Err(error);
    }
    let (body, subject) = userinfo?;
    let (permissions, api_expires_at, token_expires_at) = match introspection?
        .map(|response| {
            response.verify(
                &subject,
                auth.oauth_api_resource.as_deref(),
                super::oauth_commands::requires_resource(access_token),
            )
        })
        .transpose()?
    {
        Some(evidence) => (
            evidence.permissions,
            evidence.api_expires_at,
            evidence.token_expires_at,
        ),
        None => (
            permissions::PermissionEvidence::Active(claims(
                Endpoint::Userinfo,
                permissions::permissions_claim(&body).map_err(Unavailable),
            )?),
            None,
            claims(Endpoint::Userinfo, permissions::token_expiry(&body))?,
        ),
    };
    Ok(VerifiedSubject {
        agent_key_id: None,
        verification: None,
        subject: layer2_core::SubjectId::new(subject),
        permissions,
        profile: Profile::from_userinfo(&body),
        independent_commands: api_expires_at.is_some(),
        api_expires_at,
        token_expires_at: match (
            token_expires_at,
            claims(Endpoint::Userinfo, permissions::token_expiry(&body))?,
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        },
    })
}

async fn verify_subject_introspection_only(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    access_token: &str,
    expected_subject: Option<&str>,
    deadline: tokio::time::Instant,
    epoch: &TokenEpoch,
) -> Result<VerifiedSubject, ProviderVerificationError> {
    let started = std::time::Instant::now();
    let result =
        permissions::fetch_introspection(auth, metadata, access_token, deadline, epoch, false)
            .await
            .and_then(|response| {
                let response = response.ok_or_else(|| {
                    ProviderVerificationError::Unavailable(
                        "identity provider advertises no introspection endpoint".into(),
                    )
                })?;
                if expected_subject.is_some() {
                    claims(Endpoint::Introspection, response.require_live_access())?;
                }
                let subject = response.subject()?;
                if expected_subject.is_some_and(|expected| expected != subject) {
                    return claims(
                        Endpoint::Introspection,
                        Err(ProviderVerificationError::Rejected(
                            "introspection subject does not match retained owner".into(),
                        )),
                    );
                }
                Ok((response, subject))
            });
    tracing::info!(
        phase = "introspection",
        elapsed_ms = started.elapsed().as_millis() as u64,
        success = result.is_ok(),
        "Identity provider verification phase completed"
    );
    let (response, subject) = result?;
    let evidence = response.verify(
        &subject,
        auth.oauth_api_resource.as_deref(),
        super::oauth_commands::requires_resource(access_token),
    )?;
    Ok(VerifiedSubject {
        agent_key_id: None,
        verification: None,
        subject: layer2_core::SubjectId::new(subject),
        permissions: evidence.permissions,
        profile: Profile::default(),
        independent_commands: evidence.api_expires_at.is_some(),
        api_expires_at: evidence.api_expires_at,
        token_expires_at: evidence.token_expires_at,
    })
}

async fn userinfo(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    access_token: &str,
    deadline: tokio::time::Instant,
) -> Result<(serde_json::Value, String), ProviderVerificationError> {
    use ProviderVerificationError::Unavailable;
    let endpoint = configuration(
        Endpoint::Userinfo,
        metadata
            .userinfo_endpoint
            .as_ref()
            .ok_or_else(|| Unavailable("identity provider advertises no userinfo endpoint".into())),
    )?;
    let transport_url = auth.transport_url(endpoint);
    let body = super::identity_cooldown::json(
        auth,
        access_token,
        endpoint,
        super::verification_diagnostics::Endpoint::Userinfo,
        auth.http.get(&transport_url).bearer_auth(access_token),
        deadline,
    )
    .await?;
    claims(Endpoint::Userinfo, permissions::token_expiry(&body))?;
    let subject = claims(
        Endpoint::Userinfo,
        body.get("sub")
            .and_then(serde_json::Value::as_str)
            .filter(|subject| !subject.trim().is_empty())
            .ok_or_else(|| Unavailable("userinfo response has no subject".into())),
    )?
    .to_owned();
    Ok((body, subject))
}
