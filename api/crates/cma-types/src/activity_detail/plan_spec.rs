verus! {
use super::detail_label;

pub open spec fn reviewed(name: &str, r: Option<DetailKey>) -> bool {
    &&& (r == Some(DetailKey::Runtime)) == (name@ == "runtime"@)
    &&& (r == Some(DetailKey::Model)) == (name@ == "model"@)
    &&& (r == Some(DetailKey::ResourceName)) == (name@ == "resource_name"@)
    &&& (r == Some(DetailKey::Subject)) == (name@ == "subject"@)
    &&& (r == Some(DetailKey::ServiceId)) == (name@ == "service_id"@)
    &&& (r == Some(DetailKey::SkillId)) == (name@ == "skill_id"@)
    &&& (r == Some(DetailKey::Cursor)) == (name@ == "cursor"@)
    &&& (r == Some(DetailKey::Limit)) == (name@ == "limit"@)
    &&& (r == Some(DetailKey::Status)) == (name@ == "status"@)
    &&& (r == Some(DetailKey::Setting)) == (name@ == "setting"@)
    &&& (r == Some(DetailKey::CorrelationId)) == (name@ == "correlation_id"@)
    &&& (r == Some(DetailKey::AuthorizationGrantId)) == (name@ == "authorization_grant_id"@)
    &&& (r == Some(DetailKey::Revision)) == (name@ == "revision"@)
    &&& (r == Some(DetailKey::ProfileKind)) == (name@ == "profile_kind"@)
    &&& (r == Some(DetailKey::Visibility)) == (name@ == "visibility"@)
    &&& (r == Some(DetailKey::ActivityChannel)) == (name@ == "activity_channel"@)
    &&& (r == Some(DetailKey::RequestId)) == (name@ == "request_id"@)
    &&& (r == Some(DetailKey::RequestMethod)) == (name@ == "request_method"@)
    &&& (r == Some(DetailKey::RequestRoute)) == (name@ == "request_route"@)
    &&& (r == Some(DetailKey::CredentialKind)) == (name@ == "credential_kind"@)
    &&& (r == Some(DetailKey::ActorScope)) == (name@ == "actor_scope"@)
    &&& (r == Some(DetailKey::ScopeOwner)) == (name@ == "scope_owner"@)
    &&& (r == Some(DetailKey::HttpStatus)) == (name@ == "http_status"@)
    &&& (r == Some(DetailKey::DurationMs)) == (name@ == "duration_ms"@)
    &&& (r == Some(DetailKey::GatewayAuditWriter)) == (name@ == "gateway_audit_writer"@)
}

pub open spec fn boundary(bytes: Seq<u8>, i: int) -> bool {
    i == 0 || i == bytes.len() || (0 < i < bytes.len() && !(128 <= bytes[i] < 192))
}

pub open spec fn replacement(k: DetailKey, bytes: Seq<u8>, r: (DetailKey, usize)) -> bool {
    &&& r.0 == k && r.1 <= 512 && r.1 <= bytes.len()
    &&& boundary(bytes, r.1 as int)
    &&& forall|i: int| r.1 < i <= 512 && i <= bytes.len() ==> !boundary(bytes, i)
}

pub open spec fn found(keys: Seq<DetailKey>, q: DetailKey, r: Option<usize>) -> bool {
    match r {
        None => forall|j: int| 0 <= j < keys.len() ==> keys[j] != q,
        Some(i) => i < keys.len() && keys[i as int] == q
            && forall|j: int| 0 <= j < i ==> keys[j] != q,
    }
}

pub open spec fn stored_edit(name: &str, bytes: Seq<u8>, r: Load) -> bool {
    match r {
        Load::Warn => reviewed(name, None),
        Load::Write(k, n) => reviewed(name, Some(k)) && replacement(k, bytes, (k, n)),
    }
}

pub open spec fn next_entry(keys: Seq<DetailKey>, sent: usize, r: Option<(usize, &str)>) -> bool {
    match r {
        None => sent >= keys.len(),
        Some((i, label)) => i == sent && i + 1 <= keys.len() <= usize::MAX
            && detail_label(keys[i as int], label),
    }
}

pub open spec fn request_fields(keys: Seq<DetailKey>, mask: u32) -> bool {
    mask == 0int
        + (if keys.contains(DetailKey::ActivityChannel) { 32768int } else { 0 })
        + (if keys.contains(DetailKey::RequestId) { 65536int } else { 0 })
        + (if keys.contains(DetailKey::RequestMethod) { 131072int } else { 0 })
        + (if keys.contains(DetailKey::RequestRoute) { 262144int } else { 0 })
        + (if keys.contains(DetailKey::CredentialKind) { 524288int } else { 0 })
        + (if keys.contains(DetailKey::ActorScope) { 1048576int } else { 0 })
        + (if keys.contains(DetailKey::HttpStatus) { 4194304int } else { 0 })
        + (if keys.contains(DetailKey::DurationMs) { 8388608int } else { 0 })
}

// Each reviewed field has a stable place in the projection, independent of enum order.
pub open spec fn detail_key_weight(key: DetailKey) -> u32 {
    match key {
        DetailKey::Runtime => 1,
        DetailKey::Model => 2,
        DetailKey::ResourceName => 4,
        DetailKey::Subject => 8,
        DetailKey::ServiceId => 16,
        DetailKey::SkillId => 32,
        DetailKey::Cursor => 64,
        DetailKey::Limit => 128,
        DetailKey::Status => 256,
        DetailKey::Setting => 512,
        DetailKey::CorrelationId => 1024,
        DetailKey::AuthorizationGrantId => 2048,
        DetailKey::Revision => 4096,
        DetailKey::ProfileKind => 8192,
        DetailKey::Visibility => 16384,
        DetailKey::ActivityChannel => 32768,
        DetailKey::RequestId => 65536,
        DetailKey::RequestMethod => 131072,
        DetailKey::RequestRoute => 262144,
        DetailKey::CredentialKind => 524288,
        DetailKey::ActorScope => 1048576,
        DetailKey::ScopeOwner => 2097152,
        DetailKey::HttpStatus => 4194304,
        DetailKey::DurationMs => 8388608,
        DetailKey::GatewayAuditWriter => 16777216,
    }
}

pub open spec fn mask_member(mask: u32, key: DetailKey, r: bool) -> bool {
    r == ((mask / detail_key_weight(key)) % 2 == 1)
}
}
