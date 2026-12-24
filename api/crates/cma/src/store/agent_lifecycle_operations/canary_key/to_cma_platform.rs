//! Definitions that move to `cma-platform`.

use super::*;

pub(crate) fn operation_id(key: &str) -> Option<&str> {
    if !is_reserved(key) {
        return None;
    }
    let body = key.strip_prefix(OPERATION_PREFIX)?;
    let id = body.get(..OPERATION_ID_BYTES)?;
    let padding = body.get(OPERATION_ID_BYTES..)?;
    if id
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        && padding.bytes().all(|byte| byte == b'.')
    {
        Some(id)
    } else {
        None
    }
}

pub(crate) fn profile_key(operation_id: &str, kind: &str) -> String {
    format!("runtime-canary-profile:{operation_id}:{kind}")
}
