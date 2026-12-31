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

#[verifier::prophetic]
pub open spec fn allocated_stream_envelope_rule<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    stored: &'a T, canonical: &'a T, compare: F, equal: bool,
) -> bool {
    compare.ensures((stored, canonical), equal)
}

pub open spec fn allocated_digest_digit(digest: Seq<u8>, index: int) -> u8 {
    let byte = digest[index / 2];
    let nibble = if index % 2 == 0 { byte / 16 } else { byte % 16 };
    crate::measured_record_rules::measured_hex_nibble(nibble as u8)
}

pub open spec fn allocated_digest_hex_rule(digest: Seq<u8>, encoded: Seq<u8>) -> bool {
    encoded.len() == 64
        && forall |i: int| 0 <= i < 64 ==> #[trigger] encoded[i] == allocated_digest_digit(digest, i)
}

pub open spec fn allocated_resource_receipt_rule<T>(
    released: bool, receipt: Option<&T>, result: Option<&T>,
) -> bool {
    if released { result.is_none() } else { result == receipt }
}

}
