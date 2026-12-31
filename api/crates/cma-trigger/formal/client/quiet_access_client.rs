use cma_sandbox_domain::status::SandboxStatus;
use cma_trigger::quiet_access_rules::{quiet_access_probe_lease, quiet_access_ready_grant};
use vstd::prelude::*;

verus! {

pub fn check_quiet_access_probe_lease(lease: &u64, status: SandboxStatus) {
    let missing = quiet_access_probe_lease::<u64, u8>(None, SandboxStatus::Paused, 7);
    assert(missing == Err(7u8)); // checks quiet_access_probe_lease_result with check_quiet_access_probe_lease in quiet_access_grant_requires_active_sandbox_and_ready_connections
    let paused = quiet_access_probe_lease(Some(lease), SandboxStatus::Paused, 7u8);
    assert(paused == Ok(None));
    let live = quiet_access_probe_lease(Some(lease), SandboxStatus::Active, 7u8);
    assert(live == Ok(Some(lease)));
    let observed = quiet_access_probe_lease(Some(lease), status, 7u8);
    assert((observed == Ok(None)) == (status != SandboxStatus::Active));
    assert(status == SandboxStatus::Active ==> observed == Ok(Some(lease)));
}

pub fn check_quiet_access_ready_grant(lease: &u64, readiness: Result<bool, u8>) {
    let refused = quiet_access_ready_grant(lease, Err(9u8));
    assert(refused == Err(9u8)); // checks quiet_access_ready_grant_result with check_quiet_access_ready_grant in quiet_access_grant_requires_active_sandbox_and_ready_connections
    let waiting = quiet_access_ready_grant(lease, Ok::<bool, u8>(false));
    assert(waiting == Ok(None));
    let ready = quiet_access_ready_grant(lease, Ok::<bool, u8>(true));
    assert(ready == Ok(Some(lease)));
    let observed = quiet_access_ready_grant(lease, readiness);
    assert((observed == Ok(Some(lease))) == (readiness == Ok(true)));
}
}
