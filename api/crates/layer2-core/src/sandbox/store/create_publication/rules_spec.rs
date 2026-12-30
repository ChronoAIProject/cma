verus! {

pub open spec fn create_success_revision_result(
    sandbox: &str,
    target: &str,
    status: SandboxStatus,
    phase: OpExecPhase,
    generation: u64,
    revision: u64,
    result: Option<u64>,
) -> bool {
    match result {
        Some(next) => sandbox@ == target@ && status is Provisioning && phase is Executing
            && generation == 1 && next as int == revision as int + 1,
        None => sandbox@ != target@ || !(status is Provisioning) || !(phase is Executing)
            || generation != 1 || revision == u64::MAX,
    }
}

pub open spec fn create_failure_description_result(
    cause: RollbackCause,
    result: (&str, &str),
) -> bool {
    let (class, detail) = result;
    &&& (cause is Deadline ==> class@ == "sandbox_create_timeout"@
        && detail@ == "Sandbox creation did not complete"@)
    &&& (cause is EffectRefused ==> class@ == "sandbox_create_refused"@
        && detail@ == "Sandbox creation did not complete"@)
    &&& (cause is CreateCredentialExpiry ==> class@ == "terminal_security"@
        && detail@ == "The managed Sandbox credential expires within the safety margin"@)
}

}
