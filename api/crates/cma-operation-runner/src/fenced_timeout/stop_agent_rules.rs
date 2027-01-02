//! Stop execution under the current worker lease.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_agent_rules_spec.rs");

/// A custody loss wins a simultaneous reply in the worker's biased select.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StopDispatch<R, F> {
    CustodyLost,
    Reply(StopReply<R, F>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StopReply<R, F> {
    Accepted(R),
    StaleFence,
    AccessRevoked,
    Failed(F),
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StopAction<L, R, F, E> {
    Validate { lease: L, reply: R },
    Retry { lease: L, error: F },
    RefuseCustody(E),
    StaleFence,
    Superseded,
    AwaitingQuiescence,
}

// Rule — Only a returned reply permits a fresh custody read, including a timeout or refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_reply_result(dispatch, result)))]
pub fn stop_reply<R, F>(dispatch: StopDispatch<R, F>) -> Option<StopReply<R, F>> {
    match dispatch {
        StopDispatch::CustodyLost => None,
        StopDispatch::Reply(reply) => Some(reply),
    }
}

// Rule — Custody failure takes precedence over every returned reply. Preserve the exact lease and evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures stop_action_result(custody, reply, action)))]
pub fn stop_action<L, R, F, E>(
    custody: Result<L, E>,
    reply: StopReply<R, F>,
) -> StopAction<L, R, F, E> {
    let lease = match custody {
        Ok(lease) => lease,
        Err(error) => return StopAction::RefuseCustody(error),
    };
    match reply {
        StopReply::Accepted(reply) => StopAction::Validate { lease, reply },
        StopReply::Failed(error) => StopAction::Retry { lease, error },
        StopReply::StaleFence => StopAction::StaleFence,
        StopReply::AccessRevoked => StopAction::Superseded,
        StopReply::TimedOut => StopAction::AwaitingQuiescence,
    }
}

// Rule — An execution with a custody watch before the deadline uses its hard budget. Reconciliation uses the renewed lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stop_wait_result(watching, now_ms, deadline_ms, lease_until_ms, result)
))]
pub fn stop_wait_ms(
    watching: bool,
    now_ms: i64,
    deadline_ms: i64,
    lease_until_ms: i64,
) -> Option<u64> {
    let end = if watching && now_ms < deadline_ms {
        deadline_ms
    } else {
        lease_until_ms
    };
    let remaining = i128::from(end) - i128::from(now_ms);
    if remaining > i128::from(i64::MAX) {
        Some(i64::MAX as u64)
    } else if remaining > 0 {
        Some(remaining as u64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StopContinuation<L, Receipt, E> {
    Settle { lease: L, receipt: Receipt },
    Refuse(E),
    AwaitingQuiescence,
}

// Rule — Only a validated receipt authorizes settlement under the exact confirmed lease.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures stop_validation_result(lease, receipt, plan)))]
pub fn stop_validation<L, Receipt, E>(
    lease: L,
    receipt: Result<Receipt, E>,
) -> StopContinuation<L, Receipt, E> {
    match receipt {
        Ok(receipt) => StopContinuation::Settle { lease, receipt },
        Err(error) => StopContinuation::Refuse(error),
    }
}
