//! Encode the actual stored ciphertext without escaping the Base64 alphabet again.
use axum::response::{IntoResponse, Response};
use base64::{engine::general_purpose::STANDARD, Engine};

pub(super) fn record(id: &str, owner: &str, blob: &[u8], version: u64) -> Response {
    #[derive(serde::Serialize)]
    struct Header<'a> {
        record_id: &'a str,
        owner: &'a str,
        version: u64,
        created_at: &'static str,
        updated_at: &'static str,
    }
    let mut bytes = serde_json::to_vec(&Header {
        record_id: id,
        owner,
        version,
        created_at: "now",
        updated_at: "now",
    })
    .unwrap();
    bytes.pop();
    bytes.extend_from_slice(b",\"blob\":\"");
    let start = bytes.len();
    bytes.resize(start + blob.len().div_ceil(3) * 4, 0);
    STANDARD.encode_slice(blob, &mut bytes[start..]).unwrap();
    bytes.extend_from_slice(b"\"}");
    ([("content-type", "application/json")], bytes).into_response()
}
