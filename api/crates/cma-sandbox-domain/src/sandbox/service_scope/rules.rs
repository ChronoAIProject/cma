//! Decide which service scope a Sandbox holds, and what a change by its owner gives.

use crate::access_services::scope_service_ids_valid;
use crate::connection_scope::connection_matches_scope;
use crate::credential::service_reaches::{
    append_service_names, compare_service_bytes, resolve_service_reaches,
};
use crate::credential::{SandboxServiceGrant, SandboxServiceScopeRevision};
use crate::credential_records::ServiceConnectionSelection;
use crate::sandbox::service_access::service_access_request_time_valid;
use crate::status::SandboxStatus;
use cma_types::ServiceId;
use core::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What a Sandbox holds beside its scope. The times are in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ScopeHolder<'a> {
    pub managed: bool,
    pub owner: &'a str,
    /// Whether the runtime that the scope retains is a well-formed binding.
    pub runtime_valid: bool,
    pub bound_at: Option<u64>,
    pub authorized_at: Option<u64>,
    pub created_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub key_generation: u64,
    pub last_grant_floor: Option<u64>,
}

/// The request of an owner and the state of the Sandbox it changes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ScopeRequest<'a> {
    pub caller: &'a str,
    pub owner: &'a str,
    pub managed: bool,
    pub status: SandboxStatus,
    pub services: &'a [ServiceId],
    pub requested_connection: Option<&'a ServiceConnectionSelection>,
    pub retained_connection: Option<&'a ServiceConnectionSelection>,
    pub runtime_generation: Option<u64>,
    pub background_checkpoint: bool,
    pub checkpoint_capture: bool,
    pub credential_delivered: bool,
    pub credential_current: bool,
    pub credential_outdated: bool,
    pub credential_pending: bool,
    pub revocations_open: bool,
    pub requested_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub scope_revision: Option<u64>,
    pub key_generation: u64,
    pub sandbox_revision: u64,
}

/// The scope that an admitted request gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct ScopePlan<'a> {
    pub services: Vec<ServiceId>,
    pub connection: Option<&'a ServiceConnectionSelection>,
    pub scope_revision: u64,
    pub credential_generation_floor: u64,
    pub sandbox_revision: u64,
}

// Rule — Each service name comes after the one before it in byte order.
#[cfg_attr(verus_keep_ghost, verus_spec(ascending => ensures ascending_services_rule(services@, ascending)))]
pub fn ascending_services(services: &[ServiceId]) -> bool {
    let mut next = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= next,
            next <= services@.len() || next == 1,
            forall|i: int| 1 <= i < next && i < services@.len() ==> #[trigger] follows(services@, i),
        decreases services@.len() - next,
    ))]
    while next < services.len() {
        let order =
            compare_service_bytes(&services[next - 1].0.as_str(), &services[next].0.as_str());
        if !matches!(order, Ordering::Less) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn one_direction(left: Seq<u8>, right: Seq<u8>)
                    requires before(left, right),
                    ensures !before(right, left), left != right,
                {
                    let a = choose|i: int| #[trigger] first_smaller(left, right, i);
                    if before(right, left) {
                        let b = choose|i: int| #[trigger] first_smaller(right, left, i);
                        if a < b {
                            assert(byte_or_end(right, a) == left[a]);
                        } else if b < a {
                            assert(byte_or_end(left, b) == right[b]);
                        }
                    }
                }
                if follows(services@, next as int) {
                    one_direction(
                        vstd::utf8::encode_utf8(services@[next - 1].0@),
                        vstd::utf8::encode_utf8(services@[next as int].0@),
                    );
                }
                assert(!follows(services@, next as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(follows(services@, next as int)); }
        next += 1;
    }
    true
}

// Rule — A service in the environment of a runtime has a name of 1 to 512 bytes without a control character.
#[allow(clippy::needless_as_bytes, reason = "Verify the UTF-8 byte bound")]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_service_names_rule(services@, valid)))]
pub fn runtime_service_names_valid(services: &[ServiceId]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= services@.len(),
            forall|i: int| 0 <= i < index ==> runtime_service_name(#[trigger] services@[i].0@),
        decreases services@.len() - index,
    ))]
    while index < services.len() {
        let name = services[index].0.as_str();
        let length = name.as_bytes().len();
        if length == 0
            || length > 512
            || name.chars().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == control_character(scalar)))]
                |scalar: char| matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
            )
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!runtime_service_name(services@[index as int].0@)); }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A chosen connection has a valid identifier and serves one of the listed services. No choice fits every list.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures connection_in_scope_rule(connection, services@, fits)))]
pub fn connection_in_scope(
    connection: Option<&ServiceConnectionSelection>,
    services: &[ServiceId],
) -> bool {
    let Some(connection) = connection else {
        return true;
    };
    let mut names: Vec<&str> = Vec::with_capacity(services.len());
    append_service_names(&mut names, services);
    let fits = connection_matches_scope(
        connection.service.0.as_str(),
        connection.connection_id.as_str().as_bytes(),
        names.as_slice(),
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|i: int| 0 <= i < services@.len() implies names@[i]@ == (#[trigger] services@[i]).0@ by {}
        if exists|i: int| 0 <= i < names@.len() && #[trigger] names@[i]@ == connection.service.0@ {
            let i = choose|i: int| 0 <= i < names@.len() && #[trigger] names@[i]@ == connection.service.0@;
            assert(services@[i].0@ == connection.service.0@);
        }
        if listed_service(services@, connection.service.0@) {
            let i = choose|i: int| 0 <= i < services@.len() && #[trigger] services@[i].0@ == connection.service.0@;
            assert(names@[i]@ == connection.service.0@);
        }
    }
    fits
}

// Rule — A stored scope belongs to the owner of a managed Sandbox. Its names, connection and runtime are valid, its times are in order, and its credential floor is new and reserved.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures service_scope_rule(scope, holder, valid)))]
pub fn service_scope_valid(
    scope: Option<&SandboxServiceScopeRevision>,
    holder: ScopeHolder<'_>,
) -> bool {
    let Some(scope) = scope else {
        return true;
    };
    let ordered = match (
        holder.bound_at,
        holder.authorized_at,
        holder.created_at,
        holder.updated_at,
    ) {
        (Some(bound), Some(authorized), Some(created), Some(updated)) => {
            bound <= authorized && created <= authorized && authorized <= updated
        }
        _ => false,
    };
    let floor = scope.credential_generation_floor;
    holder.managed
        && scope.revision > 0
        && scope.authorized_by.0.as_str() == holder.owner
        && scope_service_ids_valid(scope.services.as_slice())
        && ascending_services(scope.services.as_slice())
        && connection_in_scope(scope.connection.as_ref(), scope.services.as_slice())
        && holder.runtime_valid
        && matches!(scope.runtime.provision_generation, Some(generation) if generation > 0)
        && ascending_services(scope.runtime_services.as_slice())
        && runtime_service_names_valid(scope.runtime_services.as_slice())
        && ordered
        && floor > 0
        && floor <= holder.key_generation
        && !matches!(holder.last_grant_floor, Some(granted) if granted >= floor)
}

// Rule — Only the owner of a managed, active Sandbox with a settled credential and no checkpoint may change its scope, and not before the last change.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures scope_change_rule(*request, admitted)))]
pub fn scope_change_admitted(request: &ScopeRequest<'_>) -> bool {
    request.caller == request.owner
        && request.managed
        && scope_service_ids_valid(request.services)
        && connection_in_scope(request.requested_connection, request.services)
        && matches!(request.status, SandboxStatus::Active)
        && matches!(request.runtime_generation, Some(generation) if generation > 0)
        && !request.background_checkpoint
        && !request.checkpoint_capture
        && request.credential_delivered
        && request.credential_current
        && !request.credential_outdated
        && !request.credential_pending
        && !request.revocations_open
        && service_access_request_time_valid(request.requested_at, request.updated_at)
}

// Rule — A list without a repeated service is put in byte order. A repeated service refuses the list.
#[cfg_attr(verus_keep_ghost, verus_spec(list => ensures exact_service_list_rule(services@, list)))]
pub fn exact_service_list(services: &[ServiceId]) -> Option<Vec<ServiceId>> {
    let no_grants: [SandboxServiceGrant; 0] = [];
    let list = resolve_service_reaches(None, services, &no_grants);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let given = service_bytes(services@);
        let sorted = service_bytes(list@);
        assert forall|name: Seq<u8>| #[trigger] service_has_value(list@, name) <==> service_has_value(services@, name) by {
            if service_has_value(services@, name) {
                let i = choose|i: int| 0 <= i < services@.len() && #[trigger] vstd::utf8::encode_utf8(services@[i].0@) == name;
                assert(vstd::utf8::encode_utf8(services@[i].0@) == name);
            }
            assert(service_has_value(list@, name) <==> initial_or_granted(services@, no_grants@, 0, name));
        }
        assert forall|name: Seq<u8>| #[trigger] sorted.contains(name) <==> given.contains(name) by {
            if sorted.contains(name) {
                let i = choose|i: int| 0 <= i < sorted.len() && sorted[i] == name;
                assert(vstd::utf8::encode_utf8(list@[i].0@) == name);
                assert(service_has_value(list@, name));
                let j = choose|j: int| 0 <= j < services@.len() && #[trigger] vstd::utf8::encode_utf8(services@[j].0@) == name;
                assert(given[j] == name);
            }
            if given.contains(name) {
                let i = choose|i: int| 0 <= i < given.len() && given[i] == name;
                assert(vstd::utf8::encode_utf8(services@[i].0@) == name);
                assert(service_has_value(services@, name));
                assert(service_has_value(list@, name));
                let j = choose|j: int| 0 <= j < list@.len() && #[trigger] vstd::utf8::encode_utf8(list@[j].0@) == name;
                assert(sorted[j] == name);
            }
        }
        assert forall|i: int| 1 <= i < list@.len() implies #[trigger] follows(list@, i) by {
            assert(before(vstd::utf8::encode_utf8(list@[i - 1].0@), vstd::utf8::encode_utf8(list@[i].0@)));
        }
        assert forall|i: int, j: int| 0 <= i < sorted.len() && 0 <= j < sorted.len() && i != j implies sorted[i] != sorted[j] by {
            if i < j {
                assert(before(vstd::utf8::encode_utf8(list@[i].0@), vstd::utf8::encode_utf8(list@[j].0@)));
            } else {
                assert(before(vstd::utf8::encode_utf8(list@[j].0@), vstd::utf8::encode_utf8(list@[i].0@)));
            }
        }
        assert(sorted.no_duplicates());
        sorted.unique_seq_to_set();
        assert(sorted.to_set() =~= given.to_set());
        if given.len() == sorted.len() {
            given.lemma_no_dup_set_cardinality();
        } else if given.no_duplicates() {
            given.unique_seq_to_set();
        }
        if repeated_service(services@) {
            let (i, j) = choose|i: int, j: int| 0 <= i < j < services@.len() && #[trigger] vstd::utf8::encode_utf8(services@[i].0@) == #[trigger] vstd::utf8::encode_utf8(services@[j].0@);
            assert(given[i] == given[j]);
        }
        if !given.no_duplicates() {
            let (i, j) = choose|i: int, j: int| 0 <= i < given.len() && 0 <= j < given.len() && i != j && given[i] == given[j];
            assert(vstd::utf8::encode_utf8(services@[i].0@) == vstd::utf8::encode_utf8(services@[j].0@));
            if j < i {
                assert(vstd::utf8::encode_utf8(services@[j].0@) == vstd::utf8::encode_utf8(services@[i].0@));
            }
        }
    }
    if list.len() == services.len() {
        Some(list)
    } else {
        None
    }
}

// Rule — A requested connection is used. Without one, the retained connection stays while it fits the new services.
#[cfg_attr(verus_keep_ghost, verus_spec(connection => ensures scope_connection_rule(requested, retained, services@, connection)))]
pub fn scope_connection<'a>(
    requested: Option<&'a ServiceConnectionSelection>,
    retained: Option<&'a ServiceConnectionSelection>,
    services: &[ServiceId],
) -> Option<&'a ServiceConnectionSelection> {
    if requested.is_some() {
        requested
    } else if connection_in_scope(retained, services) {
        retained
    } else {
        None
    }
}

// Rule — An admitted request gives the ordered services, the connection, and the next scope revision, credential generation and Sandbox revision. One credential generation stays free.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures scope_plan_rule(*request, plan)))]
pub fn scope_plan<'a>(request: &ScopeRequest<'a>) -> Option<ScopePlan<'a>> {
    if !scope_change_admitted(request) {
        return None;
    }
    let Some(services) = exact_service_list(request.services) else {
        return None;
    };
    let last = match request.scope_revision {
        Some(revision) => revision,
        None => 0,
    };
    if last == u64::MAX
        || request.key_generation >= u64::MAX - 1
        || request.sandbox_revision == u64::MAX
    {
        return None;
    }
    let connection = scope_connection(
        request.requested_connection,
        request.retained_connection,
        services.as_slice(),
    );
    Some(ScopePlan {
        services,
        connection,
        scope_revision: last + 1,
        credential_generation_floor: request.key_generation + 1,
        sandbox_revision: request.sandbox_revision + 1,
    })
}
