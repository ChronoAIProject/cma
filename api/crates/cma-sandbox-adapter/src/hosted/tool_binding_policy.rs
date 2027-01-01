use super::provider_relay_policy::{provider_relay_origin, RelayOrigin};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tool_binding_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Access,
    Channel,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_credential_rule(kind, bytes@, valid)))]
pub fn tool_credential(kind: ToolKind, bytes: &[u8]) -> bool {
    let prefix: &[u8] = match kind {
        ToolKind::Access => b"cma_at_",
        ToolKind::Channel => b"cma_ct_",
    };
    if bytes.len() != 71 || !bytes.starts_with(prefix) {
        return false;
    }
    let mut index = 7;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == 71, 7 <= index <= 71,
            prefix@ == tool_prefix(kind),
            bytes@.subrange(0, 7) == prefix@,
            forall|i:int| 7 <= i < index ==> lower_hex(#[trigger] bytes@[i]),
        decreases 71 - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// The actual caller supplies valid UTF-8. ASCII and two-byte C1 control codepoints
// have exactly these byte encodings.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_conversation_rule(bytes@, valid)))]
pub fn tool_conversation(bytes: &[u8]) -> bool {
    if bytes.len() == 0 || bytes.len() > 512 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= bytes.len() <= 512, index <= bytes.len(),
            forall|i:int| 0 <= i < index ==> #[trigger] conversation_byte_allowed(bytes@, i),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if byte < 32 || byte == 127
            || (byte == 194 && index + 1 < bytes.len() && 128 <= bytes[index + 1] && bytes[index + 1] <= 159)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!conversation_byte_allowed(bytes@, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolAdmission {
    Refused,
    ObserveRequestDigest,
    Allowed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_binding_admission_rule(origin, kind, credential@, fence, digest, conversation, result)))]
pub fn tool_binding_admission(
    origin: RelayOrigin<'_>, kind: ToolKind, credential: &[u8], fence: u64,
    digest: Option<bool>, conversation: Option<&[u8]>,
) -> ToolAdmission {
    if !provider_relay_origin(origin) || !tool_credential(kind, credential) || fence == 0 {
        return ToolAdmission::Refused;
    }
    match digest {
        None => ToolAdmission::ObserveRequestDigest,
        Some(false) => ToolAdmission::Refused,
        Some(true) => match conversation {
            None => ToolAdmission::Allowed,
            Some(value) if tool_conversation(value) => ToolAdmission::Allowed,
            Some(_) => ToolAdmission::Refused,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ToolScope<'a> {
    pub runtime: &'a str,
    pub agent: &'a str,
    pub request: &'a str,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_scope_rule(bound, requested, valid)))]
pub fn tool_scope_matches(bound: ToolScope<'_>, requested: ToolScope<'_>) -> bool {
    bound.runtime == requested.runtime && bound.agent == requested.agent
        && bound.request == requested.request && bound.fence == requested.fence
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_rebind_conversation_rule(retained, other, conversation@, valid)))]
pub fn tool_rebind_conversation(retained: Option<&str>, other: Option<&str>, conversation: &[u8]) -> bool {
    retained.is_none() && other.is_none() && tool_conversation(conversation)
}

/// An installed tool capability belongs only to its exact retained conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures tool_retained_conversation_rule(retained, current, matches)))]
pub fn tool_retained_conversation_matches(retained: Option<&str>, current: &str) -> bool {
    match retained {
        Some(retained) => retained == current,
        None => false,
    }
}

/// The retained tool may rebind either the exact prepared or the exact reopened conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures tool_rebound_conversation_rule(prepared, reopened, current, matches)))]
pub fn tool_rebound_conversation_matches(prepared: Option<&str>, reopened: Option<&str>, current: &str) -> bool {
    tool_retained_conversation_matches(prepared, current) || tool_retained_conversation_matches(reopened, current)
}


// Rule — Resolve the exact parsed origin and credential before requesting the
// canonical request checksum. The retained conversation is checked last.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires tool_binding_admission_rule(origin, kind, credential@, fence, None, conversation, ToolAdmission::ObserveRequestDigest)
        ==> request_matches.requires(()) && tool_digest_answer_unique(request_matches),
    ensures tool_binding_authorized_rule(origin, kind, credential@, fence, conversation, request_matches, valid),
))]
pub fn tool_binding_authorized(
    origin: RelayOrigin<'_>, kind: ToolKind, credential: &[u8], fence: u64,
    conversation: Option<&[u8]>, request_matches: impl FnOnce() -> bool,
) -> bool {
    match tool_binding_admission(origin, kind, credential, fence, None, conversation) {
        ToolAdmission::ObserveRequestDigest => {},
        _ => return false,
    }
    if !request_matches() {
        return false;
    }
    match conversation {
        None => true,
        Some(value) => tool_conversation(value),
    }
}

// Rule — Bind the numbered effect, exact Agent and optional conversation
// before reading the durable attachment request's canonical digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires numbered_access_scope_rule(operation, effect, assigned_slot, requested_slot, retained, requested)
        ==> request_matches.requires(()) && tool_digest_answer_unique(request_matches),
    ensures numbered_access_authority_rule(operation, effect, assigned_slot, requested_slot, retained, requested, request_matches, valid),
))]
pub fn numbered_access_authority(
    operation: &str, effect: &str, assigned_slot: &str, requested_slot: &str,
    retained: Option<&str>, requested: Option<&str>, request_matches: impl FnOnce() -> bool,
) -> bool {
    operation == effect
        && cma_runtime_wire::provider_finality::digest(effect)
        && assigned_slot == requested_slot
        && match (retained, requested) {
            (None, None) => true,
            (Some(retained), Some(requested)) => retained == requested,
            _ => false,
        }
        && request_matches()
}

// Rule — A resumed conversation must match either the retained or reopening
// binding. A new conversation needs no retained identity.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures numbered_access_resume_rule(requested, retained, reopened, valid)))]
pub fn numbered_access_resume_allowed(requested: Option<&str>, retained: Option<&str>, reopened: Option<&str>) -> bool {
    match requested {
        None => true,
        Some(conversation) => tool_retained_conversation_matches(retained, conversation)
            || tool_retained_conversation_matches(reopened, conversation),
    }
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberedStartupFacts {
    SuppliedTool(bool),
    SourceAndAttachment { source: bool, attachment: bool },
    MatchingAuthority(bool),
    OwnCredential(bool),
    Provenance(bool),
    Binding(bool),
    MatchingConversation(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberedStartupPlan {
    Continue,
    Skip,
    Refuse,
}

// Rule — A numbered startup refuses supplied or uncorrelated tool authority,
// skips an absent source or binding, and keeps owner credentials private.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures numbered_access_startup_rule(facts, plan)))]
pub fn numbered_access_startup_admission(facts: NumberedStartupFacts) -> NumberedStartupPlan {
    use NumberedStartupFacts::*;
    use NumberedStartupPlan::*;
    match facts {
        SuppliedTool(true) | MatchingAuthority(false) | Provenance(false) | MatchingConversation(false) => Refuse,
        SourceAndAttachment { source: false, .. } | SourceAndAttachment { attachment: false, .. }
        | OwnCredential(true) | Binding(false) => Skip,
        _ => Continue,
    }
}
