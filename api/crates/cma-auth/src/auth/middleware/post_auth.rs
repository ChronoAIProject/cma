use crate::request_audit::{self, Credential, VerifiedActor};
use axum::{
    extract::{MatchedPath, Request},
    http::Method,
    response::Response,
};
use layer2_core::{
    account_deletion::OpeningAccountStanding, resource_access::CredentialSource, ActivityChannel,
    Capability,
};

use super::super::{
    agent_keys, bearer, identity_lifetime::PostAuthDeferred, AuthMode, AuthState, RequestAuth,
};

pub(super) struct PostAuthEvidence {
    pub opening_standing: Option<OpeningAccountStanding>,
    pub api_bearer_custody: PostAuthDeferred,
}

pub(super) struct PostAuthInput {
    pub access_opening: Option<OpeningAccountStanding>,
    method: Method,
    path: String,
    matched_path: Option<String>,
    audit_actor: Option<VerifiedActor>,
    deletion_access: bool,
    personal_sandbox_list: bool,
    deferred_sandbox_delete: bool,
    deferred_direct_command: bool,
}

impl PostAuthInput {
    // formal: open — Classify the request and credential before selecting the standing checks. | post_auth_request_scope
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
        let personal_sandbox_list = request.method() == Method::GET
            && matched_path.as_deref() == Some("/api/v1/sandboxes")
            && super::is_personal_inventory(request);
        let valid_idempotency = has_valid_idempotency_key(auth, request.headers());
        let unbound = resolved.binding.is_none();
        let enabled = auth.defer_personal_sandbox_list_standing;
        let method = request.method().as_str();
        let route = matched_path.as_deref();
        let deferred_sandbox_delete = crate::standing_rules::defer_sandbox_delete(
            enabled,
            method,
            route,
            unbound,
            resolved.authorization.allows(Capability::DeleteOwnSandbox),
            valid_idempotency,
        );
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
        let deferred_direct_command = command.complete(has_command_authority, valid_idempotency);
        Self {
            access_opening: None,
            method: request.method().clone(),
            path: request.uri().path().to_owned(),
            matched_path,
            audit_actor: verified_audit_actor(auth, request, resolved, verified_proxy),
            deletion_access,
            personal_sandbox_list,
            deferred_sandbox_delete,
            deferred_direct_command,
        }
    }
}

// formal: open — Preserve the priority of standing and custody checks before request dispatch. | verify_post_auth
pub(super) async fn verify(
    auth: &AuthState,
    input: PostAuthInput,
    resolved: &RequestAuth,
) -> Result<PostAuthEvidence, Response> {
    let PostAuthInput {
        access_opening,
        method,
        path,
        matched_path,
        audit_actor,
        deletion_access,
        personal_sandbox_list,
        deferred_sandbox_delete,
        deferred_direct_command,
    } = input;
    let matched_path = matched_path.as_deref();
    let response_command = is_response_command_route(&method, matched_path);
    if let Some(opening) = access_opening.filter(|_| !response_command) {
        if !opening.covers(&auth.standing, &resolved.subject) {
            return Err(super::store_failure());
        }
        if let Some(actor) = audit_actor {
            request_audit::bind(actor)
                .await
                .map_err(|_| super::store_failure())?;
        }
        let custody = auth.spawn_api_bearer_custody_prefetch(resolved, &method, matched_path);
        return Ok(PostAuthEvidence {
            opening_standing: Some(opening),
            api_bearer_custody: PostAuthDeferred::spawned_custody(custody),
        });
    }
    if deferred_direct_command {
        if auth.standing_cached_denial(&resolved.subject) {
            return Err(auth.deletion_problem());
        }
        let custody_task = auth.spawn_api_bearer_custody_prefetch(resolved, &method, matched_path);
        if let Some(actor) = audit_actor {
            if request_audit::bind(actor).await.is_err() {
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
        }
        return Ok(PostAuthEvidence {
            opening_standing: None,
            api_bearer_custody: PostAuthDeferred::spawned_custody(custody_task),
        });
    }
    if (response_command
        || crate::standing_rules::is_agent_command_admission_route(method.as_str(), matched_path))
        && resolved.binding.is_none()
    {
        if auth.standing_cached_denial(&resolved.subject) {
            return Err(auth.deletion_problem());
        }
        // The first V2 admission consumes the check after body extraction.
        // A slow upload must not carry an old allow into command reservation.
        let standing_task = if response_command {
            super::super::identity_lifetime::DeferredStandingTask::on_submission(
                auth.standing.clone(),
                resolved.subject.clone(),
            )
        } else {
            auth.spawn_opening_standing(&resolved.subject)
        };
        let custody_task = auth.spawn_api_bearer_custody_prefetch(resolved, &method, matched_path);
        if let Some(actor) = audit_actor {
            if request_audit::bind(actor).await.is_err() {
                return Err(standing_task.into_audit_failure_response(auth).await);
            }
        }
        return Ok(PostAuthEvidence {
            opening_standing: None,
            api_bearer_custody: PostAuthDeferred::spawned(standing_task, custody_task),
        });
    }
    if deferred_sandbox_delete {
        if auth.standing_cached_denial(&resolved.subject) {
            return Err(auth.deletion_problem());
        }
        if let Some(actor) = audit_actor {
            if request_audit::bind(actor).await.is_err() {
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
        }
        return Ok(PostAuthEvidence {
            opening_standing: None,
            api_bearer_custody: PostAuthDeferred::ready_custody(None),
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
    let opening_standing = standing_result?;
    if audit_result.is_err() {
        return Err(super::store_failure());
    }
    Ok(PostAuthEvidence {
        opening_standing,
        api_bearer_custody: PostAuthDeferred::ready_custody(api_bearer_custody),
    })
}

// formal: core — Use Axum's method text and matched route template. | standing_rules::is_response_command_route
pub(super) fn is_response_command_route(method: &Method, matched_path: Option<&str>) -> bool {
    crate::standing_rules::is_response_command_route(method.as_str(), matched_path)
}

// formal: open — Require one valid key that does not use the public creation key format. | post_auth_idempotency_key
fn has_valid_idempotency_key(auth: &AuthState, headers: &axum::http::HeaderMap) -> bool {
    let mut values = headers.get_all("idempotency-key").iter();
    let Some(value) = values.next() else {
        return false;
    };
    if values.next().is_some() {
        return false;
    }
    let bytes = value.as_bytes();
    if !layer2_core::operation::valid_idempotency_key(bytes) {
        return false;
    }
    std::str::from_utf8(bytes).is_ok_and(|key| !auth.http_projection.is_covered_creation_key(key))
}

fn verified_audit_actor(
    auth: &AuthState,
    request: &Request,
    resolved: &RequestAuth,
    verified_proxy: bool,
) -> Option<VerifiedActor> {
    if !request_audit::active() {
        return None;
    }
    let (channel, credential, scope) = match resolved.credential_source {
        _ if verified_proxy => (ActivityChannel::Api, Credential::IdentityProxy, "proxy"),
        CredentialSource::Retained if matches!(auth.mode, AuthMode::Provider { .. }) => {
            (ActivityChannel::Web, Credential::WebSession, "personal")
        }
        CredentialSource::Binding => (ActivityChannel::Service, Credential::BindingKey, "binding"),
        CredentialSource::Independent { .. } => {
            let credential = if bearer::bearer_token(request.headers())
                .is_some_and(|token| agent_keys::is_agent_key(&token))
            {
                Credential::AgentKey
            } else {
                Credential::DirectBearer
            };
            (ActivityChannel::Api, credential, "personal")
        }
        _ => (ActivityChannel::Unknown, Credential::Other, "unspecified"),
    };
    Some(VerifiedActor {
        subject: resolved.subject.clone(),
        channel,
        credential,
        scope,
    })
}
