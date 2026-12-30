use crate::service_key::prefix::has_key_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bearer_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bearer_header_rule(header@, require_key_prefix, result)))]
pub fn accepts_bearer_header(header: &[u8], require_key_prefix: bool) -> bool {
    header.len() >= 7
        && header[0] == b'B'
        && header[1] == b'e'
        && header[2] == b'a'
        && header[3] == b'r'
        && header[4] == b'e'
        && header[5] == b'r'
        && header[6] == b' '
        && accepts_token(&header[7..header.len()], require_key_prefix)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bearer_token_rule(token@, require_key_prefix, result)))]
pub fn accepts_token(token: &[u8], require_key_prefix: bool) -> bool {
    !token.is_empty()
        && token.len() <= 16_384
        && token.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == visible_token_byte(*byte)))]
            |byte| (b'!'..=b'~').contains(byte),
        )
        && (!require_key_prefix || has_key_prefix(token))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures unique_bearer_suffix_rule(count, header, require_key_prefix, result),
))]
pub fn unique_bearer_suffix(
    count: usize,
    header: &[u8],
    require_key_prefix: bool,
) -> Option<&[u8]> {
    if count != 1 || !accepts_bearer_header(header, require_key_prefix) {
        return None;
    }
    Some(&header[7..header.len()])
}
