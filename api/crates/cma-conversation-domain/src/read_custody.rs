//! What a held response read may still use, and what its reader may do.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_custody_spec.rs");

/// Where a held read takes its rows from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowSource {
    Held,
    Reopen,
    /// The kept copy was named complete and lacks a row.
    Refuse,
}

// Rule — Only the owner reviews an outside approval, and only with the right to interact with the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(may =>
    ensures outside_approval_rule(owner, interacts, may),
))]
pub fn may_review_outside_approval(owner: bool, interacts: bool) -> bool {
    owner && interacts
}

// Rule — After a shared read is lost, only the owner goes on with durable reads.
#[cfg_attr(verus_keep_ghost, verus_spec(falls =>
    ensures durable_fallback_rule(owner, observing, falls),
))]
pub fn falls_back_to_durable_reads(owner: bool, observing: bool) -> bool {
    owner && observing
}

// Rule — A read without an open source opens it again. A read that was served from a complete copy never does.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures row_source_rule(open, complete, source),
))]
pub fn row_source(open: bool, complete: bool) -> RowSource {
    if open {
        RowSource::Held
    } else if complete {
        RowSource::Refuse
    } else {
        RowSource::Reopen
    }
}

// Rule — A kept response window is extended when it ends before the head of the log.
#[cfg_attr(verus_keep_ghost, verus_spec(extends =>
    ensures window_extension_rule(kept, head, extends),
))]
pub fn extends_kept_window(kept: Option<u64>, head: u64) -> bool {
    match kept {
        Some(through) => through < head,
        None => false,
    }
}

// Rule — A response without a turn holds no rows.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures unbound_response_rule(bound, rows, valid),
))]
pub fn valid_unbound_response(bound: bool, rows: usize) -> bool {
    bound || rows == 0
}
