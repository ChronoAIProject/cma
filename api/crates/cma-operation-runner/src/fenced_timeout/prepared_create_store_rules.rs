//! Qualify the Prepared Create receipt before opening publication.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_create_store_rules_spec.rs");

/// The returned receipt must name the original operation key and current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures prepared_publication_receipt_result(kind, current_fence, original_key, reply_fence, reply_key, accepted),
))]
pub fn prepared_publication_receipt_matches(
    kind: MajorOpKind,
    current_fence: u64,
    original_key: &str,
    reply_fence: u64,
    reply_key: &str,
) -> bool {
    matches!(kind, MajorOpKind::ClaimPreparedSandbox)
        && reply_fence == current_fence
        && reply_key == original_key
}

/// Read the held preparation and its cleanup checkpoint only in rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures prepared_rollback_read_result(kind, phase, allowed),
))]
pub fn prepared_rollback_read_allowed(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(
        (kind, phase),
        (
            MajorOpKind::ClaimPreparedSandbox,
            OpExecPhase::FencingRollback
        )
    )
}
