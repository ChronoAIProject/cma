use crate::request_audit::{self, VerifiedActor};
use crate::standing_rules::{
    complete_post_auth_read, deferred_post_auth_action, post_auth_audit_attribution,
    post_auth_audit_route, post_auth_inventory_template, post_auth_read_schedule,
    DeferredPostAuthAction, PostAuthAuditRoute, PostAuthReadRefusal, PostAuthReadSchedule,
};
use axum::{
    extract::{MatchedPath, Request},
    http::Method,
    response::Response,
};
use layer2_core::{
    account_deletion::OpeningAccountStanding, resource_access::CredentialSource, Capability,
};

use super::super::{bearer, identity_lifetime::PostAuthDeferred, AuthMode, AuthState, RequestAuth};

pub(super) struct PostAuthEvidence {
    pub opening_standing: Option<OpeningAccountStanding>,
    pub api_bearer_custody: PostAuthDeferred,
}

pub(super) struct PostAuthInput {
    method: Method,
    path: String,
    matched_path: Option<String>,
    audit_actor: Option<VerifiedActor>,
    deletion_access: bool,
    personal_sandbox_list: bool,
    schedule: PostAuthReadSchedule,
}

impl PostAuthInput {
    // Also applies the exact inventory template and audit attribution rules to the original request.
    // formal: core — Read Axum's request and resolved authority before selecting the post-auth checks. | standing_rules::post_auth_read_schedule
    pub(super) fn from_request(
        auth: &AuthState,
        request: &Request,
        resolved: &RequestAuth,
        deletion_access: bool,
        verified_proxy: bool,
    ) -> Self {
        let matched_path = request
            .extensions()
            .get::<MatchedPath>()
            .map(|path| path.as_str().to_owned());
        let personal_sandbox_list =
            post_auth_inventory_template(request.method().as_str(), matched_path.as_deref())
                && super::is_personal_inventory(request);
        let valid_idempotency = has_valid_idempotency_key(auth, request.headers());
        let unbound = resolved.binding.is_none();
        let enabled = auth.defer_personal_sandbox_list_standing;
        let method = request.method().as_str();
        let route = matched_path.as_deref();
        let command = crate::standing_rules::DirectCommandDeferral {
            enabled,
            method,
            route,
            unbound,
            can_use_sandboxes: resolved.authorization.allows(Capability::UseOwnSandboxes),
            independent: matches!(
                resolved.credential_source,
                CredentialSource::Independent { .. }
            ),
        };
        let has_command_authority = command.eligible()
            && resolved
                .delegated_credential
                .as_deref()
                .is_some_and(|token| auth.permits_oauth_or_key_commands(token));
        let schedule = post_auth_read_schedule(
            &command,
            resolved.authorization.allows(Capability::DeleteOwnSandbox),
            has_command_authority,
            valid_idempotency,
        );
        Self {
            method: request.method().clone(),
            path: request.uri().path().to_owned(),
            matched_path,
            audit_actor: verified_audit_actor(auth, request, resolved, verified_proxy),
            deletion_access,
            personal_sandbox_list,
            schedule,
        }
    }
}

// Also applies the selected read schedule and complete_post_auth_read for ordinary requests.
// formal: core — Perform the selected standing and custody effects and apply the audit failure plan. | standing_rules::deferred_post_auth_action
pub(super) async fn verify(
    auth: &AuthState,
    input: PostAuthInput,
    resolved: &RequestAuth,
) -> Result<PostAuthEvidence, Response> {
    let PostAuthInput {
        method,
        path,
        matched_path,
        audit_actor,
        deletion_access,
        personal_sandbox_list,
        schedule,
    } = input;
    let matched_path = matched_path.as_deref();
    if schedule != PostAuthReadSchedule::Concurrent {
        if auth.standing_cached_denial(&resolved.subject) {
            return Err(auth.deletion_problem());
        }
        // The first V2 admission consumes the check after body extraction.
        // A slow upload must not carry an old allow into command reservation.
        let standing_task = match schedule {
            PostAuthReadSchedule::ResponseSubmission => Some(
                super::super::identity_lifetime::DeferredStandingTask::on_submission(
                    auth.standing.clone(),
                    resolved.subject.clone(),
                ),
            ),
            PostAuthReadSchedule::AgentCommand => {
                Some(auth.spawn_opening_standing(&resolved.subject))
            }
            _ => None,
        };
        let custody_task = if schedule == PostAuthReadSchedule::SandboxDeletion {
            None
        } else {
            auth.spawn_api_bearer_custody_prefetch(resolved, &method, matched_path)
        };
        let audit = match audit_actor {
            Some(actor) => request_audit::bind(actor).await,
            None => Ok(()),
        };
        let standing_task = match deferred_post_auth_action(standing_task, audit) {
            DeferredPostAuthAction::ReturnEvidence(task) => task,
            DeferredPostAuthAction::CheckStanding => {
                let _ = auth
                    .check_account_standing(
                        &method,
                        &path,
                        matched_path,
                        &resolved.subject,
                        deletion_access,
                        false,
                    )
                    .await?;
                return Err(super::store_failure());
            }
            DeferredPostAuthAction::ResolveOpening(task) => {
                return Err(task.into_audit_failure_response(auth).await);
            }
        };
        let api_bearer_custody = match standing_task {
            Some(standing) => PostAuthDeferred::spawned(standing, custody_task),
            None => PostAuthDeferred::spawned_custody(custody_task),
        };
        return Ok(PostAuthEvidence {
            opening_standing: None,
            api_bearer_custody,
        });
    }
    // Standing, ingress audit binding, and read-only immutable API custody
    // prefetch touch independent stores; overlap them while preserving exact
    // standing-first refusal precedence.
    let (standing_result, audit_result, api_bearer_custody) = tokio::join!(
        auth.check_account_standing(
            &method,
            &path,
            matched_path,
            &resolved.subject,
            deletion_access,
            personal_sandbox_list,
        ),
        async {
            match audit_actor {
                Some(actor) => request_audit::bind(actor).await,
                None => Ok(()),
            }
        },
        auth.prefetch_api_bearer_custody(resolved, &method, matched_path),
    );
    match complete_post_auth_read(standing_result, audit_result, api_bearer_custody) {
        Ok((opening_standing, custody)) => Ok(PostAuthEvidence {
            opening_standing,
            api_bearer_custody: PostAuthDeferred::ready_custody(custody),
        }),
        Err(PostAuthReadRefusal::Standing(response)) => Err(response),
        Err(PostAuthReadRefusal::AuditUnavailable) => Err(super::store_failure()),
    }
}

// formal: core — Use Axum's method text and matched route template. | standing_rules::is_response_command_route
pub(super) fn is_response_command_route(method: &Method, matched_path: Option<&str>) -> bool {
    crate::standing_rules::is_response_command_route(method.as_str(), matched_path)
}

// formal: core — Select one valid key before asking the HTTP projection about the public creation-key format. | standing_rules::sole_post_auth_key
fn has_valid_idempotency_key(auth: &AuthState, headers: &axum::http::HeaderMap) -> bool {
    let mut values = headers.get_all("idempotency-key").iter();
    let first = values.next().map(axum::http::HeaderValue::as_bytes);
    let Some(bytes) = crate::standing_rules::sole_post_auth_key(first, values.next().is_some())
    else {
        return false;
    };
    std::str::from_utf8(bytes).is_ok_and(|key| !auth.http_projection.is_covered_creation_key(key))
}

// formal: core — Read the independent bearer only for that audit route and bind the original resolved subject. | standing_rules::post_auth_audit_attribution
fn verified_audit_actor(
    auth: &AuthState,
    request: &Request,
    resolved: &RequestAuth,
    verified_proxy: bool,
) -> Option<VerifiedActor> {
    let route = post_auth_audit_route(
        request_audit::active(),
        verified_proxy,
        matches!(auth.mode, AuthMode::Provider { .. }),
        &resolved.credential_source,
    );
    let token = if route == PostAuthAuditRoute::Independent {
        bearer::bearer_token(request.headers())
    } else {
        None
    };
    let attribution = post_auth_audit_attribution(route, token.as_deref())?;
    Some(VerifiedActor {
        subject: resolved.subject.clone(),
        channel: attribution.channel,
        credential: attribution.credential,
        scope: attribution.scope,
    })
}
