use cma_runtime_wire::home_volume::volume_identifier_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn snapshot_capture_header_rule(
    epoch: u64, capture_id: &str, snapshot_class: &str, accepted: bool,
) -> bool {
    accepted == (epoch > 0
        && volume_identifier_rule(capture_id)
        && volume_identifier_rule(snapshot_class)
        && capture_id.spec_bytes().len() <= 253
        && snapshot_class.spec_bytes().len() <= 253)
}

pub open spec fn snapshot_receipt_fields_rule(
    receipt: SnapshotReceiptFields<'_>, capture_id: &str, request_digest: &str, accepted: bool,
) -> bool {
    accepted == ((receipt.capture_id@, receipt.request_digest@) == (capture_id@, request_digest@)
        && volume_identifier_rule(receipt.reference) && receipt.reference.spec_bytes().len() <= 253
        && volume_identifier_rule(receipt.generation) && receipt.generation.spec_bytes().len() <= 253)
}

}
