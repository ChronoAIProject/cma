//! Decide how a cleanup restore transaction continues after each result.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cleanup_rules_spec.rs");

/// Rule — The cleanup fences the claimed work itself only when the start of its transaction has not.
#[cfg_attr(verus_keep_ghost, verus_spec(fences => ensures cleanup_fences_rule(publication_scoped, fences)))]
pub fn cleanup_fences(publication_scoped: bool) -> bool {
    !publication_scoped
}

/// Rule — Only the expected Sandbox without a reuse cleanup may release its runtime paths.
#[cfg_attr(verus_keep_ghost, verus_spec(released =>
    requires crate::rules::answers_one_result_for(same, current, expected),
    ensures cleanup_parent_released_rule(current, expected, same, reuse_cleanup, released)
))]
pub fn cleanup_parent_released<P>(
    current: P,
    expected: P,
    same: impl FnOnce(P, P) -> bool,
    reuse_cleanup: bool,
) -> bool {
    same(current, expected) && !reuse_cleanup
}

/// One read for a removal that still holds a path of the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalRead {
    ReuseTombstones,
    WorkspaceTombstones,
    Agents,
    Workspaces,
}

/// Rule — Both tombstone lists are read before the Agents and the Workspaces, each once.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures removal_read_rule(done, read)))]
pub fn removal_read(done: usize) -> Option<RemovalRead> {
    match done {
        0 => Some(RemovalRead::ReuseTombstones),
        1 => Some(RemovalRead::WorkspaceTombstones),
        2 => Some(RemovalRead::Agents),
        3 => Some(RemovalRead::Workspaces),
        _ => None,
    }
}

/// Where a stored row names the Sandbox of its removal, and which fields show that the removal is open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovalEvidence {
    /// One of these fields holds the Sandbox.
    pub parents: (&'static str, &'static str, Option<&'static str>),
    /// One of these fields is stored, also with null. A tombstone needs none.
    pub markers: Option<(&'static str, &'static str)>,
}

/// Rule — A tombstone counts when any of its three forms names the Sandbox. An Agent or a Workspace counts when either of its forms names the Sandbox and it has either mark of an open removal.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures removal_evidence_rule(read, evidence)))]
pub fn removal_evidence(read: RemovalRead) -> RemovalEvidence {
    match read {
        RemovalRead::ReuseTombstones | RemovalRead::WorkspaceTombstones => RemovalEvidence {
            parents: (
                "sandbox_id",
                "record.seal.target.sandbox_id",
                Some("record.admission.sandbox_id"),
            ),
            markers: None,
        },
        RemovalRead::Agents | RemovalRead::Workspaces => RemovalEvidence {
            parents: ("sandbox_id", "record.sandbox_id", None),
            markers: Some((
                "channel_reuse_cleanup_execution",
                "owned_workspace_cleanup_admission_v1",
            )),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalRefusal {
    Unavailable,
    Conflict,
}

/// Rule — A retained tombstone needs a migration first. A child under removal is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures removal_refusal_rule(read, found, refusal)))]
pub fn removal_refusal(read: RemovalRead, found: bool) -> Option<RemovalRefusal> {
    if !found {
        return None;
    }
    match read {
        RemovalRead::ReuseTombstones | RemovalRead::WorkspaceTombstones => {
            Some(RemovalRefusal::Unavailable)
        }
        RemovalRead::Agents | RemovalRead::Workspaces => Some(RemovalRefusal::Conflict),
    }
}

/// The store refusal that the driver's custom error carries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxedRefusal {
    Conflict,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefusal {
    Conflict,
    Unavailable,
}

/// Rule — Only a boxed conflict stays a conflict. Another refusal, and an error without one, is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures start_refusal_rule(boxed, refusal)))]
pub fn start_refusal(boxed: Option<BoxedRefusal>) -> StartRefusal {
    match boxed {
        Some(BoxedRefusal::Conflict) => StartRefusal::Conflict,
        Some(BoxedRefusal::Other) | None => StartRefusal::Unavailable,
    }
}

/// One result of the start, the body or the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupResult {
    StartFailed { transient: bool },
    BodyApplied,
    BodyRefused,
    BodyFailed { transient: bool },
    Committed,
    CommitAborted,
    CommitUnresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupNext {
    Commit,
    Complete,
    Retry,
    Refuse,
}

/// Rule — Only a transient failure with a known abort may run again.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures cleanup_next_rule(result, next)))]
pub fn cleanup_next(result: CleanupResult) -> CleanupNext {
    match result {
        CleanupResult::BodyApplied => CleanupNext::Commit,
        CleanupResult::Committed => CleanupNext::Complete,
        CleanupResult::CommitAborted => CleanupNext::Retry,
        CleanupResult::StartFailed { transient } | CleanupResult::BodyFailed { transient } => {
            if transient {
                CleanupNext::Retry
            } else {
                CleanupNext::Refuse
            }
        }
        CleanupResult::BodyRefused | CleanupResult::CommitUnresolved => CleanupNext::Refuse,
    }
}

/// Rule — Exactly a body that did not apply leaves an open transaction to abort.
#[cfg_attr(verus_keep_ghost, verus_spec(aborts => ensures cleanup_aborts_rule(result, aborts)))]
pub fn cleanup_aborts(result: CleanupResult) -> bool {
    matches!(
        result,
        CleanupResult::BodyRefused | CleanupResult::BodyFailed { .. }
    )
}
