//! Correlation of a provider observation with its original Suspend permit.
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::RuntimeTransitionPermit;

// formal: blocked — Borrow the admitted controller and version from the original permit. | Wire permit | suspend_evidence binds proof and authority to the same handle, version and owner. | hosted_suspension::foreign_owner_is_refused
pub fn admitted(
    handle: &RuntimeHandle,
    version: &str,
    owner: Option<&str>,
    permit: &RuntimeTransitionPermit<RuntimeHandle>,
) -> bool {
    super::adapter_access::suspend_evidence(
        &handle.0,
        &permit.runtime.0,
        version,
        &permit.resource_version,
        owner,
        &permit.controller_uid,
    )
}
