//! Decisions from claimed Workspace work to its terminal receipt.

use crate::workspace::parent::{
    workspace_parent_operation_matches, workspace_parent_witness, WorkspaceParentComparison,
    WorkspaceParentWitness,
};
use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_rules_spec.rs");

/// A parent snapshot and the numbered custody read from the same Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceParentAuthority<'a> {
    pub witness: WorkspaceParentWitness<'a>,
    pub lease: Option<&'a ActiveOpLease>,
}

// Rule — Only a relevant parent can change authority; snapshot drift wins even with equal leases, and equal snapshots require equal numbered custody.
#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures workspace_parent_authority_result(original, current, changed)))]
pub fn workspace_parent_authority_changed(
    original: WorkspaceParentAuthority<'_>,
    current: WorkspaceParentAuthority<'_>,
) -> bool {
    match workspace_parent_witness(original.witness, current.witness) {
        WorkspaceParentComparison::Unrelated => false,
        WorkspaceParentComparison::Changed => true,
        WorkspaceParentComparison::CheckOperation => {
            !workspace_parent_operation_matches(original.lease, current.lease)
        }
    }
}

// Rule — Parent authority is changed exactly when a present witness anywhere in the roster has changed; an absent or unrelated entry cannot conceal a later change.
#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures workspace_parent_fold_result(originals@, current, changed)))]
pub fn workspace_parent_authority_fold(
    originals: &[Option<WorkspaceParentAuthority<'_>>],
    current: WorkspaceParentAuthority<'_>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= originals@.len(),
        forall|i: int| 0 <= i < index ==> !workspace_parent_entry_changed(#[trigger] originals@[i], current),
        decreases originals@.len() - index,
    ))]
    while index < originals.len() {
        if let Some(original) = originals[index] {
            if workspace_parent_authority_changed(original, current) {
                return true;
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!workspace_parent_entry_changed(originals@[index as int], current));
        }
        index += 1;
    }
    false
}
