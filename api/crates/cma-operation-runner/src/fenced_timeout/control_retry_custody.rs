use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_retry_custody_spec.rs");

/// The custody decision from the current Agent row before checking cleanup eligibility.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlRetryCustody<'a> {
    StaleFence,
    Superseded,
    CheckClaim(&'a ActiveOpLease),
}

/// Rule — A strictly newer stored fence takes precedence. Otherwise only the exact admitted lease or its forward renewal can reach the cleanup claim check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_retry_custody_result(stored_fence, observed, admitted, result)))]
pub fn control_retry_custody<'a>(
    stored_fence: u64,
    observed: Option<&'a ActiveOpLease>,
    admitted: &ActiveOpLease,
) -> ControlRetryCustody<'a> {
    if stored_fence > admitted.observe().fence {
        return ControlRetryCustody::StaleFence;
    }
    match observed {
        Some(lease) if lease.renews(admitted) => ControlRetryCustody::CheckClaim(lease),
        _ => ControlRetryCustody::Superseded,
    }
}
