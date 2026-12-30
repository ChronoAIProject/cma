verus! {

pub open spec fn admits_update_quiescence_rule(
    sandbox_resource: bool,
    observed_sandbox: &str,
    claimed_sandbox: &str,
    update: bool,
    executing: bool,
    same_lease: bool,
    result: bool,
) -> bool {
    result == ((observed_sandbox@, sandbox_resource, update, executing, same_lease)
        == (claimed_sandbox@, true, true, true, true))
}

}
