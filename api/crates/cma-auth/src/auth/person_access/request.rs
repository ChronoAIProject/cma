//! Only matched submissions and one owner's waiting operation can request access.
use axum::{
    extract::{MatchedPath, Request},
    response::Response,
};
use layer2_core::{
    account_deletion::OpeningAccountStanding, sandbox::agent_io::ApprovalOrigin, StoreError,
    SubjectId,
};

use super::{
    fetch::{ask, Evidence},
    problem,
    publish::stored,
};
use crate::{
    auth::{account_standing, agent_keys, bearer, middleware, AuthState, RequestAuth},
    person_access::{
        access_step, after_fetch, AccessStep, AccountState, AfterFetch, Caller, Operation,
        StoredAccess,
    },
    SubjectAuthState,
};

#[derive(Default)]
pub(in crate::auth) struct AccessCall {
    route: Option<Operation>,
    waiting: Option<String>,
    pub opening: Option<OpeningAccountStanding>,
    pub refusal: Option<Response>,
    pub first_renewal: Option<SubjectAuthState>,
    handle_owner: Option<SubjectId>,
    guidance: Option<(SubjectId, Operation, AfterFetch, String)>,
}

impl AccessCall {
    // formal: no decision — Report whether the resolver already has a refusal.
    pub(in crate::auth) fn refused(&self) -> bool {
        self.refusal.is_some() || self.guidance.is_some()
    }

    // formal: core — Collect the initial review only for services that need access. | person_access::service_answer
    pub(in crate::auth) async fn take_refusal(
        &mut self,
        auth: &AuthState,
        request: &mut Request,
    ) -> Option<Response> {
        use crate::person_access::{service_answer, ServiceAnswer};
        let Some((owner, operation, action, base)) = self.guidance.take() else {
            return self.refusal.take();
        };
        let slugs = auth.http_projection.consent_services(&owner, request).await;
        let mut required: std::collections::BTreeSet<_> = slugs
            .into_iter()
            .flatten()
            .map(|v| v.as_str().to_owned())
            .collect();
        required.retain(|_| service_answer(false, None) == ServiceAnswer::AskAccess);
        let link = if required.is_empty() {
            super::fetch::consent_link(&base).then_some(base)
        } else {
            super::services::named_link(&base, &required)
        };
        Some(problem::consent(operation, action, link, &required))
    }

    // formal: core — Only creations using a handle can need review before issuing a new key. | person_access::renewal
    fn observe(&mut self, row: Option<&SubjectAuthState>) {
        self.handle_owner = row
            .filter(|_| self.route == Some(Operation::Create))
            .filter(|row| row.renewal() == crate::person_access::Renewal::Handle)
            .map(|row| row.subject.clone());
    }

    // formal: no decision — Project the verified owner into this request's service review.
    pub(in crate::auth) fn attach(
        &self,
        auth: &AuthState,
        request: &mut Request,
        resolved: &RequestAuth,
    ) {
        if let Some(owner) = self
            .handle_owner
            .as_ref()
            .filter(|owner| **owner == resolved.subject)
        {
            auth.http_projection.attach(
                request.extensions_mut(),
                crate::auth::http_projection::IdentityMarker::HandleOwner(owner.clone()),
            );
        }
    }

    // formal: no decision — Decode matched route templates into the operation understood by the access rule.
    pub(in crate::auth) fn from_request(request: &Request) -> Self {
        let matched = request
            .extensions()
            .get::<MatchedPath>()
            .map(|path| path.as_str());
        let mut waiting = None;
        let route = match (request.method().as_str(), matched) {
            ("POST", Some("/api/v1/agents" | "/api/v1/sandboxes")) => Some(Operation::Create),
            (
                "POST",
                Some(
                    "/api/v1/agents/{id}/input"
                    | "/api/v1/responses"
                    | "/api/v2/responses"
                    | "/api/v2/agents/{agent_id}/responses",
                ),
            ) => Some(Operation::Message),
            ("GET", Some("/api/v1/agent-lifecycle/{id}")) => {
                waiting = request
                    .uri()
                    .path()
                    .rsplit('/')
                    .next()
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned);
                Some(Operation::WaitingRead)
            }
            _ => None,
        };
        Self {
            route,
            waiting,
            ..Default::default()
        }
    }

    // formal: no decision — Only submissions can repair retained authority before admission.
    pub(in crate::auth) fn submission(&self) -> bool {
        matches!(self.route, Some(Operation::Create | Operation::Message))
    }

    // formal: core — Resolve the verified bearer and its stored owner without changing the direct caller's permissions. | person_access::access_step
    pub(in crate::auth) async fn bearer(
        &mut self,
        auth: &AuthState,
        request: &RequestAuth,
        verified: &SubjectId,
    ) -> Result<(), StoreError> {
        let Some(operation) = self.route else {
            return Ok(());
        };
        let Some(token) = request.delegated_credential.as_deref() else {
            return Ok(());
        };
        let caller = if agent_keys::is_agent_key(token)
            || matches!(request.approval_origin, ApprovalOrigin::AgentKey { .. })
        {
            Caller::Agent
        } else if bearer::permits_personal_authority(token) {
            Caller::Person
        } else {
            return Ok(());
        };
        let mut row = match auth.store.subject(verified).await {
            Ok(row) => row,
            Err(_) if operation == Operation::WaitingRead => return Ok(()),
            Err(error) => return Err(error),
        };
        if let Some(owner) = row.as_mut().filter(|owner| {
            owner.subject == *verified
                && request.subject == *verified
                && owner.renewal() == crate::person_access::Renewal::Handle
                && operation != Operation::WaitingRead
        }) {
            if crate::auth::refresh::refresh_if_needed(auth, owner)
                .await
                .is_err()
            {
                self.refusal = Some(middleware::identity_failure());
                return Ok(());
            }
        }
        if let Some(owner) = row.as_mut().filter(|owner| {
            owner.subject == *verified
                && request.subject == *verified
                && self.submission()
                && auth.access_refusals.get().is_none()
                && owner.renewal() == crate::person_access::Renewal::SignIn
        }) {
            // The direct caller has already established its own authority.
            // No retained evidence can grant it another permission.
            if crate::auth::refresh::due(owner) {
                crate::auth::refresh::refresh_if_needed(auth, owner).await?;
            } else if let Ok((_, Some(status))) = crate::auth::cookie_authorization::verify_status(
                auth,
                verified,
                owner,
                crate::auth::cookie_authorization::PROVIDER_VERIFICATION_TIMEOUT,
            )
            .await
            {
                if crate::access_gap::key_step(true, Some(status), false)
                    == crate::access_gap::KeyStep::Renew
                {
                    crate::auth::refresh::renew_current(auth, owner, true).await?;
                }
            }
        }
        self.observe(row.as_ref());
        self.acquire(
            auth,
            request,
            verified.as_str(),
            row.as_ref(),
            caller,
            Evidence::Bearer(token),
        )
        .await;
        Ok(())
    }

    // formal: core — The verified assertion names the caller. A forwarded, known deployment key can only restrict eligibility. | person_access::access_step
    pub(in crate::auth) async fn proxy(
        &mut self,
        auth: &AuthState,
        request: &RequestAuth,
        identity: &crate::auth::nyxid_proxy::jwt::VerifiedIdentity,
        token: &str,
        forwarded_key: Option<String>,
        current: Option<&SubjectAuthState>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        if self.route.is_none() {
            return Ok(None);
        }
        self.observe(current);
        if stored(current) == StoredAccess::Working {
            return Ok(None);
        }
        let caller = if identity.person && !identity.has_owner_session && !identity.has_owner_turn {
            Caller::Away
        } else if identity.person {
            Caller::Person
        } else if self.waiting.is_some() {
            return Ok(None);
        } else if let Some(key) = forwarded_key {
            if auth.is_known_binding_key(&key).await? {
                Caller::OwnKey
            } else {
                Caller::Agent
            }
        } else {
            Caller::Agent
        };
        Ok(self
            .acquire(
                auth,
                request,
                &identity.subject,
                current,
                caller,
                Evidence::Identity(token),
            )
            .await)
    }

    // formal: core — Reuse the opening account check and restrict polling to a verified owner's waiting creation. | person_access::access_step
    pub(super) async fn acquire(
        &mut self,
        auth: &AuthState,
        request: &RequestAuth,
        verified: &str,
        current: Option<&SubjectAuthState>,
        caller: Caller,
        evidence: Evidence<'_>,
    ) -> Option<SubjectAuthState> {
        let operation = self.route?;
        let subject = &request.subject;
        let same_person =
            verified == subject.as_str() && current.is_none_or(|row| row.subject == *subject);
        let stored = stored(current);
        if access_step(stored, caller, operation, same_person, AccountState::Open)
            == AccessStep::Continue
        {
            return None;
        }
        let read = operation == Operation::WaitingRead;
        if read
            && !auth
                .store
                .waiting_for_access(subject, self.waiting.as_deref()?)
                .await
                .unwrap_or(false)
        {
            return None;
        }
        let mark = match auth.store.access_mark(subject).await {
            Ok(Some(mark)) => mark,
            Ok(None) => {
                self.refusal = Some(auth.deletion_problem());
                return None;
            }
            Err(_) => {
                self.refusal = (!read).then(account_standing::unavailable);
                return None;
            }
        };
        let standing = match OpeningAccountStanding::check(&auth.standing, subject).await {
            Ok(Some(opening)) => {
                self.opening = Some(opening);
                AccountState::Open
            }
            Ok(None) => AccountState::Closed,
            Err(_) => AccountState::Unread,
        };
        match access_step(stored, caller, operation, same_person, standing) {
            AccessStep::Continue => return None,
            AccessStep::Refuse => {
                self.refusal = Some(auth.deletion_problem());
                return None;
            }
            AccessStep::Retry => {
                self.refusal = Some(account_standing::unavailable());
                return None;
            }
            AccessStep::Fetch => {}
        }
        let reply = ask(auth, subject, evidence, mark).await;
        let action = after_fetch(operation, reply.answer);
        self.refusal = match action {
            AfterFetch::Publish => {
                if let Some(fetched) = reply.access {
                    let offered = fetched.handle.clone();
                    if let Ok(row) = auth.publish_access(request, current, fetched).await {
                        self.observe(Some(&row));
                        if row.access_handle.as_ref() == Some(&offered) {
                            self.first_renewal = Some(row.clone());
                        }
                        // Polls keep the identity that could already read this operation.
                        return (!read).then_some(row);
                    }
                }
                (!read).then(middleware::identity_failure)
            }
            AfterFetch::Continue => None,
            AfterFetch::Refuse => Some(auth.deletion_problem()),
            AfterFetch::NeedPerson | AfterFetch::AskConsent => {
                // A concurrent press can finish while the earlier refusal is in flight.
                if let Ok(row) = auth.current_access(subject).await {
                    self.observe(Some(&row));
                    return (!read).then_some(row);
                }
                if let Some(url) = reply.consent_url {
                    self.guidance = Some((subject.clone(), operation, action, url));
                    None
                } else {
                    Some(problem::consent(
                        operation,
                        action,
                        None,
                        &Default::default(),
                    ))
                }
            }
            AfterFetch::Retry => Some(middleware::identity_failure_after(
                reply.retry_after.unwrap_or(3),
            )),
        };
        None
    }
}
