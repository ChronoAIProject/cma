//! Decide which additional services a Sandbox holds, and what a request by its owner adds.

use crate::credential::service_reaches::{
    append_service_names, compare_service_bytes, resolve_service_reaches,
};
use crate::credential::SandboxServiceGrant;
use crate::sandbox::service_access::{
    additive_service_name_valid, service_access_request_time_valid,
};
use crate::sandbox::service_scope::rules::ascending_services;
use cma_types::ServiceId;
use core::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("grants_spec.rs");

/// The most services that an owner can add to a Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ADDITIONAL_SERVICES: usize = 32;

/// What a Sandbox holds beside its grants. The times are in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct GrantHolder<'a> {
    pub owner: &'a str,
    pub initial: &'a [ServiceId],
    pub created_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub key_generation: u64,
}

/// The request of an owner for more services and the state of the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct GrantRequest<'a> {
    pub caller: &'a str,
    pub owner: &'a str,
    pub managed: bool,
    pub services: &'a [ServiceId],
    /// The services that the Sandbox reaches now.
    pub held: &'a [ServiceId],
    pub settled: bool,
    pub scoped: bool,
    pub requested_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub key_generation: u64,
    pub sandbox_revision: u64,
}

/// What an admitted request changes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum GrantPlan {
    Unchanged,
    Add {
        services: Vec<ServiceId>,
        credential_generation_floor: u64,
        sandbox_revision: u64,
    },
}

// Rule — A name is held when one of the held names has exactly its bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_name_rule(names@, name@, held)))]
pub fn holds_name(names: &[&str], name: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= names@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] vstd::utf8::encode_utf8(names@[i]@) != vstd::utf8::encode_utf8(name@),
        decreases names@.len() - index,
    ))]
    while index < names.len() {
        let order = compare_service_bytes(&names[index], &name);
        if matches!(order, Ordering::Equal) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(vstd::utf8::encode_utf8(names@[index as int]@) == vstd::utf8::encode_utf8(name@));
            }
            return true;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let left = vstd::utf8::encode_utf8(names@[index as int]@);
            let right = vstd::utf8::encode_utf8(name@);
            if left == right {
                assert(!before(left, left)) by {
                    assert forall|i: int| !#[trigger] first_smaller(left, left, i) by {}
                }
            }
        }
        index += 1;
    }
    false
}

// Rule — Every added service has a valid name that is not held yet.
#[cfg_attr(verus_keep_ghost, verus_spec(new => ensures new_services_rule(names@, services@, new)))]
pub fn new_services(names: &[&str], services: &[ServiceId]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= services@.len(),
            forall|i: int| 0 <= i < index ==> new_service(names@, #[trigger] services@[i].0@),
        decreases services@.len() - index,
    ))]
    while index < services.len() {
        let name = services[index].0.as_str();
        if !additive_service_name_valid(name) || holds_name(names, name) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!new_service(names@, services@[index as int].0@)); }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Stored grants come from the owner, in order of time and credential floor. Each adds ordered, valid services that the Sandbox did not hold before, and all together add at most 32.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures service_grants_rule(grants@, issued_at@, holder, valid)))]
pub fn service_grants_valid(
    grants: &[SandboxServiceGrant],
    issued_at: &[Option<u64>],
    holder: GrantHolder<'_>,
) -> bool {
    if grants.is_empty() {
        return true;
    }
    let (Some(created), Some(updated)) = (holder.created_at, holder.updated_at) else {
        return false;
    };
    if issued_at.len() != grants.len() {
        return false;
    }
    let mut names: Vec<&str> = Vec::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost empty = names@; }
    append_service_names(&mut names, holder.initial);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn appended(old_names: Seq<&str>, names: Seq<&str>, services: Seq<ServiceId>, query: Seq<u8>)
            requires names_appended(old_names, names, services),
            ensures has_value(names, query) <==> has_value(old_names, query) || service_has_value(services, query),
        {
            if has_value(names, query) {
                let i = choose|i: int| 0 <= i < names.len() && #[trigger] vstd::utf8::encode_utf8(names[i]@) == query;
                if i < old_names.len() {
                    assert(names[i] == old_names[i]);
                } else {
                    let j = i - old_names.len();
                    assert(names[old_names.len() + j]@ == services[j].0@);
                    assert(service_has_value(services, query));
                }
            }
            if has_value(old_names, query) {
                let i = choose|i: int| 0 <= i < old_names.len() && #[trigger] vstd::utf8::encode_utf8(old_names[i]@) == query;
                assert(names[i] == old_names[i]);
            }
            if service_has_value(services, query) {
                let i = choose|i: int| 0 <= i < services.len() && #[trigger] vstd::utf8::encode_utf8(services[i].0@) == query;
                assert(names[old_names.len() + i]@ == services[i].0@);
            }
        }
        assert forall|query: Seq<u8>| #[trigger] has_value(names@, query)
            <==> initial_or_granted(holder.initial@, grants@, 0, query) by {
            appended(empty, names@, holder.initial@, query);
        }
    }
    let mut previous = created;
    let mut floor = 0;
    let mut left = MAX_ADDITIONAL_SERVICES;
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= grants@.len(),
            grants@.len() > 0,
            issued_at@.len() == grants@.len(),
            holder.created_at == Some(created),
            holder.updated_at == Some(updated),
            previous == previous_time(issued_at@, created, next as int),
            floor == previous_floor(grants@, next as int),
            left + granted_count(grants@, next as int) == 32,
            forall|query: Seq<u8>| #[trigger] has_value(names@, query)
                <==> initial_or_granted(holder.initial@, grants@, next as int, query),
            forall|i: int| 0 <= i < next ==> #[trigger] stored_grant(grants@, issued_at@, holder, i),
        decreases grants@.len() - next,
    ))]
    while next < grants.len() {
        let grant = &grants[next];
        let services = grant.services.as_slice();
        let at = match issued_at[next] {
            Some(at) => at,
            None => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(!stored_grant(grants@, issued_at@, holder, next as int)); }
                return false;
            }
        };
        if grant.authorized_by.0.as_str() != holder.owner
            || at < previous
            || at > updated
            || grant.credential_generation_floor <= floor
            || grant.credential_generation_floor > holder.key_generation
            || services.is_empty()
            || !ascending_services(services)
            || !new_services(names.as_slice(), services)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall|name: Seq<char>| new_service(names@, name) <==> #[trigger] fresh_service(holder.initial@, grants@, next as int, name) by {}
                if stored_grant(grants@, issued_at@, holder, next as int) {
                    assert forall|i: int| 0 <= i < services@.len() implies new_service(names@, #[trigger] services@[i].0@) by {
                        assert(fresh_service(holder.initial@, grants@, next as int, grants@[next as int].services@[i].0@));
                    }
                    assert(false);
                }
            }
            return false;
        }
        if services.len() > left {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn grows(grants: Seq<SandboxServiceGrant>, low: int, high: int)
                    requires 0 <= low <= high,
                    ensures granted_count(grants, low) <= granted_count(grants, high),
                    decreases high - low,
                {
                    if low < high {
                        grows(grants, low, high - 1);
                    }
                }
                assert(granted_count(grants@, next + 1) == granted_count(grants@, next as int) + services@.len());
                grows(grants@, next + 1, grants@.len() as int);
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int| 0 <= i < services@.len()
                implies fresh_service(holder.initial@, grants@, next as int, #[trigger] grants@[next as int].services@[i].0@) by {
                assert(new_service(names@, services@[i].0@));
            }
            assert(stored_grant(grants@, issued_at@, holder, next as int));
            assert(granted_count(grants@, next + 1) == granted_count(grants@, next as int) + services@.len());
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior = names@; }
        append_service_names(&mut names, services);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn appended(old_names: Seq<&str>, names: Seq<&str>, services: Seq<ServiceId>, query: Seq<u8>)
                requires names_appended(old_names, names, services),
                ensures has_value(names, query) <==> has_value(old_names, query) || service_has_value(services, query),
            {
                if has_value(names, query) {
                    let i = choose|i: int| 0 <= i < names.len() && #[trigger] vstd::utf8::encode_utf8(names[i]@) == query;
                    if i < old_names.len() {
                        assert(names[i] == old_names[i]);
                    } else {
                        let j = i - old_names.len();
                        assert(names[old_names.len() + j]@ == services[j].0@);
                        assert(service_has_value(services, query));
                    }
                }
                if has_value(old_names, query) {
                    let i = choose|i: int| 0 <= i < old_names.len() && #[trigger] vstd::utf8::encode_utf8(old_names[i]@) == query;
                    assert(names[i] == old_names[i]);
                }
                if service_has_value(services, query) {
                    let i = choose|i: int| 0 <= i < services.len() && #[trigger] vstd::utf8::encode_utf8(services[i].0@) == query;
                    assert(names[old_names.len() + i]@ == services[i].0@);
                }
            }
            proof fn one_more(initial: Seq<ServiceId>, grants: Seq<SandboxServiceGrant>, limit: int, query: Seq<u8>)
                requires 0 <= limit < grants.len(),
                ensures initial_or_granted(initial, grants, limit + 1, query)
                    <==> initial_or_granted(initial, grants, limit, query) || service_has_value(grants[limit].services@, query),
            {
                if exists|i: int, j: int| 0 <= i < limit + 1 && 0 <= j < grants[i].services@.len()
                    && #[trigger] vstd::utf8::encode_utf8(grants[i].services@[j].0@) == query {
                    let (i, j) = choose|i: int, j: int| 0 <= i < limit + 1 && 0 <= j < grants[i].services@.len()
                        && #[trigger] vstd::utf8::encode_utf8(grants[i].services@[j].0@) == query;
                    if i == limit {
                        assert(service_has_value(grants[limit].services@, query));
                    }
                }
                if service_has_value(grants[limit].services@, query) {
                    let j = choose|j: int| 0 <= j < grants[limit].services@.len()
                        && #[trigger] vstd::utf8::encode_utf8(grants[limit].services@[j].0@) == query;
                    assert(initial_or_granted(initial, grants, limit + 1, query));
                }
            }
            assert forall|query: Seq<u8>| #[trigger] has_value(names@, query)
                <==> initial_or_granted(holder.initial@, grants@, next + 1, query) by {
                appended(prior, names@, services@, query);
                one_more(holder.initial@, grants@, next as int, query);
            }
        }
        left -= services.len();
        previous = at;
        floor = grant.credential_generation_floor;
        next += 1;
    }
    true
}

// Rule — The requested services that are not held yet are added once each, in byte order.
#[cfg_attr(verus_keep_ghost, verus_spec(added => ensures added_services_rule(held@, requested@, added@)))]
pub fn added_services(held: &[ServiceId], requested: &[ServiceId]) -> Vec<ServiceId> {
    let mut names: Vec<&str> = Vec::with_capacity(held.len());
    append_service_names(&mut names, held);
    let no_grants: [SandboxServiceGrant; 0] = [];
    let ordered = resolve_service_reaches(None, requested, &no_grants);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|query: Seq<u8>| #[trigger] has_value(names@, query) <==> service_has_value(held@, query) by {
            if has_value(names@, query) {
                let i = choose|i: int| 0 <= i < names@.len() && #[trigger] vstd::utf8::encode_utf8(names@[i]@) == query;
                assert(names@[0 + i]@ == held@[i].0@);
                assert(vstd::utf8::encode_utf8(held@[i].0@) == query);
            }
            if service_has_value(held@, query) {
                let i = choose|i: int| 0 <= i < held@.len() && #[trigger] vstd::utf8::encode_utf8(held@[i].0@) == query;
                assert(names@[0 + i]@ == held@[i].0@);
            }
        }
        assert forall|query: Seq<u8>| #[trigger] service_has_value(ordered@, query) <==> service_has_value(requested@, query) by {
            assert(service_has_value(ordered@, query) <==> initial_or_granted(requested@, no_grants@, 0, query));
        }
    }
    let mut added: Vec<ServiceId> = Vec::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut origin: Seq<int> = Seq::empty(); }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= ordered@.len(),
            forall|i: int, j: int| #![trigger ordered@[i], ordered@[j]] 0 <= i < j < ordered@.len()
                ==> before(vstd::utf8::encode_utf8(ordered@[i].0@), vstd::utf8::encode_utf8(ordered@[j].0@)),
            forall|query: Seq<u8>| #[trigger] has_value(names@, query) <==> service_has_value(held@, query),
            origin.len() == added@.len(),
            forall|i: int| 0 <= i < origin.len() ==> 0 <= #[trigger] origin[i] < index
                && added@[i].0@ == ordered@[origin[i]].0@,
            forall|i: int, j: int| 0 <= i < j < origin.len() ==> #[trigger] origin[i] < #[trigger] origin[j],
            forall|i: int| 0 <= i < added@.len() ==> !service_has_value(held@, vstd::utf8::encode_utf8(#[trigger] added@[i].0@)),
            forall|j: int| 0 <= j < index ==> service_has_value(held@, vstd::utf8::encode_utf8(#[trigger] ordered@[j].0@))
                || service_has_value(added@, vstd::utf8::encode_utf8(ordered@[j].0@)),
        decreases ordered@.len() - index,
    ))]
    while index < ordered.len() {
        let name = ordered[index].0.as_str();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost earlier = added@; }
        if !holds_name(names.as_slice(), name) {
            added.push(ServiceId(name.to_owned()));
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                origin = origin.push(index as int);
                assert(added@[earlier.len() as int].0@ == ordered@[index as int].0@);
                assert(service_has_value(added@, vstd::utf8::encode_utf8(ordered@[index as int].0@)));
                assert forall|query: Seq<u8>| service_has_value(earlier, query) implies #[trigger] service_has_value(added@, query) by {
                    let i = choose|i: int| 0 <= i < earlier.len() && #[trigger] vstd::utf8::encode_utf8(earlier[i].0@) == query;
                    assert(added@[i] == earlier[i]);
                }
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|i: int| 1 <= i < added@.len() implies #[trigger] follows(added@, i) by {
            assert(origin[i - 1] < origin[i]);
            assert(added@[i - 1].0@ == ordered@[origin[i - 1]].0@);
            assert(added@[i].0@ == ordered@[origin[i]].0@);
        }
        assert forall|query: Seq<u8>| #[trigger] service_has_value(added@, query)
            <==> service_has_value(requested@, query) && !service_has_value(held@, query) by {
            if service_has_value(added@, query) {
                let i = choose|i: int| 0 <= i < added@.len() && #[trigger] vstd::utf8::encode_utf8(added@[i].0@) == query;
                assert(ordered@[origin[i]].0@ == added@[i].0@);
                assert(service_has_value(ordered@, query));
            }
            if service_has_value(requested@, query) && !service_has_value(held@, query) {
                assert(service_has_value(ordered@, query));
                let j = choose|j: int| 0 <= j < ordered@.len() && #[trigger] vstd::utf8::encode_utf8(ordered@[j].0@) == query;
                assert(service_has_value(added@, vstd::utf8::encode_utf8(ordered@[j].0@)));
            }
        }
    }
    added
}

// Rule — Only the owner of a managed Sandbox may ask for 1 to 32 services with valid names, and not before the last change.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures grant_request_rule(*request, admitted)))]
pub fn grant_request_admitted(request: &GrantRequest<'_>) -> bool {
    let no_names: [&str; 0] = [];
    let admitted = request.managed
        && request.caller == request.owner
        && !request.services.is_empty()
        && request.services.len() <= MAX_ADDITIONAL_SERVICES
        && new_services(&no_names, request.services)
        && service_access_request_time_valid(request.requested_at, request.updated_at);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|name: Seq<char>| #[trigger] new_service(no_names@, name) <==> additive_service_name_rule(name, true) by {}
    }
    admitted
}

// Rule — A request for services that are all held changes nothing. New services are added only while the Sandbox is settled and has no explicit scope, with the next credential generation and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures grant_plan_rule(*request, plan)))]
pub fn grant_plan(request: &GrantRequest<'_>) -> Option<GrantPlan> {
    if !grant_request_admitted(request) {
        return None;
    }
    let services = added_services(request.held, request.services);
    if services.is_empty() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int| 0 <= i < request.services@.len()
                implies service_has_value(request.held@, vstd::utf8::encode_utf8(#[trigger] request.services@[i].0@)) by {
                let name = vstd::utf8::encode_utf8(request.services@[i].0@);
                assert(service_has_value(request.services@, name));
                assert(!service_has_value(services@, name));
            }
        }
        return Some(GrantPlan::Unchanged);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let name = vstd::utf8::encode_utf8(services@[0].0@);
        assert(service_has_value(services@, name));
        let i = choose|i: int| 0 <= i < request.services@.len() && #[trigger] vstd::utf8::encode_utf8(request.services@[i].0@) == name;
        assert(!service_has_value(request.held@, vstd::utf8::encode_utf8(request.services@[i].0@)));
    }
    if !request.settled
        || request.scoped
        || request.key_generation == u64::MAX
        || request.sandbox_revision == u64::MAX
    {
        return None;
    }
    Some(GrantPlan::Add {
        services,
        credential_generation_floor: request.key_generation + 1,
        sandbox_revision: request.sandbox_revision + 1,
    })
}
