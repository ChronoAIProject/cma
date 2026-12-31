//! Binding management inputs, generation fences and conversation routing.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_route_rules_spec.rs");

/// Accept precisely one nonzero canonical decimal generation, or an absent legacy header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_generation_header_rule(first, duplicate, result)))]
pub fn binding_generation_header(first: Option<&[u8]>, duplicate: bool) -> Result<Option<u64>, ()> {
    let Some(bytes) = first else {
        return Ok(None);
    };
    if duplicate || bytes.is_empty() || bytes[0] == b'0' || bytes[0] == b'+' {
        return Err(());
    }
    match crate::parse_entry_timestamp(bytes) {
        Some(generation) => Ok(Some(generation)),
        None => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_advertisement_rule(version, slug@, parsed, result)))]
pub fn binding_advertisement(
    version: u16,
    slug: &[u8],
    parsed: Option<(&str, usize, bool, bool)>,
) -> bool {
    let Some((scheme, username_length, password, fragment)) = parsed else {
        return false;
    };
    if version != 1
        || !(1..=32).contains(&slug.len())
        || username_length != 0
        || password
        || fragment
    {
        return false;
    }
    if scheme != "http" && scheme != "https" {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slug.len(),
            forall|i:int| 0 <= i < index ==> binding_slug_byte(#[trigger] slug@[i]),
        decreases slug.len() - index
    ))]
    while index < slug.len() {
        if !matches!(slug[index], b'a'..=b'z' | b'0'..=b'9' | b'_') {
            return false;
        }
        index += 1;
    }
    true
}

/// Keep the configured endpoint as authority, allowing only its exact aliases.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_gateway_rule(expected, advertised, aliases@, result)))]
pub fn binding_gateway(expected: Option<&str>, advertised: &str, aliases: &[&str]) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    if expected == advertised {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= aliases.len(),
            forall|i:int| 0 <= i < index ==> (#[trigger] aliases@[i])@ != advertised@,
        decreases aliases.len() - index
    ))]
    while index < aliases.len() {
        if aliases[index] == advertised {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_conversation_id_rule(value@, result)))]
pub fn binding_conversation_id(value: &[u8]) -> bool {
    if !(8..=128).contains(&value.len()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            forall|i:int| 0 <= i < index ==> binding_conversation_byte(#[trigger] value@[i]),
        decreases value.len() - index
    ))]
    while index < value.len() {
        let byte = value[index];
        if !(byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingReadiness {
    Provisioning,
    Ready,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingConversationAction {
    Domain,
    Transport,
    InvalidIdentifier,
    Conflict,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_attach_rule(existing_agent, source_user, readiness, current, requested, guarded, conversation@, result)))]
pub fn binding_attach(
    existing_agent: bool,
    source_user: bool,
    readiness: BindingReadiness,
    current: u64,
    requested: Option<u64>,
    guarded: bool,
    conversation: &[u8],
) -> BindingConversationAction {
    if existing_agent || !source_user {
        return BindingConversationAction::Domain;
    }
    let stale = match requested {
        Some(generation) => generation != current,
        None => guarded,
    };
    if stale {
        return BindingConversationAction::Conflict;
    }
    match readiness {
        BindingReadiness::Provisioning => BindingConversationAction::Conflict,
        BindingReadiness::Unavailable => BindingConversationAction::Unavailable,
        BindingReadiness::Ready => {
            if binding_conversation_id(conversation) {
                BindingConversationAction::Transport
            } else {
                BindingConversationAction::InvalidIdentifier
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingRemovalAction {
    Domain,
    Transport,
    InvalidIdentifier,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_remove_rule(existing_agent, source_user, conversation@, result)))]
pub fn binding_remove(
    existing_agent: bool,
    source_user: bool,
    conversation: &[u8],
) -> BindingRemovalAction {
    if existing_agent || !source_user {
        BindingRemovalAction::Domain
    } else if binding_conversation_id(conversation) {
        BindingRemovalAction::Transport
    } else {
        BindingRemovalAction::InvalidIdentifier
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationIdSource {
    Stored,
    Requested,
}

/// Return the exact HTTP replay status and choose the original requested ID only for internal aliases.
// HTTP success and resource creation status: RFC 9110, sections 15.3.1 and 15.3.2.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_replay_rule(created, stored@, result)))]
pub fn binding_replay(created: bool, stored: &[u8]) -> (u16, ConversationIdSource) {
    let status = if created { 201 } else { 200 };
    let internal =
        stored.len() >= 4 && crate::entity_tag_equal(&stored[..4], &[b'i', b'n', b'c', b'_']);
    let source = if internal {
        ConversationIdSource::Requested
    } else {
        ConversationIdSource::Stored
    };
    (status, source)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingTargetPlan<T, N> {
    Existing(T),
    Profile(Option<N>),
}

/// A pinned Agent wins, and a new profile binding uses the configured endpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_target_rule(agent, configured, result)))]
pub fn binding_target<T, N>(agent: Option<T>, configured: Option<N>) -> BindingTargetPlan<T, N> {
    match agent {
        Some(agent) => BindingTargetPlan::Existing(agent),
        None => BindingTargetPlan::Profile(configured),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_result_rule(observed, status, result)))]
pub fn binding_result<T, E>(observed: Result<T, E>, status: u16) -> Result<(u16, T), E> {
    match observed {
        Ok(value) => Ok((status, value)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingStatus<T> {
    Provisioning,
    Ready,
    Retired,
    Failed(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_state_rule(state,result)))]
pub fn binding_state<T>(state: BindingStatus<T>) -> (&'static str, Option<T>) {
    match state {
        BindingStatus::Provisioning => ("provisioning", None),
        BindingStatus::Ready => ("ready", None),
        BindingStatus::Retired => ("retired", None),
        BindingStatus::Failed(reason) => ("failed", Some(reason)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationStatus {
    Provisioning,
    Ready,
    Failed,
    Retiring,
    Retired,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_state_rule(state,result)))]
pub fn conversation_state(state: ConversationStatus) -> &'static str {
    match state {
        ConversationStatus::Provisioning => "provisioning",
        ConversationStatus::Ready => "ready",
        ConversationStatus::Failed => "failed",
        ConversationStatus::Retiring => "retiring",
        ConversationStatus::Retired => "retired",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingFailure {
    Reset(&'static str),
    AdmissionPaused,
    GlobalCapacity,
    Forbidden,
    NotFound,
    Invalid,
    Conflict,
    SkillVersion,
    Reconfigure,
    ResourcesUnavailable,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingFailureReply {
    Pause,
    Capacity,
    Problem(u16, &'static str, bool),
}

/// Keep the original HTTP code and omit internal details only for service-unavailable errors.
// HTTP client errors and service unavailability: RFC 9110, sections 15.5 and 15.6.4.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_failure_rule(reason,result)))]
pub fn binding_failure(reason: BindingFailure) -> BindingFailureReply {
    use BindingFailure::*;
    use BindingFailureReply::*;
    match reason {
        Reset(code) => Problem(409, code, false),
        AdmissionPaused => Pause,
        GlobalCapacity => Capacity,
        Forbidden => Problem(403, "forbidden", false),
        NotFound => Problem(404, "binding_not_found", false),
        Invalid => Problem(400, "invalid_binding", false),
        Conflict => Problem(409, "binding_not_ready", false),
        SkillVersion => Problem(409, "binding_skill_version_update_unsupported", false),
        Reconfigure => Problem(409, "binding_reconfiguration_unsupported", false),
        ResourcesUnavailable => Problem(409, "binding_resources_unavailable", false),
        Unavailable => Problem(503, "binding_unavailable", true),
    }
}

/// Reset and transfer require one header; preserve the legacy empty fallback for undecodable text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_operation_header_rule(count, first, result)))]
pub fn binding_operation_header(count: usize, first: Option<&str>) -> Result<&str, ()> {
    if count != 1 {
        return Err(());
    }
    match first {
        Some(key) => Ok(key),
        None => Ok(""),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingOwner<T> {
    Organization(T),
    Person(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_owner_rule(organization, owner, result)))]
pub fn binding_owner<T>(organization: bool, owner: T) -> BindingOwner<T> {
    if organization {
        BindingOwner::Organization(owner)
    } else {
        BindingOwner::Person(owner)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingResetMode {
    Receipt,
    Reset,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_reset_mode_rule(receipt_only, result)))]
pub fn binding_reset_mode(receipt_only: bool) -> BindingResetMode {
    if receipt_only {
        BindingResetMode::Receipt
    } else {
        BindingResetMode::Reset
    }
}

/// A retained receipt returns 200, an absent receipt returns 204, and the original failure is retained.
// HTTP OK and No Content: RFC 9110 sections 15.3.1 and 15.3.5.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_reset_result_rule(observed,result)))]
pub fn binding_reset_result<T, E>(observed: Result<Option<T>, E>) -> Result<(u16, Option<T>), E> {
    match observed {
        Ok(Some(receipt)) => Ok((200, Some(receipt))),
        Ok(None) => Ok((204, None)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_version_rule(version,result)))]
pub fn binding_preparation_version(version: u16) -> bool {
    version == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationAdmission {
    Allowed,
    Forbidden,
    Disabled,
}

/// Both observed grants precede the preparation deployment gate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_admission_rule(gateway, provider, enabled, result)))]
pub fn binding_preparation_admission(
    gateway: bool,
    provider: bool,
    enabled: bool,
) -> PreparationAdmission {
    if !gateway || !provider {
        PreparationAdmission::Forbidden
    } else if !enabled {
        PreparationAdmission::Disabled
    } else {
        PreparationAdmission::Allowed
    }
}

/// Match the exact operation key and schema, preserving the old optional decoded text equality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_key_rule(version,count,operation,header,result)))]
pub fn binding_preparation_key(
    version: u16,
    count: usize,
    operation: Option<&str>,
    header: Option<&str>,
) -> bool {
    if !binding_preparation_version(version) || count != 1 {
        return false;
    }
    match (operation, header) {
        (Some(operation), Some(header)) => operation == header,
        (None, None) => true,
        _ => false,
    }
}

/// Reset advice is eligible precisely when the service did not supply a refusal reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_inspection_advice_rule(reason,result)))]
pub fn binding_inspection_advice<R>(reason: Option<R>) -> (bool, Option<R>) {
    (reason.is_none(), reason)
}

/// A successful fingerprint belongs to the exact receipt; an error is reported as corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_fingerprint_rule(receipt,observed,result)))]
pub fn binding_preparation_fingerprint<R, D, E>(
    receipt: R,
    observed: Result<D, E>,
) -> Result<(R, D), ()> {
    match observed {
        Ok(value) => Ok((receipt, value)),
        Err(_) => Err(()),
    }
}
