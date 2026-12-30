//! Service-only Event Gateway audit writes into the retained Activity store.
use crate::rules::{
    audit::{bind_action, replay_status_code, BindAction},
    audit_admission::{
        audit_bind_replay_matches, audit_finish_effect, audit_finish_status, audit_identity_tags,
        audit_lookup_status, audit_principal_status, audit_request_id_matches,
        audit_reserve_effect, AuditClient, AuditCredential, AuditEffect, BindIdentity,
        IdentityTags, ReservedRequest,
    },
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
        let admission =
            audit_principal_status(subject.map(SubjectId::as_str), self.principal.as_str());
        if admission != 204 {
            return StatusCode::from_u16(admission).expect("verified audit principal status");
        }
        tokio::time::timeout(Duration::from_secs(2), self.apply(event))
            .await
            .unwrap_or(StatusCode::SERVICE_UNAVAILABLE)
    }

    // Proof open — Prove the reserve, bind and finish action plans, including refusal priority and replay fields, before the async ActivityService reads and writes.
    async fn apply(&self, event: Event) -> StatusCode {
        let request_id = event.request_id();
        if !audit_request_id_matches(request_id, (self.normalize_request_id)(request_id)) {
            return StatusCode::BAD_REQUEST;
        }
        let id = ActivityId(format!("act_eg_{}", request_id));
        let stored = self.activity.attempt(&id).await;
        let lookup = match &stored {
            Ok(row) => Ok(row
                .as_ref()
                .map(|row| row.detail.get(DetailKey::GatewayAuditWriter))),
            Err(_) => Err(()),
        };
        let code = audit_lookup_status(self.principal.as_str(), lookup);
        if code != 204 {
            return StatusCode::from_u16(code).expect("verified audit lookup status");
        }
        let stored = stored.ok().flatten();
        match event {
            Event::Reserve {
                request_id,
                method,
                route,
            } => {
                let Ok(verb) = Method::from_bytes(method.as_bytes()) else {
                    return StatusCode::BAD_REQUEST;
                };
                let stored_request = stored.as_ref().map(|row| ReservedRequest {
                    method: row.detail.get(DetailKey::RequestMethod),
                    route: row.detail.get(DetailKey::RequestRoute),
                });
                if let AuditEffect::Reply(code) =
                    audit_reserve_effect(&method, &route, stored_request)
                {
                    return StatusCode::from_u16(code).expect("verified reserve disposition");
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
                let Some(tags) = identity_values(&identity) else {
                    return StatusCode::BAD_REQUEST;
                };
                let subject = SubjectId::new(&identity.subject);
                let pending = matches!(
                    &row.outcome,
                    ActivityOutcome::Failed(reason) if reason == ACTIVITY_OUTCOME_UNCONFIRMED
                );
                match bind_action(row.actor.as_ref().map(SubjectId::as_str), pending) {
                    BindAction::Replay(actor) => {
                        return disposition(audit_bind_replay_matches(
                            BindIdentity {
                                subject: actor,
                                owner: row.detail.get(DetailKey::ScopeOwner),
                                channel: row.detail.get(DetailKey::ActivityChannel),
                                credential_kind: row.detail.get(DetailKey::CredentialKind),
                                actor_scope: row.detail.get(DetailKey::ActorScope),
                            },
                            BindIdentity {
                                subject: subject.as_str(),
                                owner: identity.organization.as_deref(),
                                channel: Some(tags.channel),
                                credential_kind: Some(tags.credential),
                                actor_scope: Some(tags.scope),
                            },
                        ));
                    }
                    BindAction::Conflict => return StatusCode::CONFLICT,
                    BindAction::Identify => {}
                }
                row.actor = Some(subject);
                for (key, value) in [
                    (DetailKey::ActivityChannel, tags.channel),
                    (DetailKey::CredentialKind, tags.credential),
                    (DetailKey::ActorScope, tags.scope),
                ] {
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
                let admission = audit_finish_status(stored.is_some(), status);
                if admission != 204 {
                    return StatusCode::from_u16(admission).expect("verified audit finish status");
                }
                let row = stored.expect("verified audit finish attempt");
                let code = StatusCode::from_u16(status).expect("verified audit event status");
                let result = (self.outcome)(code);
                let pending = row.outcome == pending_outcome();
                let status_text = status.to_string();
                if let AuditEffect::Reply(code) = audit_finish_effect(
                    pending,
                    row.outcome == result,
                    row.detail.get(DetailKey::HttpStatus),
                    &status_text,
                ) {
                    return StatusCode::from_u16(code).expect("verified finish disposition");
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

// formal: core — Convert the proved numeric HTTP status to the HTTP library type. | rules::audit::replay_status_code
fn disposition(exact: bool) -> StatusCode {
    StatusCode::from_u16(replay_status_code(exact)).expect("verified replay status")
}

fn pending_outcome() -> ActivityOutcome {
    ActivityOutcome::Failed(ACTIVITY_OUTCOME_UNCONFIRMED.into())
}

// Proof open — The pure tag values and scope are verified. The external identity
// and Activity detail keys still need exact projection contracts.
fn identity_values(identity: &Identity) -> Option<IdentityTags> {
    audit_identity_tags(
        &identity.subject,
        identity.organization.as_deref(),
        identity.scope == Scope::Organization,
        match identity.client {
            Client::Web => AuditClient::Web,
            Client::Api => AuditClient::Api,
            Client::Cli => AuditClient::Cli,
            Client::Sdk => AuditClient::Sdk,
        },
        match identity.credential {
            Credential::WebSession => AuditCredential::WebSession,
            Credential::Bearer => AuditCredential::Bearer,
            Credential::OwnerKey => AuditCredential::OwnerKey,
        },
    )
}
