use crate::request_audit::{self, Credential, VerifiedActor};
use axum::{
    extract::{MatchedPath, Request},
    http::Method,
    response::Response,
};
use layer2_core::{
    account_deletion::OpeningAccountStanding, resource_access::CredentialSource, ActivityChannel,
};

use super::super::{
    agent_keys, bearer, identity_lifetime::PostAuthDeferred, AuthMode, AuthState, RequestAuth,
};

pub(super) struct PostAuthEvidence {
    pub opening_standing: Option<OpeningAccountStanding>,
    pub api_bearer_custody: PostAuthDeferred,
}

pub(super) struct PostAuthInput {
    method: Method,
    path: String,
    matched_path: Option<String>,
    audit_actor: Option<VerifiedActor>,
    owner_session: bool,
    personal_sandbox_list: bool,
}

impl PostAuthInput {
    pub(super) fn from_request(
        auth: &AuthState,
        request: &Request,
        resolved: &RequestAuth,
        owner_session: bool,
        verified_proxy: bool,
    ) -> Self {
        let matched_path = request
            .extensions()
            .get::<MatchedPath>()
            .map(|path| path.as_str().to_owned());
        let personal_sandbox_list = request.method() == Method::GET
            && matched_path.as_deref() == Some("/api/v1/sandboxes")
            && super::is_personal_inventory(request);
        Self {
            method: request.method().clone(),
            path: request.uri().path().to_owned(),
            matched_path,
            audit_actor: verified_audit_actor(auth, request, resolved, verified_proxy),
            owner_session,
            personal_sandbox_list,
        }
    }
}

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
        owner_session,
        personal_sandbox_list,
    } = input;
    let matched_path = matched_path.as_deref();
    if is_agent_command_admission_route(&method, matched_path) && resolved.binding.is_none() {
        if auth.standing_cached_denial(&resolved.subject) {
            return Err(super::super::account_standing::deletion_problem());
        }
        let standing_task = auth.spawn_opening_standing(&resolved.subject);
        let custody_task = auth.spawn_api_bearer_custody_prefetch(resolved, &method, matched_path);
        if let Some(actor) = audit_actor {
            if request_audit::bind(actor).await.is_err() {
                return Err(standing_task.into_audit_failure_response().await);
            }
        }
        return Ok(PostAuthEvidence {
            opening_standing: None,
            api_bearer_custody: PostAuthDeferred::spawned(standing_task, custody_task),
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
            owner_session,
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

fn is_agent_command_admission_route(method: &Method, matched_path: Option<&str>) -> bool {
    *method == Method::POST
        && matches!(
            matched_path,
            Some(
                "/api/v1/agents/{id}/input"
                    | "/api/v1/agents/{id}/steer"
                    | "/api/v1/agents/{id}/interrupt"
                    | "/api/v1/agents/{id}/approvals/{request_id}",
            )
        )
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
