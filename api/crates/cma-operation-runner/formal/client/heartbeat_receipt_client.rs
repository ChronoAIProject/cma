use cma_operation_runner::agent_ownership::{
    heartbeat_receipt::{legacy_heartbeat_reply, LegacyHeartbeatReply},
    HeartbeatError,
};
use cma_sandbox_domain::ownership::OwnershipError;
use vstd::prelude::*;

verus! {

pub fn check_legacy_heartbeat_reply(error: OwnershipError, sample: u8)
    requires error is Unavailable,
{
    let ghost expected = error;
    let unavailable = legacy_heartbeat_reply::<u8>(Some(Err(HeartbeatError::Store(error))));
    assert(unavailable == LegacyHeartbeatReply::Unavailable(expected)); // checks legacy_heartbeat_reply_result with check_legacy_heartbeat_reply in heartbeat_receipt::legacy_heartbeat_preserves_timers_errors_and_samples
    let timed_out = legacy_heartbeat_reply::<u8>(None);
    let deadline = legacy_heartbeat_reply::<u8>(Some(Err(HeartbeatError::Deadline)));
    assert(timed_out is TimedOut && deadline is TimedOut);
    let stale = legacy_heartbeat_reply::<u8>(Some(Err(HeartbeatError::Store(OwnershipError::Stale))));
    assert(stale == LegacyHeartbeatReply::Refused(OwnershipError::Stale));
    let fresh = legacy_heartbeat_reply(Some(Ok(sample)));
    assert(fresh == LegacyHeartbeatReply::Confirmed(sample));
}

}
