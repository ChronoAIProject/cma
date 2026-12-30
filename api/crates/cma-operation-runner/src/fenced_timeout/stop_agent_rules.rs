#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_agent_rules_spec.rs");

/// The exact timed Stop provider result, with the two existing terminal refusal tags.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StopReply<Reply, Retry> {
    Accepted(Reply),
    StaleFence,
    AccessRevoked,
    Failed(Retry),
    TimedOut,
}

/// The permitted action after observing current custody and the timed reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StopAction<Lease, Reply, Retry, Error> {
    Settle { lease: Lease, reply: Reply },
    Retry { lease: Lease, error: Retry },
    RefuseCustody(Error),
    StaleFence,
    Superseded,
    AwaitingQuiescence,
}

/// Rule — Confirm current custody before a Stop reply can settle, retry or produce its refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures stop_action_result(custody, reply, action)))]
pub fn stop_action<Lease, Reply, Retry, Error>(
    custody: Result<Lease, Error>,
    reply: StopReply<Reply, Retry>,
) -> StopAction<Lease, Reply, Retry, Error> {
    let lease = match custody {
        Ok(lease) => lease,
        Err(error) => return StopAction::RefuseCustody(error),
    };
    match reply {
        StopReply::Accepted(reply) => StopAction::Settle { lease, reply },
        StopReply::StaleFence => StopAction::StaleFence,
        StopReply::AccessRevoked => StopAction::Superseded,
        StopReply::Failed(error) => StopAction::Retry { lease, error },
        StopReply::TimedOut => StopAction::AwaitingQuiescence,
    }
}

/// Whether the biased provider select observed a custody loss or the timed reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StopDispatch<Reply, Retry> {
    CustodyLost,
    Reply(StopReply<Reply, Retry>),
}

/// Rule — The post-effect custody read is allowed only after a completed dispatch, and retains its exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_reply_result(observed, result)))]
pub fn stop_reply<Reply, Retry>(
    observed: StopDispatch<Reply, Retry>,
) -> Option<StopReply<Reply, Retry>> {
    match observed {
        StopDispatch::CustodyLost => None,
        StopDispatch::Reply(reply) => Some(reply),
    }
}
