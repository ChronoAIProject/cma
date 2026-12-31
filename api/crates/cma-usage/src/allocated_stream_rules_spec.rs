use crate::completeness_contract::digest_valid;

verus! {

pub open spec fn allocated_stream_progress_rule(
    progress: &StoredStreamProgress<'_>, result: bool,
) -> bool {
    let first = progress.first_revision;
    let last = progress.last_revision;
    let predecessor = progress.previous_digest;
    let position_matches = match progress.projected_revision {
        Some(revision) => first <= revision <= last && progress.sequence >= 2,
        None => true,
    };
    result <==> {
        &&& progress.created_at <= progress.tracking_started_at <= progress.capture_start <= progress.last_ended_at
        &&& 1000 * progress.last_ended_at as int <= i64::MAX
        &&& 0 < first <= last <= i64::MAX
        &&& progress.sequence <= i64::MAX
        &&& (progress.sequence == 0) == predecessor.is_none()
        &&& predecessor matches Some(value) ==> digest_valid(value@)
        &&& position_matches
    }
}

pub open spec fn allocated_stream_continuity_rule(
    stored: &AllocatedStreamEnd<'_>, incoming: &AllocatedStreamAppend<'_>, result: bool,
) -> bool {
    let stored_identity = (stored.owner@, stored.issuer@, stored.tracking_started_at);
    let incoming_identity = (incoming.owner@, incoming.issuer@, incoming.tracking_started_at);
    result <==> stored_identity == incoming_identity && stored.revision < incoming.revision
        && incoming.started_at >= stored.ended_at
}

pub open spec fn allocated_stream_initial_position_rule(
    original_complete: bool, revision: u64, position: &InitialAllocatedPosition,
) -> bool {
    &&& position.first_revision == revision
    &&& position.last_revision == position.first_revision
    &&& position.complete_lifecycle ==> original_complete && revision == 1
    &&& original_complete && revision == 1 ==> position.complete_lifecycle
    &&& position.sequence == 0
    &&& position.previous_digest.is_none()
    &&& position.projected_revision.is_none()
}

pub open spec fn allocated_stream_id_versions_rule(
    stream: Option<usize>, epoch: Option<usize>, result: bool,
) -> bool {
    result <==> (stream, epoch) == (Some(4), Some(4))
}

pub open spec fn allocated_record_payload_rule<T>(version: Option<i64>, record: Option<T>, result: Option<T>) -> bool {
    &&& result.is_some() <==> version == Some(1) && record.is_some()
    &&& result.is_some() ==> result == record
}

pub open spec fn allocated_resource_receipt_rule<T>(
    released: bool, receipt: Option<&T>, result: Option<&T>,
) -> bool {
    if released { result.is_none() } else { result == receipt }
}

}
