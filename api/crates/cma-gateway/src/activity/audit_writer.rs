//! Service-only Event Gateway audit writes into the retained Activity store.
use crate::rules::{
    audit::{
        bind_action, field_matches, identity_scope_allowed, replay_disposition,
        replay_fields_match, BindAction, ReplayDisposition,
    },
    audit_route_allowed, audit_status_allowed,
};
use axum::http::{Method, StatusCode};
use cma_service_auth::request_audit::{Client, Credential, Event, Identity, Scope};
use layer2_core::{
    ActivityAction, ActivityId, ActivityOutcome, ActivityRecord, ActivityService, ActivityTarget,
    DetailKey, SubjectId, ACTIVITY_OUTCOME_UNCONFIRMED,
};
use std::{sync::Arc, time::Duration};

pub struct ActivityAuditWriter {
    principal: SubjectId,
    activity: Arc<ActivityService>,
    classify: fn(&Method, &str) -> ActivityAction,
    outcome: fn(StatusCode) -> ActivityOutcome,
    normalize_request_id: for<'a> fn(&'a str) -> Option<&'a str>,
}

impl ActivityAuditWriter {
    // formal: no decision — Carry the verified writer and the supplied activity classification functions.
    pub fn new(
        principal: SubjectId,
        activity: Arc<ActivityService>,
        classify: fn(&Method, &str) -> ActivityAction,
        outcome: fn(StatusCode) -> ActivityOutcome,
        normalize_request_id: for<'a> fn(&'a str) -> Option<&'a str>,
    ) -> Self {
        Self {
            principal,
            activity,
            classify,
            outcome,
            normalize_request_id,
        }
    }

    /// Apply a service audit event under the exact writer authenticated by the caller.
    // Proof open — Prove that the authenticated SubjectId and configured principal reach the verified equality check unchanged, and bind its result to the refusal and Tokio timeout.
    pub async fn write(&self, subject: Option<&SubjectId>, event: Event) -> StatusCode {
        if !field_matches(
            subject.map(SubjectId::as_str),
            Some(self.principal.as_str()),
        ) {
            return StatusCode::FORBIDDEN;
        }
        tokio::time::timeout(Duration::from_secs(2), self.apply(event))
            .await
            .unwrap_or(StatusCode::SERVICE_UNAVAILABLE)
    }

    // Proof open — Prove the reserve, bind and finish action plans, including refusal priority and replay fields, before the async ActivityService reads and writes.
    async fn apply(&self, event: Event) -> StatusCode {
        let request_id = event.request_id();
        if (self.normalize_request_id)(request_id) != Some(request_id) {
            return StatusCode::BAD_REQUEST;
        }
        let id = ActivityId(format!("act_eg_{}", request_id));
        let stored = match self.activity.attempt(&id).await {
            Ok(Some(row))
                if field_matches(
                    row.detail.get(DetailKey::GatewayAuditWriter),
                    Some(self.principal.as_str()),
                ) =>
            {
                Some(row)
            }
            Ok(Some(_)) => return StatusCode::CONFLICT,
            Ok(None) => None,
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE,
        };
        match event {
            Event::Reserve {
                request_id,
                method,
                route,
            } => {
                let Ok(verb) = Method::from_bytes(method.as_bytes()) else {
                    return StatusCode::BAD_REQUEST;
                };
                if !matches!(
                    verb,
                    Method::GET
                        | Method::HEAD
                        | Method::POST
                        | Method::PATCH
                        | Method::PUT
                        | Method::DELETE
                ) || !safe_route(&route)
                {
                    return StatusCode::BAD_REQUEST;
                }
                if let Some(row) = stored {
                    return disposition(replay_fields_match(
                        &[
                            row.detail.get(DetailKey::RequestMethod),
                            row.detail.get(DetailKey::RequestRoute),
                        ],
                        &[Some(method.as_str()), Some(route.as_str())],
                    ));
                }
                let mut row =
                    ActivityRecord::new((self.classify)(&verb, &route), pending_outcome())
                        .on(ActivityTarget::Resource(route.clone()));
                row.id = id;
                for (key, value) in [
                    (DetailKey::RequestId, request_id.as_str()),
                    (DetailKey::RequestMethod, method.as_str()),
                    (DetailKey::RequestRoute, route.as_str()),
                    (DetailKey::ActivityChannel, "unknown"),
                    (DetailKey::GatewayAuditWriter, self.principal.as_str()),
                ] {
                    row.detail.record(key, value);
                }
                if self.activity.record(&row).await.is_ok() {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            }
            Event::Bind { identity, .. } => {
                let Some(mut row) = stored else {
                    return StatusCode::NOT_FOUND;
                };
                let Some(values) = identity_values(&identity) else {
                    return StatusCode::BAD_REQUEST;
                };
                let subject = SubjectId::new(&identity.subject);
                let pending = matches!(
                    &row.outcome,
                    ActivityOutcome::Failed(reason) if reason == ACTIVITY_OUTCOME_UNCONFIRMED
                );
                match bind_action(row.actor.as_ref().map(SubjectId::as_str), pending) {
                    BindAction::Replay(actor) => {
                        return disposition(
                            field_matches(Some(actor), Some(subject.as_str()))
                                && field_matches(
                                    row.detail.get(DetailKey::ScopeOwner),
                                    identity.organization.as_deref(),
                                )
                                && replay_fields_match(
                                    &values.map(|(key, _)| row.detail.get(key)),
                                    &values.map(|(_, expected)| Some(expected)),
                                ),
                        );
                    }
                    BindAction::Conflict => return StatusCode::CONFLICT,
                    BindAction::Identify => {}
                }
                row.actor = Some(subject);
                for (key, value) in values {
                    row.detail.record(key, value);
                }
                if let Some(owner) = identity.organization {
                    row.detail.record(DetailKey::ScopeOwner, owner);
                }
                if self.activity.identify_attempt(&row).await.is_ok() {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            }
            Event::Finish { status, .. } => {
                let Some(row) = stored else {
                    return StatusCode::NOT_FOUND;
                };
                let Ok(code) = StatusCode::from_u16(status) else {
                    return StatusCode::BAD_REQUEST;
                };
                if !audit_status_allowed(status) {
                    return StatusCode::BAD_REQUEST;
                }
                let result = (self.outcome)(code);
                if row.outcome != pending_outcome() {
                    return disposition(
                        row.outcome == result
                            && field_matches(
                                row.detail.get(DetailKey::HttpStatus),
                                Some(status.to_string().as_str()),
                            ),
                    );
                }
                if self
                    .activity
                    .finish_attempt(&id, &result, status)
                    .await
                    .is_ok()
                {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            }
        }
    }
}

// formal: core — Map the verified exact and conflicting replay decisions to HTTP 204 and 409. | rules::audit::replay_disposition
fn disposition(exact: bool) -> StatusCode {
    match replay_disposition(exact) {
        ReplayDisposition::Exact => StatusCode::NO_CONTENT,
        ReplayDisposition::Conflicting => StatusCode::CONFLICT,
    }
}

fn pending_outcome() -> ActivityOutcome {
    ActivityOutcome::Failed(ACTIVITY_OUTCOME_UNCONFIRMED.into())
}

// formal: core — Observe the named placeholder and pass the entire route by bytes. | rules::audit_route_allowed
fn safe_route(route: &str) -> bool {
    audit_route_allowed(route == "unknown", route.as_bytes())
}

// Proof open — Prove credential and scope authority and the exact output tags, with a projection for Rust Unicode trimming and control-character checks.
fn identity_values(identity: &Identity) -> Option<[(DetailKey, &'static str); 3]> {
    let valid_subject = |subject: &str| {
        !subject.is_empty()
            && subject.len() <= 256
            && subject.trim() == subject
            && !subject.chars().any(char::is_control)
    };
    if !valid_subject(&identity.subject)
        || !identity_scope_allowed(
            identity.scope == Scope::Organization,
            identity.organization.as_deref().map(valid_subject),
            identity.client == Client::Web,
            identity.credential == Credential::WebSession,
        )
    {
        return None;
    }
    Some([
        (
            DetailKey::ActivityChannel,
            match identity.client {
                Client::Web => "web",
                Client::Api => "api",
                Client::Cli => "cli",
                Client::Sdk => "sdk",
            },
        ),
        (
            DetailKey::CredentialKind,
            match identity.credential {
                Credential::WebSession => "web_session",
                Credential::Bearer => "bearer",
                Credential::OwnerKey => "agent_key",
            },
        ),
        (
            DetailKey::ActorScope,
            match identity.scope {
                Scope::Personal => "personal",
                Scope::Organization => "organization",
            },
        ),
    ])
}
