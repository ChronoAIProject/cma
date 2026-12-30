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

use super::{
    cookie_authorization,
    http_projection::{IdentityMarker, Refusal},
    nyxid_proxy::{self, jwt},
    persistence::SubjectAuthState,
    AuthMode, AuthState, AUTH_COOKIE, AUTH_COOKIE_DOMAIN,
};

struct Authority {
    owner: SubjectAuthState,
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
            let owner = self
                .store
                .subject(&subject)
                .await
                .map_err(|_| UNAVAILABLE)?
                .filter(|owner| owner.subject == subject)
                .ok_or(StatusCode::FORBIDDEN)?;
            let asserted = crate::permissions::capabilities_from_permissions(identity.permissions);
            return Ok(Authority {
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
            let owner = self
                .store
                .subject(&verified.subject)
                .await
                .map_err(|_| UNAVAILABLE)?
                .filter(|owner| owner.subject == verified.subject)
                .ok_or(StatusCode::FORBIDDEN)?;
            return Ok(Authority {
                owner,
                key_id: Some(key_id.to_owned()),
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
        if owner.subject != login.subject {
            return Err(UNAVAILABLE);
        }
        Ok(Authority {
            owner,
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

    async fn verify_creation_standing(&self, authority: &Authority) -> Result<(), StatusCode> {
        let unavailable = |_| StatusCode::SERVICE_UNAVAILABLE;
        let owner = &authority.owner;
        if authority
            .expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
            || authority
                .ceiling
                .as_ref()
                .is_some_and(|ceiling| !ceiling.allows(Capability::UseOwnSandboxes))
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let Some(tokens) = owner.usable_tokens(SystemTime::now()) else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        let verified =
            cookie_authorization::request_for_browser_cookie(self, &owner.subject, owner.clone())
                .await
                .map_err(unavailable)?
                .ok_or(StatusCode::FORBIDDEN)?;
        let effective = authority
            .ceiling
            .as_ref()
            .map_or(verified.authorization.clone(), |ceiling| {
                nyxid_proxy::intersect(ceiling, &verified.authorization)
            });
        if !effective.allows(Capability::UseOwnSandboxes)
            || self.owner_session_authority(&verified).is_none()
        {
            return Err(StatusCode::FORBIDDEN);
        }
        if self
            .standing
            .authoritative(&owner.subject)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        {
            return Err(StatusCode::FORBIDDEN);
        }
        if let Some(session) = &authority.session {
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
        } else {
            cookie_authorization::require_current_custody(self, owner)
                .await
                .map_err(unavailable)?;
        }
        if authority
            .expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
        {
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
            subject: authority.owner.subject.clone(),
            channel,
            credential,
            scope: "personal",
        })
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        auth.http_projection.attach(
            request.extensions_mut(),
            IdentityMarker::Subject(authority.owner.subject.clone()),
        );
        auth.http_projection.attach(
            request.extensions_mut(),
            IdentityMarker::CreationLookup(authority.owner.subject.clone()),
        );
        let response = next.run(request).await;
        if response.status().is_success() || response.status() == StatusCode::CONFLICT {
            auth.check_creation_standing(&authority).await?;
            if let (Some(headers), Some(id)) = (key_headers, authority.key_id.as_deref()) {
                let current = auth
                    .resolve_request(&headers)
                    .await
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
                    .ok_or(StatusCode::UNAUTHORIZED)?;
                if current.subject != authority.owner.subject
                    || current.account_key().map(|(id, _)| id) != Some(id)
                    || !current.authorization.allows(Capability::UseOwnSandboxes)
                {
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
