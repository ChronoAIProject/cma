//! Select custody and finality for the existing Agent Delete operation.

use super::phase_b_budget_ms;
use cma_sandbox_domain::{
    lease::{LeaseObservation, OpExecPhase},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delete_agent_rules_spec.rs");

/// The source of finality to try in the claim transaction before returning a worker claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteClaimPath {
    Offline,
    Undispatched,
    Receiver,
}

/// Rule — A Paused Sandbox with no runtime takes precedence over an empty effect journal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_claim_path_result(parent, runtime_present, undispatched, result),
))]
pub fn delete_claim_path(
    parent: SandboxStatus,
    runtime_present: bool,
    undispatched: bool,
) -> DeleteClaimPath {
    if matches!(parent, SandboxStatus::Paused) && !runtime_present {
        DeleteClaimPath::Offline
    } else if undispatched {
        DeleteClaimPath::Undispatched
    } else {
        DeleteClaimPath::Receiver
    }
}

/// Rule — Active Delete may still owe a purge after its numbered deadline. It only starts a
/// receiver attempt during its live custody window, and bounds that attempt by the window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_receiver_budget_result(now_ms, lease_until_ms, result),
))]
pub fn delete_receiver_budget_ms(now_ms: i64, lease_until_ms: i64) -> Option<u64> {
    phase_b_budget_ms(now_ms, lease_until_ms)
}

/// Placement and checkout named by the committed Delete claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteReceiverTarget<'a> {
    pub workspace: &'a str,
    pub checkout: &'a str,
    pub slot: &'a str,
    pub runtime: &'a str,
    pub boot: &'a str,
    pub generation: u64,
    pub home: &'a str,
}

/// Placement and checkout read by the worker before dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteReceiverObservation<'a> {
    pub workspace: &'a str,
    pub checkout: &'a str,
    pub slot: Option<&'a str>,
    pub runtime: Option<DeleteRuntimeObservation<'a>>,
    pub home: Option<&'a str>,
    pub parent: SandboxStatus,
}

/// The reported incarnation of the runtime binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteRuntimeObservation<'a> {
    pub id: &'a str,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
}

/// What the inspected parents allow the worker to do.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteReceiverAction {
    Superseded,
    AwaitingQuiescence,
    CheckCustody,
}

/// Rule — A changed checkout or retained runtime supersedes the claim before Sandbox status
/// can defer it. Only an exact Active placement proceeds to the custody clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_receiver_action_result(target, observation, result),
))]
pub fn delete_receiver_action(
    target: DeleteReceiverTarget<'_>,
    observation: DeleteReceiverObservation<'_>,
) -> DeleteReceiverAction {
    let Some(runtime) = observation.runtime else {
        return DeleteReceiverAction::Superseded;
    };
    if observation.workspace != target.workspace
        || observation.checkout != target.checkout
        || !matches!(observation.slot, Some(slot) if slot == target.slot)
        || runtime.id != target.runtime
        || !matches!(runtime.boot, Some(boot) if boot == target.boot)
        || runtime.generation != Some(target.generation)
        || !matches!(observation.home, Some(home) if home == target.home)
    {
        DeleteReceiverAction::Superseded
    } else if !matches!(observation.parent, SandboxStatus::Active) {
        DeleteReceiverAction::AwaitingQuiescence
    } else {
        DeleteReceiverAction::CheckCustody
    }
}

/// The claim transaction can renew a live incumbent only in Mongo.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteClaimStore {
    Memory,
    Mongo,
}

/// The custody update or refusal before touching the persisted lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteCustodyAction {
    Start { expires_ms: i64 },
    Renew,
    Reacquire,
    TakeOver,
    Hold,
    Invalid,
}

/// Rule — Claim an exact unclaimed Mongo admission, renew a live Mongo incumbent only,
/// and use a successor fence at and after expiry. Keep the memory store's due-only claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_claim_custody_result(store, incumbent, member, now_ms, duration_ms, result),
))]
pub fn delete_claim_custody(
    store: DeleteClaimStore,
    incumbent: &LeaseObservation<'_>,
    member: &str,
    now_ms: i64,
    duration_ms: i64,
) -> DeleteCustodyAction {
    use DeleteCustodyAction::*;

    if incumbent.owner == "unclaimed" {
        if matches!(store, DeleteClaimStore::Mongo)
            && (incumbent.until_ms != 0
                || incumbent.origin != incumbent.fence
                || !matches!(incumbent.phase, OpExecPhase::Executing))
        {
            return Invalid;
        }
        return match now_ms.checked_add(duration_ms) {
            Some(expires_ms) => Start { expires_ms },
            None => Invalid,
        };
    }
    if now_ms < incumbent.until_ms {
        if matches!(store, DeleteClaimStore::Mongo) && incumbent.owner == member {
            Renew
        } else {
            Hold
        }
    } else if incumbent.owner == member {
        Reacquire
    } else {
        TakeOver
    }
}

/// The receiver observation before the worker chooses whether it can publish.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeletePurgeReply<R, E> {
    Acknowledged(R),
    StaleFence,
    AccessRevoked,
    Failed(E),
    AttemptExpired,
}

/// The outcome of a bounded purge attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeletePurgeAction<R, E> {
    Settle(R),
    StaleFence,
    Superseded,
    Retry(E),
    AwaitingQuiescence,
}

/// Rule — Only the acknowledged purge can settle, and timeout leaves finality owing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_purge_action_result(reply, result)))]
pub fn delete_purge_action<R, E>(reply: DeletePurgeReply<R, E>) -> DeletePurgeAction<R, E> {
    match reply {
        DeletePurgeReply::Acknowledged(receipt) => DeletePurgeAction::Settle(receipt),
        DeletePurgeReply::StaleFence => DeletePurgeAction::StaleFence,
        DeletePurgeReply::AccessRevoked => DeletePurgeAction::Superseded,
        DeletePurgeReply::Failed(error) => DeletePurgeAction::Retry(error),
        DeletePurgeReply::AttemptExpired => DeletePurgeAction::AwaitingQuiescence,
    }
}

pub mod entry;
pub mod terminal;
