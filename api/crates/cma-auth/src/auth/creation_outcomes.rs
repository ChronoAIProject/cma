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

use crate::{
    account_access_rules::{
        creation_key_readback, creation_reader_decision, creation_recheck, creation_standing,
        creation_stored_owner, lookup_authority, matches_lookup_subject, CreationRecheck, Login,
        LookupAuthority, LookupRefusal, OwnerAction, OwnerGrant, Reader, ReaderAction,
        SessionLogin, Standing, StandingAction, StatementResult,
    },
    owner_grant_fence::OwnerGrantCredential,
};

use super::{
    cookie_authorization,
    http_projection::{IdentityMarker, Refusal},
    nyxid_proxy::{self, jwt},
    persistence::{DurableSubjectTokens, SubjectAuthState},
    AuthMode, AuthState, AUTH_COOKIE, AUTH_COOKIE_DOMAIN,
};

impl From<LookupRefusal> for StatusCode {
    // formal: blocked — Translate each proved creation lookup refusal to its HTTP status. | creation_refusals_preserve_http_status
    fn from(refusal: LookupRefusal) -> Self {
        match refusal {
            LookupRefusal::Unauthorized => StatusCode::UNAUTHORIZED,
            LookupRefusal::Forbidden => StatusCode::FORBIDDEN,
            LookupRefusal::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

// formal: blocked — SystemTime gives the signed distance to expiry for the creation lookup rules. | a_signed_statement_answers_for_a_person_without_a_stored_sign_in
fn remaining(expires_at: SystemTime) -> Option<u128> {
    expires_at
        .duration_since(SystemTime::now())
        .ok()
        .map(|span| span.as_nanos())
}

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
    // formal: core — Resolve the selected credential and read only its owner. | HTTP header decoding, NyxID verification and Auth store | Supply actual credential and store results in the order requested by the rule. | account_access_rules::creation_reader_decision
    async fn creation_reader(&self, headers: &HeaderMap) -> Result<Authority, StatusCode> {
        let statement = headers
            .contains_key(nyxid_proxy::HEADER)
            .then(|| jwt::identity_token(headers).ok().flatten());
        let bearer = super::bearer::bearer_token(headers);
        let mut reader = Reader {
            proof_required: self.proxy_require_request_proof,
            resource_header: headers.contains_key(super::resource_request::HEADER),
            statement,
            verifier: self.identity_proxy.is_some(),
            bearer: bearer.as_deref(),
            trusted: matches!(self.mode, AuthMode::Trusted { .. }),
            cookie: super::session_routes::request_cookie(headers, AUTH_COOKIE),
            identity: None,
            key: None,
            login: None,
            owner: None,
        };

        // The rule selects a single credential. Its next decision gates the owner read.
        let mut identity = None;
        let mut key = None;
        let mut browser = None;
        match creation_reader_decision(&reader)? {
            ReaderAction::VerifyStatement(token) => {
                let verifier = self
                    .identity_proxy
                    .as_ref()
                    .ok_or(StatusCode::UNAUTHORIZED)?;
                let result = verifier.verify(token).await;
                identity = Some(
                    result
                        .map(|identity| {
                            let subject = SubjectId::new(identity.subject);
                            (
                                subject,
                                identity.person,
                                identity.permissions,
                                identity.expires_at,
                            )
                        })
                        .map_err(|error| match error {
                            jwt::VerifyError::Rejected(_) => StatementResult::Rejected,
                            jwt::VerifyError::Unavailable(_)
                            | jwt::VerifyError::Retryable { .. } => StatementResult::Unavailable,
                        }),
                );
                reader.identity = identity.as_ref().map(|result| match result {
                    Ok((subject, person, _, _)) => StatementResult::Verified {
                        subject,
                        person: *person,
                    },
                    Err(error) => *error,
                });
            }
            ReaderAction::ResolveKey => {
                key = Some(self.resolve_request(headers).await);
                reader.key = key.as_ref().map(|result| {
                    result.as_ref().map_err(|_| ()).map(|verified| {
                        verified.as_ref().map(|request| {
                            (&request.subject, request.account_key().map(|(id, _)| id))
                        })
                    })
                });
            }
            ReaderAction::ReadLogin(cookie) => {
                let id = super::persistence::SecretDigest::identify(AUTH_COOKIE_DOMAIN, cookie);
                let login = self.store.browser_login(&id).await;
                browser = Some((id, login));
                reader.login = browser.as_ref().map(|(_, result)| {
                    result.as_ref().map_err(|_| ()).map(|login| {
                        login.as_ref().map(|login| Login {
                            subject: &login.subject,
                            remaining: remaining(login.expires_at),
                        })
                    })
                });
            }
            _ => return Err(StatusCode::SERVICE_UNAVAILABLE),
        }
        let ReaderAction::ReadOwner(subject) = creation_reader_decision(&reader)? else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        let owner = self.store.subject(subject).await;
        reader.owner = Some(
            owner
                .as_ref()
                .map_err(|_| ())
                .map(|owner| owner.as_ref().map(|owner| &owner.subject)),
        );
        let action = creation_reader_decision(&reader)?;
        let ready = match action {
            ReaderAction::ReadyStatement => ReaderAction::ReadyStatement,
            ReaderAction::ReadyKey => ReaderAction::ReadyKey,
            ReaderAction::ReadyBrowser => ReaderAction::ReadyBrowser,
            _ => return Err(StatusCode::SERVICE_UNAVAILABLE),
        };
        let owner = owner.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        match (ready, identity, key, browser) {
            (
                ReaderAction::ReadyStatement,
                Some(Ok((subject, _, permissions, expires_at))),
                _,
                _,
            ) => Ok(Authority {
                subject,
                owner,
                ceiling: Some(crate::permissions::capabilities_from_permissions(
                    permissions,
                )),
                expires_at: Some(expires_at),
                key_id: None,
                session: None,
            }),
            (ReaderAction::ReadyKey, _, Some(Ok(Some(verified))), _) => {
                let (key_id, expires_at) = verified.account_key().ok_or(StatusCode::FORBIDDEN)?;
                Ok(Authority {
                    owner,
                    key_id: Some(key_id.to_owned()),
                    subject: verified.subject.clone(),
                    ceiling: Some(verified.authorization),
                    expires_at,
                    session: None,
                })
            }
            (ReaderAction::ReadyBrowser, _, _, Some((id, Ok(Some(login))))) => Ok(Authority {
                subject: login.subject,
                owner,
                ceiling: None,
                expires_at: Some(login.expires_at),
                key_id: None,
                session: Some(id),
            }),
            _ => Err(StatusCode::SERVICE_UNAVAILABLE),
        }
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
    // formal: core — Verify the stored tokens and restrict the verified permission. | Provider verification, capability set and SystemTime | Project token text, remaining time, personal authority and both Sandbox grants. | account_access_rules::creation_stored_owner
    async fn verify_stored_owner<'a>(
        &self,
        owner: &'a SubjectAuthState,
        ceiling: Option<&Authorization>,
    ) -> Result<&'a DurableSubjectTokens, LookupRefusal> {
        let tokens = owner.tokens.as_ref();
        let credential = tokens.map(|tokens| OwnerGrantCredential {
            access_token: tokens.access_token.expose(),
            remaining_nanos: remaining(tokens.expires_at),
        });
        let OwnerAction::VerifyProvider = creation_stored_owner(credential.as_ref(), None, None)?
        else {
            return Err(LookupRefusal::Unavailable);
        };
        let verified =
            cookie_authorization::request_for_browser_cookie(self, &owner.subject, owner.clone())
                .await;
        let grant = verified.as_ref().map_err(|_| ()).map(|verified| {
            verified.as_ref().map(|verified| OwnerGrant {
                personal: self.owner_session_authority(verified).is_some(),
                sandbox: verified.authorization.allows(Capability::UseOwnSandboxes),
            })
        });
        let OwnerAction::Ready = creation_stored_owner(
            credential.as_ref(),
            Some(grant),
            ceiling.map(|limit| limit.allows(Capability::UseOwnSandboxes)),
        )?
        else {
            return Err(LookupRefusal::Unavailable);
        };
        tokens.ok_or(LookupRefusal::Unavailable)
    }

    // formal: core — Require standing and current custody before the last expiry check. | Auth store, standing, provider and SystemTime | Execute only the next read selected by the rule and supply its exact result. | account_access_rules::creation_standing
    async fn verify_creation_standing(&self, authority: &Authority) -> Result<(), StatusCode> {
        let mut input = Standing {
            initial: authority.expires_at.map(remaining),
            ceiling: authority
                .ceiling
                .as_ref()
                .map(|limit| limit.allows(Capability::UseOwnSandboxes)),
            has_owner: authority.owner.is_some(),
            has_session: authority.session.is_some(),
            owner_check: None,
            standing: None,
            session: None,
            custody: None,
            statement_owner: None,
            final_expiry: None,
        };
        let mut tokens = None;
        if let StandingAction::VerifyOwner = creation_standing(&input)? {
            let owner = authority
                .owner
                .as_ref()
                .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
            let result = self
                .verify_stored_owner(owner, authority.ceiling.as_ref())
                .await;
            input.owner_check = Some(result.map(|_| ()));
            tokens = result.ok();
        }
        let StandingAction::ReadStanding = creation_standing(&input)? else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        input.standing = Some(
            self.standing
                .authoritative(&authority.subject)
                .await
                .map_err(|_| ()),
        );

        let mut session_read = None;
        if let StandingAction::ReadSession = creation_standing(&input)? {
            let id = authority.session.as_ref().ok_or(StatusCode::FORBIDDEN)?;
            let owner = authority
                .owner
                .as_ref()
                .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
            session_read = Some(self.store.browser_session(id).await);
            input.session = session_read.as_ref().map(|result| {
                result.as_ref().map_err(|_| ()).map(|record| {
                    record.as_ref().map(|(login, current)| SessionLogin {
                        expected_id: id.as_bytes(),
                        actual_id: login.id.as_bytes(),
                        expected_subject: &owner.subject,
                        login: Login {
                            subject: &login.subject,
                            remaining: remaining(login.expires_at),
                        },
                        has_current_owner: current.is_some(),
                    })
                })
            });
        }
        match creation_standing(&input)? {
            StandingAction::CheckSessionCustody => {
                let (Some(owner), Some(tokens), Some(Ok(Some((_, Some(current)))))) =
                    (&authority.owner, tokens, &session_read)
                else {
                    return Err(StatusCode::SERVICE_UNAVAILABLE);
                };
                input.custody = Some(
                    cookie_authorization::require_matching_custody(owner, tokens, current, false)
                        .map_err(|_| ()),
                );
            }
            StandingAction::CheckOwnerCustody => {
                let owner = authority
                    .owner
                    .as_ref()
                    .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
                input.custody = Some(
                    cookie_authorization::require_current_custody(self, owner)
                        .await
                        .map_err(|_| ()),
                );
            }
            StandingAction::RecheckStatement => {
                input.statement_owner = Some(
                    self.lookup_owner(&authority.subject, true)
                        .await
                        .map(|owner| owner.map(|_| ()))
                        .map_err(|_| ()),
                );
            }
            _ => return Err(StatusCode::SERVICE_UNAVAILABLE),
        }
        let StandingAction::CheckExpiry = creation_standing(&input)? else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        input.final_expiry = Some(authority.expires_at.map(remaining));
        match creation_standing(&input)? {
            StandingAction::Ready => Ok(()),
            _ => Err(StatusCode::SERVICE_UNAVAILABLE),
        }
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
