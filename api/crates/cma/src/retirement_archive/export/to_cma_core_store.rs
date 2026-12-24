//! Definitions that move to `cma-core-store`.

use super::*;

pub(crate) fn exclusion(request: &Request) -> Result<Vec<u8>> {
    let bytes =
        layer3_adapter::archive_source::read_private_file(&request.exclusion_receipt, 1024 * 1024)?;
    if digest(&bytes) != request.exclusion_sha256 {
        return Err(REFUSED);
    }
    let value: ExclusionReceipt = serde_json::from_slice(&bytes).map_err(|_| REFUSED)?;
    value.require(request, &layer2_core::now_rfc3339())?;
    Ok(bytes)
}
