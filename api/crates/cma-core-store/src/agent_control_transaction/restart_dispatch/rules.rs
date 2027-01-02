//! Decide when a restarting Agent gets its Open, how the Open is recorded and what the commit proves.
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::{
    lease::{LeaseObservation, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};

use crate::{
    agent_restart_predecessor::rules::times_ordered, agent_worker_capacity::rules::CapacityEffect,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The last change of the Agent and the time of its dispatch, in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DispatchTimes {
    pub updated: Option<u64>,
    pub dispatched: Option<u64>,
}

/// The parents of a restarting Agent as the transaction reads them, and the revision of the Worktree
/// that the Restart came from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DispatchParents<'a, L, C> {
    pub sandbox: SandboxStatus,
    pub operation: Option<&'a L>,
    pub capture: Option<&'a C>,
    pub delivered: bool,
    pub workspace: WorkspaceStatus,
    pub worktree_revision: u64,
    pub source_revision: u64,
}

/// What the row needs before the Agent may open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchStep {
    Write,
    Repeat,
    Refuse,
}

/// What the caller does after the commit of a dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchEnd<E> {
    Recorded,
    Again,
    ReadBack(E),
    Failed(E),
}

// Rule — An Open is dispatched only by an executing Restart before the end of its lease and of its deadline, not before the last change of its Agent, on a free and active Sandbox with its credential, in a ready Workspace and from the Worktree that the Restart came from. The Open, its options, the retained runtime and the Agent must fit as well.
#[cfg_attr(verus_keep_ghost, verus_spec(permitted =>
    requires request.requires(()), options.requires(()), retained.requires(()), qualified.requires(()),
        crate::rules::answers_once(request),
        crate::rules::answers_once(options),
        crate::rules::answers_once(retained),
        crate::rules::answers_once(qualified),
    ensures restart_dispatch_permit_rule(lease, times, parents, request, options, retained, qualified, permitted),
))]
pub fn dispatch_permitted<
    L,
    C,
    F: FnOnce() -> bool,
    G: FnOnce() -> bool,
    H: FnOnce() -> bool,
    I: FnOnce() -> bool,
>(
    lease: &LeaseObservation<'_>,
    times: DispatchTimes,
    parents: &DispatchParents<'_, L, C>,
    request: F,
    options: G,
    retained: H,
    qualified: I,
) -> bool {
    let before_end = match times.dispatched {
        Some(at) => {
            let at = at as i128 * 1_000;
            at < lease.until_ms as i128 && at < lease.deadline_ms as i128
        }
        None => false,
    };
    let running = matches!(lease.phase, OpExecPhase::Executing)
        && before_end
        && times_ordered(times.updated, times.dispatched);
    let ready = matches!(parents.sandbox, SandboxStatus::Active)
        && parents.operation.is_none()
        && parents.capture.is_none()
        && parents.delivered
        && matches!(parents.workspace, WorkspaceStatus::Ready)
        && parents.worktree_revision == parents.source_revision;
    running && ready && request() && options() && retained() && qualified()
}

// Rule — An Open is recorded once. The same Open is used again, and another one is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        recorded matches Some(recorded) ==> crate::rules::single_answer(equal, (recorded, requested)),
    ensures restart_dispatch_step_rule(recorded, requested, equal, step),
))]
pub fn dispatch_step<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    recorded: Option<&'a T>,
    requested: &'a T,
    equal: F,
) -> DispatchStep {
    match recorded {
        None => DispatchStep::Write,
        Some(recorded) => {
            if equal(recorded, requested) {
                DispatchStep::Repeat
            } else {
                DispatchStep::Refuse
            }
        }
    }
}

// Rule — A commit without an answer is read back only after a write. Without a write the dispatch runs again.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures restart_dispatch_end_rule(written, resolution, end)))]
pub fn dispatch_end<E>(written: bool, resolution: CommitResolution<E>) -> DispatchEnd<E> {
    match resolution {
        CommitResolution::Committed => DispatchEnd::Recorded,
        CommitResolution::Retry(_) => DispatchEnd::Again,
        CommitResolution::Unknown(error) => {
            if written {
                DispatchEnd::ReadBack(error)
            } else {
                DispatchEnd::Again
            }
        }
        CommitResolution::Failed(error) => DispatchEnd::Failed(error),
    }
}

// Rule — A write into a segmented log is proved only by its publication. A legacy write has none.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures restart_dispatch_publication_rule(found, proved)))]
pub fn publication_proved(found: Option<bool>) -> bool {
    match found {
        Some(found) => found,
        None => true,
    }
}

// Rule — Only an Open and a Close are effects on a process. What an Agent adds or removes on disk is not.
#[cfg_attr(verus_keep_ghost, verus_spec(process => ensures restart_process_effect_rule(effect, process)))]
pub fn process_effect(effect: CapacityEffect) -> bool {
    matches!(
        effect,
        CapacityEffect::OpenConversation | CapacityEffect::CloseProcess
    )
}

/// The places of the receipts that the Agent keeps when its Open is recorded.
// Rule — Every receipt of another effect stays, once and in its order. Every receipt of an earlier process effect goes.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    ensures restart_kept_receipts_rule(effects@, effects@.len() as int, kept@),
))]
pub fn kept_receipts(effects: &[CapacityEffect]) -> Vec<usize> {
    let mut kept = Vec::new();
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant at <= effects.len(),
            restart_kept_receipts_rule(effects@, at as int, kept@),
        decreases effects.len() - at,
    ))]
    while at < effects.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost earlier = kept@; }
        if !process_effect(effects[at]) {
            kept.push(at);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |row: int| 0 <= row < at + 1 && restart_process_effect_rule(#[trigger] effects@[row], false)
                && (row == at as int || keeps_receipt(earlier, row)) implies keeps_receipt(kept@, row) by {
                if row == at as int {
                    assert(kept@[kept@.len() - 1] as int == row);
                } else {
                    let place = choose |place: int| 0 <= place < earlier.len()
                        && #[trigger] earlier[place] as int == row;
                    assert(kept@[place] == earlier[place]);
                }
            };
        }
        at += 1;
    }
    kept
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DispatchGuard<'a> {
    pub agent: &'a str,
    pub status: &'static str,
    pub position: Option<(i64, i64)>,
    pub absent: Option<[&'static str; 3]>,
}

// Rule — A dispatch names its restarting Agent, with an exact position and all three exclusions for the first Open.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures restart_dispatch_guard_rule(agent, first, &guard)))]
pub fn dispatch_guard(agent: &str, first: Option<(i64, i64)>) -> DispatchGuard<'_> {
    let absent = if first.is_some() {
        Some([
            "channel_reuse_cleanup_execution",
            "channel_history_seal",
            "control_restart_dispatch_v1",
        ])
    } else {
        None
    };
    DispatchGuard {
        agent,
        status: "restarting",
        position: first,
        absent,
    }
}
