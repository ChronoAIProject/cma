//! Fresh exact-caller proof before public owner lookup. No completed-result cache.
use super::{
    browser_session::live_login_matches, cookie_authorization, identity::VerifiedSubject,
    identity_lifetime, persistence::*, session_routes, AuthMode, AuthState,
};
use crate::rules::{relay_credential_text_matches, relay_ingress_recent, relay_target_matches};
use crate::standing_rules::{
    relay_authority_matches, relay_custody_refusal, relay_entry, relay_read, relay_recheck_plan,
    RelayCustodyFailure, RelayCustodyRefusal, RelayEntry, RelayRead, RelayRecheck,
};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use layer2_core::resource_access::{CallerContext, CredentialSource};
use std::{sync::Arc, time::SystemTime};

mod peer;
pub use peer::{PeerBrowserClaim, PeerBrowserReceipt};

pub struct RelayCaller {
    auth: Arc<AuthState>,
    context: CallerContext,
    browser: Option<(SecretDigest, SubjectAuthState)>,
    verification: Option<Arc<VerifiedSubject>>,
    peer: Option<PeerBrowserReceipt>,
}

#[derive(Clone, Copy)]
pub struct ReuseFilePreviewIdentity;

/// A live browser verification captured by the ambient middleware for this request.
#[derive(Clone)]
pub struct BrowserRelayProof {
    login: SecretDigest,
    verified_at: tokio::time::Instant,
    key: cookie_authorization::VerificationKey,
    verification: Arc<VerifiedSubject>,
    target: Option<(Method, SecretDigest)>,
}

impl BrowserRelayProof {
    pub(super) fn capture(
        login: SecretDigest,
        receipt: cookie_authorization::BrowserVerification,
    ) -> Self {
        Self {
            login,
            verified_at: tokio::time::Instant::now(),
            key: receipt.key,
            verification: receipt.evidence,
            target: None,
        }
    }

    pub(super) fn bind(mut self, method: &Method, uri: &Uri) -> Self {
        self.target = Some((method.clone(), Self::target_digest(uri)));
        self
    }

    // formal: core — Compare the bound method and the observed URI digest using the target rule. | rules::relay_target_matches
    pub fn matches(&self, method: &Method, uri: &Uri) -> bool {
        relay_target_matches(
            self.target
                .as_ref()
                .map(|(bound, digest)| (bound.as_str(), digest.as_bytes())),
            method.as_str(),
            Self::target_digest(uri).as_bytes(),
        )
    }

    // formal: core — Compare the elapsed monotonic observation with the original freshness budget. | rules::relay_ingress_recent
    pub(super) fn recent(&self) -> bool {
        relay_ingress_recent(
            self.verified_at.elapsed().as_nanos(),
            cookie_authorization::PROVIDER_VERIFICATION_TIMEOUT.as_nanos(),
        )
    }

    // The retained login and current verification key are rechecked before the latest clock and epoch check.
    // formal: core — Apply the initial and final context checks around the retained session read. | standing_rules::relay_read
    pub(super) async fn current_session(
        &self,
        auth: &AuthState,
        context: &CallerContext,
    ) -> Result<SubjectAuthState, StatusCode> {
        valid(context)?;
        let subject = &context.caller.subject;
        let (login, state) = match relay_read(auth.store.browser_session(&self.login).await) {
            RelayRead::Current((login, Some(state))) => (login, state),
            RelayRead::Current((_, None)) | RelayRead::Missing => {
                return Err(StatusCode::UNAUTHORIZED)
            }
            RelayRead::Unavailable(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
        };
        if !live_login_matches(&login, &self.login, subject)
            || !subject_matches(&state, subject, &self.key)
            || !identity_lifetime::current(auth, &self.verification)
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        valid(context)?;
        Ok(state)
    }

    pub(super) fn authorizes(&self, context: &CallerContext) -> bool {
        authorizes(&self.verification, context)
    }

    fn target_digest(uri: &Uri) -> SecretDigest {
        SecretDigest::identify("file-preview-relay-target", &uri.to_string())
    }
}

// formal: core — Read the exact provider capability set and compare it with the authenticated caller. | standing_rules::relay_authority_matches
fn authorizes(proof: &VerifiedSubject, context: &CallerContext) -> bool {
    let observed = match &proof.permissions {
        super::permissions::PermissionEvidence::Active(permissions) => {
            let authority = crate::permissions::capabilities_from_permissions(permissions);
            Some(authority.iter().collect::<Vec<_>>())
        }
        super::permissions::PermissionEvidence::Inactive => None,
    };
    let expected: Vec<_> = context.caller.authorization.iter().collect();
    relay_authority_matches(
        proof.subject.as_str(),
        context.caller.subject.as_str(),
        observed.as_deref(),
        &expected,
    )
}

impl RelayCaller {
    pub async fn verify(
        auth: Arc<AuthState>,
        headers: &HeaderMap,
        context: &CallerContext,
        credential: Option<&str>,
        browser_proof: Option<&BrowserRelayProof>,
        peer: Option<&PeerBrowserReceipt>,
    ) -> Result<Self, StatusCode> {
        valid(context)?;
        let browser = match relay_entry(
            &context.credential_source,
            peer,
            browser_proof.is_some(),
            matches!(auth.mode, AuthMode::Provider { .. }),
        ) {
            RelayEntry::Refuse => return Err(StatusCode::UNAUTHORIZED),
            RelayEntry::RecheckPeer(peer) => {
                if !peer.matches_caller(context, credential) {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                return Ok(Self {
                    auth,
                    context: context.clone(),
                    browser: None,
                    verification: None,
                    peer: Some(peer.clone()),
                });
            }
            RelayEntry::RequestBound => {
                // Ordinary middleware already verified the exact method/path/query proof.
                // Its deadline remains attached; ambient credentials never replace it.
                return Ok(Self {
                    auth,
                    context: context.clone(),
                    browser: None,
                    verification: None,
                    peer: None,
                });
            }
            RelayEntry::RetainedProvider => {
                let cookie = session_routes::request_cookie(headers, super::AUTH_COOKIE)
                    .ok_or(StatusCode::UNAUTHORIZED)?;
                let login = SecretDigest::identify(super::AUTH_COOKIE_DOMAIN, cookie);
                require_login(&auth, &login, context).await?;
                let state = auth
                    .store
                    .subject(&context.caller.subject)
                    .await
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
                    .ok_or(StatusCode::UNAUTHORIZED)?;
                if !state.tokens.as_ref().is_some_and(|tokens| {
                    relay_credential_text_matches(Some(tokens.access_token.expose()), credential)
                        && crate::rules::browser_expiry_is_live(
                            tokens
                                .expires_at
                                .duration_since(SystemTime::now())
                                .ok()
                                .map(|left| left.as_nanos()),
                        )
                }) {
                    return Err(StatusCode::UNAUTHORIZED);
                }

                Some((login, state))
            }
            RelayEntry::ResolveFresh => None,
        };
        if let Some(proof) = browser_proof {
            let (login, state) = browser.as_ref().ok_or(StatusCode::UNAUTHORIZED)?;
            let tokens = state.tokens.as_ref().ok_or(StatusCode::UNAUTHORIZED)?;
            if login != &proof.login
                || cookie_authorization::VerificationKey::new(state, tokens) != proof.key
                || !proof.authorizes(context)
                || !identity_lifetime::current(&auth, &proof.verification)
            {
                return Err(StatusCode::UNAUTHORIZED);
            }
            let caller = Self {
                auth,
                context: context.clone(),
                browser,
                verification: Some(proof.verification.clone()),
                peer: None,
            };
            caller.current().await?;
            tracing::debug!(
                event = "file_preview_ingress_identity_reused",
                "File preview reused its live ingress identity verification"
            );
            return Ok(caller);
        }
        // Reuse only the live, local ingress receipt for this exact bearer.
        // A peer still authenticates its own wire request independently.
        let bearer_proof = credential
            .filter(|token| {
                matches!(
                    context.credential_source,
                    CredentialSource::Independent { .. }
                ) && !headers.contains_key(super::nyxid_proxy::HEADER)
                    && !headers.contains_key(super::resource_request::HEADER)
                    && session_routes::request_cookie(headers, super::AUTH_COOKIE).is_none()
                    && !super::agent_keys::is_agent_key(token)
            })
            .and_then(|token| identity_lifetime::request_bearer_evidence(&auth, token));
        if let Some(proof) = bearer_proof {
            let source = CredentialSource::Independent {
                expires_at: proof.api_expires_at,
            };
            if context.credential_source != source
                || !relay_credential_text_matches(
                    super::bearer::bearer_token(headers).as_deref(),
                    credential,
                )
                || !authorizes(&proof, context)
            {
                return Err(StatusCode::UNAUTHORIZED);
            }
            return Ok(Self {
                auth,
                context: context.clone(),
                browser: None,
                verification: Some(proof),
                peer: None,
            });
        }
        let resolved = match &browser {
            Some((_, state)) => {
                cookie_authorization::request_for_browser_cookie(
                    &auth,
                    &context.caller.subject,
                    state.clone(),
                )
                .await
            }
            None => auth.resolve_request(headers).await,
        }
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
        if resolved.subject != context.caller.subject
            || resolved.authorization != context.caller.authorization
            || resolved.credential_source != context.credential_source
            || resolved.binding.is_some()
            || !relay_credential_text_matches(resolved.delegated_credential.as_deref(), credential)
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let proof = Self {
            auth,
            context: context.clone(),
            browser,
            verification: None,
            peer: None,
        };
        proof.current().await?;
        Ok(proof)
    }

    /// Policy IO may overlap logout, credential replacement or expiry.
    // The local branch preserves the browser custody, retained login and live verification order.
    // formal: core — Recheck the selected original receipts around the current principal and clock. | standing_rules::relay_recheck_plan
    pub async fn current(&self) -> Result<(), StatusCode> {
        valid(&self.context)?;
        let (browser, verification) = match relay_recheck_plan(
            self.peer.as_ref(),
            self.browser.as_ref(),
            self.verification.as_ref(),
        ) {
            RelayRecheck::Peer(peer) => return peer.current(&self.auth).await,
            RelayRecheck::Local {
                browser,
                verification,
            } => (browser, verification),
        };
        if let Some((login, state)) = browser {
            cookie_authorization::current_custody(&self.auth, state)
                .await
                .map_err(|error| {
                    let finding = match error {
                        cookie_authorization::CustodyError::Changed => RelayCustodyFailure::Changed,
                        cookie_authorization::CustodyError::Store(_) => {
                            RelayCustodyFailure::StoreUnavailable
                        }
                        cookie_authorization::CustodyError::ConsumptionChanged => {
                            RelayCustodyFailure::ConsumptionChanged
                        }
                        cookie_authorization::CustodyError::PublicationChanged => {
                            RelayCustodyFailure::PublicationChanged
                        }
                    };
                    match relay_custody_refusal(finding) {
                        RelayCustodyRefusal::Unauthorized => StatusCode::UNAUTHORIZED,
                        RelayCustodyRefusal::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
                    }
                })?;
            require_login(&self.auth, login, &self.context).await?;
        }
        if verification.is_some_and(|receipt| !identity_lifetime::current(&self.auth, receipt)) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        valid(&self.context)
    }
}

// The caller context checks the exact credential, caller and actor through its principal rule.
// formal: core — Reject an invalid principal before applying the optional credential lifetime. | account_access_rules::optional_expiry_live
fn valid(context: &CallerContext) -> Result<(), StatusCode> {
    if !context.validate_principal()
        || !crate::account_access_rules::optional_expiry_live(context.credential_deadline().map(
            |deadline| {
                deadline
                    .checked_duration_since(tokio::time::Instant::now())
                    .map(|left| left.as_nanos())
            },
        ))
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

// formal: core — Recheck the exact retained login and discard only the successful expiry value. | rules::browser_login_identity_matches
async fn require_login(
    auth: &AuthState,
    login: &SecretDigest,
    context: &CallerContext,
) -> Result<(), StatusCode> {
    login_expiry(auth, login, &context.caller.subject)
        .await
        .map(|_| ())
}

// Also applies rules::browser_expiry_is_live.
// formal: core — Read the retained login and apply exact login identity and expiry. | rules::browser_login_identity_matches
async fn login_expiry(
    auth: &AuthState,
    login: &SecretDigest,
    subject: &layer2_core::SubjectId,
) -> Result<SystemTime, StatusCode> {
    let current = match relay_read(auth.store.browser_login(login).await) {
        RelayRead::Current(login) => login,
        RelayRead::Missing => return Err(StatusCode::UNAUTHORIZED),
        RelayRead::Unavailable(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
    };
    if live_login_matches(&current, login, subject) {
        Ok(current.expires_at)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

// Also applies rules::relay_verification_key_matches.
// formal: core — Read the original subject and preserve missing and unavailable before checking its usable key. | standing_rules::relay_read
async fn subject_custody(
    auth: &AuthState,
    subject: &layer2_core::SubjectId,
    key: &cookie_authorization::VerificationKey,
) -> Result<SubjectAuthState, StatusCode> {
    let state = match relay_read(auth.store.subject(subject).await) {
        RelayRead::Current(state) => state,
        RelayRead::Missing => return Err(StatusCode::UNAUTHORIZED),
        RelayRead::Unavailable(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !subject_matches(&state, subject, key) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(state)
}

// formal: core — Compare the current usable verification key with the original recorded subject and custody. | rules::relay_verification_key_matches
fn subject_matches(
    state: &SubjectAuthState,
    subject: &layer2_core::SubjectId,
    key: &cookie_authorization::VerificationKey,
) -> bool {
    state
        .usable_tokens(SystemTime::now())
        .is_some_and(|tokens| {
            key.matches_relay_subject(
                &cookie_authorization::VerificationKey::new(state, tokens),
                subject,
            )
        })
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod tests;
