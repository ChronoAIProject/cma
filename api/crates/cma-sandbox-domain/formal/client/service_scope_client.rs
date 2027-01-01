use cma_sandbox_domain::access_services::scope_service_ids_allowed;
use cma_sandbox_domain::credential::service_reaches::service_has_value;
use cma_sandbox_domain::credential::SandboxServiceScopeRevision;
use cma_sandbox_domain::credential_records::ServiceConnectionSelection;
use cma_sandbox_domain::sandbox::service_scope::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::ServiceId;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_ascending_services(ordered: &[ServiceId], reversed: &[ServiceId])
    requires
        ordered@.len() == 2, follows(ordered@, 1),
        reversed@.len() == 2, !follows(reversed@, 1),
{
    let up = ascending_services(ordered);
    let down = ascending_services(reversed);
    let none = ascending_services(&[]);
    proof {
        assert forall|i: int| 1 <= i < ordered@.len() implies #[trigger] follows(ordered@, i) by { assert(i == 1); }
    }
    let ghost exact = up && !down && none;
    assert(exact); // checks ascending_services_rule with service_scope_client::check_ascending_services in service_scope::service_names_are_in_byte_order
}

pub fn check_runtime_service_names(named: &[ServiceId], control: &[ServiceId])
    requires
        named@.len() == 1, runtime_service_name(named@[0].0@),
        control@.len() == 1, control@[0].0@.len() == 1, control@[0].0@[0] == '\n',
{
    let valid = runtime_service_names_valid(named);
    let refused = runtime_service_names_valid(control);
    proof {
        assert(control_character(control@[0].0@[0]));
        assert(!runtime_service_name(control@[0].0@));
    }
    let ghost exact = valid && !refused;
    assert(exact); // checks runtime_service_names_rule with service_scope_client::check_runtime_service_names in service_scope::the_environment_of_a_runtime_has_plain_names
}

pub fn check_connection_in_scope(connection: &ServiceConnectionSelection, services: &[ServiceId], other: &[ServiceId])
    requires connection_serves(*connection, services@), !listed_service(other@, connection.service.0@),
{
    let fits = connection_in_scope(Some(connection), services);
    let foreign = connection_in_scope(Some(connection), other);
    let unchosen = connection_in_scope(None, other);
    let ghost exact = fits && !foreign && unchosen;
    assert(exact); // checks connection_in_scope_rule with service_scope_client::check_connection_in_scope in service_scope::a_connection_serves_a_listed_service
}

pub fn check_service_scope(scope: &SandboxServiceScopeRevision, holder: ScopeHolder<'_>)
    requires
        scope.revision == 1, scope.authorized_by.0@ == holder.owner@, scope.connection is None,
        scope_service_ids_allowed(scope.services@), in_byte_order(scope.services@),
        scope.runtime.provision_generation == Some(1u64), scope.runtime_services@.len() == 0,
        scope.credential_generation_floor == 3, holder.managed, holder.runtime_valid,
        holder.bound_at == Some(4u64), holder.authorized_at == Some(5u64), holder.created_at == Some(4u64),
        holder.updated_at == Some(5u64), holder.key_generation == 3, holder.last_grant_floor == Some(2u64),
{
    let valid = service_scope_valid(Some(scope), holder);
    let absent = service_scope_valid(None, ScopeHolder { managed: false, ..holder });
    let supplied = service_scope_valid(Some(scope), ScopeHolder { managed: false, ..holder });
    let unreserved = service_scope_valid(Some(scope), ScopeHolder { key_generation: 2, ..holder });
    let granted = service_scope_valid(Some(scope), ScopeHolder { last_grant_floor: Some(3), ..holder });
    let early = service_scope_valid(Some(scope), ScopeHolder { bound_at: Some(6), ..holder });
    let ghost exact = valid && absent && !supplied && !unreserved && !granted && !early;
    assert(exact); // checks service_scope_rule with service_scope_client::check_service_scope in service_scope::a_stored_scope_is_checked_as_a_whole
}

pub open spec fn quiet_request(request: ScopeRequest<'_>) -> bool {
    &&& request.caller@ == request.owner@ && request.managed && request.status is Active
    &&& request.services@.len() == 1 && scope_service_ids_allowed(request.services@)
    &&& request.requested_connection is None && request.retained_connection is None
    &&& request.runtime_generation == Some(1u64)
    &&& !request.background_checkpoint && !request.checkpoint_capture
    &&& request.credential_delivered && request.credential_current && !request.credential_outdated
    &&& !request.credential_pending && !request.revocations_open
    &&& request.requested_at == Some(5u64) && request.updated_at == Some(5u64)
    &&& request.scope_revision == Some(4u64) && request.key_generation == 7 && request.sandbox_revision == 9
}

pub fn check_scope_change(request: ScopeRequest<'_>, foreign: &str)
    requires quiet_request(request), foreign@ != request.owner@,
{
    let admitted = scope_change_admitted(&request);
    let other = scope_change_admitted(&ScopeRequest { caller: foreign, ..request });
    let paused = scope_change_admitted(&ScopeRequest { status: SandboxStatus::Paused, ..request });
    let pending = scope_change_admitted(&ScopeRequest { credential_pending: true, ..request });
    let early = scope_change_admitted(&ScopeRequest { requested_at: Some(4), ..request });
    let ghost exact = admitted && !other && !paused && !pending && !early;
    assert(exact); // checks scope_change_rule with service_scope_client::check_scope_change in service_scope::only_a_settled_sandbox_changes_its_scope
}

pub fn check_exact_service_list(distinct: &[ServiceId], repeated: &[ServiceId])
    requires
        distinct@.len() == 2, encode_utf8(distinct@[0].0@) != encode_utf8(distinct@[1].0@),
        repeated@.len() == 2, encode_utf8(repeated@[0].0@) == encode_utf8(repeated@[1].0@),
{
    let list = exact_service_list(distinct);
    let refused = exact_service_list(repeated);
    proof {
        assert(!repeated_service(distinct@));
        assert(repeated_service(repeated@));
    }
    let ghost exact = list is Some && list->0@.len() == 2 && in_byte_order(list->0@) && refused is None;
    assert(exact); // checks exact_service_list_rule with service_scope_client::check_exact_service_list in service_scope::a_repeated_service_refuses_the_list
}

pub fn check_scope_connection(
    requested: &ServiceConnectionSelection, retained: &ServiceConnectionSelection, services: &[ServiceId], other: &[ServiceId],
)
    requires connection_serves(*retained, services@), !listed_service(other@, retained.service.0@),
{
    let chosen = scope_connection(Some(requested), Some(retained), services);
    let kept = scope_connection(None, Some(retained), services);
    let dropped = scope_connection(None, Some(retained), other);
    let ghost exact = chosen == Some(requested) && kept == Some(retained) && dropped is None;
    assert(exact); // checks scope_connection_rule with service_scope_client::check_scope_connection in service_scope::a_retained_connection_stays_while_it_fits
}

pub fn check_scope_plan(request: ScopeRequest<'_>)
    requires quiet_request(request),
{
    proof { assert(!repeated_service(request.services@)); }
    let plan = scope_plan(&request);
    let full = scope_plan(&ScopeRequest { key_generation: u64::MAX - 1, ..request });
    let first = scope_plan(&ScopeRequest { scope_revision: None, ..request });
    let ghost exact = plan is Some && plan->0.scope_revision == 5 && plan->0.credential_generation_floor == 8 && plan->0.sandbox_revision == 10 && plan->0.connection is None
        && full is None && first is Some && first->0.scope_revision == 1;
    assert(exact); // checks scope_plan_rule with service_scope_client::check_scope_plan in service_scope::a_plan_counts_every_number_once
}

} // verus!
