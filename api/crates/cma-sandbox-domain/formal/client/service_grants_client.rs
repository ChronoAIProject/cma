use cma_sandbox_domain::credential::service_reaches::{has_value, service_has_value};
use cma_sandbox_domain::credential::SandboxServiceGrant;
use cma_sandbox_domain::sandbox::service_access::grants::*;
use cma_types::ServiceId;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn plain_name(name: Seq<char>) -> bool {
    &&& 1 <= name.len() && encode_utf8(name).len() <= 256
    &&& !name[0].is_whitespace() && !name.last().is_whitespace()
    &&& forall|index: int| 0 <= index < name.len() ==> {
        let code = (#[trigger] name[index]) as u32;
        32 <= code && !(127 <= code < 160)
    }
}

pub fn check_held_name(names: &[&str], other: &[&str], name: &str)
    requires
        names@.len() == 1, names@[0]@ == name@,
        other@.len() == 1, encode_utf8(other@[0]@) != encode_utf8(name@),
{
    let held = holds_name(names, name);
    let missing = holds_name(other, name);
    proof {
        assert(encode_utf8(names@[0]@) == encode_utf8(name@));
        assert(has_value(names@, encode_utf8(name@)));
        assert(!has_value(other@, encode_utf8(name@)));
    }
    let ghost exact = held && !missing;
    assert(exact); // checks held_name_rule with service_grants_client::check_held_name in service_grants::a_name_is_held_by_its_exact_bytes
}

pub fn check_new_services(services: &[ServiceId], invalid: &[ServiceId], held: &[&str])
    requires
        services@.len() == 1, plain_name(services@[0].0@),
        invalid@.len() == 1, invalid@[0].0@.len() == 0,
        held@.len() == 1, held@[0]@ == services@[0].0@,
{
    let new = new_services(&[], services);
    let refused = new_services(&[], invalid);
    let repeated = new_services(held, services);
    proof {
        assert(encode_utf8(held@[0]@) == encode_utf8(services@[0].0@));
        assert(has_value(held@, encode_utf8(services@[0].0@)));
        assert(!new_service(held@, services@[0].0@));
    }
    let ghost exact = new && !refused && !repeated;
    assert(exact); // checks new_services_rule with service_grants_client::check_new_services in service_grants::an_added_service_is_valid_and_new
}

pub fn check_service_grants(grants: &[SandboxServiceGrant], holder: GrantHolder<'_>)
    requires
        grants@.len() == 1, grants@[0].authorized_by.0@ == holder.owner@, grants@[0].credential_generation_floor == 2,
        grants@[0].services@.len() == 1, plain_name(grants@[0].services@[0].0@),
        holder.initial@.len() == 0, holder.created_at == Some(3u64), holder.updated_at == Some(5u64), holder.key_generation == 2,
{
    let valid = service_grants_valid(grants, &[Some(4)], holder);
    let early = service_grants_valid(grants, &[Some(2)], holder);
    let untimed = service_grants_valid(grants, &[], holder);
    let unreserved = service_grants_valid(grants, &[Some(4)], GrantHolder { key_generation: 1, ..holder });
    let none = service_grants_valid(&[], &[], GrantHolder { created_at: None, ..holder });
    proof {
        let issued = [Some(4u64)]@;
        assert(granted_count(grants@, 0) == 0);
        assert(granted_count(grants@, 1) == 1);
        assert(fresh_service(holder.initial@, grants@, 0, grants@[0].services@[0].0@));
        assert forall|i: int| 0 <= i < grants@.len() implies #[trigger] stored_grant(grants@, issued, holder, i) by { assert(i == 0); }
        assert(!stored_grant(grants@, [Some(2u64)]@, holder, 0));
        assert(!stored_grant(grants@, issued, GrantHolder { key_generation: 1, ..holder }, 0));
    }
    let ghost exact = valid && !early && !untimed && !unreserved && none;
    assert(exact); // checks service_grants_rule with service_grants_client::check_service_grants in service_grants::stored_grants_are_checked_in_order
}

pub fn check_added_services(held: &[ServiceId], requested: &[ServiceId])
    requires
        held@.len() == 1, requested@.len() == 2, requested@[0].0@ == held@[0].0@,
        encode_utf8(requested@[1].0@) != encode_utf8(held@[0].0@),
{
    let added = added_services(held, requested);
    let ghost old = encode_utf8(held@[0].0@);
    let ghost new = encode_utf8(requested@[1].0@);
    proof {
        assert(encode_utf8(requested@[0].0@) == old);
        assert(service_has_value(requested@, old) && service_has_value(held@, old));
        assert(service_has_value(requested@, new) && !service_has_value(held@, new));
    }
    let ghost exact = service_has_value(added@, new) && !service_has_value(added@, old);
    assert(exact); // checks added_services_rule with service_grants_client::check_added_services in service_grants::only_new_services_are_added
}

pub open spec fn plain_request(request: GrantRequest<'_>) -> bool {
    &&& request.managed && request.caller@ == request.owner@
    &&& request.services@.len() == 1 && plain_name(request.services@[0].0@)
    &&& request.held@.len() == 0 && request.settled && !request.scoped
    &&& request.requested_at == Some(5u64) && request.updated_at == Some(5u64)
    &&& request.key_generation == 7 && request.sandbox_revision == 9
}

pub fn check_grant_request(request: GrantRequest<'_>, foreign: &str)
    requires plain_request(request), foreign@ != request.owner@,
{
    let admitted = grant_request_admitted(&request);
    let other = grant_request_admitted(&GrantRequest { caller: foreign, ..request });
    let empty = grant_request_admitted(&GrantRequest { services: &[], ..request });
    let early = grant_request_admitted(&GrantRequest { requested_at: Some(4), ..request });
    let ghost exact = admitted && !other && !empty && !early;
    assert(exact); // checks grant_request_rule with service_grants_client::check_grant_request in service_grants::only_the_owner_asks_for_services
}

spec fn adds(plan: Option<GrantPlan>, floor: u64, revision: u64) -> bool {
    match plan {
        Some(GrantPlan::Add { credential_generation_floor, sandbox_revision, .. }) =>
            credential_generation_floor == floor && sandbox_revision == revision,
        _ => false,
    }
}

pub fn check_grant_plan(request: GrantRequest<'_>)
    requires plain_request(request),
{
    let ghost name = encode_utf8(request.services@[0].0@);
    let added = grant_plan(&request);
    let scoped = grant_plan(&GrantRequest { scoped: true, ..request });
    let held = grant_plan(&GrantRequest { held: request.services, scoped: true, settled: false, ..request });
    proof {
        assert(!service_has_value(request.held@, name));
        assert(service_has_value(request.services@, name));
        assert(!all_held(request));
        assert(!all_held(GrantRequest { scoped: true, ..request }));
        assert(all_held(GrantRequest { held: request.services, scoped: true, settled: false, ..request }));
    }
    let ghost exact = adds(added, 8, 10) && scoped is None && held is Some && (held->0 is Unchanged);
    assert(exact); // checks grant_plan_rule with service_grants_client::check_grant_plan in service_grants::a_grant_waits_for_a_settled_sandbox
}

} // verus!
