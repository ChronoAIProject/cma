//! Retained creation outcome evidence.

pub fn valid_sandbox_id(id: &str) -> bool {
    id.strip_prefix("sbx_").is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix.len() <= 64
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    })
}
