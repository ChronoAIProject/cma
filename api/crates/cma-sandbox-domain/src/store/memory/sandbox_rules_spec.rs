verus! {

pub open spec fn direct_sandbox_admission_rule(
    custom_runtime: bool, migration: bool, service_grants: bool, service_scope: bool,
    origin_bound: bool, result: Result<(), SandboxStoreError>,
) -> bool {
    let ordinary = !(custom_runtime || migration || service_grants || service_scope || origin_bound);
    &&& (result == Ok(()) <==> ordinary)
    &&& (result is Err <==> !ordinary)
    &&& result is Err ==> match result {
        Err(SandboxStoreError::InvalidTransaction(message)) => {
            ||| (custom_runtime || migration)
                && message@ == "custom runtime authority requires retained migration admission"@
            ||| !(custom_runtime || migration) && (service_grants || service_scope)
                && message@ == "service access requires an existing sandbox and an atomic grant"@
            ||| !(custom_runtime || migration || service_grants || service_scope) && origin_bound
                && message@ == "origin-bound sandboxes require atomic admission"@
        }
        _ => false,
    }
}

pub open spec fn sandbox_name_reserved_rule(
    stored_owner: &str, stored_name: &str, owner: &str, name: &str, retired: bool, result: bool,
) -> bool {
    result == ((stored_owner@, stored_name@, retired) == (owner@, name@, false))
}

pub open spec fn maintenance_candidate_rule(
    status: SandboxStatus, stored: &str, identity: &str, result: Result<bool, &'static str>,
) -> bool {
    let eligible = status is Active || status is Paused;
    let same = stored@ == identity@;
    &&& (result == Ok(false) <==> !eligible)
    &&& (result == Ok(true) <==> eligible && same)
    &&& (result is Err <==> eligible && !same)
    &&& result is Err ==> result->Err_0@ == "stored Sandbox key disagrees with its identity"@
}

}
