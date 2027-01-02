use crate::{
    access_service_name, access_service_selection_valid, access_service_utf8,
    connection_scope::allowed_name,
    sandbox_runtime_validation::sandbox_runtime_binding_result,
    sandbox_service_validation::{
        sandbox_service_scope_floor_result, sandbox_service_scope_identity_result,
        sandbox_service_scope_stamps_result,
    },
};
use crate::sandbox_service_rosters::{service_member, service_order_prefix};
use cma_types::has_control;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn scope_service_names_valid(services: &[ServiceId]) -> bool {
    1 <= services@.len() <= 32
        && (forall |i: int| 0 <= i < services@.len()
            ==> access_service_name(encode_utf8((#[trigger] services@[i]).0@)))
}

pub open spec fn scope_service_names_result(services: &[ServiceId], valid: bool) -> bool {
    valid <==> scope_service_names_valid(services)
}

pub open spec fn scope_connection_matches(services: &[ServiceId], selected: Option<ScopeConnection<'_>>) -> bool {
    selected is None || (selected matches Some(connection)
        && service_member(services, connection.service@) && allowed_name(connection.identifier@))
}

pub open spec fn scope_connection_result(services: &[ServiceId], selected: Option<ScopeConnection<'_>>, valid: bool) -> bool {
    valid <==> scope_connection_matches(services, selected)
}

pub open spec fn runtime_service_prefix_valid(services: &[ServiceId], end: int) -> bool {
    forall |i: int| 0 <= i < end ==> {
        let text = (#[trigger] services@[i]).0@;
        1 <= encode_utf8(text).len() <= 512 && !has_control(text)
    }
}

pub open spec fn scope_runtime_services_result(services: &[ServiceId], valid: bool) -> bool {
    valid <==> runtime_service_prefix_valid(services, services@.len() as int)
}

pub open spec fn revised_service_scope_valid(parent: ServiceScopeParent<'_>, scope: StoredServiceScope<'_>) -> bool {
    &&& sandbox_service_scope_identity_result(parent.managed, scope.revision, parent.owner, scope.author, true)
    &&& scope_service_names_valid(scope.services)
    &&& scope_connection_matches(scope.services, scope.connection)
    &&& service_order_prefix(scope.services, scope.services@.len() as int)
    &&& sandbox_runtime_binding_result(scope.runtime, scope.bound_at, true)
    &&& (scope.runtime.provision_generation matches Some(generation) && generation > 0)
    &&& service_order_prefix(scope.runtime_services, scope.runtime_services@.len() as int)
    &&& runtime_service_prefix_valid(scope.runtime_services, scope.runtime_services@.len() as int)
    &&& sandbox_service_scope_stamps_result(scope.bound_at, scope.authorized_at, parent.created, parent.updated, true)
    &&& sandbox_service_scope_floor_result(scope.floor, parent.reserved, parent.last_grant, true)
}

pub open spec fn sandbox_revised_scope_result(parent: ServiceScopeParent<'_>, observed: Option<StoredServiceScope<'_>>, result: Result<(), SandboxModelError>) -> bool {
    let valid = observed is None || (observed matches Some(scope) && revised_service_scope_valid(parent, scope));
    &&& (result is Ok <==> valid)
    &&& (result is Err ==> result->Err_0 == SandboxModelError::InvalidValue { field: "sandbox.service_scope" })
}

}
