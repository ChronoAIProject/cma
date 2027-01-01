#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_policy_spec.rs");

// The caller has trimmed the decoded text. The existing bearer filter also
// rejects the space byte, all ASCII control bytes, and DEL.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    custody_bearer_text_rule(token@, allowed)
))]
pub fn custody_bearer_text_allowed(token: &[u8]) -> bool {
    if token.is_empty() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==>
            32 < #[trigger] token@[i] && token@[i] != 127,
    ))]
    for index in 0..token.len() {
        let byte = token[index];
        if byte <= 32 || byte == 127 {
            return false;
        }
    }
    true
}

// A write requires its configured writer. Reads always use the independent verifier.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures custody_credential_path_rule(writer, write_path, verify_path, path)))]
pub fn custody_credential_path<'a, T>(
    writer: bool,
    write_path: Option<&'a T>,
    verify_path: &'a T,
) -> Option<&'a T> {
    if writer {
        write_path
    } else {
        Some(verify_path)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(prefix => ensures custody_upload_path_rule(upload, prefix)))]
pub fn custody_upload_path(upload: bool) -> Option<&'static str> {
    if upload {
        Some("upload")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(payload => ensures custody_request_payload_rule(body, payload)))]
pub fn custody_request_payload<T>(body: Option<T>) -> Option<(&'static str, T)> {
    match body {
        Some(bytes) => Some(("application/octet-stream", bytes)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures custody_generation_query_rule(generation, query)))]
pub fn custody_generation_query(generation: Option<&str>) -> Option<(&'static str, &str)> {
    match generation {
        Some(generation) => Some(("generation", generation)),
        None => None,
    }
}
