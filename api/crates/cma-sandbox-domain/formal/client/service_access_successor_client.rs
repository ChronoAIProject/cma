use cma_sandbox_domain::credential::{
    same_credential_source, same_service_grant, same_service_ids, service_access_successor_allowed,
    service_scope_preserved, SandboxCredentialSource, SandboxCredentialState, SandboxServiceGrant,
    SandboxServiceScopeRevision, SandboxSignInState,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_types::ServiceId;
use vstd::prelude::*;

verus! {

pub fn check_service_ids(left: &[ServiceId], right: &[ServiceId]) {
    let equal = same_service_ids(left, right);
    assert(equal ==> left@.len() == right@.len()); // checks service_ids_equality_rule with service_access_successor_client::check_service_ids in service_access_successor::ordinary_save_preserves_ordered_service_authority
    let one = vec![ServiceId("one".to_owned())];
    let other = Vec::<ServiceId>::new();
    let retained = same_service_ids(&one, &one);
    let removed = same_service_ids(&one, &other);
    assert(retained && !removed);
}

pub fn check_credential_source(left: &SandboxCredentialSource, right: &SandboxCredentialSource) {
    let equal = same_credential_source(left, right);
    assert(equal && left is Managed ==> right is Managed); // checks credential_source_equality_rule with service_access_successor_client::check_credential_source in service_access_successor::ordinary_save_preserves_ordered_service_authority
    let managed = SandboxCredentialSource::Managed;
    let supplied = SandboxCredentialSource::Provided { key_sha256: "receipt".to_owned() };
    let retained = same_credential_source(&managed, &managed);
    let changed = same_credential_source(&managed, &supplied);
    assert(retained && !changed);
}

pub fn check_service_grant(left: &SandboxServiceGrant, right: &SandboxServiceGrant) {
    let equal = same_service_grant(left, right);
    assert(equal ==> left.credential_generation_floor == right.credential_generation_floor); // checks service_grant_equality_rule with service_access_successor_client::check_service_grant in service_access_successor::ordinary_save_preserves_ordered_service_authority
    assert(equal ==> left.authorized_by.0@ == right.authorized_by.0@);
    let identical = same_service_grant(left, left);
    let earlier = SandboxServiceGrant {
        services: Vec::new(), authorized_by: cma_types::SubjectId("owner".to_owned()),
        authorized_at: "at".to_owned(), credential_generation_floor: 1,
    };
    let later = SandboxServiceGrant {
        services: Vec::new(), authorized_by: cma_types::SubjectId("owner".to_owned()),
        authorized_at: "at".to_owned(), credential_generation_floor: 2,
    };
    let changed = same_service_grant(&earlier, &later);
    assert(identical && !changed);
}

pub fn check_scope(left: &SandboxServiceScopeRevision, right: &SandboxServiceScopeRevision) {
    let equal = service_scope_preserved(Some(left), Some(right));
    assert(equal ==> left.runtime.bound_at@ == right.runtime.bound_at@); // checks service_scope_preservation_rule with service_access_successor_client::check_scope in service_access_successor::ordinary_save_preserves_ordered_service_authority
    let existing = SandboxServiceScopeRevision {
        revision: 3, services: Vec::new(), connection: None,
        authorized_by: cma_types::SubjectId("owner".to_owned()), authorized_at: "at".to_owned(),
        credential_generation_floor: 9,
        runtime: RuntimeBinding {
            boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
            provision_generation: Some(1), bound_at: "time".to_owned(),
        },
        runtime_services: Vec::new(),
    };
    let unchanged = service_scope_preserved(Some(&existing), Some(&existing));
    let dropped = service_scope_preserved(Some(&existing), None);
    assert(unchanged && !dropped);
}

fn credential(generation: u64) -> (state: SandboxCredentialState)
    ensures state.key_generation == generation, state.source is Managed, state.reaches@.len() == 0,
        state.service_grants@.len() == 0, state.service_scope is None,
{
    SandboxCredentialState {
        source: SandboxCredentialSource::Managed, reaches: Vec::new(), service_grants: Vec::new(),
        service_scope: None, key_generation: generation, delivered: false, current: None,
        pending: None, revoke_debt: Vec::new(), sign_in: SandboxSignInState::NotRequired,
    }
}

pub fn check_service_access_successor(current: &SandboxCredentialState, next: &SandboxCredentialState) {
    let allowed = service_access_successor_allowed(current, next);
    assert(allowed ==> current.key_generation <= next.key_generation); // checks service_access_successor_rule with service_access_successor_client::check_service_access_successor in service_access_successor::ordinary_save_preserves_ordered_service_authority
    assert(allowed ==> current.reaches@.len() == next.reaches@.len()
        && current.service_grants@.len() == next.service_grants@.len());
    let current = credential(3);
    let larger = credential(4);
    let smaller = credential(2);
    let advancing = service_access_successor_allowed(&current, &larger);
    let regressing = service_access_successor_allowed(&current, &smaller);
    assert(advancing && !regressing);
}

} // verus!
