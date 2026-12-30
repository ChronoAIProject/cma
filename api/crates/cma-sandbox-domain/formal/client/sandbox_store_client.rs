use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::store::{
    check_direct_sandbox_admission, maintenance_candidate, sandbox_name_reserved, SandboxStoreError,
};
use vstd::prelude::*;

verus! {

pub fn check_direct_creation(
    custom: bool, migrating: bool, grants: bool, scoped: bool, bound: bool,
) {
    let initial = check_direct_sandbox_admission(false, false, false, false, false);
    let all = check_direct_sandbox_admission(true, true, true, true, true);
    assert(initial == Ok(()) && match all { // checks direct_sandbox_admission_rule with sandbox_store_client::check_direct_creation in store_cases::sandbox_store_preserves_direct_admission_and_owner_scope
        Err(SandboxStoreError::InvalidTransaction(message)) =>
            message@ == "custom runtime authority requires retained migration admission"@,
        _ => false,
    });
    let service = check_direct_sandbox_admission(false, false, false, true, true);
    assert(match service {
        Err(SandboxStoreError::InvalidTransaction(message)) =>
            message@ == "service access requires an existing sandbox and an atomic grant"@,
        _ => false,
    });
    let origin = check_direct_sandbox_admission(false, false, false, false, true);
    assert(match origin {
        Err(SandboxStoreError::InvalidTransaction(message)) =>
            message@ == "origin-bound sandboxes require atomic admission"@,
        _ => false,
    });
    let result = check_direct_sandbox_admission(custom, migrating, grants, scoped, bound);
    assert(result == Ok(()) <==> !custom && !migrating && !grants && !scoped && !bound);
}

pub fn check_maintenance_candidate(status: SandboxStatus, stored: &str, identity: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let selected = maintenance_candidate(SandboxStatus::Paused, "a", "a");
    let skipped = maintenance_candidate(SandboxStatus::Retiring, "a", "b");
    let wrong = maintenance_candidate(SandboxStatus::Active, "a", "b");
    assert(selected == Ok(true) && skipped == Ok(false) && wrong is Err);
    assert(wrong->Err_0@ == "stored Sandbox key disagrees with its identity"@); // checks maintenance_candidate_rule with sandbox_store_client::check_maintenance_candidate in store_cases::sandbox_store_preserves_direct_admission_and_owner_scope
    let result = maintenance_candidate(status, stored, identity);
    assert(result == Ok(false) <==> !(status is Paused || status is Active));
    assert(result == Ok(true) <==> (status is Paused || status is Active) && stored@ == identity@);
    assert(result is Err <==> (status is Paused || status is Active) && stored@ != identity@);
}

pub fn check_sandbox_name(
    stored_owner: &str, stored_name: &str, owner: &str, name: &str, retired: bool,
) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let active = sandbox_name_reserved("a", "b", "a", "b", false);
    let retired_row = sandbox_name_reserved("a", "b", "a", "b", true);
    assert(active && !retired_row); // checks sandbox_name_reserved_rule with sandbox_store_client::check_sandbox_name in store_cases::sandbox_store_preserves_direct_admission_and_owner_scope
    let foreign = sandbox_name_reserved("a", "b", "b", "b", false);
    assert(!foreign);
    let result = sandbox_name_reserved(stored_owner, stored_name, owner, name, retired);
    assert(result <==> !retired && stored_owner@ == owner@ && stored_name@ == name@);
}

}
