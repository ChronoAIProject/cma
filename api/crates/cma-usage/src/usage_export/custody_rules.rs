use super::EvidenceError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures destination_rule(destination, result)))]
pub fn producer_destination(destination: &[u8]) -> bool {
    if destination.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= destination.len(), destination.len() == 64,
            forall |i: int| 0 <= i < index ==> destination_hex_byte(#[trigger] destination@[i]),
        decreases destination.len() - index
    ))]
    while index < destination.len() {
        let byte = destination[index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    producer_custody_rule(version, same_destination, forbidden, result)
))]
pub fn producer_custody(
    version: i64,
    same_destination: bool,
    forbidden: bool,
) -> Result<bool, EvidenceError> {
    if version != 1 || !same_destination {
        return Err(EvidenceError::Corrupt);
    }
    Ok(forbidden)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StreamWatermark {
    pub tracking_start: u64,
    pub revision: u64,
    pub ended_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    stream_continuation_rule(owner, issuer, retained, tracking_start, revision, started_at, result)
))]
pub fn stream_continues(
    owner: bool,
    issuer: bool,
    retained: StreamWatermark,
    tracking_start: u64,
    revision: u64,
    started_at: u64,
) -> bool {
    owner
        && issuer
        && retained.tracking_start == tracking_start
        && retained.revision < revision
        && retained.ended_at <= started_at
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    initial_stream_scope_rule(lifecycle_complete, revision, result)
))]
pub fn initial_stream_complete(lifecycle_complete: bool, revision: u64) -> bool {
    lifecycle_complete && revision == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreviousCapture {
    pub revision: u64,
    pub ended_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    capture_continuation_rule(previous, revision, started_at, baseline, result)
))]
pub fn capture_continuation(
    previous: Option<PreviousCapture>,
    revision: u64,
    started_at: u64,
    baseline: bool,
) -> (Option<u64>, bool) {
    match previous {
        None => (None, false),
        Some(PreviousCapture {
            revision: old_revision,
            ended_at,
        }) => {
            let gap =
                old_revision.checked_add(1) != Some(revision) || ended_at != started_at || baseline;
            (Some(old_revision), gap)
        }
    }
}
