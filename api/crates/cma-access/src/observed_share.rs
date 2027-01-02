//! Select stored shares for the exact Sandbox and selector of a snapshot.

use cma_types::resource_access::{ResourceScope, ResourceSelector, ResourceShare};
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

// Rule — Select every share at its original position for the exact observed Sandbox and scope.
#[cfg_attr(verus_keep_ghost, verus_spec(positions =>
    ensures observed_share_positions_rule(rows@, scope, positions@),
))]
pub fn observed_share_positions(
    rows: &[(SandboxId, ResourceShare)],
    scope: &ResourceScope,
) -> Vec<usize> {
    let mut retained = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            retained@ == observed_share_positions_prefix(rows@, scope, index as nat),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        if observed_share_applies(&rows[index].0, &rows[index].1.selector, scope) {
            retained.push(index);
        }
        index += 1;
    }
    retained
}
