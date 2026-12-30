use cma_runtime_wire::byte_sink::{be_u64, framed_u64};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn snapshot_digest_bytes_rule(
    before: Seq<u8>, after: Seq<u8>, fields: SnapshotDigestFields<'_>, epoch: u64,
) -> bool {
    let exact = before + b"cma-home-snapshot-v1\0"@
        + framed_u64(fields.capture_id.spec_bytes())
        + framed_u64(fields.home_request_sha256.spec_bytes())
        + framed_u64(fields.volume_id.spec_bytes())
        + framed_u64(fields.receipt_request_sha256.spec_bytes())
        + framed_u64(fields.storage_reference.spec_bytes())
        + framed_u64(fields.storage_generation.spec_bytes())
        + framed_u64(fields.snapshot_class.spec_bytes())
        + be_u64(epoch);
    after =~= exact
}

}
