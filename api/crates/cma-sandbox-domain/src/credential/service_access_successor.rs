use cma_types::ServiceId;

use super::{
    SandboxCredentialSource, SandboxCredentialState, SandboxServiceGrant,
    SandboxServiceScopeRevision,
};
use crate::runtime_binding::same_runtime_binding;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_access_successor_spec.rs");

/// Preserve the sequence of service IDs, including duplicates where stored.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures service_ids_equality_rule(left, right, equal)))]
pub fn same_service_ids(left: &[ServiceId], right: &[ServiceId]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len(), left.len() == right.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i].0@ == right@[i].0@,
        decreases left.len() - index,
    ))]
    while index < left.len() {
        if left[index].as_str() != right[index].as_str() {
            return false;
        }
        index += 1;
    }
    true
}

/// Compare every retained credential-source variant and its payload.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures credential_source_equality_rule(left, right, equal)))]
pub fn same_credential_source(
    left: &SandboxCredentialSource,
    right: &SandboxCredentialSource,
) -> bool {
    match (left, right) {
        (SandboxCredentialSource::Managed, SandboxCredentialSource::Managed) => true,
        (
            SandboxCredentialSource::ManagedConnection { initial: left },
            SandboxCredentialSource::ManagedConnection { initial: right },
        ) => {
            left.selection.service.as_str() == right.selection.service.as_str()
                && left.selection.connection_id.as_str() == right.selection.connection_id.as_str()
                && left.requirement as u8 == right.requirement as u8
                && left.repository.as_str() == right.repository.as_str()
        }
        (
            SandboxCredentialSource::Provided { key_sha256: left },
            SandboxCredentialSource::Provided { key_sha256: right },
        ) => left.as_str() == right.as_str(),
        (
            SandboxCredentialSource::Binding {
                binding_id: left,
                tool_endpoint: left_endpoint,
            },
            SandboxCredentialSource::Binding {
                binding_id: right,
                tool_endpoint: right_endpoint,
            },
        ) => {
            left.as_str() == right.as_str()
                && match (left_endpoint, right_endpoint) {
                    (None, None) => true,
                    (Some(left), Some(right)) => left.as_str() == right.as_str(),
                    _ => false,
                }
        }
        _ => false,
    }
}

/// Compare an ordered grant and its original authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures service_grant_equality_rule(left, right, equal)))]
pub fn same_service_grant(left: &SandboxServiceGrant, right: &SandboxServiceGrant) -> bool {
    let same_services = same_service_ids(&left.services, &right.services);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let left = left.services@;
        let right = right.services@;
        assert(service_ids_match(left, right) == (service_values(left) == service_values(right))) by {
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
    }
    left.authorized_by.as_str() == right.authorized_by.as_str()
        && left.authorized_at.as_str() == right.authorized_at.as_str()
        && left.credential_generation_floor == right.credential_generation_floor
        && same_services
}

/// Preserve the exact scope revision, connection and original runtime environment.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures service_scope_preservation_rule(left, right, equal)))]
pub fn service_scope_preserved(
    left: Option<&SandboxServiceScopeRevision>,
    right: Option<&SandboxServiceScopeRevision>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            let same_connection = match (&left.connection, &right.connection) {
                (None, None) => true,
                (Some(left), Some(right)) => {
                    left.service.as_str() == right.service.as_str()
                        && left.connection_id.as_str() == right.connection_id.as_str()
                }
                _ => false,
            };
            same_connection
                && left.authorized_by.as_str() == right.authorized_by.as_str()
                && left.authorized_at.as_str() == right.authorized_at.as_str()
                && left.credential_generation_floor == right.credential_generation_floor
                && left.revision == right.revision
                && same_runtime_binding(&left.runtime, &right.runtime)
                && same_service_ids(&left.services, &right.services)
                && same_service_ids(&left.runtime_services, &right.runtime_services)
        }
        _ => false,
    }
}

/// Ordinary writes can advance the generation without changing granted service access.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures service_access_successor_rule(current, next, allowed)))]
pub fn service_access_successor_allowed(
    current: &SandboxCredentialState,
    next: &SandboxCredentialState,
) -> bool {
    if !same_credential_source(&current.source, &next.source)
        || !same_service_ids(&current.reaches, &next.reaches)
        || current.service_grants.len() != next.service_grants.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= current.service_grants.len(),
            current.service_grants.len() == next.service_grants.len(),
            credential_source_equality_rule(&current.source, &next.source, true),
            service_ids_match(current.reaches@, next.reaches@),
            forall|i: int| 0 <= i < index
                ==> #[trigger] service_grant_value(&current.service_grants@[i])
                    == service_grant_value(&next.service_grants@[i]),
        decreases current.service_grants.len() - index,
    ))]
    while index < current.service_grants.len() {
        if !same_service_grant(&current.service_grants[index], &next.service_grants[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(service_grant_value(&current.service_grants@[index as int])
                    != service_grant_value(&next.service_grants@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    let current_scope = match &current.service_scope {
        Some(scope) => Some(scope),
        None => None,
    };
    let next_scope = match &next.service_scope {
        Some(scope) => Some(scope),
        None => None,
    };
    service_scope_preserved(current_scope, next_scope)
        && next.key_generation >= current.key_generation
}
