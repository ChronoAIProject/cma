use super::transport_review::upload_digest_suffix_result;
use crate::rules::{activation_id_result, digest_bytes_result, document_path_result};

verus! {

pub open spec fn stored_inventory_binding_result(
    present: bool, decoded: Option<&str>, requested: &str, result: Result<(), DocumentError>,
) -> bool {
    let malformed = present && decoded is None;
    let different = decoded is Some && decoded->Some_0@ != requested@;
    result == if malformed { Err(DocumentError::Corrupt) }
        else if different { Err(DocumentError::Conflict) }
        else { Ok(()) }
}

pub open spec fn storage_binding_request_result(
    activation: Seq<u8>, inventory: Seq<u8>, namespace: Seq<u8>, result: Result<(), DocumentError>,
) -> bool {
    let qualified = activation_id_result(activation, true)
        && digest_bytes_result(inventory, true) && digest_bytes_result(namespace, true);
    result == if qualified { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn storage_upload_admission_result(
    bytes: usize, generation: u64, path_and_digest: Option<(&[u8], &[u8])>,
    result: Result<(), DocumentError>,
) -> bool {
    let authorized = 1 <= bytes <= 1_048_576 && 1 <= generation <= 9_007_199_254_740_991;
    let name = path_and_digest is None
        || upload_digest_suffix_result(path_and_digest->Some_0.0@, path_and_digest->Some_0.1@, true);
    result == if authorized && name { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn maintenance_listing_request_result(
    enabled: bool, prefix: Seq<u8>, cursor_bytes: Option<usize>, result: Result<(), DocumentError>,
) -> bool {
    let allowed = document_path_result(prefix, true, true)
        && (cursor_bytes is None || cursor_bytes->Some_0 <= 4096);
    result == if !enabled { Err(DocumentError::Unavailable) }
        else if allowed { Ok(()) }
        else { Err(DocumentError::Invalid) }
}

pub open spec fn fenced_delete_request_result(
    enabled: bool, key: Seq<u8>, generation: u64, result: Result<(), DocumentError>,
) -> bool {
    let allowed = document_path_result(key, false, true) && 2 <= generation <= 9_007_199_254_740_991;
    result == if !enabled { Err(DocumentError::Unavailable) }
        else if allowed { Ok(()) }
        else { Err(DocumentError::Invalid) }
}

}
