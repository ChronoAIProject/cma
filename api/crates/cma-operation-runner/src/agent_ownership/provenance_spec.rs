verus! {

pub open spec fn validity_heartbeat_mark_result<Deadline>(
    original: Validity<Deadline>, episode: u64, next: Validity<Deadline>,
) -> bool {
    &&& (!(original is Live) ==> next == original)
    &&& (original matches Validity::Live { until, .. } ==>
        next matches Validity::Live { until: retained, heartbeat_mark: Some(mark) }
            && (retained, mark.until, mark.episode) == (until, until, episode))
}

pub open spec fn validity_retry_expiry_result<Deadline>(
    original: Validity<Deadline>, generation: u64, delta: i128,
    result: Option<HeartbeatMark<Deadline>>,
) -> bool {
    &&& (result is Some <==> (original matches Validity::Expired { mark: Some(mark), .. }
        && mark.episode == generation && delta == 0))
    &&& (result is Some ==> original matches Validity::Expired { mark, .. } && result == mark)
}

}
