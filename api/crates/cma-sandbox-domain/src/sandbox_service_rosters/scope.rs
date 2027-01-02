//! Exact revised scope, connection, and admitted runtime validation.

use super::service_roster_ordered;
use crate::{
    SandboxModelError,
    connection_scope::connection_matches_scope,
    runtime_binding::RuntimeBinding,
    sandbox_runtime_validation::sandbox_runtime_binding,
    sandbox_service_validation::{
        sandbox_runtime_service, sandbox_service_scope_floor, sandbox_service_scope_identity,
        sandbox_service_scope_stamps,
    },
    validate_access_services,
};
use cma_types::ServiceId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scope_spec.rs");

/// The original selected connection fields in a stored owner revision.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ScopeConnection<'a> {
    pub service: &'a str,
    pub identifier: &'a [u8],
}

/// All stored fields needed to qualify a present owner scope revision.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredServiceScope<'a> {
    pub revision: u64,
    pub services: &'a [ServiceId],
    pub connection: Option<ScopeConnection<'a>>,
    pub author: &'a str,
    pub authorized_at: &'a str,
    pub floor: u64,
    pub runtime: &'a RuntimeBinding,
    pub bound_at: &'a str,
    pub runtime_services: &'a [ServiceId],
}

/// Original Sandbox authority for its optional revised scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ServiceScopeParent<'a> {
    pub managed: bool,
    pub owner: &'a str,
    pub created: &'a str,
    pub updated: &'a str,
    pub reserved: u64,
    pub last_grant: Option<u64>,
}

/// Rule — Validate the original 1–32 typed owner scope names using the shared
/// provisioning grammar. Preserve every name and the list's stored order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures scope_service_names_result(services, valid)))]
pub fn scope_service_names(services: &[ServiceId]) -> bool {
    if services.is_empty() || services.len() > 32 {
        return false;
    }
    let mut names = Vec::new();
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        1 <= services.len() <= 32,
        at <= services.len(),
        names.len() == at,
        forall |i: int| 0 <= i < at ==> (#[trigger] names@[i])@ == services@[i].0@,
        decreases services.len() - at,
    ))]
    while at < services.len() {
        names.push(services[at].as_str().to_owned());
        at += 1;
    }
    let valid = validate_access_services(&names, ()).is_ok();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if access_service_selection_valid(names@) {
            assert forall |i: int| 0 <= i < services@.len()
                implies access_service_name(encode_utf8((#[trigger] services@[i]).0@)) by {
                assert(access_service_name(access_service_utf8(names@[i])));
                assert(names@[i]@ == services@[i].0@);
            }
        } else if scope_service_names_result(services, true) {
            assert forall |i: int| 0 <= i < names@.len()
                implies access_service_name(access_service_utf8(#[trigger] names@[i])) by {
                assert(access_service_name(encode_utf8(services@[i].0@)));
                assert(names@[i]@ == services@[i].0@);
            }
        }
        assert(access_service_selection_valid(names@) == scope_service_names_result(services, true));
    }
    valid
}

/// Rule — A stored connection may be absent. A present connection must name
/// one of these exact services and satisfy the existing identifier grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures scope_connection_result(services, selected, valid)))]
pub fn scope_connection_valid(
    services: &[ServiceId],
    selected: Option<ScopeConnection<'_>>,
) -> bool {
    let Some(selected) = selected else {
        return true;
    };
    let mut names = Vec::new();
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at <= services.len(),
        names.len() == at,
        forall |i: int| 0 <= i < at ==> (#[trigger] names@[i])@ == services@[i].0@,
        decreases services.len() - at,
    ))]
    while at < services.len() {
        names.push(services[at].as_str());
        at += 1;
    }
    let valid = connection_matches_scope(selected.service, selected.identifier, &names);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((exists |i: int| 0 <= i < names@.len() && #[trigger] names@[i]@ == selected.service@)
            == service_member(services, selected.service@)) by {
            if service_member(services, selected.service@) {
                let i = choose |i: int| 0 <= i < services@.len() && services@[i].0@ == selected.service@;
                assert(names@[i]@ == selected.service@);
            } else if exists |i: int| 0 <= i < names@.len() && names@[i]@ == selected.service@ {
                let i = choose |i: int| 0 <= i < names@.len() && names@[i]@ == selected.service@;
                assert(services@[i].0@ == selected.service@);
            }
        }
    }
    valid
}

/// Rule — The historical runtime roster uses its original text grammar and may be empty.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures scope_runtime_services_result(services, valid)))]
pub fn scope_runtime_services_valid(services: &[ServiceId]) -> bool {
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at <= services.len(),
        runtime_service_prefix_valid(services, at as int),
        decreases services.len() - at,
    ))]
    while at < services.len() {
        if !sandbox_runtime_service(services[at].as_str()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!runtime_service_prefix_valid(services, services.len() as int));
            }
            return false;
        }
        at += 1;
    }
    true
}

/// Rule — Absence retains the legacy scope. A stored revision checks original
/// owner, names, connection, runtime binding/generation and historical roster
/// before the original time and reservation gates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_revised_scope_result(parent, observed, result)))]
pub fn validate_revised_service_scope(
    parent: ServiceScopeParent<'_>,
    observed: Option<StoredServiceScope<'_>>,
) -> Result<(), SandboxModelError> {
    let Some(scope) = observed else {
        return Ok(());
    };
    if sandbox_service_scope_identity(parent.managed, scope.revision, parent.owner, scope.author)
        && scope_service_names(scope.services)
        && scope_connection_valid(scope.services, scope.connection)
        && service_roster_ordered(scope.services)
        && sandbox_runtime_binding(scope.runtime, scope.bound_at)
        && matches!(scope.runtime.provision_generation, Some(generation) if generation > 0)
        && service_roster_ordered(scope.runtime_services)
        && scope_runtime_services_valid(scope.runtime_services)
        && sandbox_service_scope_stamps(
            scope.bound_at,
            scope.authorized_at,
            parent.created,
            parent.updated,
        )
        && sandbox_service_scope_floor(scope.floor, parent.reserved, parent.last_grant)
    {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.service_scope",
        })
    }
}
