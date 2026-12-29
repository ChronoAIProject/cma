#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::lower_hex_rule(bytes@, expected_len as int, result)))]
pub fn is_lower_hex(bytes: &[u8], expected_len: usize) -> bool {
    bytes.len() == expected_len
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == super::lower_hex_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::release_identity_rule(source@, service_matches, digest, result)))]
pub fn check_release_identity(
    source: &[u8],
    service_matches: bool,
    digest: Option<&[u8]>,
) -> crate::Result<()> {
    if is_lower_hex(source, 40)
        && service_matches
        && match digest {
            Some(value) => is_lower_hex(value, 64),
            None => false,
        }
    {
        Ok(())
    } else {
        Err("migration requires the service's immutable release identity")
    }
}
