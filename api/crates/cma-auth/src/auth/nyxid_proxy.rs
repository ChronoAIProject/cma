//! NyxID's existing signed service identity authenticates the whole CMA API.
//!
//! NyxID checks the Agent Key, service grant and any action approval before
//! forwarding. CMA checks the signed service identity and its own resource
//! permissions. Accepted commands retain that admission's permission ceiling;
//! the owner's renewable credential is execution custody, never a replacement
//! for the proxy's authority. Ending a NyxBot turn does not cancel work CMA has
//! already accepted. Legacy ingress checks assertion expiry on each request.

use axum::http::HeaderMap;
use layer2_core::resource_access::CredentialSource;
use layer2_core::sandbox::agent_access::{ApprovingKey, SignedApprover};
use layer2_core::{Authorization, StoreError, SubjectId};
use std::sync::Arc;

use super::{cookie_authorization, refresh, AuthMode, AuthState, RequestAuth};

pub mod commands;
pub mod jwt;
pub use jwt::HEADER;

/// Record, without any claim or token content, why CMA did not accept a
/// proxied NyxID identity. The request still continues to the other
/// authentication lanes, so an unaccepted assertion otherwise leaves no trace
/// behind its eventual `401`.
fn note_unaccepted(stage: &'static str, reason: &'static str) {
    note_verification_failure(stage, reason, "rejected");
}

fn note_verification_failure(stage: &'static str, reason: &'static str, disposition: &'static str) {
    let context = layer2_core::diagnostic_context::DiagnosticContext::current();
    let span = tracing::warn_span!(
        target: crate::diagnostics::PROVIDER_IDENTITY_TARGET,
        parent: None,
        "identity_verification"
    );
    if span.is_disabled() {
        return;
    }
    let _entered = span.enter();
    tracing::warn!(
        target: crate::diagnostics::PROVIDER_IDENTITY_TARGET,
        parent: &span,
        event = "identity_verification_failure",
        request_hash = context.request_hash.as_ref(),
        endpoint = "identity_proxy",
        stage,
        reason,
        disposition,
        "NyxID proxy identity was not accepted"
    );
}

fn note_key_fetch_failure(cause: cma_service_auth::signing_keys::TransportCause) {
    use cma_service_auth::signing_keys::TransportCause;
    use layer2_core::dependency_diagnostics::{Dependency, Failure, Reason};

    let reason = match cause {
        TransportCause::Timeout => Reason::Timeout,
        TransportCause::Connection => Reason::Connection,
        TransportCause::Http502 => Reason::BadGateway,
        TransportCause::Http503 => Reason::UpstreamUnavailable,
        TransportCause::Http429 => Reason::RateLimited,
        TransportCause::BodyTimeout => Reason::BodyTimeout,
        TransportCause::BodyRead => Reason::ResponseBody,
    };
    Failure::new(Dependency::IdentityProvider, reason).record();
    let disposition = if cause == TransportCause::Http429 {
        "rate_limited"
    } else {
        "transient"
    };
    note_verification_failure("signing_keys", reason.label(), disposition);
}

/// A NyxID identity assertion reached a CMA whose proxy lane is disabled.
pub(super) fn note_disabled() {
    note_unaccepted("configuration", "proxy_disabled");
}

#[cfg(test)]
#[path = "nyxid_proxy/diagnostic_tests.rs"]
mod diagnostic_tests;

pub use crate::ProxyGrant;

impl AuthState {
    /// Refuse identity-only proxy ingress while retaining accepted-command custody.
    pub fn with_proxy_require_request_proof(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .proxy_require_request_proof = enabled;
        self
    }

    pub(super) fn rejects_unverified_proxy_headers(&self, headers: &HeaderMap) -> bool {
        self.proxy_require_request_proof
            && (headers.contains_key(HEADER)
                || headers.contains_key(super::resource_request::HEADER))
    }

    pub fn with_identity_proxy(
        mut self: Arc<Self>,
        enabled: bool,
        issuer: Option<String>,
        jwks_url: Option<String>,
        audience: Option<String>,
    ) -> Result<Arc<Self>, String> {
        if !enabled {
            return Ok(self);
        }
        let AuthMode::Provider { public_url, .. } = &self.mode else {
            return Err("NyxID proxy authentication requires provider auth".into());
        };
        let config = jwt::Config {
            issuer: issuer.ok_or("CHRONO_NYXID_PROXY_ISSUER is required")?,
            jwks_url: jwks_url.ok_or("CHRONO_NYXID_PROXY_JWKS_URL is required")?,
            audience: audience.unwrap_or_else(|| public_url.trim_end_matches('/').to_owned()),
            service_id: self
                .agent_key_service_id
                .clone()
                .ok_or("CHRONO_NYXID_SERVICE_ID is required")?,
        };
        let verifier =
            jwt::Verifier::new(config).map_err(|_| "invalid NyxID proxy verifier configuration")?;
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .identity_proxy = Some(verifier);
        Ok(self)
    }

    /// Record the stable replay principal on new proxy command admissions.
    ///
    /// Each proxied request carries a fresh signed assertion, so the exact
    /// grant (which includes the assertion id) cannot scope idempotency: an
    /// exact-key retry would otherwise admit a second command. Readers accept
    /// the principal already; enable this only after every running reader
    /// includes that floor.
    pub fn with_proxy_replay_principal(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .proxy_replay_principal_enabled = enabled;
        self
    }

    async fn approval_proof(
        &self,
        headers: &HeaderMap,
        identity: &jwt::VerifiedIdentity,
        key_id: &str,
    ) -> Result<Option<ApprovingKey>, StoreError> {
        let Some(key) = forwarded_key(headers) else {
            return Ok(None);
        };
        if self.is_known_binding_key(&key).await? {
            return Ok(None);
        }
        let expires_at =
            match super::agent_keys::approval_expiry(self, &key, &identity.subject, key_id).await {
                Ok(expiry) => expiry,
                Err(super::verification_error::ProviderVerificationError::Rejected(_)) => {
                    return Ok(None)
                }
                Err(_) => {
                    return Err(StoreError::Unavailable(
                        "agent approval verification unavailable".into(),
                    ))
                }
            };
        if identity.expires_at <= std::time::SystemTime::now() {
            return Ok(None);
        }
        Ok(Some(ApprovingKey {
            key_id: key_id.into(),
            key_sha256: super::identity::key_digest(&key),
            expires_at: Some(
                expires_at.map_or(identity.expires_at, |end| end.min(identity.expires_at)),
            ),
        }))
    }

    pub(super) async fn proxy_request(
        &self,
        headers: &HeaderMap,
        personal_inventory: bool,
        approval: Option<&mut Option<SignedApprover>>,
        access: Option<&mut super::person_access::AccessCall>,
    ) -> Result<Option<RequestAuth>, StoreError> {
        let token = match jwt::identity_token(headers) {
            Ok(Some(token)) => token,
            Ok(None) => return Ok(None),
            Err(jwt::VerifyError::Rejected(reason)) => {
                note_unaccepted("header", reason);
                return Ok(None);
            }
            Err(jwt::VerifyError::Unavailable(_) | jwt::VerifyError::Retryable { .. }) => {
                note_unaccepted("header", "unreadable");
                return Ok(None);
            }
        };
        let Some(verifier) = &self.identity_proxy else {
            return Ok(None);
        };
        let identity = match verifier.verify(token).await {
            Ok(identity) => identity,
            Err(jwt::VerifyError::Rejected(reason)) => {
                note_unaccepted("assertion", reason);
                return Ok(None);
            }
            Err(jwt::VerifyError::Retryable { cause, retry_after }) => {
                note_key_fetch_failure(cause);
                super::identity_throttle::RetryAfter::from(retry_after).record();
                return Err(super::identity_retry::unavailable());
            }
            Err(jwt::VerifyError::Unavailable(_)) => {
                return Err(StoreError::Unavailable(
                    "NyxID signing keys unavailable".into(),
                ))
            }
        };
        let subject = SubjectId::new(identity.subject.clone());
        let authorization =
            crate::permissions::capabilities_from_permissions(identity.permissions.iter().cloned());
        let approving = approval.is_some();
        if let Some(output) = approval {
            let key = match identity.agent_key.as_deref() {
                Some(id) => self.approval_proof(headers, &identity, id).await?,
                None => None,
            };
            if identity.person || key.is_some() {
                *output = Some(SignedApprover {
                    owner: subject.clone(),
                    expires_at: identity.expires_at,
                    key,
                });
            }
        }
        use layer2_core::sandbox::agent_io::ApprovalOrigin;
        // Only the signed assertion identifies this caller. The optional
        // bearer is not bound to it outside the service approval proof.
        let approval_origin = if identity.person {
            ApprovalOrigin::Person
        } else {
            ApprovalOrigin::AgentKey {
                id: identity.agent_key.clone(),
                sha256: None,
            }
        };
        let assertion_only = || RequestAuth {
            approval_origin: approval_origin.clone(),
            binding: None,
            credential_source: CredentialSource::Independent {
                expires_at: Some(identity.expires_at),
            },
            subject: subject.clone(),
            authorization: authorization.clone(),
            profile: identity.profile.clone(),
            delegated_credential: None,
            asserted_person: identity.person,
        };
        let mut current = self.store.subject(&subject).await?;
        if let Some(owner) = &mut current {
            if owner.subject != subject {
                return Err(StoreError::Malformed("proxy owner mismatch".into()));
            }
            refresh::refresh_if_needed(self, owner).await?;
        }
        let mut checked = None;
        if let Some(call) = access.filter(|_| self.key_access_offered()) {
            let request = assertion_only();
            let can_renew =
                identity.has_owner_session || identity.has_owner_turn || !identity.person;
            if let Some(row) = current.as_mut().filter(|owner| {
                call.submission()
                    && (can_renew || owner.renewal() == crate::person_access::Renewal::Handle)
                    && owner.renewal() != crate::person_access::Renewal::Absent
                    && owner.usable_tokens(std::time::SystemTime::now()).is_some()
            }) {
                let (verified, status) = cookie_authorization::verify_submission(
                    self,
                    &subject,
                    row,
                    identity.expires_at,
                )
                .await?;
                if crate::access_gap::key_step(can_renew, status, false)
                    == crate::access_gap::KeyStep::Renew
                    && self.key_access_offered()
                {
                    refresh::renew_current(self, row, true).await?;
                    if self.key_access_off() {
                        checked = Some(verified);
                    }
                } else {
                    checked = Some(verified);
                }
            }
            if let Some(published) = call
                .proxy(
                    self,
                    &request,
                    &identity,
                    token,
                    forwarded_key(headers),
                    current.as_ref(),
                )
                .await?
            {
                current = Some(published);
            }
            if call.refused() {
                return Ok(None);
            }
        }
        let Some(owner) = current else {
            // Renewable CMA credentials are optional for synchronous resources.
            return Ok(Some(assertion_only()));
        };
        let owner_incarnation = owner.incarnation.clone();
        let mut request = if personal_inventory || approving {
            let retained = match checked {
                Some(verified) => verified,
                None => {
                    cookie_authorization::verify_with_timeout(
                        self,
                        &subject,
                        owner,
                        cookie_authorization::PROVIDER_VERIFICATION_TIMEOUT,
                    )
                    .await?
                }
            };
            match retained {
                Some(request) if request.delegated_credential.is_some() => request,
                _ => {
                    // Inventory needs only the assertion. Approval reports missing
                    // owner authority at the decision boundary, before any write.
                    return Ok(Some(assertion_only()));
                }
            }
        } else if let Some(verified) = checked {
            verified.ok_or_else(|| {
                StoreError::Unavailable("cookie authorization could not be verified".into())
            })?
        } else {
            cookie_authorization::request_for_cookie(self, &subject, owner).await?
        };
        request.authorization = intersect(&authorization, &request.authorization);
        let grant = ProxyGrant {
            id: ProxyGrant::identity(
                &identity.issuer,
                &identity.service_id,
                &subject,
                &identity.jti,
            ),
            issuer: identity.issuer,
            service_id: identity.service_id,
            assertion_id: identity.jti,
            subject,
            authorization: request.authorization.clone(),
            owner_incarnation,
        };
        grant.validate()?;
        // Persist the ceiling once; a replay cannot replace its owner incarnation
        // or gain permissions which were absent at the original admission.
        self.store.insert_proxy_grant(grant.clone()).await?;
        let saved = self
            .store
            .proxy_grant(&grant.id)
            .await?
            .ok_or_else(|| StoreError::Unavailable("proxy admission unavailable".into()))?;
        if saved.subject != grant.subject
            || saved.owner_incarnation != grant.owner_incarnation
            || saved.issuer != grant.issuer
            || saved.service_id != grant.service_id
        {
            return Ok(None);
        }
        request.authorization = intersect(&request.authorization, &saved.authorization);
        request.credential_source = CredentialSource::IdentityProxy {
            grant_digest: grant.id,
        };
        request.asserted_person = identity.person;
        request.approval_origin = approval_origin;
        Ok(Some(request))
    }
}

/// What opens the Guild share routes to a person the identity provider
/// vouches for: its signed assertion, verified for this request, names the
/// subject's own sign-in and no binding acts for them. It is given on those
/// routes alone and is deliberately not an owner session.
// formal: open — Require a verified unbound personal assertion on a Guild share route. | verified_guild_share_person
pub(super) fn is_guild_share_person(
    auth: &AuthState,
    resolved: &RequestAuth,
    verified_proxy: bool,
    path: &str,
) -> bool {
    resolved.asserted_person
        && verified_proxy
        && resolved.binding.is_none()
        && auth.http_projection.is_guild_share_route(path)
}

pub(super) fn intersect(left: &Authorization, right: &Authorization) -> Authorization {
    Authorization::new(left.iter().filter(|capability| right.allows(*capability)))
}

fn forwarded_key(headers: &HeaderMap) -> Option<String> {
    super::bearer::bearer_token(headers).filter(|key| super::agent_keys::is_agent_key(key))
}

#[test]
fn proxy_approval_agent_requires_a_forwarded_key() {
    use axum::http::{header::AUTHORIZATION, HeaderValue};
    let mut headers = HeaderMap::new();
    assert!(forwarded_key(&headers).is_none());
    headers.insert(AUTHORIZATION, HeaderValue::from_static("Basic invalid"));
    assert!(forwarded_key(&headers).is_none());
    headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer invalid"));
    assert!(forwarded_key(&headers).is_none());
    headers.append(AUTHORIZATION, HeaderValue::from_static("Bearer ambiguous"));
    assert!(forwarded_key(&headers).is_none());
}
