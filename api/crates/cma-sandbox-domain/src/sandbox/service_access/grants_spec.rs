use crate::credential::service_reaches::{
    before, first_smaller, has_value, initial_or_granted, names_appended, service_has_value,
};
use crate::sandbox::service_access::rules::additive_service_name_rule;
use crate::sandbox::service_scope::rules::{follows, in_byte_order};

verus! {

pub open spec fn held_name_rule(names: Seq<&str>, name: Seq<char>, held: bool) -> bool {
    held == has_value(names, vstd::utf8::encode_utf8(name))
}

pub open spec fn new_service(names: Seq<&str>, name: Seq<char>) -> bool {
    additive_service_name_rule(name, true) && !has_value(names, vstd::utf8::encode_utf8(name))
}

pub open spec fn new_services_rule(names: Seq<&str>, services: Seq<ServiceId>, new: bool) -> bool {
    new == forall|index: int| 0 <= index < services.len()
        ==> new_service(names, #[trigger] services[index].0@)
}

pub open spec fn previous_time(issued_at: Seq<Option<u64>>, created: u64, index: int) -> u64 {
    if index <= 0 { created } else { issued_at[index - 1]->0 }
}

pub open spec fn previous_floor(grants: Seq<SandboxServiceGrant>, index: int) -> u64 {
    if index <= 0 { 0 } else { grants[index - 1].credential_generation_floor }
}

pub open spec fn granted_count(grants: Seq<SandboxServiceGrant>, count: int) -> nat
    decreases count,
{
    if count <= 0 { 0 } else { granted_count(grants, count - 1) + grants[count - 1].services@.len() }
}

pub open spec fn fresh_service(
    initial: Seq<ServiceId>, grants: Seq<SandboxServiceGrant>, index: int, name: Seq<char>,
) -> bool {
    additive_service_name_rule(name, true)
        && !initial_or_granted(initial, grants, index, vstd::utf8::encode_utf8(name))
}

pub open spec fn stored_grant(
    grants: Seq<SandboxServiceGrant>, issued_at: Seq<Option<u64>>, holder: GrantHolder<'_>, index: int,
) -> bool {
    let grant = grants[index];
    let at = issued_at[index];
    &&& grant.authorized_by.0@ == holder.owner@
    &&& at is Some
    &&& previous_time(issued_at, holder.created_at->0, index) <= at->0 <= holder.updated_at->0
    &&& previous_floor(grants, index) < grant.credential_generation_floor <= holder.key_generation
    &&& grant.services@.len() > 0 && in_byte_order(grant.services@)
    &&& forall|i: int| 0 <= i < grant.services@.len()
        ==> fresh_service(holder.initial@, grants, index, #[trigger] grant.services@[i].0@)
}

pub open spec fn service_grants_rule(
    grants: Seq<SandboxServiceGrant>, issued_at: Seq<Option<u64>>, holder: GrantHolder<'_>, valid: bool,
) -> bool {
    valid == (grants.len() == 0 || {
        &&& holder.created_at is Some && holder.updated_at is Some
        &&& issued_at.len() == grants.len()
        &&& granted_count(grants, grants.len() as int) <= 32
        &&& forall|index: int| 0 <= index < grants.len()
            ==> #[trigger] stored_grant(grants, issued_at, holder, index)
    })
}

pub open spec fn added_services_rule(
    held: Seq<ServiceId>, requested: Seq<ServiceId>, added: Seq<ServiceId>,
) -> bool {
    in_byte_order(added)
        && forall|name: Seq<u8>| #[trigger] service_has_value(added, name)
            <==> service_has_value(requested, name) && !service_has_value(held, name)
}

pub open spec fn grant_request_allowed(request: GrantRequest<'_>) -> bool {
    &&& request.managed && request.caller@ == request.owner@
    &&& 1 <= request.services@.len() <= 32
    &&& forall|index: int| 0 <= index < request.services@.len()
        ==> additive_service_name_rule(#[trigger] request.services@[index].0@, true)
    &&& request.requested_at is Some && request.updated_at is Some
    &&& request.updated_at->0 <= request.requested_at->0
}

pub open spec fn grant_request_rule(request: GrantRequest<'_>, admitted: bool) -> bool {
    admitted == grant_request_allowed(request)
}

pub open spec fn all_held(request: GrantRequest<'_>) -> bool {
    forall|index: int| 0 <= index < request.services@.len()
        ==> service_has_value(request.held@, vstd::utf8::encode_utf8(#[trigger] request.services@[index].0@))
}

pub open spec fn grant_plan_rule(request: GrantRequest<'_>, plan: Option<GrantPlan>) -> bool {
    let open = request.settled && !request.scoped
        && request.key_generation < u64::MAX && request.sandbox_revision < u64::MAX;
    match plan {
        None => !grant_request_allowed(request) || (!all_held(request) && !open),
        Some(GrantPlan::Unchanged) => grant_request_allowed(request) && all_held(request),
        Some(GrantPlan::Add { services, credential_generation_floor, sandbox_revision }) => {
            &&& grant_request_allowed(request) && !all_held(request) && open
            &&& services@.len() > 0 && added_services_rule(request.held@, request.services@, services@)
            &&& credential_generation_floor == request.key_generation + 1
            &&& sandbox_revision == request.sandbox_revision + 1
        },
    }
}

} // verus!
