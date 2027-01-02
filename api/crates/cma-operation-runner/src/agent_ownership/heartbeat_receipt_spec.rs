verus! {

pub open spec fn legacy_heartbeat_reply_result<Sample>(
    receipt: Option<Result<Sample, HeartbeatError>>,
    result: LegacyHeartbeatReply<Sample>,
) -> bool {
    &&& (result is Confirmed <==> (receipt matches Some(Ok(_))))
    &&& (result matches LegacyHeartbeatReply::Confirmed(sample) ==> receipt == Some(Ok(sample)))
    &&& (result is TimedOut <==> receipt is None || receipt == Some(Err(HeartbeatError::Deadline)))
    &&& (result is Unavailable <==>
        (receipt matches Some(Err(HeartbeatError::Store(OwnershipError::Unavailable(_))))))
    &&& (result matches LegacyHeartbeatReply::Unavailable(error) ==>
        receipt == Some(Err(HeartbeatError::Store(error))))
    &&& (result matches LegacyHeartbeatReply::Refused(error) ==>
        receipt == Some(Err(HeartbeatError::Store(error))))
}

}
