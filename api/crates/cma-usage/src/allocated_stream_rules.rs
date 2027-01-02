use crate::completeness_contract::digest;
use crate::measured_record_rules::hex_nibble;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_stream_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredStreamProgress<'a> {
    pub created_at: u64,
    pub tracking_started_at: u64,
    pub capture_start: u64,
    pub last_ended_at: u64,
    pub first_revision: u64,
    pub last_revision: u64,
    pub sequence: u64,
    pub previous_digest: Option<&'a str>,
    pub projected_revision: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocatedStreamEnd<'a> {
    pub owner: &'a str,
    pub issuer: &'a str,
    pub tracking_started_at: u64,
    pub revision: u64,
    pub ended_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocatedStreamAppend<'a> {
    pub owner: &'a str,
    pub issuer: &'a str,
    pub tracking_started_at: u64,
    pub revision: u64,
    pub started_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialAllocatedPosition {
    pub first_revision: u64,
    pub last_revision: u64,
    pub complete_lifecycle: bool,
    pub sequence: u64,
    pub previous_digest: Option<String>,
    pub projected_revision: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_stream_progress_rule(progress, result),
))]
pub fn allocated_stream_progress(progress: &StoredStreamProgress<'_>) -> bool {
    if progress.created_at > progress.tracking_started_at
        || progress.tracking_started_at > progress.capture_start
        || progress.capture_start > progress.last_ended_at
        || progress.last_ended_at > i64::MAX as u64 / 1000
        || progress.first_revision == 0
        || progress.first_revision > progress.last_revision
        || progress.last_revision > i64::MAX as u64
        || progress.sequence > i64::MAX as u64
    {
        return false;
    }
    match progress.previous_digest {
        Some(value) if progress.sequence > 0 && digest(value) => {}
        None if progress.sequence == 0 => {}
        _ => return false,
    }
    match progress.projected_revision {
        Some(revision) => {
            progress.first_revision <= revision
                && revision <= progress.last_revision
                && progress.sequence >= 2
        }
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_stream_continuity_rule(stored, incoming, result),
))]
pub fn allocated_stream_continuity(
    stored: &AllocatedStreamEnd<'_>,
    incoming: &AllocatedStreamAppend<'_>,
) -> bool {
    stored.owner == incoming.owner
        && stored.issuer == incoming.issuer
        && stored.tracking_started_at == incoming.tracking_started_at
        && stored.revision < incoming.revision
        && stored.ended_at <= incoming.started_at
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_stream_initial_position_rule(complete_lifecycle, revision, &result),
))]
pub fn allocated_stream_initial_position(
    complete_lifecycle: bool,
    revision: u64,
) -> InitialAllocatedPosition {
    InitialAllocatedPosition {
        first_revision: revision,
        last_revision: revision,
        complete_lifecycle: complete_lifecycle && revision == 1,
        sequence: 0,
        previous_digest: None,
        projected_revision: None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_stream_id_versions_rule(stream, epoch, result),
))]
pub fn allocated_stream_id_versions(stream: Option<usize>, epoch: Option<usize>) -> bool {
    stream == Some(4) && epoch == Some(4)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_record_payload_rule(version, record, result),
))]
pub fn allocated_record_payload<T>(version: Option<i64>, record: Option<T>) -> Option<T> {
    if version == Some(1) {
        record
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    requires compare.requires((stored, canonical)),
    ensures allocated_stream_envelope_rule(stored, canonical, compare, equal),
))]
pub fn allocated_stream_envelope_matches<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    stored: &'a T,
    canonical: &'a T,
    compare: F,
) -> bool {
    compare(stored, canonical)
}

#[cfg_attr(verus_keep_ghost, verus_spec(encoded => ensures
    allocated_digest_hex_rule(digest_bytes@, encoded@),
))]
pub fn allocated_digest_hex(digest_bytes: &[u8; 32]) -> Vec<u8> {
    let mut encoded = Vec::with_capacity(64);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 64, encoded@.len() == index,
            forall |i: int| 0 <= i < index ==> #[trigger] encoded@[i] == allocated_digest_digit(digest_bytes@, i),
        decreases 64 - index,
    ))]
    while index < 64 {
        let value = digest_bytes[index / 2];
        let nibble = if index % 2 == 0 { value / 16 } else { value % 16 };
        encoded.push(hex_nibble(nibble));
        index += 1;
    }
    encoded
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_resource_receipt_rule(released, receipt, result),
))]
pub fn allocated_resource_receipt<T>(released: bool, receipt: Option<&T>) -> Option<&T> {
    if released {
        None
    } else {
        receipt
    }
}
