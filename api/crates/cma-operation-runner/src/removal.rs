//! Bind removal finality to the exact runtime request.

use cma_runtime_wire::fenced::{ReplyEvidence, RequestIdentity};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayload, RemoveWorkspaceReceipt};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removal_spec.rs");

// Rule — A removal receipt must name the exact requested operation and Workspace under the request's authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_receipt_result(&request, &reply, result)))]
pub fn removal_receipt_matches<S>(
    request: RequestIdentity<'_, RemoveWorkspacePayload<S>>,
    reply: ReplyEvidence<'_, RemoveWorkspaceReceipt>,
) -> bool {
    let (expected_fence, expected) = request.parts();
    let (observed_fence, observed) = reply.parts();
    observed_fence == expected_fence
        && observed.rt_op_id == expected.rt_op_id
        && observed.workspace_id == expected.workspace_id
}
