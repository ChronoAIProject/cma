//! Edits and serialization steps on reviewed activity metadata.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("plan_spec.rs");
use super::DetailKey;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DETAIL_VALUE: usize = 512;

/// A borrowed UTF-8 slice keeps exact spelling, case, and padding.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reviewed(name, r)))]
pub fn detail_key(name: &str) -> Option<DetailKey> {
    if name == "runtime" {
        return Some(DetailKey::Runtime);
    }
    if name == "model" {
        return Some(DetailKey::Model);
    }
    if name == "resource_name" {
        return Some(DetailKey::ResourceName);
    }
    if name == "subject" {
        return Some(DetailKey::Subject);
    }
    if name == "service_id" {
        return Some(DetailKey::ServiceId);
    }
    if name == "skill_id" {
        return Some(DetailKey::SkillId);
    }
    if name == "cursor" {
        return Some(DetailKey::Cursor);
    }
    if name == "limit" {
        return Some(DetailKey::Limit);
    }
    if name == "status" {
        return Some(DetailKey::Status);
    }
    if name == "setting" {
        return Some(DetailKey::Setting);
    }
    if name == "correlation_id" {
        return Some(DetailKey::CorrelationId);
    }
    if name == "authorization_grant_id" {
        return Some(DetailKey::AuthorizationGrantId);
    }
    if name == "revision" {
        return Some(DetailKey::Revision);
    }
    if name == "profile_kind" {
        return Some(DetailKey::ProfileKind);
    }
    if name == "visibility" {
        return Some(DetailKey::Visibility);
    }
    if name == "activity_channel" {
        return Some(DetailKey::ActivityChannel);
    }
    if name == "request_id" {
        return Some(DetailKey::RequestId);
    }
    if name == "request_method" {
        return Some(DetailKey::RequestMethod);
    }
    if name == "request_route" {
        return Some(DetailKey::RequestRoute);
    }
    if name == "credential_kind" {
        return Some(DetailKey::CredentialKind);
    }
    if name == "actor_scope" {
        return Some(DetailKey::ActorScope);
    }
    if name == "scope_owner" {
        return Some(DetailKey::ScopeOwner);
    }
    if name == "http_status" {
        return Some(DetailKey::HttpStatus);
    }
    if name == "duration_ms" {
        return Some(DetailKey::DurationMs);
    }
    if name == "gateway_audit_writer" {
        return Some(DetailKey::GatewayAuditWriter);
    }
    None
}

/// On UTF-8 input, only continuation bytes are inside a character.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures replacement(key, bytes@, r)))]
pub fn write(key: DetailKey, bytes: &[u8]) -> (DetailKey, usize) {
    if bytes.len() <= MAX_DETAIL_VALUE {
        return (key, bytes.len());
    }
    let mut end = MAX_DETAIL_VALUE;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant end <= 512 < bytes.len(), forall|j: int| end < j <= 512 ==> !boundary(bytes@, j), decreases end))]
    while end > 0 && (128..192).contains(&bytes[end]) {
        end -= 1;
    }
    (key, end)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures found(keys@, q, r)))]
pub fn find(keys: &[DetailKey], q: DetailKey) -> Option<usize> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= keys.len(), forall|j: int| 0 <= j < i ==> keys@[j] != q, decreases keys.len() - i))]
    while i < keys.len() {
        if keys[i] == q {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Load {
    Warn,
    Write(DetailKey, usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures stored_edit(name, bytes@, r)))]
pub fn load(name: &str, bytes: &[u8]) -> Load {
    match detail_key(name) {
        None => Load::Warn,
        Some(k) => {
            let (key, end) = write(k, bytes);
            Load::Write(key, end)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures next_entry(keys@, sent, r)))]
pub fn emit(keys: &[DetailKey], sent: usize) -> Option<(usize, &'static str)> {
    if sent < keys.len() {
        Some((sent, keys[sent].as_str()))
    } else {
        None
    }
}

/// Bit positions follow the declaration order of DetailKey.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures request_fields(keys@, r)))]
pub fn summary(keys: &[DetailKey]) -> u32 {
    let mut mask = 0;
    if keys.contains(&DetailKey::ActivityChannel) {
        mask += 0x00_8000;
    }
    if keys.contains(&DetailKey::RequestId) {
        mask += 0x01_0000;
    }
    if keys.contains(&DetailKey::RequestMethod) {
        mask += 0x02_0000;
    }
    if keys.contains(&DetailKey::RequestRoute) {
        mask += 0x04_0000;
    }
    if keys.contains(&DetailKey::CredentialKind) {
        mask += 0x08_0000;
    }
    if keys.contains(&DetailKey::ActorScope) {
        mask += 0x10_0000;
    }
    if keys.contains(&DetailKey::HttpStatus) {
        mask += 0x40_0000;
    }
    if keys.contains(&DetailKey::DurationMs) {
        mask += 0x80_0000;
    }
    mask
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures mask_member(mask, key, r)))]
pub fn selected(mask: u32, key: DetailKey) -> bool {
    let weight = match key {
        DetailKey::Runtime => 0x00000001,
        DetailKey::Model => 0x00000002,
        DetailKey::ResourceName => 0x00000004,
        DetailKey::Subject => 0x00000008,
        DetailKey::ServiceId => 0x00000010,
        DetailKey::SkillId => 0x00000020,
        DetailKey::Cursor => 0x00000040,
        DetailKey::Limit => 0x00000080,
        DetailKey::Status => 0x00000100,
        DetailKey::Setting => 0x00000200,
        DetailKey::CorrelationId => 0x00000400,
        DetailKey::AuthorizationGrantId => 0x00000800,
        DetailKey::Revision => 0x00001000,
        DetailKey::ProfileKind => 0x00002000,
        DetailKey::Visibility => 0x00004000,
        DetailKey::ActivityChannel => 0x00008000,
        DetailKey::RequestId => 0x00010000,
        DetailKey::RequestMethod => 0x00020000,
        DetailKey::RequestRoute => 0x00040000,
        DetailKey::CredentialKind => 0x00080000,
        DetailKey::ActorScope => 0x00100000,
        DetailKey::ScopeOwner => 0x00200000,
        DetailKey::HttpStatus => 0x00400000,
        DetailKey::DurationMs => 0x00800000,
        DetailKey::GatewayAuditWriter => 0x01000000,
    };
    (mask / weight) % 2 != 0
}
