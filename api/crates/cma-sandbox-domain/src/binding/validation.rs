//! Validation of retained binding lifecycle evidence.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BINDING_CONFORMANCE_LEVEL: u8 = 2;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum State {
    Provisioning,
    Ready,
    Failed,
    Retired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Work {
    Idle,
    RetireCurrentConversations,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Lifecycle<'a> {
    pub generation: u64,
    pub revision: u64,
    pub level: u8,
    pub previous: Option<u64>,
    pub borrowed_agent: Option<(&'a str, &'a str)>,
    pub state: State,
    pub work: Work,
    pub has_environment: bool,
    pub timestamps: Option<(u64, u64)>,
}

// Rule — A retained binding has ordered versions and times and a lifecycle compatible with its work and hierarchy ownership.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_lifecycle_rule(facts, result)))]
pub fn lifecycle_allowed(facts: Lifecycle<'_>) -> bool {
    if facts.generation == 0
        || facts.revision == 0
        || !(1..=BINDING_CONFORMANCE_LEVEL).contains(&facts.level)
    {
        return false;
    }
    if let Some((created, updated)) = facts.timestamps {
        if updated < created {
            return false;
        }
    } else {
        return false;
    }
    if let Some(previous) = facts.previous {
        if previous >= facts.generation {
            return false;
        }
    }
    if let Some((agent, worktree)) = facts.borrowed_agent {
        if agent.is_empty()
            || worktree.is_empty()
            || facts.previous.is_some()
            || !matches!(facts.state, State::Ready | State::Retired)
            || !matches!(facts.work, Work::Idle | Work::RetireCurrentConversations)
            || facts.level != 1
        {
            return false;
        }
    }
    match facts.state {
        State::Ready => matches!(facts.work, Work::Idle) && facts.previous.is_none(),
        State::Provisioning => !matches!(facts.work, Work::Idle) && facts.has_environment,
        State::Failed | State::Retired => true,
    }
}

// Rule — A binding identifier has at most 128 ASCII key bytes and meets the caller's minimum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_id_shape(value, minimum, result)))]
pub fn valid_id(value: &str, minimum: usize) -> bool {
    let bytes = value.as_bytes();
    (minimum..=128).contains(&bytes.len()) && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == binding_id_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
    )
}

// Rule — A persisted key digest is exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_digest_shape(value, result)))]
pub fn valid_sha256(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 64 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == binding_digest_byte(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}

/// Profile digests carry the exact algorithm tag ahead of the stored hex.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tagged_binding_digest_rule(bytes@, valid)))]
pub fn valid_tagged_sha256(bytes: &[u8]) -> bool {
    let prefix = [b's', b'h', b'a', b'2', b'5', b'6', b':'];
    if bytes.len() != 71 || !bytes.starts_with(&prefix) {
        return false;
    }
    let mut index = 7;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes.len() == 71,
            tagged_binding_digest_prefix().is_prefix_of(bytes@),
            7 <= index <= bytes.len(),
            forall|i: int| 7 <= i < index ==> binding_digest_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderBindingIdentity<'a> {
    pub binding: &'a str,
    pub manager: &'a str,
    pub owner: &'a str,
    pub profile_owner: &'a str,
    pub profile_digest: &'a str,
    pub retained_digest: &'a str,
    pub key_digest: &'a str,
}

// Rule — The retained binding agrees with its profile's owner and exact pinned digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_binding_identity_rule(identity, result)))]
pub fn provider_binding_identity_allowed(identity: ProviderBindingIdentity<'_>) -> bool {
    valid_id(identity.binding, 1)
        && !identity.manager.is_empty()
        && !identity.owner.is_empty()
        && identity.owner == identity.profile_owner
        && identity.profile_digest == identity.retained_digest
        && valid_sha256(identity.key_digest)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConversationIdentity<'a> {
    pub binding: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
    pub revision: u64,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub agent: &'a str,
    pub worktree: &'a str,
    pub timestamps: Option<(u64, u64)>,
}

// Rule — A stored conversation has canonical keys, complete hierarchy custody, positive versions and ordered times.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_identity_rule(identity, result)))]
pub fn conversation_identity_allowed(identity: ConversationIdentity<'_>) -> bool {
    valid_id(identity.binding, 1)
        && valid_id(identity.conversation, 8)
        && identity.generation > 0
        && identity.revision > 0
        && !identity.owner.is_empty()
        && !identity.sandbox.is_empty()
        && !identity.workspace.is_empty()
        && !identity.agent.is_empty()
        && !identity.worktree.is_empty()
        && match identity.timestamps {
            Some((created, updated)) => created <= updated,
            None => false,
        }
}
