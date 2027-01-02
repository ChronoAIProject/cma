verus! {

pub open spec fn cold_publication_receipt_result(
    kind: MajorOpKind, current_fence: u64, original_key: &str,
    reply_fence: u64, reply_key: &str, accepted: bool,
) -> bool {
    accepted <==> (kind is ProvisionSandbox
        && (reply_fence, reply_key@) == (current_fence, original_key@))
}

pub open spec fn cold_home_replay_result(
    marker: ColdHomeMarker, acknowledgement: ColdHomeAck, route: ColdHomeReplay,
) -> bool {
    &&& (route is Observe <==> (!(marker is Other) && acknowledgement is Absent))
    &&& (route is Decode <==> (!(marker is Other) && acknowledgement is Stored))
    &&& (route is VerifyOriginal <==> (marker is SingleSend && acknowledgement is Decoded))
    &&& (route is Accept <==> (marker is SingleSend
        && (acknowledgement matches ColdHomeAck::Qualified(exact) && exact)))
}

}
