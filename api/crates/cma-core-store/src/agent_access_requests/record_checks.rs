#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_checks_spec.rs");

/// A stored document's envelope names the same request as its payload.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures request_envelope_identity(envelope_id, record_id, matches)))]
pub fn envelope_matches(envelope_id: Option<&str>, record_id: &str) -> bool {
    match envelope_id {
        Some(id) => id == record_id,
        None => false,
    }
}

/// A retained connection binding refers to the request's Sandbox and scope.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures connection_binding_identity(request_sandbox, expected_revision, connection_present, binding, matches)))]
pub fn binding_matches(
    request_sandbox: &str,
    expected_revision: Option<u64>,
    connection_present: bool,
    binding: Option<(&str, u64)>,
) -> bool {
    match binding {
        None => true,
        Some((sandbox, revision)) => {
            connection_present && sandbox == request_sandbox && expected_revision == Some(revision)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HotRuntimeEvidence {
    pub next_authority: u64,
    pub provision_generation: Option<u64>,
    pub delivered_runtime_matches_or_absent: bool,
}

/// Hot grants and pause/revive grants keep different forms of runtime custody.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_custody_matches(phase, fence, pause, revive, grant, hot, valid)))]
pub fn runtime_custody_is_valid(
    phase: super::AgentAccessPhase,
    fence: Option<u64>,
    pause: bool,
    revive: bool,
    grant: bool,
    hot: Option<HotRuntimeEvidence>,
) -> bool {
    use super::AgentAccessPhase::*;

    match hot {
        None => {
            !matches!(phase, Updating)
                && match fence {
                    None => true,
                    Some(value) => value > 0 && revive,
                }
        }
        Some(hot) => {
            matches!(phase, Updating | Notifying | Succeeded | Failed)
                && !pause
                && !revive
                && grant
                && hot.next_authority > 0
                && hot.provision_generation.is_some()
                && hot.delivered_runtime_matches_or_absent
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures stored_identity_matches(id, request_id, retry_of, valid)))]
pub fn stored_identity_is_valid(id: &str, request_id: &str, retry_of: Option<&str>) -> bool {
    id == request_id
        && match retry_of {
            Some(previous) => previous != id,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures header_evidence_matches(core, conversation@, timestamps, valid)))]
pub fn header_evidence_is_valid(
    core: HeaderIdentity<'_>,
    conversation: &[u8],
    timestamps: (&str, &str),
) -> bool {
    core.body_digest == core.expected_digest
        && core.agent == core.creation_agent
        && core.sandbox == core.creation_sandbox
        && !conversation.is_empty()
        && conversation.len() <= 512
        && super::owner_authority::is_control_free(conversation)
        && !timestamps.0.is_empty()
        && !timestamps.1.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HeaderIdentity<'a> {
    pub body_digest: &'a str,
    pub expected_digest: &'a str,
    pub agent: &'a str,
    pub creation_agent: &'a str,
    pub sandbox: &'a str,
    pub creation_sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures delivered_runtime_matches(generation, runtime_present, valid)))]
pub fn delivered_runtime_is_valid(generation: Option<u64>, runtime_present: bool) -> bool {
    match generation {
        None => true,
        Some(generation) => generation != 0 && runtime_present,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures delivered_notification_phase(phase, hot, valid)))]
pub fn notification_is_valid_for_phase(phase: super::AgentAccessPhase, hot: bool) -> bool {
    use super::AgentAccessPhase::*;

    hot && matches!(phase, Notifying | Succeeded | Failed)
}

/// Comparisons between the next record and the corresponding old progress fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProgressMatches {
    pub renewed_from: bool,
    pub sandbox_operation_fence: bool,
    pub delivered_conversation_generation: bool,
    pub notification_intent: Option<bool>,
    pub hot_update: Option<bool>,
    pub pause_operation_id: Option<bool>,
    pub grant_generation_floor: Option<bool>,
    pub revive_operation_id: Option<bool>,
    pub delivered_credential: Option<bool>,
    pub delivered_runtime: Option<bool>,
    pub notification_command_id: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retained_progress_matches(observed, accepted)))]
pub fn retains_progress(observed: ProgressMatches) -> bool {
    observed.renewed_from
        && observed.sandbox_operation_fence
        && observed.delivered_conversation_generation
        && observed.notification_intent != Some(false)
        && observed.hot_update != Some(false)
        && observed.pause_operation_id != Some(false)
        && observed.grant_generation_floor != Some(false)
        && observed.revive_operation_id != Some(false)
        && observed.delivered_credential != Some(false)
        && observed.delivered_runtime != Some(false)
        && observed.notification_command_id != Some(false)
}

/// An approval returns its own value verbatim. Other decisions return the caller's conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approved_value_matches(value, conflict, result)))]
pub fn require_approved<T, E>(value: Option<T>, conflict: E) -> Result<T, E> {
    match value {
        Some(value) => Ok(value),
        None => Err(conflict),
    }
}

/// Only an explicitly recorded replacement scope must be serialized.
#[cfg_attr(verus_keep_ghost, verus_spec(additive => ensures additive_scope_matches(replacement, additive)))]
pub fn is_additive_scope<T>(replacement: Option<T>) -> bool {
    replacement.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(suffix => ensures notification_retry_matches(attempt, suffix)))]
pub fn notification_retry_suffix(attempt: Option<u32>) -> Option<u32> {
    match attempt {
        Some(attempt) if attempt > 0 => Some(attempt),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(steer => ensures notification_dispatch_matches(turn, steer)))]
pub fn notification_uses_steer(turn: Option<u64>) -> bool {
    turn.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures record_revision_matches(revision, valid)))]
pub fn record_revision_is_valid(revision: u64) -> bool {
    revision != 0
}
