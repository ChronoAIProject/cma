//! Staged parent-missing Workspace claim reads.

use super::create_workspace_claim_transaction::WorkspaceClaimStage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_parent_read_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceClaimParentRead<P, E> {
    Found(P),
    ReadChild(i64),
    RevisionCorrupt,
    Unavailable(E),
}

// Rule — Parent driver failure retains the original error, a present parent continues regardless of the child revision, and only a missing parent interprets the exact child revision for the orphan snapshot read.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_claim_parent_read_result(observed, revision, action)))]
pub fn workspace_claim_parent_read<P, E>(
    observed: Result<Option<P>, E>,
    revision: u64,
) -> WorkspaceClaimParentRead<P, E> {
    match observed {
        Err(error) => WorkspaceClaimParentRead::Unavailable(error),
        Ok(Some(parent)) => WorkspaceClaimParentRead::Found(parent),
        Ok(None) if revision <= i64::MAX as u64 => {
            WorkspaceClaimParentRead::ReadChild(revision as i64)
        }
        Ok(None) => WorkspaceClaimParentRead::RevisionCorrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceOrphanChildRead<C, K, E> {
    Decode { child: C, kind: K },
    Declined,
    Unavailable(E),
}

// Rule — The orphan child driver result refuses before operation kind. A missing child or missing kind declines without lease decoding. Only the exact found child and selected kind reach the decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_orphan_child_read_result(observed, kind, action)))]
pub fn workspace_orphan_child_read<C, K, E>(
    observed: Result<Option<C>, E>,
    kind: Option<K>,
) -> WorkspaceOrphanChildRead<C, K, E> {
    match observed {
        Err(error) => WorkspaceOrphanChildRead::Unavailable(error),
        Ok(None) => WorkspaceOrphanChildRead::Declined,
        Ok(Some(child)) => match kind {
            None => WorkspaceOrphanChildRead::Declined,
            Some(kind) => WorkspaceOrphanChildRead::Decode { child, kind },
        },
    }
}

// Rule — A completed orphan lease decode retains the exact optional stored lease, including genuine absence. Any broken lease preserves its original error and never defers orphan work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_orphan_lease_result(observed, result)))]
pub fn workspace_orphan_lease<C, L, E>(
    observed: Result<Option<L>, E>,
) -> Result<WorkspaceClaimStage<C, Option<L>>, E> {
    match observed {
        Ok(lease) => Ok(WorkspaceClaimStage::ParentMissing(lease)),
        Err(error) => Err(error),
    }
}
