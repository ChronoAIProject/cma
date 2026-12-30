use cma_runtime_wire::home_volume::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

// Rule — A capture requires a nonzero epoch and valid capture and class identifiers within the 253-byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_capture_header_rule(epoch, capture_id, snapshot_class)))]
pub fn snapshot_capture_header_valid(epoch: u64, capture_id: &str, snapshot_class: &str) -> bool {
    epoch != 0
        && capture_id.as_bytes().len() <= 253
        && identifier(capture_id)
        && snapshot_class.as_bytes().len() <= 253
        && identifier(snapshot_class)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotReceiptFields<'a> {
    pub capture_id: &'a str,
    pub request_digest: &'a str,
    pub reference: &'a str,
    pub generation: &'a str,
}

// Rule — The receipt must bind the exact capture and digest and name a valid provider reference and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_receipt_fields_rule(receipt, capture_id, request_digest)))]
pub fn snapshot_receipt_matches(
    receipt: SnapshotReceiptFields<'_>,
    capture_id: &str,
    request_digest: &str,
) -> bool {
    receipt.capture_id == capture_id
        && receipt.request_digest == request_digest
        && receipt.reference.as_bytes().len() <= 253
        && identifier(receipt.reference)
        && receipt.generation.as_bytes().len() <= 253
        && identifier(receipt.generation)
}
