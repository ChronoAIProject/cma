use crate::credential::RepositoryCredentialRequirement;
use crate::credential_records::ServiceConnectionSelection;
use crate::runtime_binding::exact_runtime_binding_fields;

verus! {

pub open spec fn service_ids_match(left: Seq<ServiceId>, right: Seq<ServiceId>) -> bool {
    left.len() == right.len()
        && forall|index: int| 0 <= index < left.len()
            ==> #[trigger] left[index].0@ == right[index].0@
}

pub open spec fn service_ids_equality_rule(left: &[ServiceId], right: &[ServiceId], equal: bool) -> bool {
    equal == service_ids_match(left@, right@)
}

pub enum CredentialSourceValue {
    Managed,
    ManagedConnection(Seq<char>, Seq<char>, RepositoryCredentialRequirement, Seq<char>),
    Provided(Seq<char>),
    Binding(Seq<char>, Option<Seq<char>>),
}

pub open spec fn optional_credential_text(text: &Option<String>) -> Option<Seq<char>> {
    match text { None => None, Some(text) => Some(text@) }
}

pub open spec fn retained_credential_source(source: &SandboxCredentialSource) -> CredentialSourceValue {
    match source {
        SandboxCredentialSource::Managed => CredentialSourceValue::Managed,
        SandboxCredentialSource::ManagedConnection { initial } => CredentialSourceValue::ManagedConnection(
            initial.selection.service.0@, initial.selection.connection_id@, initial.requirement, initial.repository@,
        ),
        SandboxCredentialSource::Provided { key_sha256 } => CredentialSourceValue::Provided(key_sha256@),
        SandboxCredentialSource::Binding { binding_id, tool_endpoint } =>
            CredentialSourceValue::Binding(binding_id@, optional_credential_text(tool_endpoint)),
    }
}

pub open spec fn credential_source_equality_rule(
    left: &SandboxCredentialSource, right: &SandboxCredentialSource, equal: bool,
) -> bool {
    equal == (retained_credential_source(left) == retained_credential_source(right))
}

pub open spec fn service_values(services: Seq<ServiceId>) -> Seq<Seq<char>> {
    Seq::new(services.len(), |index: int| services[index].0@)
}

proof fn service_values_equality(left: Seq<ServiceId>, right: Seq<ServiceId>)
    ensures service_ids_match(left, right) == (service_values(left) == service_values(right)),
{
    let a = service_values(left);
    let b = service_values(right);
    assert(a.len() == left.len() && b.len() == right.len());
    if service_ids_match(left, right) {
        assert forall |i: int| 0 <= i < a.len() implies a[i] == b[i] by {
            assert(left[i].0@ == right[i].0@);
        }
        assert(a =~= b);
    }
    if a == b {
        assert forall |i: int| 0 <= i < left.len() implies #[trigger] left[i].0@ == right[i].0@ by {
            assert(a[i] == b[i]);
        }
    }
}

pub open spec fn service_grant_value(grant: &SandboxServiceGrant)
    -> (Seq<char>, Seq<char>, u64, Seq<Seq<char>>)
{
    (grant.authorized_by.0@, grant.authorized_at@, grant.credential_generation_floor,
        service_values(grant.services@))
}

pub open spec fn service_grant_equality_rule(left: &SandboxServiceGrant, right: &SandboxServiceGrant, equal: bool) -> bool {
    equal == (service_grant_value(left) == service_grant_value(right))
}

pub open spec fn retained_scope_connection(value: &Option<ServiceConnectionSelection>)
    -> Option<(Seq<char>, Seq<char>)>
{
    match value {
        Some(connection) => Some((connection.service.0@, connection.connection_id@)),
        None => None,
    }
}

pub open spec fn retained_scope_authority(scope: &SandboxServiceScopeRevision)
    -> (u64, u64, Seq<char>, Seq<char>, Option<(Seq<char>, Seq<char>)>)
{
    (scope.revision, scope.credential_generation_floor, scope.authorized_by.0@,
        scope.authorized_at@, retained_scope_connection(&scope.connection))
}

pub open spec fn service_scope_preservation_rule(
    left: Option<&SandboxServiceScopeRevision>, right: Option<&SandboxServiceScopeRevision>, equal: bool,
) -> bool {
    equal <==> (left is None && right is None)
        || (left is Some && right is Some
            && retained_scope_authority(left->0) == retained_scope_authority(right->0)
            && exact_runtime_binding_fields(&left->0.runtime) == exact_runtime_binding_fields(&right->0.runtime)
            && service_ids_match(left->0.services@, right->0.services@)
            && service_ids_match(left->0.runtime_services@, right->0.runtime_services@))
}

pub open spec fn borrowed_service_scope(scope: &Option<SandboxServiceScopeRevision>)
    -> Option<&SandboxServiceScopeRevision>
{
    match scope { None => None, Some(scope) => Some(scope) }
}

pub open spec fn service_access_successor_rule(
    current: &SandboxCredentialState, next: &SandboxCredentialState, allowed: bool,
) -> bool {
    allowed <==> (retained_credential_source(&current.source) == retained_credential_source(&next.source)
        && next.key_generation >= current.key_generation
        && service_ids_match(current.reaches@, next.reaches@)
        && service_scope_preservation_rule(
            borrowed_service_scope(&current.service_scope), borrowed_service_scope(&next.service_scope), true,
        )
        && current.service_grants@.len() == next.service_grants@.len()
        && forall |index: int| 0 <= index < current.service_grants@.len()
            ==> #[trigger] service_grant_value(&current.service_grants@[index])
                == service_grant_value(&next.service_grants@[index]))
}

} // verus!
