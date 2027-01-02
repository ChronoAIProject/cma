use cma_operation_runner::agent_ownership::{
    heartbeat_receipt::{legacy_heartbeat_reply, LegacyHeartbeatReply},
    HeartbeatError, OwnershipError,
};

#[test]
fn legacy_heartbeat_preserves_timers_errors_and_samples() {
    let unavailable = OwnershipError::Unavailable("reply missing".into());
    let invalid = OwnershipError::Invalid("bad renewal".into());
    for (receipt, expected) in [
        (None, LegacyHeartbeatReply::TimedOut),
        (
            Some(Err(HeartbeatError::Deadline)),
            LegacyHeartbeatReply::TimedOut,
        ),
        (
            Some(Err(HeartbeatError::Store(unavailable.clone()))),
            LegacyHeartbeatReply::Unavailable(unavailable),
        ),
        (
            Some(Err(HeartbeatError::Store(invalid.clone()))),
            LegacyHeartbeatReply::Refused(invalid),
        ),
        (
            Some(Err(HeartbeatError::Store(OwnershipError::Stale))),
            LegacyHeartbeatReply::Refused(OwnershipError::Stale),
        ),
        (
            Some(Err(HeartbeatError::Store(
                OwnershipError::IncompatibleProtocol,
            ))),
            LegacyHeartbeatReply::Refused(OwnershipError::IncompatibleProtocol),
        ),
        (
            Some(Ok((7u64, 19u64))),
            LegacyHeartbeatReply::Confirmed((7, 19)),
        ),
    ] {
        assert_eq!(legacy_heartbeat_reply(receipt), expected);
    }
}
