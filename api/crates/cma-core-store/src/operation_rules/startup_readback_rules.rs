//! Select the remaining evidence required for replaying a Startup Ready receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReadbackStep<'a, Command> {
    ReadReceipt,
    ReadParents,
    ReadPublication,
    ReadWorktree,
    ReadFirstCommand,
    CheckRelease(&'a Command),
    ReadEvent,
    PrepareLogRead,
    ReadSegmentedLog,
    ReadLegacyFirst,
    ReadLegacySecond,
    Replayed,
    Superseded,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReceiptRead {
    Absent,
    ForeignClaim,
    ExactClaim,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyLogRead {
    Legacy,
    Exact,
    Different,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReadFence {
    Current,
    Stale,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReconcileStep<'a, Row> {
    CheckFence,
    ReadRow,
    ReadReceipt(&'a Row),
    StaleFence,
    Superseded,
    Unresolved,
}

// Rule — Reconciliation reads the receipt only after the current fence and the exact Agent row are present.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_reconcile_rule(fence, row, step)))]
pub fn startup_ready_reconcile_step<Row>(
    fence: Option<ReadyReadFence>,
    row: Option<Option<&Row>>,
) -> ReadyReconcileStep<'_, Row> {
    match fence {
        None => ReadyReconcileStep::CheckFence,
        Some(ReadyReadFence::Stale) => ReadyReconcileStep::StaleFence,
        Some(ReadyReadFence::Superseded) => ReadyReconcileStep::Superseded,
        Some(ReadyReadFence::Current) => match row {
            None => ReadyReconcileStep::ReadRow,
            Some(None) => ReadyReconcileStep::Unresolved,
            Some(Some(row)) => ReadyReconcileStep::ReadReceipt(row),
        },
    }
}

/// Keep a missing receipt field distinct from a present value of the wrong type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyLogHead {
    Missing,
    Invalid,
    Recorded(i64),
}

// Rule — Legacy receipts name the claim head by omission. A new receipt must name both the exact claim head and a source head at least as high.
#[cfg_attr(verus_keep_ghost, verus_spec(head => ensures startup_ready_log_head_rule(claim, recorded_claim, source, head)))]
pub fn startup_ready_log_head(
    claim: u64,
    recorded_claim: ReadyLogHead,
    source: ReadyLogHead,
) -> Option<u64> {
    match (recorded_claim, source) {
        (ReadyLogHead::Missing, ReadyLogHead::Missing) => Some(claim),
        (ReadyLogHead::Recorded(recorded), ReadyLogHead::Recorded(source))
            if recorded >= 0 && recorded as u64 == claim && source >= recorded =>
        {
            Some(source as u64)
        }
        _ => None,
    }
}

/// Each optional observation is missing until its existing reader completes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyReadback<'a, Command> {
    pub receipt: Option<ReadyReceiptRead>,
    pub parents: Option<bool>,
    pub publication: Option<bool>,
    pub worktree: Option<bool>,
    pub first_command: Option<bool>,
    pub expected_command: Option<&'a Command>,
    pub release: Option<bool>,
    pub event: Option<bool>,
    pub log_authority: Option<bool>,
    pub segmented_log: Option<ReadyLogRead>,
    pub legacy_first: Option<bool>,
    pub legacy_second: Option<bool>,
}

// Rule — A foreign claim supersedes. A missing receipt or any failed evidence leaves publication unresolved. Replay requires the exact parent and Worktree, held command and release, single event and both log entries, in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_readback_rule(facts, step)))]
pub fn startup_ready_readback_step<'a, Command>(
    facts: &ReadyReadback<'a, Command>,
) -> ReadyReadbackStep<'a, Command> {
    match facts.receipt {
        None => return ReadyReadbackStep::ReadReceipt,
        Some(ReadyReceiptRead::Absent) => return ReadyReadbackStep::Unresolved,
        Some(ReadyReceiptRead::ForeignClaim) => return ReadyReadbackStep::Superseded,
        Some(ReadyReceiptRead::ExactClaim) => {}
    }
    match facts.parents {
        None => return ReadyReadbackStep::ReadParents,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.publication {
        None => return ReadyReadbackStep::ReadPublication,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.worktree {
        None => return ReadyReadbackStep::ReadWorktree,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.first_command {
        None => return ReadyReadbackStep::ReadFirstCommand,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    if let Some(command) = facts.expected_command {
        match facts.release {
            None => return ReadyReadbackStep::CheckRelease(command),
            Some(false) => return ReadyReadbackStep::Unresolved,
            Some(true) => {}
        }
    }
    match facts.event {
        None => return ReadyReadbackStep::ReadEvent,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.log_authority {
        None => return ReadyReadbackStep::PrepareLogRead,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.segmented_log {
        None => return ReadyReadbackStep::ReadSegmentedLog,
        Some(ReadyLogRead::Exact) => return ReadyReadbackStep::Replayed,
        Some(ReadyLogRead::Different) => return ReadyReadbackStep::Unresolved,
        Some(ReadyLogRead::Legacy) => {}
    }
    match facts.legacy_first {
        None => return ReadyReadbackStep::ReadLegacyFirst,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.legacy_second {
        None => ReadyReadbackStep::ReadLegacySecond,
        Some(false) => ReadyReadbackStep::Unresolved,
        Some(true) => ReadyReadbackStep::Replayed,
    }
}
