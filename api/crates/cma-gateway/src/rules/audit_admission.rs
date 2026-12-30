//! Authorize audit principals and project checked identity tags before persistence.
use super::{
    audit::{field_matches, identity_scope_allowed, replay_fields_match, replay_status_code},
    audit_status_allowed, safe_route,
    target_text::{contains_control, has_no_edge_space},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("audit_admission_spec.rs");

// Rule — Only the authenticated principal configured for this audit writer may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_principal_rule(caller, principal, result)))]
pub fn audit_principal_status(caller: Option<&str>, principal: &str) -> u16 {
    if field_matches(caller, Some(principal)) {
        204
    } else {
        403
    }
}

// Rule — The request ID must match the exact normalized value before the store is read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_request_id_rule(requested, normalized, result)))]
pub fn audit_request_id_matches(requested: &str, normalized: Option<&str>) -> bool {
    field_matches(normalized, Some(requested))
}

// Rule — An existing attempt must carry the exact writer before any event-specific decision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_lookup_rule(principal, stored, result)))]
pub fn audit_lookup_status(principal: &str, stored: Result<Option<Option<&str>>, ()>) -> u16 {
    match stored {
        Err(()) => 503,
        Ok(None) => 204,
        Ok(Some(writer)) => {
            if field_matches(writer, Some(principal)) {
                204
            } else {
                409
            }
        }
    }
}

// Rule — The exact six audit verbs and an approved route are required for Reserve.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_reserve_rule(method, route, result)))]
pub fn audit_reserve_allowed(method: &str, route: &str) -> bool {
    (method == "GET"
        || method == "HEAD"
        || method == "POST"
        || method == "PATCH"
        || method == "PUT"
        || method == "DELETE")
        && safe_route(route)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditClient {
    Web,
    Api,
    Cli,
    Sdk,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditCredential {
    WebSession,
    Bearer,
    OwnerKey,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IdentityTags {
    pub channel: &'static str,
    pub credential: &'static str,
    pub scope: &'static str,
}

// Rule — A recorded actor may replay only with identical subject, owner and identity tags.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindIdentity<'a> {
    pub subject: &'a str,
    pub owner: Option<&'a str>,
    pub channel: Option<&'a str>,
    pub credential_kind: Option<&'a str>,
    pub actor_scope: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_bind_replay_rule(observed, requested, result)))]
pub fn audit_bind_replay_matches(observed: BindIdentity<'_>, requested: BindIdentity<'_>) -> bool {
    field_matches(Some(observed.subject), Some(requested.subject))
        && field_matches(observed.owner, requested.owner)
        && field_matches(observed.channel, requested.channel)
        && field_matches(observed.credential_kind, requested.credential_kind)
        && field_matches(observed.actor_scope, requested.actor_scope)
}

// Rule — A missing attempt is refused before validating the requested finish status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_finish_admission_rule(has_attempt, status, result)))]
pub fn audit_finish_status(has_attempt: bool, status: u16) -> u16 {
    if !has_attempt {
        404
    } else if !audit_status_allowed(status) {
        400
    } else {
        204
    }
}

// Rule — Finish replay requires both the exact outcome and the stored status text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_finish_replay_rule(same_outcome, stored, expected, result)))]
pub fn audit_finish_replay_matches(
    same_outcome: bool,
    stored: Option<&str>,
    expected: &str,
) -> bool {
    same_outcome && field_matches(stored, Some(expected))
}

// Rule — Subjects and scope owners must be unpadded, noncontrol strings within 256 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_subject_rule(value, result)))]
pub fn audit_subject_valid(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty() && bytes.len() <= 256 && has_no_edge_space(value) && !contains_control(value)
}

// Rule — Authorize the supplied scope and credentials and produce the exact three retained tags.
#[allow(
    clippy::manual_map,
    reason = "Verus checks the optional owner projection directly"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_identity_tags_rule(subject, owner, organization, client, credential, result)))]
pub fn audit_identity_tags(
    subject: &str,
    owner: Option<&str>,
    organization: bool,
    client: AuditClient,
    credential: AuditCredential,
) -> Option<IdentityTags> {
    let valid_owner = match owner {
        Some(owner) => Some(audit_subject_valid(owner)),
        None => None,
    };
    if !audit_subject_valid(subject)
        || !identity_scope_allowed(
            organization,
            valid_owner,
            matches!(client, AuditClient::Web),
            matches!(credential, AuditCredential::WebSession),
        )
    {
        return None;
    }
    Some(IdentityTags {
        channel: match client {
            AuditClient::Web => "web",
            AuditClient::Api => "api",
            AuditClient::Cli => "cli",
            AuditClient::Sdk => "sdk",
        },
        credential: match credential {
            AuditCredential::WebSession => "web_session",
            AuditCredential::Bearer => "bearer",
            AuditCredential::OwnerKey => "agent_key",
        },
        scope: if organization {
            "organization"
        } else {
            "personal"
        },
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditEffect {
    Persist,
    Reply(u16),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReservedRequest<'a> {
    pub method: Option<&'a str>,
    pub route: Option<&'a str>,
}

// Rule — An approved Reserve writes only a new attempt, or replies with the exact stored method and route comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures audit_reserve_effect_rule(method, route, stored, effect)))]
pub fn audit_reserve_effect(
    method: &str,
    route: &str,
    stored: Option<ReservedRequest<'_>>,
) -> AuditEffect {
    if !audit_reserve_allowed(method, route) {
        return AuditEffect::Reply(400);
    }
    match stored {
        Some(row) => AuditEffect::Reply(replay_status_code(replay_fields_match(
            &[row.method, row.route],
            &[Some(method), Some(route)],
        ))),
        None => AuditEffect::Persist,
    }
}

// Rule — Only a pending audit attempt can be finished. Other attempts return the exact replay status.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures audit_finish_effect_rule(pending, same_outcome, stored, requested, effect)))]
pub fn audit_finish_effect(
    pending: bool,
    same_outcome: bool,
    stored: Option<&str>,
    requested: &str,
) -> AuditEffect {
    if pending {
        AuditEffect::Persist
    } else {
        AuditEffect::Reply(replay_status_code(audit_finish_replay_matches(
            same_outcome,
            stored,
            requested,
        )))
    }
}
