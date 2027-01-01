//! Select stored shares for the exact Sandbox and selector of a snapshot.

use cma_types::resource_access::{ResourceScope, ResourceSelector};
use cma_types::SandboxId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observed_share_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(visible =>
    ensures observed_share_scope_rule(row_sandbox, selector, scope, visible),
))]
pub fn observed_share_applies(
    row_sandbox: &SandboxId,
    selector: &ResourceSelector,
    scope: &ResourceScope,
) -> bool {
    row_sandbox == &scope.sandbox_id && selector.covers(scope)
}
