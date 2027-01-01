use crate::access_services::scope_service_ids_allowed;
use crate::connection_scope::allowed_name;
use crate::credential::service_reaches::{
    before, byte_or_end, first_smaller, initial_or_granted, service_has_value,
};

verus! {

pub open spec fn follows(services: Seq<ServiceId>, index: int) -> bool {
    before(vstd::utf8::encode_utf8(services[index - 1].0@), vstd::utf8::encode_utf8(services[index].0@))
}

pub open spec fn in_byte_order(services: Seq<ServiceId>) -> bool {
    forall|index: int| 1 <= index < services.len() ==> #[trigger] follows(services, index)
}

pub open spec fn ascending_services_rule(services: Seq<ServiceId>, ascending: bool) -> bool {
    ascending == in_byte_order(services)
}

pub open spec fn control_character(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn runtime_service_name(name: Seq<char>) -> bool {
    &&& 1 <= vstd::utf8::encode_utf8(name).len() <= 512
    &&& forall|index: int| 0 <= index < name.len() ==> !control_character(#[trigger] name[index])
}

pub open spec fn runtime_service_names_rule(services: Seq<ServiceId>, valid: bool) -> bool {
    valid == forall|index: int| 0 <= index < services.len()
        ==> runtime_service_name(#[trigger] services[index].0@)
}

pub open spec fn listed_service(services: Seq<ServiceId>, name: Seq<char>) -> bool {
    exists|index: int| 0 <= index < services.len() && #[trigger] services[index].0@ == name
}

pub open spec fn connection_serves(connection: ServiceConnectionSelection, services: Seq<ServiceId>) -> bool {
    listed_service(services, connection.service.0@)
        && allowed_name(vstd::utf8::encode_utf8(connection.connection_id@))
}

pub open spec fn connection_fits(connection: Option<&ServiceConnectionSelection>, services: Seq<ServiceId>) -> bool {
    connection is Some ==> connection_serves(*connection->0, services)
}

pub open spec fn connection_in_scope_rule(
    connection: Option<&ServiceConnectionSelection>, services: Seq<ServiceId>, fits: bool,
) -> bool {
    fits == connection_fits(connection, services)
}

pub open spec fn scope_times(holder: ScopeHolder<'_>) -> bool {
    &&& holder.bound_at is Some && holder.authorized_at is Some
    &&& holder.created_at is Some && holder.updated_at is Some
    &&& holder.bound_at->0 <= holder.authorized_at->0
    &&& holder.created_at->0 <= holder.authorized_at->0 <= holder.updated_at->0
}

pub open spec fn service_scope_rule(
    scope: Option<&SandboxServiceScopeRevision>, holder: ScopeHolder<'_>, valid: bool,
) -> bool {
    valid == (scope is Some ==> {
        let scope = scope->0;
        &&& holder.managed && scope.revision > 0
        &&& scope.authorized_by.0@ == holder.owner@
        &&& scope_service_ids_allowed(scope.services@) && in_byte_order(scope.services@)
        &&& (scope.connection is Some ==> connection_serves(scope.connection->0, scope.services@))
        &&& holder.runtime_valid
        &&& scope.runtime.provision_generation is Some && scope.runtime.provision_generation->0 > 0
        &&& in_byte_order(scope.runtime_services@)
        &&& runtime_service_names_rule(scope.runtime_services@, true)
        &&& scope_times(holder)
        &&& 0 < scope.credential_generation_floor <= holder.key_generation
        &&& holder.last_grant_floor is Some ==> holder.last_grant_floor->0 < scope.credential_generation_floor
    })
}

pub open spec fn scope_change_allowed(request: ScopeRequest<'_>) -> bool {
    let unsettled = !request.credential_delivered || !request.credential_current
        || request.credential_outdated || request.credential_pending || request.revocations_open;
    &&& request.caller@ == request.owner@ && request.managed
    &&& scope_service_ids_allowed(request.services@)
    &&& connection_fits(request.requested_connection, request.services@)
    &&& request.status is Active
    &&& request.runtime_generation is Some && request.runtime_generation->0 > 0
    &&& !request.background_checkpoint && !request.checkpoint_capture
    &&& !unsettled
    &&& request.requested_at is Some && request.updated_at is Some
    &&& request.updated_at->0 <= request.requested_at->0
}

pub open spec fn scope_change_rule(request: ScopeRequest<'_>, admitted: bool) -> bool {
    admitted == scope_change_allowed(request)
}

pub open spec fn service_bytes(services: Seq<ServiceId>) -> Seq<Seq<u8>> {
    Seq::new(services.len(), |index: int| vstd::utf8::encode_utf8(services[index].0@))
}

pub open spec fn repeated_service(services: Seq<ServiceId>) -> bool {
    exists|i: int, j: int| 0 <= i < j < services.len()
        && #[trigger] vstd::utf8::encode_utf8(services[i].0@) == #[trigger] vstd::utf8::encode_utf8(services[j].0@)
}

pub open spec fn same_services(left: Seq<ServiceId>, right: Seq<ServiceId>) -> bool {
    forall|name: Seq<u8>| #[trigger] service_has_value(left, name) <==> service_has_value(right, name)
}

pub open spec fn exact_service_list_rule(services: Seq<ServiceId>, list: Option<Vec<ServiceId>>) -> bool {
    match list {
        Some(list) => {
            &&& !repeated_service(services) && list@.len() == services.len()
            &&& in_byte_order(list@) && same_services(list@, services)
        },
        None => repeated_service(services),
    }
}

pub open spec fn scope_connection_rule(
    requested: Option<&ServiceConnectionSelection>, retained: Option<&ServiceConnectionSelection>,
    services: Seq<ServiceId>, connection: Option<&ServiceConnectionSelection>,
) -> bool {
    connection == if requested is Some {
        requested
    } else if connection_fits(retained, services) {
        retained
    } else {
        None
    }
}

pub open spec fn scope_plan_rule(request: ScopeRequest<'_>, plan: Option<ScopePlan<'_>>) -> bool {
    let last = if request.scope_revision is Some { request.scope_revision->0 } else { 0 };
    let numbered = last < u64::MAX && request.key_generation + 1 < u64::MAX && request.sandbox_revision < u64::MAX;
    match plan {
        Some(plan) => {
            &&& scope_change_allowed(request) && numbered
            &&& exact_service_list_rule(request.services@, Some(plan.services))
            &&& scope_connection_rule(request.requested_connection, request.retained_connection, plan.services@, plan.connection)
            &&& plan.scope_revision == last + 1
            &&& plan.credential_generation_floor == request.key_generation + 1
            &&& plan.sandbox_revision == request.sandbox_revision + 1
        },
        None => !scope_change_allowed(request) || repeated_service(request.services@) || !numbered,
    }
}

} // verus!
