//! Under which permission the worker writes, when it tries again, and which rows a scan returns.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeKind {
    Reconcile,
    Claim,
    Renew,
    Release,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkerSession {
    WithoutPermit,
    Admitted,
}

// Rule — A claim, its renewal and its release never write the member, so they run without its permit. Every other change, and every change without a member, asks for admission.
#[cfg_attr(verus_keep_ghost, verus_spec(opening => ensures worker_session_rule(kind, has_member, opening)))]
pub fn worker_session(kind: ChangeKind, has_member: bool) -> WorkerSession {
    let lease_only = match kind {
        ChangeKind::Claim | ChangeKind::Renew | ChangeKind::Release => true,
        ChangeKind::Reconcile | ChangeKind::Reject => false,
    };
    if lease_only && has_member {
        WorkerSession::WithoutPermit
    } else {
        WorkerSession::Admitted
    }
}

/// How one transaction of the worker ended without a confirmed commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkerEnd {
    /// The ledger refused the change before the commit.
    Refused {
        conflict: bool,
        reconciling: bool,
    },
    /// The driver stopped it before the commit.
    Driver {
        transient: bool,
    },
    /// MongoDB aborted the commit.
    CommitAborted,
    CommitFailed,
    /// The commit has no answer; `stored` reports whether its rows were read back.
    CommitUnknown {
        stored: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NextWorkerStep {
    /// Let other tasks run, then start a new transaction.
    AfterYield,
    AtOnce,
    /// Give the answer of this transaction.
    Answer,
    /// Pass the refusal of the ledger forward.
    Refuse,
    Unavailable,
}

// Rule — A new transaction starts only after a transient error, an aborted commit, or a conflict of a reconciliation. An unknown commit is answered only when its rows are stored, and it is never repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures worker_attempt_rule(end, next)))]
pub fn next_worker_step(end: WorkerEnd) -> NextWorkerStep {
    match end {
        WorkerEnd::Refused {
            conflict,
            reconciling,
        } => {
            if conflict && reconciling {
                NextWorkerStep::AfterYield
            } else {
                NextWorkerStep::Refuse
            }
        }
        WorkerEnd::Driver { transient } => {
            if transient {
                NextWorkerStep::AfterYield
            } else {
                NextWorkerStep::Unavailable
            }
        }
        WorkerEnd::CommitAborted => NextWorkerStep::AtOnce,
        WorkerEnd::CommitFailed => NextWorkerStep::Unavailable,
        WorkerEnd::CommitUnknown { stored } => {
            if stored {
                NextWorkerStep::Answer
            } else {
                NextWorkerStep::Unavailable
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadbackSource {
    Block,
    Receipt,
}

// Rule — A command that this transaction blocked is confirmed by its own block. Every other change is confirmed only by its log receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures readback_source_rule(has_command, blocked, source)))]
pub fn readback_source(has_command: bool, blocked: bool) -> ReadbackSource {
    if has_command && blocked {
        ReadbackSource::Block
    } else {
        ReadbackSource::Receipt
    }
}

// Rule — A scan stops when it has examined as many rows as the page may hold.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures full_scan_rule(examined, limit, full)))]
pub fn scan_is_full(examined: u16, limit: u16) -> bool {
    examined == limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowRead {
    Command,
    Damaged,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScannedRow {
    Return,
    Record,
    Refuse,
}

// Rule — A readable command is returned, unless its reported loss has no valid Stop receipt. That one and a damaged row are recorded, and every other refusal ends the scan.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures scanned_row_rule(read, valid_receipt, row)))]
pub fn scanned_row(read: RowRead, valid_receipt: Option<bool>) -> ScannedRow {
    match read {
        RowRead::Command => match valid_receipt {
            Some(false) => ScannedRow::Record,
            Some(true) | None => ScannedRow::Return,
        },
        RowRead::Damaged => ScannedRow::Record,
        RowRead::Refused => ScannedRow::Refuse,
    }
}

/// The ownership lease that a scan joined to one command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct JoinedLease<'a> {
    pub agent: &'a str,
    pub expires_at: i64,
}

// Rule — An owner is observed only when exactly one row was joined, for the Agent of the command, and only while its lease outlives the time of the scan. The rest of that lease is its lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(lifetime => ensures observed_lifetime_rule(joined, lease, agent, now, lifetime)))]
pub fn observed_lifetime(
    joined: usize,
    lease: Option<JoinedLease<'_>>,
    agent: &str,
    now: i64,
) -> Option<u64> {
    let lease = lease?;
    if joined != 1 || lease.agent != agent || lease.expires_at <= now {
        return None;
    }
    let lifetime = lease.expires_at.checked_sub(now)?;
    Some(lifetime as u64)
}
