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
    access_gap::{press_step, PressStep},
    auth::{
        http_projection::IdentityMarker, middleware::identity_failure, nyxid_proxy::jwt, refresh,
        AuthState, RequestAuth,
    },
    person_access::{FetchAnswer, Renewal},
    SubjectAuthState,
};

// formal: no decision — Dispatch only the bodyless operation registered on the public router.
pub(in crate::auth) fn matches(request: &Request) -> bool {
    request.method() == axum::http::Method::POST
        && request
            .extensions()
            .get::<MatchedPath>()
            .is_some_and(|path| path.as_str() == "/api/v1/nyxid-access")
}

// formal: no decision — Project a fixed problem without provider fields or credentials.
fn problem(status: StatusCode, code: &'static str, title: &'static str) -> Response {
    (status, [(header::CONTENT_TYPE, "application/problem+json")],
        Json(serde_json::json!({"type":format!("https://spec.chrono-ai.fun/cma/1.0/problems/{}", code.replace('_', "-")),
        "title":code.replace('_', " "),"detail":title,"status":status.as_u16(),"code":code}))).into_response()
}

// formal: no decision — Only the successful access receipt reaches the handler.
pub(in crate::auth) async fn attach(
    auth: Arc<AuthState>,
    request: Request,
    next: Next,
    renewal: &mut Option<SubjectAuthState>,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let mut response = match reconcile(&auth, &parts.headers, body, renewal).await {
        Ok(owner) => {
            auth.http_projection
                .attach(&mut parts.extensions, IdentityMarker::Subject(owner));
            auth.http_projection
                .attach(&mut parts.extensions, IdentityMarker::AccessReady);
            next.run(Request::from_parts(parts, Body::empty())).await
        }
        Err(response) => response,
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

// formal: core — A signed, present person alone can reconcile access. Repeats use the same renewal lease. | access_gap::press_step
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
    if auth.rejects_unverified_proxy_headers(headers)
        || headers.contains_key(crate::auth::resource_request::HEADER)
    {
        return Err(denied());
    }
    let token = jwt::identity_token(headers)
        .ok()
        .flatten()
        .ok_or_else(denied)?;
    let verifier = auth.identity_proxy.as_ref().ok_or_else(denied)?;
    if !auth.requires_credential() || auth.access_offer.off() {
        return Err(identity_failure());
    }
    if !matches!(tokio::time::timeout(Duration::from_secs(2), to_bytes(body, 0)).await, Ok(Ok(bytes)) if bytes.is_empty())
    {
        return Err(problem(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "This request must have an empty body.",
        ));
    }
    let identity = verifier.verify_session(token).await.map_err(|e| match e {
        jwt::VerifyError::Rejected(_) => denied(),
        _ => identity_failure(),
    })?;
    let step = |row: Option<&SubjectAuthState>, attempted| {
        press_step(
            identity.person,
            identity.has_owner_session,
            !auth.access_offer.off(),
            row.is_some_and(|r| r.usable_tokens(SystemTime::now()).is_some()),
            row.is_some_and(|r| r.renewal() != Renewal::Absent),
            attempted,
        )
    };
    if step(None, false) == PressStep::Refuse {
        return Err(denied());
    }
    let owner = SubjectId::new(identity.subject.clone());
    let _opening = OpeningAccountStanding::check(&auth.standing, &owner)
        .await
        .map_err(|_| identity_failure())?
        .ok_or_else(|| auth.deletion_problem())?;
    let mut current = auth
        .store
        .subject(&owner)
        .await
        .map_err(|_| identity_failure())?;
    if current
        .as_ref()
        .is_some_and(|r| r.subject != owner || r.validate().is_err())
    {
        return Err(identity_failure());
    }
    let mut attempted = false;
    loop {
        match step(current.as_ref(), attempted) {
            PressStep::Refuse => return Err(denied()),
            PressStep::Unavailable => return Err(identity_failure()),
            PressStep::Renew => {
                let row = current.as_mut().ok_or_else(identity_failure)?;
                refresh::renew_current(auth, row, true)
                    .await
                    .map_err(|_| identity_failure())?;
                attempted = true;
            }
            PressStep::Wake => {
                let row = current.as_ref().ok_or_else(identity_failure)?;
                // A short token without a renewal source must still pass live verification.
                if !attempted {
                    let verified = crate::auth::cookie_authorization::request_for_browser_cookie(
                        auth,
                        &owner,
                        row.clone(),
                    )
                    .await
                    .map_err(|_| identity_failure())?;
                    if verified.and_then(|r| r.delegated_credential).is_none() {
                        return Err(identity_failure());
                    }
                }
                wake(auth, &owner).await;
                return Ok(owner);
            }
            PressStep::Fetch => break,
        }
    }
    if identity.expires_at <= SystemTime::now() {
        return Err(denied());
    }
    // Take the mark first, then read the standing again. Only an account that
    // is open after the mark can receive the access it asks for.
    let mark = auth
        .store
        .access_mark(&owner)
        .await
        .map_err(|_| identity_failure())?
        .ok_or_else(|| auth.deletion_problem())?;
    let _marked = OpeningAccountStanding::check(&auth.standing, &owner)
        .await
        .map_err(|_| identity_failure())?
        .ok_or_else(|| auth.deletion_problem())?;
    let reply = ask(auth, &owner, Evidence::Identity(token), mark).await;
    let Some(fetched) = reply.access else {
        return Err(match reply.answer {
            FetchAnswer::AccountClosed => auth.deletion_problem(),
            FetchAnswer::PersonNeeded | FetchAnswer::ConsentNeeded => problem(
                StatusCode::FORBIDDEN,
                "nyxid_access_required",
                "NyxID has not granted access.",
            ),
            _ => crate::auth::middleware::identity_failure_after(reply.retry_after.unwrap_or(3)),
        });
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
    if row.usable_tokens(SystemTime::now()).is_none() {
        return Err(identity_failure());
    }
    if row.access_handle.as_ref() == Some(&offered) {
        *renewal = Some(row);
    } else {
        wake(auth, &owner).await;
    }
    Ok(owner)
}
