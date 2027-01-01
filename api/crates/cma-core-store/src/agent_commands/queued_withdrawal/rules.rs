//! What follows a transaction that withdrew a queued message.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How one transaction of a withdrawal ended without a confirmed commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WithdrawalEnd {
    /// The driver stopped it before the commit.
    Driver {
        transient: bool,
        duplicate: bool,
    },
    /// MongoDB aborted the commit.
    CommitAborted,
    CommitFailed,
    /// The commit has no answer; `stored` reports whether its receipt was read back.
    CommitUnknown {
        stored: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NextWithdrawal {
    /// Let other tasks run, then start a new transaction.
    AfterYield,
    AtOnce,
    /// Give the answer of this transaction.
    Answer,
    Unavailable,
}

// Rule — A new transaction starts only after a transient error, a taken key or an aborted commit. An unknown commit is answered only when its receipt is stored, and it is never repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures withdrawal_attempt_rule(end, next)))]
pub fn next_withdrawal(end: WithdrawalEnd) -> NextWithdrawal {
    match end {
        WithdrawalEnd::Driver {
            transient,
            duplicate,
        } => {
            if transient || duplicate {
                NextWithdrawal::AfterYield
            } else {
                NextWithdrawal::Unavailable
            }
        }
        WithdrawalEnd::CommitAborted => NextWithdrawal::AtOnce,
        WithdrawalEnd::CommitFailed => NextWithdrawal::Unavailable,
        WithdrawalEnd::CommitUnknown { stored } => {
            if stored {
                NextWithdrawal::Answer
            } else {
                NextWithdrawal::Unavailable
            }
        }
    }
}
