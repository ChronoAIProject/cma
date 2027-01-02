//! Reconcile a verified person's current provider access after a consent change.
use axum::{
    body::{to_bytes, Body},
    extract::{MatchedPath, Request},
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    account_deletion::OpeningAccountStanding, resource_access::CredentialSource,
    sandbox::agent_io::ApprovalOrigin, SubjectId,
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use super::fetch::{ask, Evidence};
use crate::{
    access_request::{
        press_action, request_step, PressAction as Action, PressEvent as Event, RequestEvent,
        RequestStep,
    },
    auth::{
        expiry_is_live, http_projection::IdentityMarker, middleware::identity_failure,
        nyxid_proxy::jwt, refresh, AuthState, RequestAuth,
    },
    person_access::AccountState,
    SubjectAuthState,
};

// formal: core — Match the signed press independently of the ordinary offer gate. | access_request::request_step
pub(in crate::auth) fn matches(request: &Request) -> bool {
    request_step(RequestEvent::Route {
        method: request.method().as_str(),
        path: request
            .extensions()
            .get::<MatchedPath>()
            .map_or("", MatchedPath::as_str),
        offered: false,
        has_id: false,
    }) == RequestStep::Press
}

// formal: no decision — Project a fixed problem without provider fields or credentials.
fn problem(status: StatusCode, code: &'static str, title: &'static str) -> Response {
    (status, [(header::CONTENT_TYPE, "application/problem+json")],
        Json(serde_json::json!({"type":format!("https://spec.chrono-ai.fun/cma/1.0/problems/{}", code.replace('_', "-")),
        "title":code.replace('_', " "),"detail":title,"status":status.as_u16(),"code":code}))).into_response()
}

// formal: blocked — Reconcile before dispatching the empty request with both receipts and set private caching on either result. | async, HTTP | Decided by access_request::press_action. | auth::person_access::tests::request_order_tests::a_new_press_dispatches_both_receipts_and_an_empty_body_only_after_publication
pub(in crate::auth) async fn attach(
    auth: Arc<AuthState>,
    request: Request,
    next: Next,
    renewal: &mut Option<SubjectAuthState>,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let result = reconcile(&auth, &parts.headers, body, renewal).await;
    let mut response = match (press_action(Event::Dispatch(result.is_ok())), result) {
        (Action::Attach, Ok(owner)) => {
            auth.http_projection
                .attach(&mut parts.extensions, IdentityMarker::Subject(owner));
            auth.http_projection
                .attach(&mut parts.extensions, IdentityMarker::AccessReady);
            next.run(Request::from_parts(parts, Body::empty())).await
        }
        (Action::ReturnRefusal, Err(response)) => response,
        _ => identity_failure(),
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    response
}

// formal: no decision — Forward the same two notifications as a newly published row.
async fn wake(auth: &AuthState, owner: &SubjectId) {
    auth.store.wake_waiting_creations(owner);
    auth.notify_sandbox_renewals(owner).await;
}

// formal: core — Only an open account can proceed past a mark or an opening check. | access_request::press_action
fn checked<T, E>(auth: &AuthState, answer: Result<Option<T>, E>) -> Result<T, Response> {
    let state = match &answer {
        Ok(Some(_)) => AccountState::Open,
        Ok(None) => AccountState::Closed,
        Err(_) => AccountState::Unread,
    };
    match (press_action(Event::Standing(state)), answer) {
        (Action::Check, Ok(Some(receipt))) => Ok(receipt),
        (Action::Closed, _) => Err(auth.deletion_problem()),
        _ => Err(identity_failure()),
    }
}

// formal: core — Sample the clock once and report strict liveness separately from nonblank text. | rules::browser_expiry_is_live
fn token_fields(row: &SubjectAuthState) -> Option<(bool, bool)> {
    let now = SystemTime::now();
    row.tokens.as_ref().map(|token| {
        (
            expiry_is_live(token.expires_at, now),
            !token.access_token.expose().trim().is_empty(),
        )
    })
}

// formal: blocked — Check headers and mode before the offer, forward the row checked by SubjectAuthState::validate to renewal and recheck standing after the mark. AccessHandle::eq compares both fields for same_handle. A handle holds a signing key, so printable observations contain no secret. A missing or different handle wakes only for a live token. See auth::person_access::tests::request_order_tests::only_the_complete_published_handle_queues_renewal. | async, HTTP and MongoDB | Decided by access_request::press_action, credential_claims::signed_person, rules::browser_expiry_is_live, access_offer::offer_step, person_access::complete_row, fencing::SubjectFencing::validate, person_access::renewal and access_gap::press_step. | auth::person_access::tests::request_order_tests::both_acquisition_paths_check_standing_after_the_mark_and_before_the_post
async fn reconcile(
    auth: &Arc<AuthState>,
    headers: &axum::http::HeaderMap,
    body: Body,
    renewal: &mut Option<SubjectAuthState>,
) -> Result<SubjectId, Response> {
    let denied = || {
        problem(
            StatusCode::UNAUTHORIZED,
            "nyxid_session_required",
            "A signed personal NyxID session is required.",
        )
    };
    let headers_step = press_action(Event::Headers {
        proof_required: auth.proxy_require_request_proof,
        identity: headers.contains_key(jwt::HEADER),
        resource: headers.contains_key(crate::auth::resource_request::HEADER),
    });
    if headers_step != Action::ReadCredential {
        return Err(denied());
    }
    let token = jwt::identity_token(headers).ok().flatten();
    let verifier = auth.identity_proxy.as_ref();
    let action = press_action(Event::Credential {
        token: token.is_some(),
        verifier: verifier.is_some(),
    });
    let (token, verifier) = match (action, token, verifier) {
        (Action::CheckProvider, Some(token), Some(verifier)) => (token, verifier),
        (Action::Deny, _, _) => return Err(denied()),
        _ => return Err(identity_failure()),
    };
    if press_action(Event::Provider(auth.requires_credential())) != Action::ReadOffer {
        return Err(identity_failure());
    }
    let Action::EmptyBody(seconds) = press_action(Event::Off(auth.access_offer.off())) else {
        return Err(identity_failure());
    };
    let size = tokio::time::timeout(Duration::from_secs(seconds), to_bytes(body, 0))
        .await
        .ok()
        .and_then(Result::ok)
        .map(|bytes| bytes.len());
    if press_action(Event::Body(size)) == Action::InvalidBody {
        return Err(problem(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "This request must have an empty body.",
        ));
    }
    let verified = verifier.verify_session(token).await;
    let action = press_action(Event::Identity {
        rejected: matches!(&verified, Err(jwt::VerifyError::Rejected(_))),
        verified: verified.is_ok(),
        person: verified.as_ref().is_ok_and(|v| v.person),
        session: verified.as_ref().is_ok_and(|v| v.has_owner_session),
    });
    let identity = match (action, verified) {
        (Action::Check, Ok(identity)) => identity,
        (Action::Deny, _) => return Err(denied()),
        _ => return Err(identity_failure()),
    };
    let owner = SubjectId::new(identity.subject.clone());
    let _opening = checked(
        auth,
        OpeningAccountStanding::check(&auth.standing, &owner).await,
    )?;
    let read = auth.store.subject(&owner).await;
    let row = read.as_ref().ok().and_then(Option::as_ref);
    let action = press_action(Event::Row {
        failed: read.is_err(),
        owner: owner.as_str(),
        subject: row.map(|r| r.subject.as_str()),
        valid: row.is_some_and(|r| r.validate().is_ok()),
    });
    let mut current = match (action, read) {
        (Action::Check, Ok(row)) => row,
        _ => return Err(identity_failure()),
    };
    let mut attempted = false;
    loop {
        let row = current.as_ref();
        match press_action(Event::Access {
            off: auth.access_offer.off(),
            token: row.and_then(token_fields),
            renewal: row.map(SubjectAuthState::renewal),
            attempted,
        }) {
            Action::Renew => {
                let row = current.as_mut().ok_or_else(identity_failure)?;
                refresh::renew_current(auth, row, true)
                    .await
                    .map_err(|_| identity_failure())?;
                attempted = true;
            }
            Action::VerifyLive => {
                let row = row.ok_or_else(identity_failure)?;
                let verified = crate::auth::cookie_authorization::request_for_browser_cookie(
                    auth,
                    &owner,
                    row.clone(),
                )
                .await
                .ok()
                .flatten()
                .and_then(|r| r.delegated_credential);
                if press_action(Event::Live(verified.is_some())) != Action::Wake {
                    return Err(identity_failure());
                }
                wake(auth, &owner).await;
                return Ok(owner);
            }
            Action::Wake => {
                wake(auth, &owner).await;
                return Ok(owner);
            }
            Action::CheckProof => break,
            _ => return Err(identity_failure()),
        }
    }
    let live = expiry_is_live(identity.expires_at, SystemTime::now());
    if press_action(Event::Proof(live)) != Action::Mark {
        return Err(denied());
    }
    let mark = checked(auth, auth.store.access_mark(&owner).await)?;
    let _marked = checked(
        auth,
        OpeningAccountStanding::check(&auth.standing, &owner).await,
    )?;
    let reply = ask(auth, &owner, Evidence::Identity(token), mark).await;
    let action = press_action(Event::Reply {
        present: reply.access.is_some(),
        answer: reply.answer,
        retry: reply.retry_after,
    });
    let fetched = match (action, reply.access) {
        (Action::Publish, Some(fetched)) => fetched,
        (Action::Closed, _) => return Err(auth.deletion_problem()),
        (Action::AccessRequired, _) => {
            return Err(problem(
                StatusCode::FORBIDDEN,
                "nyxid_access_required",
                "NyxID has not granted access.",
            ))
        }
        (Action::Retry(seconds), _) => {
            return Err(crate::auth::middleware::identity_failure_after(seconds))
        }
        _ => return Err(identity_failure()),
    };
    let request = RequestAuth {
        approval_origin: ApprovalOrigin::Person,
        binding: None,
        credential_source: CredentialSource::Independent {
            expires_at: Some(identity.expires_at),
        },
        subject: owner.clone(),
        authorization: crate::permissions::capabilities_from_permissions(identity.permissions),
        profile: identity.profile,
        delegated_credential: None,
        asserted_person: true,
    };
    let offered = fetched.handle.clone();
    let row = auth
        .publish_access(&request, current.as_ref(), fetched)
        .await
        .map_err(|_| identity_failure())?;
    match press_action(Event::Published {
        token: token_fields(&row),
        same_handle: row.access_handle.as_ref() == Some(&offered),
    }) {
        Action::QueueRenewal => *renewal = Some(row),
        Action::Wake => wake(auth, &owner).await,
        _ => return Err(identity_failure()),
    }
    Ok(owner)
}
