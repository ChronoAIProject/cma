//! Pure decisions of the quarantine of one retained Sandbox row.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the row of the cursor shows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FirstLook<S> {
    Held,
    Healthy(S),
    Damaged,
}

/// Rule — A marked row is passed over, also when it can be read. Every other readable row is served, and only an unreadable one is damaged.
#[cfg_attr(verus_keep_ghost, verus_spec(look => ensures first_look_rule(marked, sandbox, look)))]
pub fn first_look<S>(marked: bool, sandbox: Option<S>) -> FirstLook<S> {
    if marked {
        return FirstLook::Held;
    }
    match sandbox {
        Some(sandbox) => FirstLook::Healthy(sandbox),
        None => FirstLook::Damaged,
    }
}

/// The unmarked row as the transaction reads it. `known` means that this reader knows its envelope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CurrentRow<S> {
    pub known: bool,
    pub healthy: Option<S>,
    pub claimed: bool,
}

/// Why a row stays without a new mark.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Kept<S> {
    Gone,
    Unknown,
    Healthy(S),
    Claimed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Checked<S> {
    Kept(Kept<S>),
    Damaged,
}

/// Rule — A row is damaged only when it exists without a mark, has a known envelope, cannot be read and has no claim of an account erasure. An unknown envelope is judged first, and a repaired row is served also under a claim.
#[cfg_attr(verus_keep_ghost, verus_spec(checked => ensures recheck_rule(row, checked)))]
pub fn recheck<S>(row: Option<CurrentRow<S>>) -> Checked<S> {
    let row = match row {
        None => return Checked::Kept(Kept::Gone),
        Some(row) => row,
    };
    if !row.known {
        return Checked::Kept(Kept::Unknown);
    }
    if let Some(sandbox) = row.healthy {
        return Checked::Kept(Kept::Healthy(sandbox));
    }
    if row.claimed {
        return Checked::Kept(Kept::Claimed);
    }
    Checked::Damaged
}

/// Rule — Only a write that matched exactly one row is committed.
#[cfg_attr(verus_keep_ghost, verus_spec(commit => ensures marks_one_row_rule(matched, commit)))]
pub fn marks_one_row(matched: u64) -> bool {
    matched == 1
}

/// The command before the commit that failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuarantineStage {
    Session,
    Begin,
    Recheck,
    Write,
}

/// How one attempt ended. `Unmatched` means that the row changed before the write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QuarantineEnd<S, E> {
    Kept(Kept<S>),
    Unmatched,
    Failed {
        stage: QuarantineStage,
        transient: bool,
        error: E,
    },
    Sent(CommitResolution<E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum QuarantineStep<S, E> {
    Kept(Kept<S>),
    Marked,
    Again,
    Refused {
        text: &'static str,
        can_be_stored: bool,
        error: E,
    },
}

/// Rule — Only a confirmed commit reports the mark. A changed row, a transient failure and a commit without a known result try again. A session that cannot start is refused at once. Every refusal keeps its error, names its command, and tells for the write and the commit that the mark can be stored.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures quarantine_step_rule(end, step)))]
pub fn quarantine_step<S, E>(end: QuarantineEnd<S, E>) -> QuarantineStep<S, E> {
    let (stage, transient, error) = match end {
        QuarantineEnd::Kept(kept) => return QuarantineStep::Kept(kept),
        QuarantineEnd::Unmatched => return QuarantineStep::Again,
        QuarantineEnd::Sent(CommitResolution::Committed) => return QuarantineStep::Marked,
        QuarantineEnd::Sent(CommitResolution::Retry(_) | CommitResolution::Unknown(_)) => {
            return QuarantineStep::Again
        }
        QuarantineEnd::Sent(CommitResolution::Failed(error)) => {
            return QuarantineStep::Refused {
                text: "cannot commit retained Sandbox quarantine",
                can_be_stored: true,
                error,
            }
        }
        QuarantineEnd::Failed {
            stage,
            transient,
            error,
        } => (stage, transient, error),
    };
    let (text, repeats, can_be_stored) = match stage {
        QuarantineStage::Session => (
            "cannot start retained Sandbox quarantine session",
            false,
            false,
        ),
        QuarantineStage::Begin => (
            "cannot start retained Sandbox quarantine transaction",
            true,
            false,
        ),
        QuarantineStage::Recheck => (
            "cannot recheck retained Sandbox before quarantine",
            true,
            false,
        ),
        QuarantineStage::Write => ("cannot quarantine retained Sandbox", true, true),
    };
    if transient && repeats {
        return QuarantineStep::Again;
    }
    QuarantineStep::Refused {
        text,
        can_be_stored,
        error,
    }
}
