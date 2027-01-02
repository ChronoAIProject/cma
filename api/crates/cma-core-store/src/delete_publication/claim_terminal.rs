//! Select the next terminal write step for a numbered Agent Delete.

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

use super::{
    PurgeAuthority, PurgeReceipt, PurgeRequest, delete_predecessor_matches, delete_purge_matches,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_terminal_spec.rs");

/// The writer authority seen by the original Agent fence read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DeleteTerminalFence {
    Current,
    StaleFence,
    Superseded,
}

/// Terminal observations in transaction order. The undispatched qualification
/// comes from the reservation and journal rule over the same snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteTerminalRead<'a> {
    BeforeSnapshot {
        kind: MajorOpKind,
        phase: OpExecPhase,
        at: Option<u64>,
        fence: Option<DeleteTerminalFence>,
    },
    Predecessor {
        revision: u64,
        expected_revision: u64,
        status: &'a str,
        has_turn: bool,
        has_stop: bool,
        agent: &'a str,
        worktree_agent: Option<&'a str>,
    },
    Purged {
        authority: PurgeAuthority<'a>,
        request: PurgeRequest<'a>,
        receipt: PurgeReceipt<'a>,
    },
    Undispatched {
        qualified: bool,
    },
    Offline {
        parent: SandboxStatus,
        has_runtime: bool,
    },
    GuardedRow {
        found: bool,
    },
}

/// The next effect, or the original first refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteTerminalAction {
    ReadFence,
    ReadSnapshot,
    PrepareGuard,
    EncodeFinality,
    BuildFrame,
    Conflict,
    Superseded,
    StaleFence,
}

/// Rule — Admit a terminal write only after the executing request, current
/// fence, exact predecessor, finality, and original write selector qualify.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures delete_terminal_read_result(read, action)))]
pub fn claimed_delete_terminal(read: DeleteTerminalRead<'_>) -> DeleteTerminalAction {
    use DeleteTerminalAction::*;

    match read {
        DeleteTerminalRead::BeforeSnapshot {
            kind,
            phase,
            at,
            fence,
        } => {
            if !matches!(kind, MajorOpKind::DeleteAgent)
                || !matches!(phase, OpExecPhase::Executing)
                || at.is_none()
            {
                return Conflict;
            }
            match fence {
                None => ReadFence,
                Some(DeleteTerminalFence::Current) => ReadSnapshot,
                Some(DeleteTerminalFence::StaleFence) => StaleFence,
                Some(DeleteTerminalFence::Superseded) => Superseded,
            }
        }
        DeleteTerminalRead::Predecessor {
            revision,
            expected_revision,
            status,
            has_turn,
            has_stop,
            agent,
            worktree_agent,
        } => {
            if delete_predecessor_matches(
                revision,
                expected_revision,
                status,
                has_turn,
                has_stop,
                agent,
                worktree_agent,
            ) {
                PrepareGuard
            } else {
                Superseded
            }
        }
        DeleteTerminalRead::Purged {
            authority,
            request,
            receipt,
        } => {
            if delete_purge_matches(authority, request, receipt) {
                EncodeFinality
            } else {
                Conflict
            }
        }
        DeleteTerminalRead::Undispatched { qualified } => {
            if qualified {
                EncodeFinality
            } else {
                Superseded
            }
        }
        DeleteTerminalRead::Offline {
            parent,
            has_runtime,
        } => {
            if matches!(parent, SandboxStatus::Paused) && !has_runtime {
                EncodeFinality
            } else {
                Superseded
            }
        }
        DeleteTerminalRead::GuardedRow { found } => {
            if found {
                BuildFrame
            } else {
                Superseded
            }
        }
    }
}
