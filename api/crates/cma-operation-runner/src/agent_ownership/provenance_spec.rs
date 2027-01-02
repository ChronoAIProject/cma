verus! {

pub closed spec fn heartbeat_mark_identity<Deadline>(mark: HeartbeatMark<Deadline>) -> (u64, Deadline) {
    (mark.episode, mark.until)
}

pub open spec fn validity_heartbeat_mark_result<Deadline>(
    original: Validity<Deadline>, episode: u64, next: Validity<Deadline>,
) -> bool {
    &&& (!(original is Live) ==> next == original)
    &&& (original matches Validity::Live { until, .. } ==>
        (next matches Validity::Live { until: retained, heartbeat_mark: Some(mark) }
            && retained == until && heartbeat_mark_identity(mark) == (episode, until)))
}

pub open spec fn validity_retry_expiry_result<Deadline>(
    original: Validity<Deadline>, generation: u64, delta: i128,
    result: Option<HeartbeatMark<Deadline>>,
) -> bool {
    &&& (result is Some <==> (original matches Validity::Expired { mark: Some(mark), .. }
        && heartbeat_mark_identity(mark).0 == generation && delta == 0))
    &&& (result is Some ==> (original matches Validity::Expired { mark, .. } && result == mark))
}

}
