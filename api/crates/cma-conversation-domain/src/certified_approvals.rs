//! What the last approval row of a turn proves about an approval that is still open.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("certified_approvals_spec.rs");

/// The last approval row of a turn, compared with the open approval.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastApproval {
    pub sequence: u64,
    pub requested: bool,
    pub same_approval: bool,
}

/// Whether an unfinished message waits for an approval.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalWait {
    Waits,
    Clear,
    /// The last row requests an approval that the index does not hold.
    Refuse,
}

// Rule — An open approval is refuted when the last approval row resolves it or requests it again at another position.
#[cfg_attr(verus_keep_ghost, verus_spec(refuted =>
    ensures refuted_approval_rule(open, last, refuted),
))]
pub fn refutes_open_approval(open: u64, last: Option<LastApproval>) -> bool {
    match last {
        Some(last) => last.same_approval && (!last.requested || last.sequence != open),
        None => false,
    }
}

// Rule — An unfinished message waits for its open approval. Without one, a last row that requests an approval is accepted only when a lifecycle event closed all approvals.
#[cfg_attr(verus_keep_ghost, verus_spec(wait =>
    ensures approval_wait_rule(open, closed, last_requested, wait),
))]
pub fn approval_wait(open: bool, closed: bool, last_requested: bool) -> ApprovalWait {
    if open {
        ApprovalWait::Waits
    } else if last_requested && !closed {
        ApprovalWait::Refuse
    } else {
        ApprovalWait::Clear
    }
}
