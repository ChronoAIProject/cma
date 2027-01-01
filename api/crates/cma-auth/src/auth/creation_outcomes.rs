//! Read authority for receipt inspection. This path never refreshes credentials
//! or records a delegated command grant.

use std::{sync::Arc, time::SystemTime};

use axum::{
    extract::Request,
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};
use layer2_core::{Authorization, Capability, SubjectId};

use crate::account_access_rules::{
    creation_ceiling_allows, creation_key_readback, creation_recheck, lookup_authority,
    matches_lookup_subject, observed_expiry_live, CreationRecheck, LookupAuthority,
};

use super::{
    cookie_authorization,
    http_projection::{IdentityMarker, Refusal},
    nyxid_proxy::{self, jwt},
    persistence::{DurableSubjectTokens, SubjectAuthState},
    AuthMode, AuthState, AUTH_COOKIE, AUTH_COOKIE_DOMAIN,
};

struct Authority {
    subject: SubjectId,
    /// The stored sign-in. Without one the signed statement of the person is the authority.
    owner: Option<SubjectAuthState>,
    ceiling: Option<Authorization>,
    expires_at: Option<SystemTime>,
    key_id: Option<String>,
    session: Option<super::persistence::SecretDigest>,
}

impl AuthState {
    pub fn with_creation_outcomes_enabled(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure auth before sharing")
            .creation_outcomes_enabled = enabled;
        self
    }

    /// Read the stored sign-in, or accept the signed statement of a person alone.
    // formal: core — Read the stored owner and compare its subject. | Auth store | A store failure stays retryable. Also decided by account_access_rules::matches_lookup_subject. | account_access_rules::lookup_authority
    async fn lookup_owner(
        &self,
        subject: &SubjectId,
        person: bool,
    ) -> Result<Option<SubjectAuthState>, StatusCode> {
        let stored = self
            .store
            .subject(subject)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let same = stored
            .as_ref()
            .map(|owner| matches_lookup_subject(subject, &owner.subject));
        match lookup_authority(person, same) {
            LookupAuthority::StoredOwner | LookupAuthority::Statement => Ok(stored),
            LookupAuthority::Refuse => Err(StatusCode::FORBIDDEN),
        }
    }

    /// Resolve the one credential of this request and the person behind it.
    // formal: core — Verify the statement, the key or the browser session, in this order, then read the owner. | NyxID identity verifier and auth store | A provider failure stays retryable. The owner of a statement or a key is decided in lookup_owner. | account_access_rules::matches_lookup_subject
    async fn creation_reader(&self, headers: &HeaderMap) -> Result<Authority, StatusCode> {
        const UNAVAILABLE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
        if self.rejects_unverified_proxy_headers(headers) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if headers.contains_key(nyxid_proxy::HEADER) {
            let token = jwt::identity_token(headers)
                .ok()
                .flatten()
                .ok_or(StatusCode::UNAUTHORIZED)?;
            let verifier = self
                .identity_proxy
                .as_ref()
                .ok_or(StatusCode::UNAUTHORIZED)?;
            let identity = verifier.verify(token).await.map_err(|error| match error {
                jwt::VerifyError::Rejected(_) => StatusCode::UNAUTHORIZED,
                jwt::VerifyError::Unavailable(_) | jwt::VerifyError::Retryable { .. } => {
                    UNAVAILABLE
                }
            })?;
            let subject = SubjectId::new(identity.subject);
            let owner = self.lookup_owner(&subject, identity.person).await?;
            let asserted = crate::permissions::capabilities_from_permissions(identity.permissions);
            return Ok(Authority {
                subject,
                owner,
                ceiling: Some(asserted),
                expires_at: Some(identity.expires_at),
                key_id: None,
                session: None,
            });
        }
        if let Some(token) = super::bearer::bearer_token(headers) {
            if !super::agent_keys::is_agent_key(&token) {
                return Err(StatusCode::FORBIDDEN);
            }
            let verified = self
                .resolve_request(headers)
                .await
                .map_err(|_| UNAVAILABLE)?
                .ok_or(StatusCode::UNAUTHORIZED)?;
            let (key_id, expires_at) = verified.account_key().ok_or(StatusCode::FORBIDDEN)?;
            let owner = self.lookup_owner(&verified.subject, false).await?;
            return Ok(Authority {
                owner,
                key_id: Some(key_id.to_owned()),
                subject: verified.subject.clone(),
                ceiling: Some(verified.authorization),
                expires_at,
                session: None,
            });
        }
        if matches!(self.mode, AuthMode::Trusted { .. }) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let cookie = super::session_routes::request_cookie(headers, AUTH_COOKIE)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let id = super::persistence::SecretDigest::identify(AUTH_COOKIE_DOMAIN, cookie);
        let login = self
            .store
            .browser_login(&id)
            .await
            .map_err(|_| UNAVAILABLE)?
            .filter(|login| login.expires_at > SystemTime::now())
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let owner = self
            .store
            .subject(&login.subject)
            .await
            .map_err(|_| UNAVAILABLE)?
            .ok_or(StatusCode::UNAUTHORIZED)?;
        if !matches_lookup_subject(&login.subject, &owner.subject) {
            return Err(UNAVAILABLE);
        }
        Ok(Authority {
            subject: login.subject,
            owner: Some(owner),
            ceiling: None,
            expires_at: Some(login.expires_at),
            key_id: None,
            session: Some(id),
        })
    }

    async fn check_creation_standing(&self, authority: &Authority) -> Result<(), StatusCode> {
        super::identity_lifetime::scope(
            self,
            async {
                self.verify_creation_standing(authority).await?;
                Ok(Some(()))
            },
            || StatusCode::SERVICE_UNAVAILABLE,
        )
        .await
        .map(|_| ())
    }

    /// Verify the stored sign-in with its provider, under the limit of this request.
    // formal: core — Verify the stored tokens and narrow their permission to the limit of this request. | Provider verification | Tokens that are used up stay retryable, because a lookup never renews them. | account_access_rules::creation_ceiling_allows
    async fn verify_stored_owner<'a>(
        &self,
        owner: &'a SubjectAuthState,
        ceiling: Option<&Authorization>,
    ) -> Result<&'a DurableSubjectTokens, StatusCode> {
        let Some(tokens) = owner.usable_tokens(SystemTime::now()) else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        let verified =
            cookie_authorization::request_for_browser_cookie(self, &owner.subject, owner.clone())
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
                .ok_or(StatusCode::FORBIDDEN)?;
        let effective = ceiling.map_or(verified.authorization.clone(), |ceiling| {
            nyxid_proxy::intersect(ceiling, &verified.authorization)
        });
        if !creation_ceiling_allows(
            self.owner_session_authority(&verified).is_some(),
            Some(effective.allows(Capability::UseOwnSandboxes)),
        ) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(tokens)
    }

    // formal: core — Check the permission and the end of the credential, the stored sign-in, the account standing and the custody or the absence of a stored sign-in, and the end once more. | Auth store, provider and account standing | A credential that ends during the check refuses. A sign-in that appears during the check is retryable. Also decided by account_access_rules::optional_expiry_live. | account_access_rules::creation_ceiling_allows
    async fn verify_creation_standing(&self, authority: &Authority) -> Result<(), StatusCode> {
        let unavailable = |_| StatusCode::SERVICE_UNAVAILABLE;
        if !creation_ceiling_allows(
            observed_expiry_live(authority.expires_at),
            authority
                .ceiling
                .as_ref()
                .map(|ceiling| ceiling.allows(Capability::UseOwnSandboxes)),
        ) {
            return Err(StatusCode::FORBIDDEN);
        }
        // A signed statement without a stored sign-in has nothing to renew or to
        // compare. Its permission and its end are checked above and below.
        let stored = match &authority.owner {
            Some(owner) => {
                let ceiling = authority.ceiling.as_ref();
                Some((owner, self.verify_stored_owner(owner, ceiling).await?))
            }
            None => None,
        };
        if self
            .standing
            .authoritative(&authority.subject)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        {
            return Err(StatusCode::FORBIDDEN);
        }
        if let (Some(session), Some((owner, tokens))) = (&authority.session, stored) {
            let (login, current) = self
                .store
                .browser_session(session)
                .await
                .map_err(unavailable)?
                .ok_or(StatusCode::FORBIDDEN)?;
            if !super::browser_session::live_login_matches(&login, session, &owner.subject) {
                return Err(StatusCode::FORBIDDEN);
            }
            let current = current.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
            cookie_authorization::require_matching_custody(owner, tokens, &current, false)
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        } else if let Some((owner, _)) = stored {
            cookie_authorization::require_current_custody(self, owner)
                .await
                .map_err(unavailable)?;
        } else if !matches!(self.lookup_owner(&authority.subject, true).await, Ok(None)) {
            // The person signed in meanwhile. The next lookup starts with that sign-in.
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        if !observed_expiry_live(authority.expires_at) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }
}

// formal: open — Resolve and recheck authority before projecting creation lookup outcomes. | creation_lookup_auth
pub(super) async fn attach(auth: &Arc<AuthState>, mut request: Request, next: Next) -> Response {
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        if request
            .headers()
            .contains_key(super::resource_request::HEADER)
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let authority = auth.creation_reader(request.headers()).await?;
        let key_headers = authority.key_id.as_ref().map(|_| {
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, request.headers()[AUTHORIZATION].clone());
            headers
        });
        let (channel, credential) = if key_headers.is_some() {
            (
                layer2_core::ActivityChannel::Api,
                crate::request_audit::Credential::AgentKey,
            )
        } else {
            (
                layer2_core::ActivityChannel::Web,
                crate::request_audit::Credential::WebSession,
            )
        };
        auth.check_creation_standing(&authority).await?;
        crate::request_audit::bind(crate::request_audit::VerifiedActor {
            subject: authority.subject.clone(),
            channel,
            credential,
            scope: "personal",
        })
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        auth.http_projection.attach(
            request.extensions_mut(),
            IdentityMarker::Subject(authority.subject.clone()),
        );
        auth.http_projection.attach(
            request.extensions_mut(),
            IdentityMarker::CreationLookup(authority.subject.clone()),
        );
        let response = next.run(request).await;
        let key_readback = key_headers.zip(authority.key_id.as_deref());
        let recheck = creation_recheck(response.status().as_u16(), key_readback.is_some());
        if recheck != CreationRecheck::None {
            auth.check_creation_standing(&authority).await?;
            if let (CreationRecheck::StandingAndKey, Some((headers, id))) = (recheck, key_readback) {
                let current = auth
                    .resolve_request(&headers)
                    .await
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
                    .ok_or(StatusCode::UNAUTHORIZED)?;
                if !creation_key_readback(
                    &authority.subject,
                    &current.subject,
                    id,
                    current.account_key().map(|(id, _)| id),
                    current.authorization.allows(Capability::UseOwnSandboxes),
                ) {
                    return Err(StatusCode::FORBIDDEN);
                }
                tracing::info!(actor = "agent_key", key_id_sha256 = %super::identity::key_digest(id), "Authorize creation outcome lookup");
            }
        }
        Ok(response)
    })
    .await;
    match outcome {
        Ok(Ok(response)) => response,
        Ok(Err(status)) => auth
            .http_projection
            .refusal(Refusal::CreationLookup(status)),
        Err(_) => auth
            .http_projection
            .refusal(Refusal::CreationLookup(StatusCode::SERVICE_UNAVAILABLE)),
    }
}

#[cfg(test)]
#[path = "creation_outcomes_tests.rs"]
mod tests;
