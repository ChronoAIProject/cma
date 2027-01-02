//! Attach verified identity and authority to one incoming request.

use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::resource_access::{CallerContext, CredentialSource};

use super::{
    bearer_authorization::BearerUse,
    http_projection::{IdentityMarker, Refusal},
    AuthState,
};
use layer2_core::dependency_diagnostics::{
    self as diagnostics, Dependency, Failure, Operation, Reason,
};

mod ambient_routes;
mod create_refusal;
mod failure_diagnostics;
mod post_auth;
use ambient_routes::{audit_subscription, bypasses_ambient_auth, is_personal_inventory};

// formal: open — Project the account and runtime cache headers after authentication. | auth_cache_projection
pub async fn attach_subject(
    state: State<Arc<AuthState>>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let account_route = request.uri().path() == "/api/v1/account/deletion"
        && matches!(request.method().as_str(), "GET" | "POST");
    let projection = state.0.http_projection;
    let runtime_switch_route = projection.is_runtime_switch_route(request.uri().path());
    let mut response = attach_subject_inner(state, request, next).await;
    if runtime_switch_route {
        projection.make_runtime_switch_response_private(&mut response);
    }
    if account_route {
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        );
    }
    response
}

// formal: open — Preserve dispatch, refusal priority and final identity rechecks across providers and route projection. | auth_request_dispatch | auth::notification_credential::notification_request | auth::notification_credential::notification_credential_plan
async fn attach_subject_inner(
    State(auth): State<Arc<AuthState>>,
    mut request: axum::extract::Request,
    next: Next,
) -> Response {
    let lookup = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .is_some_and(|path| path.as_str() == auth.http_projection.routes().control_receipt);
    if lookup
        && (request.headers().contains_key(super::nyxid_proxy::HEADER)
            || request
                .headers()
                .contains_key(super::resource_request::HEADER))
    {
        // The current proxy proof contract authorizes only bodyless reads and
        // cannot establish the replay principal for this body-bound request.
        return auth
            .http_projection
            .refusal(Refusal::ControlReceiptAuthenticationRequired);
    }
    let peer_claim = request
        .extensions_mut()
        .remove::<super::relay::PeerBrowserClaim>();
    if let Some(claim) = peer_claim {
        return attach_file_preview_peer(&auth, request, next, claim).await;
    }
    if request.uri().path() == auth.http_projection.routes().creation_lookup {
        if !auth.creation_outcomes_enabled {
            return StatusCode::NOT_FOUND.into_response();
        }
        return super::creation_outcomes::attach(&auth, request, next).await;
    }
    if super::worker_credentials::matches_path(auth.http_projection, request.uri().path()) {
        return super::worker_credentials::attach(&auth, request, next).await;
    }
    if request
        .headers()
        .contains_key(super::resource_request::HEADER)
    {
        return super::resource_request::attach(&auth, request, next).await;
    }
    if bypasses_ambient_auth(request.uri().path()) {
        if let Some(owner) = super::session_routes::logout_budget_owner(
            &auth,
            request.method(),
            request.extensions().get(),
            request.headers(),
        )
        .await
        {
            request.extensions_mut().insert(owner);
        }
        let mut observation =
            crate::request_observation::Resolution::start(&request, "independent");
        observation.finish("bypassed", crate::request_observation::Consumer::Unknown);
        drop(observation);
        return next.run(request).await;
    }
    if auth.rejects_unverified_proxy_headers(request.headers()) {
        let observation = crate::request_observation::Resolution::start(&request, "ambient");
        return observation.rejected(
            (
                StatusCode::UNAUTHORIZED,
                [(axum::http::header::CONTENT_TYPE, "application/problem+json")],
                Json(serde_json::json!({
                    "type": "about:blank",
                    "title": "Request proof required",
                    "status": 401,
                    "code": "nyxid_proxy_request_proof_required",
                })),
            )
                .into_response(),
        );
    }
    let mut observation = crate::request_observation::Resolution::start(&request, "ambient");
    let personal_inventory = is_personal_inventory(&request);
    let mut browser_proof = None;
    let mut notification_browser_proof = None;
    let browser_command = post_auth::is_response_command_route(
        request.method(),
        request
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .map(|path| path.as_str()),
    );
    let capture_relay = ambient_routes::capture_relay(&request);
    let notification = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .and_then(|path| {
            super::notification_credential::notification_request(
                request.method().as_str(),
                path.as_str(),
            )
        });
    let promote_browser_read = capture_relay || lookup || browser_command;
    let capture_browser = if promote_browser_read {
        Some(&mut browser_proof)
    } else {
        notification.map(|_| &mut notification_browser_proof)
    };
    // Submissions and reads share issuer capacity. Interrupt, stop and queue
    // controls keep their immediate path, including an expedited shared check.
    let bearer_use = if request.uri().path() == "/auth/session" {
        BearerUse::Profile
    } else if !lookup
        && !capture_relay
        && !browser_command
        && request
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .is_some_and(|path| {
                super::polling::eligible(
                    request.method().as_str(),
                    path.as_str(),
                    request.uri().query(),
                )
            })
    {
        BearerUse::Poll
    } else if matches!(request.method().as_str(), "GET" | "HEAD") && !lookup {
        BearerUse::Read
    } else if request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .is_some_and(|path| {
            matches!(
                (request.method().as_str(), path.as_str()),
                (
                    "POST",
                    "/api/v2/responses"
                        | "/api/v2/agents/{agent_id}/responses"
                        | "/api/v1/agents"
                        | "/api/v1/agents/{id}/input"
                        | "/api/v1/agents/{id}/restart"
                        | "/api/v1/sandboxes"
                        | "/api/v1/sandboxes/{id}/pause"
                        | "/api/v1/sandboxes/{id}/revive"
                ) | ("PATCH", "/api/v1/agents/{id}/settings")
                    | ("DELETE", "/api/v1/agents/{id}" | "/api/v1/sandboxes/{id}")
            )
        })
    {
        BearerUse::Submission
    } else {
        BearerUse::Request
    };
    // Keep the resolver's state out of each diagnostic scope's future.
    let mut approval = None;
    let resolution = Box::pin(auth.resolve_request_with_proxy_inventory(
        request.headers(),
        personal_inventory,
        ambient_routes::approval_target(&request).map(|_| &mut approval),
        capture_browser,
        promote_browser_read,
        lookup
            || (matches!(request.method().as_str(), "GET" | "HEAD")
                && request.uri().path() == super::service_authorization::START_PATH),
        bearer_use,
    ));
    let ((resolved, failure), retry_after) = super::identity_throttle::capture(
        layer2_core::diagnostic_context::DiagnosticContext::current()
            .with_phase("identity")
            .scope(diagnostics::capture(
                super::identity_lifetime::scope_with_receipts(&auth, resolution, || {
                    layer2_core::StoreError::Unavailable(
                        "authentication evidence expired or changed".into(),
                    )
                }),
            )),
    )
    .await;
    let outcome = match &resolved {
        Ok(Some(_)) => "resolved",
        Ok(None) => "anonymous",
        Err(_) => "unavailable",
    };
    // The resolver exclusively verifies this path when configured; an accepted
    // proxy read need not have enrolled renewable owner authority.
    let verified_proxy =
        auth.identity_proxy.is_some() && request.headers().contains_key(super::nyxid_proxy::HEADER);
    let consumer = resolved.as_ref().ok().and_then(Option::as_ref).map_or(
        crate::request_observation::Consumer::Unknown,
        |(request, _)| match request.credential_source {
            _ if verified_proxy => crate::request_observation::Consumer::Nyxid,
            CredentialSource::IdentityProxy { .. } => crate::request_observation::Consumer::Nyxid,
            CredentialSource::Independent { .. } | CredentialSource::Binding => {
                crate::request_observation::Consumer::DirectApi
            }
            CredentialSource::Retained if matches!(auth.mode, super::AuthMode::Provider { .. }) => {
                crate::request_observation::Consumer::PublicUser
            }
            _ => crate::request_observation::Consumer::Unknown,
        },
    );
    observation.finish(outcome, consumer);
    drop(observation);
    let resolved = match resolved {
        Ok(resolved) => resolved,
        Err(error) => {
            let failure = failure.unwrap_or(Failure::new(
                Dependency::AuthenticationAuthority,
                Reason::Unknown,
            ));
            failure_diagnostics::record(&error, failure);
            diagnostics::report(Operation::Authentication, Some(failure));
            let mut response = if matches!(&error,
                layer2_core::StoreError::Unavailable(detail)
                    if detail == "identity_provider_unavailable")
            {
                identity_failure_after(retry_after.unwrap_or(3))
            } else {
                store_failure()
            };
            create_refusal::decorate(&auth, &request, &mut response);
            if request.uri().path().starts_with("/auth/") {
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    "no-store".parse().unwrap(),
                );
            }
            return response;
        }
    };
    let mut request_evidence = None;
    let mut origin = None;
    if let Some((mut resolved, receipts)) = resolved {
        let owner_session = auth.owner_session_authority(&resolved);
        let key_read = ambient_routes::account_reader(&request, &resolved, verified_proxy);
        let post_auth_input = post_auth::PostAuthInput::from_request(
            &auth,
            &request,
            &resolved,
            crate::account_access_rules::deletion_read_access(
                owner_session.is_some(),
                key_read.is_some(),
                request.method().as_str(),
                request.uri().path(),
            ),
            verified_proxy,
        );
        let post_auth = match Box::pin(post_auth::verify(&auth, post_auth_input, &resolved)).await {
            Ok(evidence) => evidence,
            Err(response) => return response,
        };
        if let Some(opening) = &post_auth.opening_standing {
            request.extensions_mut().insert(opening.clone());
        }
        request_evidence = super::identity_lifetime::RequestEvidence::capture(
            &auth,
            &resolved,
            &receipts,
            browser_proof.take_if(|_| browser_command),
            post_auth.opening_standing,
            post_auth.api_bearer_custody,
        );
        let context = auth.resource_request_context(&resolved);
        if let Some(operation) = notification {
            match ambient_routes::notification_credential(
                &auth,
                auth.permits_browser_origin(request.headers()),
                operation,
                &resolved,
                &context,
                verified_proxy,
                owner_session.as_ref(),
                notification_browser_proof.as_ref(),
            )
            .await
            {
                Ok(Some(evidence)) => {
                    request.extensions_mut().insert(evidence);
                }
                Ok(None) => {}
                Err(status) => return status.into_response(),
            }
        }
        if request.uri().path() == "/api/v1/bots"
            || request.uri().path().starts_with("/api/v1/bots/")
        {
            let route = request
                .extensions()
                .get::<axum::extract::MatchedPath>()
                .map(|path| path.as_str());
            match auth.authorize_bot_route(&mut resolved, request.method().as_str(), route).await {
                Ok(true) => {},
                Ok(false) => return (
                    StatusCode::FORBIDDEN,
                    [(axum::http::header::CONTENT_TYPE, "application/problem+json")],
                    Json(serde_json::json!({"type":"about:blank","title":"renewable owner authority required","status":403,
                        "detail":"Sign in to CMA with this account to authorize renewable Bot credentials.","code":"bot_owner_authority_required"})),
                ).into_response(),
                Err(_) => return store_failure(),
            }
        }
        if let Some(binding) = &resolved.binding {
            if !super::binding::permits_request(
                request.method(),
                request.uri().path(),
                binding.binding_id(),
            ) {
                return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":{"code":"binding_key_scope","message":"Binding keys are limited to their conversation interface.","type":"permission_error"}}))).into_response();
            }
            auth.http_projection.attach(
                request.extensions_mut(),
                IdentityMarker::BindingKey(binding.binding_id().into()),
            );
        }
        if request.uri().path().starts_with("/api/v1/agents/")
            && request.uri().path().ends_with("/desktop/ws")
        {
            // The domain service uses this independent port only in replica
            // mode. Retain legacy authentication behavior if capture is refused.
            match super::desktop::capture(auth.clone(), request.headers(), &resolved) {
                Ok(authority) => {
                    request.extensions_mut().insert(authority);
                }
                Err(_) => tracing::debug!("desktop renewable authority unavailable"),
            }
        }
        if !verified_proxy {
            super::service_authorization::KeyReader::attach(&mut request, &resolved);
        }
        request.extensions_mut().insert(context);
        if let Some(reader) = key_read {
            request.extensions_mut().insert(reader);
        }
        if let Some(authority) = owner_session {
            request.extensions_mut().insert(authority);
        }
        if let Some(proof) = approval.filter(|_| verified_proxy && resolved.binding.is_none()) {
            request.extensions_mut().insert(proof);
        }
        let path = request.uri().path();
        if super::nyxid_proxy::is_guild_share_person(&auth, &resolved, verified_proxy, path) {
            auth.http_projection.attach(
                request.extensions_mut(),
                IdentityMarker::GuildSharePerson(resolved.subject.clone()),
            );
        }
        if auth
            .http_projection
            .is_runtime_switch_route(request.uri().path())
            && resolved
                .delegated_credential
                .as_deref()
                .is_some_and(|token| !super::bearer::permits_personal_authority(token))
        {
            return auth.http_projection.refusal(Refusal::Worker(
                StatusCode::FORBIDDEN,
                "runtime_switch_forbidden",
                "Runtime settings require an operator acting on their own behalf.",
            ));
        }
        origin = Some((resolved.approval_origin, resolved.asserted_person));
        if let Some(value) = resolved.delegated_credential {
            auth.http_projection
                .attach(request.extensions_mut(), IdentityMarker::Delegated(value));
        }
        if let Some(proof) = browser_proof
            .take_if(|_| !lookup)
            .map(|proof| proof.bind(request.method(), request.uri()))
        {
            request.extensions_mut().insert(proof);
        }
        request.extensions_mut().insert(resolved.authorization);
        request.extensions_mut().insert(resolved.profile);
        auth.http_projection.attach(
            request.extensions_mut(),
            IdentityMarker::Subject(resolved.subject),
        );
    }
    let context = browser_proof
        .as_ref()
        .and_then(|_| request.extensions().get::<CallerContext>().cloned());
    let run = super::identity_lifetime::run_with_request_evidence(
        &auth,
        request_evidence,
        next.run(request),
    );
    let response = match origin {
        Some((origin, signed)) => origin.scope(audit_subscription(signed, run)).await,
        None => run.await,
    };
    if let Some(proof) = browser_proof {
        let Some(context) = context else {
            return auth
                .http_projection
                .refusal(Refusal::ControlReceiptAuthenticationRequired);
        };
        return match proof.current_session(&auth, &context).await {
            Ok(_) => response,
            Err(StatusCode::SERVICE_UNAVAILABLE) => auth
                .http_projection
                .refusal(Refusal::ControlReceiptUnavailable),
            Err(_) => auth
                .http_projection
                .refusal(Refusal::ControlReceiptAuthenticationRequired),
        };
    }
    response
}

// formal: open — Resolve and recheck the peer claim before attaching preview identity. | preview_peer_auth
async fn attach_file_preview_peer(
    auth: &AuthState,
    mut request: axum::extract::Request,
    next: Next,
    claim: super::relay::PeerBrowserClaim,
) -> Response {
    let mut observation = crate::request_observation::Resolution::start(&request, "relay_browser");
    let (resolved, receipt) = match claim
        .resolve(auth, request.headers(), request.method(), request.uri())
        .await
    {
        Ok(value) => value,
        Err(StatusCode::SERVICE_UNAVAILABLE) => return observation.rejected(store_failure()),
        Err(status) => return observation.rejected(status.into_response()),
    };
    if let Some(response) = auth
        .account_gate(
            request.method().as_str(),
            request.uri().path(),
            &resolved.subject,
            auth.owner_session_authority(&resolved).is_some(),
        )
        .await
    {
        return observation.rejected(response);
    }
    if let Err(status) = receipt.require_time() {
        return observation.rejected(status.into_response());
    }
    request
        .extensions_mut()
        .insert(auth.resource_request_context(&resolved));
    request.extensions_mut().insert(resolved.authorization);
    request.extensions_mut().insert(resolved.profile);
    auth.http_projection.attach(
        request.extensions_mut(),
        IdentityMarker::Subject(resolved.subject),
    );
    if let Some(credential) = resolved.delegated_credential {
        auth.http_projection.attach(
            request.extensions_mut(),
            IdentityMarker::Delegated(credential),
        );
    }
    request.extensions_mut().insert(receipt.clone());
    observation.finish("resolved", crate::request_observation::Consumer::PublicUser);
    drop(observation);
    match tokio::time::timeout_at(receipt.deadline(), next.run(request)).await {
        Ok(response) if receipt.require_time().is_ok() => response,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

pub fn identity_failure() -> Response {
    identity_failure_after(3)
}

fn identity_failure_after(seconds: u64) -> Response {
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (axum::http::header::CONTENT_TYPE, "application/problem+json"),
            (axum::http::header::RETRY_AFTER, "3"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        Json(serde_json::json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/identity-unavailable",
            "title": "Identity service temporarily unavailable",
            "status": 503,
            "detail": "The identity service is temporarily unavailable. Please retry shortly.",
            "code": "identity_unavailable",
            "retryable": true,
        })),
    )
        .into_response();
    response.headers_mut().insert(
        axum::http::header::RETRY_AFTER,
        seconds.max(1).to_string().parse().expect("integer header"),
    );
    response
}

pub fn store_failure() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/store-failed",
            "title": "store failed",
            "status": 503,
            "detail": "Authentication authority is temporarily unavailable.",
            "code": "store_failed",
            // Invalid provider evidence also reaches this response. A 503 alone
            // must not authorize automatic browser identity retries.
            "retryable": false,
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "error_metadata_tests.rs"]
mod error_metadata_tests;
