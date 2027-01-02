//! How the end of a failed startup is published, and what a later read accepts as that end.
use cma_sandbox_domain::status::WorktreeStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A startup can fail only while its Worktree is still being created.
#[cfg_attr(verus_keep_ghost, verus_spec(may_fail =>
    ensures startup_worktree_rule(status, may_fail),
))]
pub fn worktree_may_fail(status: WorktreeStatus) -> bool {
    matches!(status, WorktreeStatus::Creating)
}

/// The first message keeps the binding of its claim. An Agent without one must not gain one.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires held matches Some(stored) ==> claimed matches Some(named) ==> crate::rules::answers_one_result_for(same, stored, named),
    ensures startup_message_binding_rule(held, claimed, same, kept),
))]
pub fn binding_kept<B>(
    held: Option<&B>,
    claimed: Option<&B>,
    same: impl FnOnce(&B, &B) -> bool,
) -> bool {
    match (held, claimed) {
        (None, None) => true,
        (Some(held), Some(claimed)) => same(held, claimed),
        _ => false,
    }
}

/// The write that carries one change of a starting Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartingWrite {
    /// The log has segments. Its writer publishes the change.
    Segments,
    /// The log has none and gets no row. Its proof moves on to the new revision.
    Revision,
    /// The log has none. Its rows and its proof are written with the Agent.
    Rows,
}

#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    ensures startup_write_rule(segmented, rows, write),
))]
pub fn starting_write(segmented: bool, rows: usize) -> StartingWrite {
    if segmented {
        StartingWrite::Segments
    } else if rows == 0 {
        StartingWrite::Revision
    } else {
        StartingWrite::Rows
    }
}

/// The digest of the Open request as a finished reservation stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredDigest<'a> {
    Absent,
    /// The startup ended before its Open request was stored.
    Null,
    Text(&'a [u8]),
    Other,
}

/// A finished reservation always records its Open request, or that there was none.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded =>
    ensures startup_digest_rule(stored, recorded),
))]
pub fn digest_recorded(stored: StoredDigest<'_>) -> bool {
    let digest = match stored {
        StoredDigest::Null => return true,
        StoredDigest::Text(digest) => digest,
        StoredDigest::Absent | StoredDigest::Other => return false,
    };
    if digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= digest.len(), digest.len() == 64,
        stored matches StoredDigest::Text(text) && text@ == digest@,
        forall |i: int| 0 <= i < index ==> hexadecimal(#[trigger] digest@[i]),
        decreases digest.len() - index
    ))]
    while index < digest.len() {
        let byte = digest[index];
        if !byte.is_ascii_hexdigit() {
            return false;
        }
        index += 1;
    }
    true
}

/// The startup fields that the row of a failed Agent still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupRemains {
    pub open_request: bool,
    pub open_receiver: bool,
    pub skills: bool,
    pub skill_refusal: bool,
    pub checkout_refusal: bool,
}

/// The end belongs to this reservation, and the same write removed every field of the startup.
#[cfg_attr(verus_keep_ghost, verus_spec(ended =>
    requires crate::rules::answers_one_result_for(same, recorded, reservation),
    ensures startup_ended_rule(recorded, reservation, remains, same, ended),
))]
pub fn startup_ended<D>(
    recorded: &D,
    reservation: &D,
    remains: StartupRemains,
    same: impl FnOnce(&D, &D) -> bool,
) -> bool {
    !(remains.open_request
        || remains.open_receiver
        || remains.skills
        || remains.skill_refusal
        || remains.checkout_refusal)
        && same(recorded, reservation)
}

/// Skills recorded by the startup complete a claim without skills and may not change claimed ones.
#[cfg_attr(verus_keep_ghost, verus_spec(fit =>
    requires claimed matches Some(named) ==> crate::rules::answers_one_result_for(same, named, recorded),
    ensures startup_skills_rule(claimed, recorded, same, fit),
))]
pub fn recorded_skills_fit<S>(
    claimed: Option<&S>,
    recorded: &S,
    same: impl FnOnce(&S, &S) -> bool,
) -> bool {
    match claimed {
        None => true,
        Some(claimed) => same(claimed, recorded),
    }
}

/// A stored row is the one that the end of this startup wrote.
#[cfg_attr(verus_keep_ghost, verus_spec(written =>
    requires stored matches Some(row) ==> crate::rules::answers_one_result_for(same, row, expected),
    ensures startup_written_rule(stored, expected, same, written),
))]
pub fn row_written<T>(stored: Option<&T>, expected: &T, same: impl FnOnce(&T, &T) -> bool) -> bool {
    match stored {
        Some(stored) => same(stored, expected),
        None => false,
    }
}

/// The receipt is complete only with the settled operation that it names itself.
#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    requires crate::rules::answers_one_result_for(same_receipt, receipt.0, receipt.1),
        operation.0 matches Some(stored) ==> operation.1 matches Some(named)
            ==> crate::rules::answers_one_result_for(same_operation, stored, named),
    ensures startup_end_receipt_rule(receipt, operation, same_receipt, same_operation, fits),
))]
pub fn receipt_fits<D, B>(
    receipt: (&D, &D),
    operation: (Option<&B>, Option<&B>),
    same_receipt: impl FnOnce(&D, &D) -> bool,
    same_operation: impl FnOnce(&B, &B) -> bool,
) -> bool {
    match operation {
        (Some(stored), Some(named)) => {
            same_receipt(receipt.0, receipt.1) && same_operation(stored, named)
        }
        _ => false,
    }
}
