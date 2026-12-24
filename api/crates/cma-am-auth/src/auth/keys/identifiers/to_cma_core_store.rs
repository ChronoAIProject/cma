//! Definitions that move to `cma-core-store`.

pub fn valid_provider_key_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && valid_identifier_bytes(value)
}

pub(super) fn valid_identifier_bytes(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}
