verus! {
// DetailKey names are the reviewed metadata keys accepted by from_stored.
pub open spec fn detail_label(kind: DetailKey, label: &str) -> bool {
    &&& (kind is Runtime) == (label@ == "runtime"@)
    &&& (kind is Model) == (label@ == "model"@)
    &&& (kind is ResourceName) == (label@ == "resource_name"@)
    &&& (kind is Subject) == (label@ == "subject"@)
    &&& (kind is ServiceId) == (label@ == "service_id"@)
    &&& (kind is SkillId) == (label@ == "skill_id"@)
    &&& (kind is Cursor) == (label@ == "cursor"@)
    &&& (kind is Limit) == (label@ == "limit"@)
    &&& (kind is Status) == (label@ == "status"@)
    &&& (kind is Setting) == (label@ == "setting"@)
    &&& (kind is CorrelationId) == (label@ == "correlation_id"@)
    &&& (kind is AuthorizationGrantId) == (label@ == "authorization_grant_id"@)
    &&& (kind is Revision) == (label@ == "revision"@)
    &&& (kind is ProfileKind) == (label@ == "profile_kind"@)
    &&& (kind is Visibility) == (label@ == "visibility"@)
    &&& (kind is ActivityChannel) == (label@ == "activity_channel"@)
    &&& (kind is RequestId) == (label@ == "request_id"@)
    &&& (kind is RequestMethod) == (label@ == "request_method"@)
    &&& (kind is RequestRoute) == (label@ == "request_route"@)
    &&& (kind is CredentialKind) == (label@ == "credential_kind"@)
    &&& (kind is ActorScope) == (label@ == "actor_scope"@)
    &&& (kind is ScopeOwner) == (label@ == "scope_owner"@)
    &&& (kind is HttpStatus) == (label@ == "http_status"@)
    &&& (kind is DurationMs) == (label@ == "duration_ms"@)
    &&& (kind is GatewayAuditWriter) == (label@ == "gateway_audit_writer"@)
}

// A fresh detail has no entries and a lookup returns only the named entry.
pub open spec fn empty_detail(m: Map<DetailKey, String>) -> bool {
    m == Map::<DetailKey, String>::empty()
}

pub open spec fn default_detail(m: Map<DetailKey, String>) -> bool {
    empty_detail(m)
}

pub open spec fn lookup(m: Map<DetailKey, String>, k: DetailKey, answer: Option<&str>) -> bool {
    &&& answer.is_some() == m.dom().contains(k)
    &&& answer.is_some() ==> (answer->Some_0)@ == m[k]@
}

pub closed spec fn entries(d: &ActivityDetail) -> Map<DetailKey, String> { d.0@ }
}

pub mod checked {
    pub use super::plan::*;
}

verus! {
impl vstd::std_specs::cmp::PartialEqSpecImpl for DetailKey {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { *self == *other }
}
}
