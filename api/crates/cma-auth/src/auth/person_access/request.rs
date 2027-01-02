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
    access_request::{request_step, RequestEvent as Event, RequestStep as Step},
    auth::{account_standing, agent_keys, bearer, middleware, AuthState, RequestAuth},
    person_access::{AccountState, AfterFetch, Caller, Operation, Renewal, StoredAccess},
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
    // formal: core — Pending guidance stops resolution even before a refusal has been rendered. | access_request::request_step
    pub(in crate::auth) fn refused(&self) -> bool {
        request_step(Event::Refused {
            response: self.refusal.is_some(),
            guidance: self.guidance.is_some(),
        }) == Step::Proceed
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

    // formal: core — Retain a handle owner only for creation. | access_request::request_step
    fn observe(&mut self, row: Option<&SubjectAuthState>) {
        let action = request_step(Event::Observe(
            self.route,
            row.map(SubjectAuthState::renewal),
        ));
        self.handle_owner = row
            .filter(|_| action == Step::Proceed)
            .map(|row| row.subject.clone());
    }

    // formal: core — Attach the previously selected owner only when the resolved subject agrees. | access_request::request_step
    pub(in crate::auth) fn attach(
        &self,
        auth: &AuthState,
        request: &mut Request,
        resolved: &RequestAuth,
    ) {
        let owner_matches = self.handle_owner.as_ref() == Some(&resolved.subject);
        if request_step(Event::Attach { owner_matches }) == Step::Proceed {
            auth.http_projection.attach(
                request.extensions_mut(),
                crate::auth::http_projection::IdentityMarker::HandleOwner(resolved.subject.clone()),
            );
        }
    }

    // formal: core — Capture the route with the offer known at admission. | access_request::request_step
    pub(in crate::auth) fn for_server(auth: &AuthState, request: &Request) -> Self {
        Self::capture(request, auth.key_access_offered())
    }

    #[cfg(test)]
    pub(super) fn from_request(request: &Request) -> Self {
        Self::capture(request, true)
    }

    // formal: core — Use only matched routes and preserve the exact nonempty waiting identifier. | access_request::request_step
    fn capture(request: &Request, offered: bool) -> Self {
        let path = request
            .extensions()
            .get::<MatchedPath>()
            .map_or("", MatchedPath::as_str);
        let id = request.uri().path().rsplit('/').next().unwrap_or_default();
        let action = request_step(Event::Route {
            method: request.method().as_str(),
            path,
            offered,
            has_id: !id.is_empty(),
        });
        match action {
            Step::RouteTo(operation, retain_id) => Self {
                route: Some(operation),
                waiting: retain_id.then(|| id.to_owned()),
                ..Default::default()
            },
            _ => Self::default(),
        }
    }

    // formal: core — Only creation and message routes can repair retained authority before admission. | access_request::request_step
    pub(in crate::auth) fn submission(&self) -> bool {
        request_step(Event::Submission(self.route)) == Step::Proceed
    }

    // formal: blocked — Check the offer, forward the observed owner row to renewal only on Refresh, then recheck the offer before acquisition. | async, MongoDB and HTTP | Decided by access_request::request_step. | auth::person_access::tests::availability_tests::an_expired_handle_is_preserved_across_a_provider_refusal
    pub(in crate::auth) async fn bearer(
        &mut self,
        auth: &AuthState,
        request: &RequestAuth,
        verified: &SubjectId,
    ) -> Result<(), StoreError> {
        let entry = request_step(Event::Enter {
            offered: auth.key_access_offered(),
            route: self.route,
        });
        let (Step::Proceed, Some(operation)) = (entry, self.route) else {
            return Ok(());
        };
        let token = request.delegated_credential.as_deref();
        let action = request_step(Event::Bearer {
            token: token.is_some(),
            agent_key: token.is_some_and(agent_keys::is_agent_key),
            agent_origin: matches!(request.approval_origin, ApprovalOrigin::AgentKey { .. }),
            personal: token.is_some_and(bearer::permits_personal_authority),
        });
        let (Step::As(caller), Some(token)) = (action, token) else {
            return Ok(());
        };
        let read = auth.store.subject(verified).await;
        let owner = read.as_ref().ok().and_then(Option::as_ref);
        let action = request_step(Event::Owner {
            operation,
            read_failed: read.is_err(),
            verified_owner: owner.is_some_and(|row| row.subject == *verified),
            request_owner: request.subject == *verified,
            renewal: owner.map_or(Renewal::Absent, SubjectAuthState::renewal),
        });
        if action == Step::Skip {
            return Ok(());
        }
        let mut row = read?;
        let failed = match (action, row.as_mut()) {
            (Step::Refresh, Some(owner)) => crate::auth::refresh::refresh_if_needed(auth, owner)
                .await
                .is_err(),
            _ => false,
        };
        match request_step(Event::Refreshed {
            failed,
            offered: auth.key_access_offered(),
        }) {
            Step::Proceed => {}
            Step::Unavailable => {
                self.refusal = Some(middleware::identity_failure());
                return Ok(());
            }
            _ => return Ok(()),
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

    // formal: blocked — Read forwarded key history before taking the access mark or requesting a binding. | async, MongoDB and HTTP | Decided by access_request::request_step. | auth::person_access::tests::request_order_tests::a_known_forwarded_key_stops_before_the_access_mark_and_binding_request
    pub(in crate::auth) async fn proxy(
        &mut self,
        auth: &AuthState,
        request: &RequestAuth,
        identity: &crate::auth::nyxid_proxy::jwt::VerifiedIdentity,
        token: &str,
        forwarded_key: Option<String>,
        current: Option<&SubjectAuthState>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        if request_step(Event::Enter {
            offered: auth.key_access_offered(),
            route: self.route,
        }) != Step::Proceed
        {
            return Ok(None);
        }
        self.observe(current);
        let mut action = request_step(Event::Proxy {
            working: stored(current) == StoredAccess::Working,
            person: identity.person,
            session: identity.has_owner_session,
            turn: identity.has_owner_turn,
            waiting: self.waiting.is_some(),
            forwarded: forwarded_key.is_some(),
        });
        if let (Step::CheckKey, Some(key)) = (action, forwarded_key) {
            let known = auth.is_known_binding_key(&key).await;
            action = request_step(Event::Key(known.as_ref().ok().copied()));
            if action == Step::Propagate {
                known?;
            }
        }
        let Step::As(caller) = action else {
            return Ok(None);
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

    // formal: blocked — Check any waiting receipt, take the mark and confirm standing before requesting a binding. | async, MongoDB and HTTP | Decided by access_request::request_step. | auth::person_access::tests::request_order_tests::both_acquisition_paths_check_standing_after_the_mark_and_before_the_post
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
        let mut action = request_step(Event::Begin {
            operation,
            caller,
            stored: stored(current),
            same_person,
            has_id: self.waiting.is_some(),
        });
        if action == Step::CheckWaiting {
            let id = self.waiting.as_deref()?;
            action = request_step(Event::Waiting(
                auth.store.waiting_for_access(subject, id).await.ok(),
            ));
        }
        if action != Step::ReadMark {
            return None;
        }
        let mark = auth.store.access_mark(subject).await;
        let state = match &mark {
            Ok(Some(_)) => AccountState::Open,
            Ok(None) => AccountState::Closed,
            Err(_) => AccountState::Unread,
        };
        action = request_step(Event::Mark(operation, state));
        if action == Step::CheckStanding {
            let standing = match OpeningAccountStanding::check(&auth.standing, subject).await {
                Ok(Some(opening)) => {
                    self.opening = Some(opening);
                    AccountState::Open
                }
                Ok(None) => AccountState::Closed,
                Err(_) => AccountState::Unread,
            };
            action = request_step(Event::Standing(
                operation,
                standing,
                auth.key_access_offered(),
            ));
        }
        match action {
            Step::Closed => {
                self.refusal = Some(auth.deletion_problem());
                return None;
            }
            Step::StandingFailure => {
                self.refusal = Some(account_standing::unavailable());
                return None;
            }
            Step::Fetch => {}
            _ => return None,
        }
        let reply = ask(auth, subject, evidence, mark.ok()??).await;
        let Step::After(action) = request_step(Event::Reply(operation, reply.answer)) else {
            self.refusal = Some(middleware::identity_failure());
            return None;
        };
        self.refusal = match action {
            AfterFetch::Publish => {
                let published = match reply.access {
                    Some(fetched) => {
                        let offered = fetched.handle.clone();
                        auth.publish_access(request, current, fetched)
                            .await
                            .ok()
                            .map(|row| (row, offered))
                    }
                    None => None,
                };
                let step = request_step(Event::Published {
                    operation,
                    success: published.is_some(),
                    same_handle: published
                        .as_ref()
                        .is_some_and(|(row, handle)| row.access_handle.as_ref() == Some(handle)),
                });
                match (step, published) {
                    (Step::Adopt { queue, replace }, Some((row, _))) => {
                        self.observe(Some(&row));
                        if queue {
                            self.first_renewal = Some(row.clone());
                        }
                        return replace.then_some(row);
                    }
                    (Step::Unavailable, _) => Some(middleware::identity_failure()),
                    _ => None,
                }
            }
            AfterFetch::Continue => None,
            AfterFetch::Refuse => Some(auth.deletion_problem()),
            AfterFetch::NeedPerson | AfterFetch::AskConsent => {
                let winner = auth.current_access(subject).await.ok();
                let step = request_step(Event::Guidance {
                    winner: winner.is_some(),
                    link: reply.consent_url.is_some(),
                });
                match step {
                    Step::UseWinner => {
                        self.observe(winner.as_ref());
                        return winner;
                    }
                    Step::NameServices => {
                        self.guidance =
                            Some((subject.clone(), operation, action, reply.consent_url?));
                        None
                    }
                    _ => Some(problem::consent(
                        operation,
                        action,
                        None,
                        &Default::default(),
                    )),
                }
            }
            AfterFetch::Retry => {
                let seconds = match request_step(Event::Retry(reply.retry_after)) {
                    Step::RetryAfter(seconds) => seconds,
                    _ => 3,
                };
                Some(middleware::identity_failure_after(seconds))
            }
        };
        None
    }
}
