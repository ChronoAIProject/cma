const MAX_IMAGE_REFERENCE_LENGTH: usize = 2_048;
pub(super) const SHA256_SEPARATOR: &str = "@sha256:";

pub(super) fn parse_pinned_image(key: &str, raw: &str) -> Result<String, String> {
    let valid = raw
        .rsplit_once(SHA256_SEPARATOR)
        .is_some_and(|(image, digest)| {
            raw.len() <= MAX_IMAGE_REFERENCE_LENGTH
                && !image.is_empty()
                && !image.contains('@')
                && !image.contains("://")
                && !image.starts_with(['.', '-', '_', '/', ':'])
                && !image.ends_with(['.', '-', '_', '/', ':'])
                && !image.contains("//")
                && image.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b':')
                })
                && digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        });
    if !valid {
        return Err(format!(
            "{key} must be an immutable OCI image reference ending in @sha256: and 64 lowercase hexadecimal digits"
        ));
    }
    Ok(raw.to_owned())
}
