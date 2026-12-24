//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) fn receipt_key(launch: &str) -> Document {
    doc! {"_id": {"scope": "launch_home_capacity", "launch": launch}}
}

pub(in crate::store) fn fence_key() -> Document {
    doc! {"_id": {"scope": "global_sandbox_capacity"}}
}

pub(crate) fn pending_homes(document: Option<&Document>) -> Result<u64, StoreError> {
    let Some(document) = document else {
        return Ok(0);
    };
    require_version(document).map_err(StoreError::Malformed)?;
    match document.get("pending_launch_homes") {
        None => Ok(0),
        Some(Bson::Int64(count)) => u64::try_from(*count),
        Some(Bson::Int32(count)) => u64::try_from(*count),
        Some(_) => return Err(StoreError::Malformed("invalid pending home count".into())),
    }
    .map_err(|_| StoreError::Malformed("negative pending home count".into()))
}
