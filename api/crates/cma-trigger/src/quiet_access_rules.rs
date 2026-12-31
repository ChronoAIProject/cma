//! Lease and readiness decisions for approved service scope grants.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("quiet_access_rules_spec.rs");

// Rule — A missing lease conflicts regardless of Sandbox status. Only an Active Sandbox can probe with the exact retained lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiet_access_probe_lease_result(lease, status, missing, result)))]
pub fn quiet_access_probe_lease<L, E>(
    lease: Option<&L>,
    status: SandboxStatus,
    missing: E,
) -> Result<Option<&L>, E> {
    match lease {
        None => Err(missing),
        Some(lease) if matches!(status, SandboxStatus::Active) => Ok(Some(lease)),
        Some(_) => Ok(None),
    }
}

// Rule — Grant with the exact retained lease only after connections are ready. Preserve the original refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiet_access_ready_grant_result(lease, readiness, result)))]
pub fn quiet_access_ready_grant<L, E>(
    lease: &L,
    readiness: Result<bool, E>,
) -> Result<Option<&L>, E> {
    match readiness {
        Ok(true) => Ok(Some(lease)),
        Ok(false) => Ok(None),
        Err(error) => Err(error),
    }
}
