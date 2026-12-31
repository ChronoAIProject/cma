verus! {

pub open spec fn quiet_access_probe_lease_result<L, E>(
    lease: Option<&L>, status: SandboxStatus, missing: E, result: Result<Option<&L>, E>,
) -> bool {
    &&& (result == Err(missing)) == (lease is None)
    &&& (result == Ok(None)) == (lease is Some && status != SandboxStatus::Active)
    &&& lease is Some && status == SandboxStatus::Active ==> result == Ok(lease)
}

pub open spec fn quiet_access_ready_grant_result<L, E>(
    lease: &L, readiness: Result<bool, E>, result: Result<Option<&L>, E>,
) -> bool {
    &&& (result == Ok(Some(lease))) == (readiness == Ok(true))
    &&& (result == Ok(None)) == (readiness == Ok(false))
    &&& readiness is Err ==> result == Err(readiness->Err_0)
}
}
